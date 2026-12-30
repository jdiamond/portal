//! Top-level App struct and event loop.
//!
//! Orchestrates: list → details → render → input.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use anyhow::Result;
use crossterm::event::{self, Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use futures_util::{Stream, StreamExt};
use ratatui::backend::Backend;
use ratatui::{Frame, Terminal};

use crate::clipboard::{Clipboard, SystemClipboard};
use crate::commands::{self, PendingSpawn, Ran};
use crate::config::{
    Config, DEFAULT_THEME, DefaultMode, FilterOn, ViewEntry, ViewOrigin, ViewStartupAction,
    check_set, declared_vars,
};
use crate::expr::{Argument, var_values};
use crate::item::Item;
use crate::keymap::{
    self, Action, ActionConfig, ActionKind, CommandConfig, GotoConfig, Key, RunOn, ShellMode,
};
use crate::list::{Look, News, ROWS_OUTDATED, ROWS_PARTIAL};
use crate::menu::{ActionMenu, MenuEntry, MenuGroup, MenuOutcome, MenuTab, MenuTarget};
use crate::open_lists::{OpenLists, Visit};
use crate::panics;
use crate::popups::{Confirm, Popup, Popups};
use crate::process::Foreground;
use crate::prompt::{Prompt, PromptOutcome, one_line};
use crate::search::SearchDirection;
use crate::terminal::{AppTerminal, close_terminal, open_terminal, wait_to_go_back};
use crate::ui;
use crate::ui::scroll::{Move, Scroll};
use crate::ui::theme::Theme;
use crate::updates::WakeSignal;
use crate::view::{Invalidation, Location};

/// How long typing pauses before a filter runs the list command, when no setting
/// says.
const LIST_FILTER_DEBOUNCE_MS: u64 = 250;

/// How long a warning about leaving waits to be confirmed.
const LEAVE_CONFIRM: Duration = Duration::from_secs(5);

/// How long a notice or "Done" stays in the status bar, when no setting says.
const NOTICE_DURATION_MS: u64 = 3000;
/// How long each step of the spinner lasts.
const SPINNER_STEP_MS: u64 = 120;

// ── App ───────────────────────────────────────────────────────────────

pub struct App {
    pub config: Config,
    pub(crate) theme: Theme,
    /// The theme in use, and the one to return to if the picker is cancelled.
    theme_name: String,
    /// Whether the theme in use came from `--theme` and not the config.
    theme_from_cli: bool,
    theme_before_picker: Option<String>,
    /// The open views, the one on screen among them, and the history.
    pub(crate) lists: OpenLists,
    /// What wakes the main loop. This is the only one, and `lists` gives it to
    /// every view.
    wake_signal: WakeSignal,
    /// Whether Portal was started with a filter, which a single match may act on.
    startup_filter: bool,
    /// What the toggle chose for this session, over every setting.
    session_filter_on: Option<FilterOn>,
    pub handoff_file: Option<PathBuf>,
    /// Where a copy action sends its text.
    clipboard: Box<dyn Clipboard>,
    /// The CLI's `--no-startup-actions`: never run an action at startup.
    no_startup_actions: bool,
    pub running: bool,
    /// What is open over the list: help, the error log, a picker, a question.
    popups: Popups,
    /// Ring buffer of recent errors: (item name, message).
    pub errors: VecDeque<(String, String)>,
    pending_spawn: Option<PendingSpawn>,
    /// When leaving was last refused because of unfinished actions.
    leave_warned: Option<Instant>,
    /// Something to tell the user for a moment.
    notice: Option<(String, Instant)>,
    /// Something happened since the screen was last drawn.
    redraw: bool,
    /// What the bars said when the screen was last drawn. They are where time
    /// passing shows, as a spinner turns or a message expires.
    drawn_bars: Vec<ui::bar::Piece>,
    /// The prompt being typed at, which holds what isn't in effect yet.
    prompt: Option<Prompt>,
}

impl App {
    pub fn new(
        config: Config,
        handoff_file: Option<PathBuf>,
        initial_filter: Option<String>,
    ) -> Self {
        let theme_name = config.theme_name().to_string();
        let theme_from_cli = config.theme_from_cli;
        let theme = Theme::resolve(&config.themes, &theme_name);
        let wake_signal = WakeSignal::default();
        let mut lists = OpenLists::new(&config, wake_signal.clone());
        // A startup filter is in effect from the start, whenever typed ones are.
        // Where the list command filters, it's told before it first runs, and
        // without one the var's own value is the filter.
        let startup_filter = initial_filter.as_ref().is_some_and(|text| !text.is_empty());
        if let Some(text) = initial_filter {
            lists.shown_mut().start_with_filter(&text);
        }
        let mut app = Self {
            config,
            theme,
            theme_name,
            theme_from_cli,
            theme_before_picker: None,
            lists,
            wake_signal,
            startup_filter,
            session_filter_on: None,
            handoff_file,
            clipboard: Box::new(SystemClipboard::default()),
            no_startup_actions: false,
            running: true,
            popups: Popups::default(),
            notice: None,
            redraw: true,
            drawn_bars: Vec::new(),
            leave_warned: None,
            errors: VecDeque::new(),
            pending_spawn: None,
            prompt: None,
        };
        app.prompt_for_opened_view();
        app
    }

    /// Turn off running a startup single match's action for this run, as the
    /// `--no-startup-actions` flag does.
    #[must_use]
    pub fn without_startup_actions(mut self) -> Self {
        self.no_startup_actions = true;
        self
    }

    /// The prompt that is open, if one is.
    pub(crate) fn prompt(&self) -> Option<&Prompt> {
        self.prompt.as_ref()
    }

    /// Whether the filter prompt is open.
    pub(crate) fn filtering(&self) -> bool {
        self.prompt().is_some_and(Prompt::is_filter)
    }

    /// Whether the search prompt is open.
    pub(crate) fn searching(&self) -> bool {
        self.prompt().is_some_and(|prompt| !prompt.is_filter())
    }

    /// When a typed filter applies: the session's toggle, else the view's
    /// setting, else the config's, else as it is typed.
    fn filter_on(&self) -> FilterOn {
        self.session_filter_on
            .or(self.lists.shown().view().config.filter_on)
            .or(self.config.filter_on)
            .unwrap_or_default()
    }

    /// How long a notice stays.
    fn notice_duration(&self) -> Duration {
        Duration::from_millis(self.config.notice_duration.unwrap_or(NOTICE_DURATION_MS))
    }

    /// How long typing pauses before the filter applies as you type.
    fn filter_debounce(&self) -> Duration {
        let milliseconds = self
            .lists
            .shown()
            .view()
            .config
            .filter_debounce
            .or(self.config.filter_debounce);
        // Running the list command for every key is worth a pause by itself.
        let unset = match self.lists.shown().view().filter_var() {
            Some(_) => LIST_FILTER_DEBOUNCE_MS,
            None => 0,
        };
        Duration::from_millis(milliseconds.unwrap_or(unset))
    }

    /// The typed filter changed: apply it now, later, or leave it for `Enter`.
    fn filter_edited(&mut self, text: &str) {
        let follows =
            self.filter_on() == FilterOn::Change && text != self.lists.shown().filter_text();
        if follows && self.filter_debounce().is_zero() {
            self.apply_filter(text);
        } else if let Some(prompt) = &mut self.prompt {
            prompt.set_waiting(follows);
        }
    }

    /// Apply a filter whose debounce is over.
    fn apply_due_filter(&mut self) {
        let debounce = self.filter_debounce();
        if let Some(prompt) = &self.prompt
            && prompt.wait_left(debounce) == Some(Duration::ZERO)
        {
            let text = prompt.text().to_string();
            self.apply_filter(&text);
        }
    }

    /// How the table is framed: the view's choice, else the config's.
    pub(crate) fn border(&self) -> crate::config::Border {
        self.lists
            .shown()
            .view()
            .config
            .table
            .border
            .unwrap_or(self.config.border)
    }

    /// Access the resolved theme.
    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// Run the main event loop. A single match with the initial filter runs a
    /// handoff startup action without starting the TUI.
    pub async fn run(&mut self) -> Result<()> {
        // Other views wait until they are first shown.
        self.lists.shown_mut().load();
        self.await_direct_jump().await;
        if self.jump_to_only_match() {
            return Ok(());
        }
        self.lists.shown_mut().hold_back();

        let enhanced = crossterm::terminal::supports_keyboard_enhancement().unwrap_or(false);
        panics::on_panic(move || close_terminal(enhanced));
        let mut terminal = open_terminal(enhanced);
        let result = self.run_event_loop(&mut terminal, enhanced).await;
        close_terminal(enhanced);
        result
    }

    /// The actions a single startup match would run the first of, before
    /// checking whether that can run without showing the TUI. Precedence: CLI
    /// flag, global veto, per-view setting, global default, `default_action`.
    fn startup_actions(&self) -> Vec<Action> {
        if self.no_startup_actions || self.config.disable_startup_single_match_action {
            return Vec::new();
        }
        let view = &self.lists.shown().view().config;
        match &view.startup_single_match_action {
            Some(ViewStartupAction::Disabled) => Vec::new(),
            Some(ViewStartupAction::Action(name)) => self.named_actions(std::slice::from_ref(name)),
            None => match self.config.startup_single_match_action {
                Some(false) => Vec::new(),
                Some(true) | None => self.default_actions(),
            },
        }
    }

    /// Whether a startup action might leave Portal without asking anything.
    fn may_jump(&self) -> bool {
        let actions = self.startup_actions();
        actions
            .iter()
            .any(|action| matches!(action, Action::Custom(action) if leaves_unasked(action)))
    }

    /// Whether the initial filter settled on one item and jumped to it.
    fn jump_to_only_match(&mut self) -> bool {
        if !self.startup_filter
            || self.lists.shown().rows_unsure().is_some()
            || self.popups.error_log().is_some()
            || self.lists.shown().filtered_indices().len() != 1
            || !self.may_jump()
        {
            return false;
        }
        self.lists.shown_mut().put_on_first_row();
        let actions = self.startup_actions();
        match self.first_of(&actions, true) {
            Some((Action::Custom(action), Ok(Applies::Yes(rows)))) if leaves_unasked(action) => {
                self.perform(action, rows);
            }
            Some((_, Err(failure))) => self.report_when(failure),
            _ => {}
        }
        !self.running
    }

    /// Run until told to stop. Between things to do it sleeps: until a key, an
    /// update from a command, or the moment something on screen changes by
    /// itself, such as a spinner's next step.
    async fn run_event_loop(&mut self, terminal: &mut AppTerminal, enhanced: bool) -> Result<()> {
        let mut events = Some(EventStream::new());
        while self.running {
            // Suspend TUI to spawn external commands, then resume.
            if let Some(spawn) = self.pending_spawn.take() {
                // So that the commands get the keys, not Portal.
                drop(events.take());
                // Before raw mode ends, after which `Ctrl+C` is a signal.
                let foreground = Foreground::begin()?;
                close_terminal(enhanced);
                let ran = commands::run_rows(spawn, &foreground);
                if ran.foreground_pause {
                    // Carry on if the terminal can't be asked.
                    let _ = wait_to_go_back();
                }
                *terminal = open_terminal(enhanced);
                drop(foreground);
                self.redraw = true;
                self.after_foreground(ran);
                while event::poll(Duration::from_millis(0)).unwrap_or(false) {
                    let _ = event::read();
                }
                events = Some(EventStream::new());
                continue;
            }

            let stream = events.as_mut().expect("the events are open");
            if !self.turn(terminal, stream).await? {
                // The terminal went away.
                break;
            }
        }

        Ok(())
    }

    /// One turn of the event loop: take in what commands have sent, draw if that
    /// changed the screen, and wait for something else. Every turn does all
    /// three, so neither a stream of updates nor a held key can keep the other
    /// waiting. Returns false once the events have ended.
    async fn turn<B, S>(&mut self, terminal: &mut Terminal<B>, events: &mut S) -> Result<bool>
    where
        B: Backend<Error: std::error::Error + Send + Sync + 'static>,
        S: Stream<Item = std::io::Result<Event>> + Unpin,
    {
        self.drain_status();
        self.schedule_details();
        if self.take_redraw() {
            terminal.draw(|frame| self.draw(frame))?;
            self.collect_reports();
            // Now that the rows on screen are known, more may be wanted, so
            // there is another turn to come. A key goes first.
            self.wake_signal.send();
        }
        self.wait_for_something(events).await
    }

    /// Sleep until something needs attention: an event, which is handled, an
    /// update from a command, or the moment something on screen changes by
    /// itself. With none of those it sleeps for good, using nothing. An event
    /// comes before the rest. Returns false once the events have ended.
    async fn wait_for_something<S>(&mut self, events: &mut S) -> Result<bool>
    where
        S: Stream<Item = std::io::Result<Event>> + Unpin,
    {
        let deadline = self.next_wake();
        tokio::select! {
            biased;
            event = events.next() => match event {
                Some(event) => self.handle_event(event?),
                None => return Ok(false),
            },
            () = self.wake_signal.wait() => {}
            () = sleep_for(deadline) => {}
        }
        self.apply_due_filter();
        Ok(true)
    }

    fn handle_event(&mut self, event: Event) {
        match event {
            Event::Key(key) if key.kind == KeyEventKind::Press => self.handle_key(key),
            Event::Paste(text) => self.handle_paste(&text),
            Event::Resize(..) => self.redraw = true,
            _ => {}
        }
    }

    /// How long until something on screen changes with nothing to say so:
    /// a spinner's next step, or a message that has had its time, which the
    /// bars show.
    fn next_wake(&self) -> Option<Duration> {
        let mut soonest: Option<Duration> = None;
        let mut by = |wait: Duration| soonest = Some(soonest.map_or(wait, |s| s.min(wait)));

        let busy = self.lists.shown().view().is_busy();
        if self.lists.shown().loading()
            || busy
            || self.lists.shown().view().scoring_name().is_some()
        {
            let now = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            by(Duration::from_millis(
                SPINNER_STEP_MS - now % SPINNER_STEP_MS,
            ));
        }
        if !self.lists.shown().loading()
            && !busy
            && let Some(done_at) = self.lists.shown().view().operations_done_at
            && let Some(left) = self.notice_duration().checked_sub(done_at.elapsed())
        {
            by(left);
        }
        if let Some((_, since)) = &self.notice
            && let Some(left) = self.notice_duration().checked_sub(since.elapsed())
        {
            by(left);
        }
        if self.unfinished_actions() > 0
            && let Some(at) = self.leave_warned
            && let Some(left) = LEAVE_CONFIRM.checked_sub(at.elapsed())
        {
            by(left);
        }
        let debounce = self.filter_debounce();
        if let Some(left) = self.prompt().and_then(|prompt| prompt.wait_left(debounce)) {
            by(left);
        }
        soonest
    }

    /// Whether the screen is out of date, which only draws if it is: a frame
    /// costs rebuilding the screen, and whatever it sends over the wire, even
    /// when nothing on it moved.
    ///
    /// What changes without anything happening is what the bars say, so that's
    /// compared; every other change comes from a key, a resize, an update from
    /// a command, or an error, each of which says so.
    fn take_redraw(&mut self) -> bool {
        let bars = ui::bar::contents(self);
        let changed = std::mem::take(&mut self.redraw) || bars != self.drawn_bars;
        self.drawn_bars = bars;
        changed
    }

    /// With an initial query, hold the TUI until the list command has printed
    /// everything, or until a second match rules out jumping directly.
    async fn await_direct_jump(&mut self) {
        if !self.startup_filter || !self.may_jump() {
            return;
        }
        while self.lists.shown().view().listing && self.lists.shown().filtered_indices().len() < 2 {
            // Each item listed wakes this.
            self.wake_signal.wait().await;
            self.drain_status();
            // Nothing is on screen, so these can't be seen to move.
            self.lists.shown_mut().place_unplaced();
        }
    }

    /// Start details commands for the items the view wants that are out of
    /// date, a few at a time, so rows scrolled past are never fetched. With
    /// none left to start, its run of commands may be over, as may those of the
    /// views off screen.
    fn schedule_details(&mut self) {
        // The one on screen comes first, and has more to start if it just did.
        let unfinished = usize::from(self.start_details());
        for list in self.lists.all_mut().skip(unfinished) {
            list.settle_operations();
        }
    }

    /// Start the next details commands, returning whether there were any to.
    fn start_details(&mut self) -> bool {
        let Some(errors) = self.lists.shown_mut().start_details() else {
            return false;
        };
        // Rows show a placeholder while their details are fetched.
        self.redraw = true;
        for (name, message) in errors {
            self.push_error(name, message);
        }
        true
    }

    /// An action's command for each of these items. What can't be worked out
    /// is reported.
    fn row_commands(&mut self, action: &CommandConfig, items: &[Item]) -> commands::RowCommands {
        let mut made = self.lists.shown_mut().row_commands(action, items);
        for (name, message) in std::mem::take(&mut made.errors) {
            self.push_error(name, message);
        }
        made
    }

    /// Catch up with what a foreground action did, once for all of its rows.
    fn after_foreground(&mut self, ran: Ran) {
        for (name, message) in ran.errors {
            self.push_error(name, message);
        }
        self.lists.shown_mut().refresh_after(ran.refresh, &ran.ids);
        if let Some(invalidation) = ran.invalidation {
            self.invalidate(&invalidation);
        }
        if let Some(left) = ran.interrupted {
            let message = match left {
                0 => "Interrupted".to_string(),
                left => format!("Interrupted, {left} not run"),
            };
            self.notice = Some((message, Instant::now()));
        }
    }

    /// Open the error log for a list that failed, which can happen at any
    /// moment. At a prompt it would take the next key, so there the error only
    /// waits in the log.
    fn show_list_failure(&mut self) {
        if self.prompt.is_none() {
            self.open_errors();
        }
    }

    /// Put the error log up, at the top where the newest is.
    fn open_errors(&mut self) {
        if self.popups.error_log().is_none() {
            self.popups.open(Popup::Errors(Scroll::default()));
        }
    }

    /// The notice to show, while it still says something.
    pub(crate) fn live_notice(&self) -> Option<&str> {
        let (message, since) = self.notice.as_ref()?;
        // Nothing is left to explain once the rows are all there.
        let explains = [ROWS_OUTDATED, ROWS_PARTIAL].contains(&message.as_str());
        let answered = explains && self.lists.shown().rows_unsure().is_none();
        (since.elapsed() < self.notice_duration() && !answered).then_some(message.as_str())
    }

    /// How many background actions are running or waiting for a turn, in any
    /// view.
    fn unfinished_actions(&self) -> usize {
        self.lists
            .all()
            .flat_map(|list| list.view().actions_running.values())
            .sum()
    }

    /// How many unfinished actions another try at leaving would stop, while the
    /// warning about that waits to be confirmed.
    pub(crate) fn leave_warning(&self) -> Option<usize> {
        let unfinished = self.unfinished_actions();
        (unfinished > 0 && self.leave_pending()).then_some(unfinished)
    }

    /// What the view on screen is doing, or has just done.
    pub(crate) fn activity(&self) -> Option<String> {
        if self.lists.shown().loading() {
            let spinner = spinner_char();
            let loaded = self.lists.shown().view().loaded();
            // A reload's count would sit oddly under the rows already listed.
            Some(if self.lists.shown().view().items.len() > loaded {
                format!(
                    "{spinner} Reloading {}...",
                    self.lists.shown().view().config.name
                )
            } else {
                format!(
                    "{spinner} Loading {}... ({loaded} found)",
                    self.lists.shown().view().config.name
                )
            })
        } else if self.lists.shown().view().is_busy() {
            Some(format!(
                "{} {} operation(s) in progress...",
                spinner_char(),
                self.lists.shown().view().busy_items()
            ))
        } else {
            let elapsed = self.lists.shown().view().operations_done_at?.elapsed();
            (elapsed < self.notice_duration()).then(|| "✓ Done".into())
        }
    }

    /// That a score command is running, once the rows it ranks are listed.
    pub(crate) fn sorting(&self) -> Option<String> {
        if self.lists.shown().loading() {
            return None;
        }
        let name = self.lists.shown().view().scoring_name()?;
        Some(format!("{} Sorting by {name}...", spinner_char()))
    }

    /// Refresh details without listing again, saying so where a filter
    /// narrowed it.
    fn refresh(&mut self) {
        if let Some(message) = self.lists.shown_mut().refresh() {
            self.notice = Some((message, Instant::now()));
        }
    }

    /// Take in what commands have sent, without waiting. While something is
    /// being chosen it waits, so the choice is about what's on screen.
    fn drain_status(&mut self) {
        if self.popups.choosing() {
            return;
        }
        let mut news = News::default();
        for list in self.lists.all_mut() {
            news.add(list.take_updates());
        }
        self.redraw |= news.received;
        if news.list_failed {
            self.show_list_failure();
        }
        for (name, message) in news.errors {
            self.push_error(name, message);
        }
        // Before what actions made stale, as listing again forgets that.
        self.lists.shown_mut().catch_up();
        for invalidation in news.invalidations {
            self.invalidate(&invalidation);
        }
        // Where the cursors are now, and what has been found, say how far to
        // read.
        for list in self.lists.all_mut() {
            list.read_on();
        }
    }

    /// Make stale what an action changed in a view, wherever it is open. A view
    /// that isn't open has nothing stale, so its file isn't read.
    fn invalidate(&mut self, invalidation: &Invalidation) {
        for list in self.lists.all_mut() {
            list.invalidate(invalidation);
        }
        self.lists.shown_mut().catch_up();
    }

    fn draw(&self, frame: &mut Frame) {
        let area = frame.area();
        frame.render_widget(
            ratatui::widgets::Block::default().style(self.theme.style("body")),
            area,
        );

        let chunks = ratatui::layout::Layout::vertical([
            ratatui::layout::Constraint::Min(0),
            ratatui::layout::Constraint::Length(1),
        ])
        .split(area);
        let (main_area, status_area) = (chunks[0], chunks[1]);

        ui::list::draw(frame, main_area, self);

        ui::bar::draw_status(frame, status_area, self);

        for popup in self.popups.iter() {
            match popup {
                Popup::Help(scroll) => {
                    ui::popup::help(
                        frame,
                        area,
                        self.lists.shown().keymap(),
                        scroll,
                        &self.theme,
                    );
                }
                Popup::Errors(scroll) => {
                    ui::popup::errors(frame, area, &self.errors, scroll, &self.theme);
                }
                Popup::Menu(menu) => ui::popup::menu(frame, area, menu, &self.theme),
                Popup::Confirm(confirm) => {
                    let Confirm {
                        question, scroll, ..
                    } = confirm;
                    ui::popup::confirm(frame, area, question, scroll, &self.theme);
                }
            }
        }
    }

    /// Apply a filter, dropping any debounce.
    fn apply_filter(&mut self, text: &str) {
        if let Some(prompt) = &mut self.prompt {
            prompt.set_waiting(false);
        }
        self.lists.shown_mut().apply_filter(text);
        self.redraw = true;
    }

    fn toggle_filter_on(&mut self) {
        let (next, message) = match self.filter_on() {
            FilterOn::Change => (FilterOn::Enter, "Filtering on Enter"),
            FilterOn::Enter => (FilterOn::Change, "Filtering as you type"),
        };
        self.session_filter_on = Some(next);
        self.notice = Some((message.into(), Instant::now()));
    }

    fn start_search(&mut self, direction: SearchDirection) {
        self.withdraw_leave_warning();
        self.lists.shown_mut().start_search(direction);
        self.prompt = Some(Prompt::search(self.theme.style("status")));
    }

    /// Preview the typed search, without narrowing the list.
    fn update_search_preview(&mut self, text: String) {
        if self.lists.shown_mut().preview_search(text) {
            self.notice = None;
        }
    }

    /// Move to the next or previous match of the active search.
    fn step_search(&mut self, reverse: bool) {
        let look = self.lists.shown_mut().step_search(reverse);
        self.say(look);
    }

    /// Say what a search came to.
    fn say(&mut self, look: Look) {
        match look {
            Look::Found => self.notice = None,
            Look::Missed(message) => self.notice = Some((message, Instant::now())),
            Look::Nothing => {}
        }
    }

    fn handle_key(&mut self, key: KeyEvent) {
        self.redraw = true;
        // The one in front gets the key. It is out of the list meanwhile, so its
        // handler can have all of `self`; one that opens another of its kind
        // mustn't stay, or it would take the new one's place.
        if let Some(mut popup) = self.popups.close() {
            let stays = match &mut popup {
                Popup::Help(scroll) => self.handle_help_key(scroll, key),
                Popup::Errors(scroll) => self.handle_errors_key(scroll, key),
                Popup::Menu(menu) => self.handle_menu_key(menu, key),
                Popup::Confirm(confirm) => self.answer(confirm, key),
            };
            if stays {
                self.popups.open(popup);
            }
            return;
        }

        if self.prompt.is_some() {
            self.handle_prompt_key(key);
            return;
        }

        if let Some(action) = self.lists.shown().action_for(key) {
            self.dispatch_action(action);
        }
    }

    /// Put pasted text where typed text would go: into the picker in front, or
    /// with no popup, the prompt. Anywhere else it does nothing, as a paste is
    /// never a key.
    fn handle_paste(&mut self, text: &str) {
        let text = one_line(text);
        if text.is_empty() {
            return;
        }
        match self.popups.close() {
            Some(mut popup) => {
                if let Popup::Menu(menu) = &mut popup {
                    self.redraw = true;
                    menu.add_to_query(&text);
                    if self.theme_before_picker.is_some() {
                        self.follow_theme_picker(menu, &MenuOutcome::Stay);
                    }
                }
                self.popups.open(popup);
            }
            None => {
                if let Some(prompt) = &mut self.prompt {
                    self.redraw = true;
                    let filter = prompt.is_filter();
                    let outcome = prompt.paste(&text);
                    self.follow_prompt(outcome, filter);
                }
            }
        }
    }

    /// Take a key while a prompt is open.
    fn handle_prompt_key(&mut self, key: KeyEvent) {
        let bound = self.lists.shown().action_for(key);
        let Some(prompt) = &mut self.prompt else {
            return;
        };
        let filter = prompt.is_filter();
        let outcome = prompt.key(key, bound.as_ref());
        self.follow_prompt(outcome, filter);
    }

    /// Do what the open prompt, a filter's or a search's, says to.
    fn follow_prompt(&mut self, outcome: PromptOutcome, filter: bool) {
        match outcome {
            PromptOutcome::Cancelled if filter => {
                self.prompt = None;
                self.lists.shown_mut().clear_filter();
            }
            PromptOutcome::Cancelled => {
                self.prompt = None;
                self.lists.shown_mut().cancel_search();
            }
            PromptOutcome::Entered(text) if filter => {
                self.prompt = None;
                self.apply_filter(&text);
            }
            PromptOutcome::Entered(text) => {
                self.prompt = None;
                let look = self.lists.shown_mut().finish_search(text);
                self.say(look);
            }
            PromptOutcome::Follow(text) if filter => self.filter_edited(&text),
            PromptOutcome::Follow(text) => self.update_search_preview(text),
            PromptOutcome::Step(rows) => self.lists.shown_mut().step(rows),
            PromptOutcome::Stay => {}
        }
    }

    /// The move through a popup that a key asks for: one that means it in every
    /// popup, or one bound to moving through the list.
    fn movement(&self, key: KeyEvent) -> Option<Move> {
        let plain = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        Move::of(key.code).filter(|_| plain).or_else(|| {
            match self.lists.shown().action_for(key)? {
                Action::NavigateUp => Some(Move::Up),
                Action::NavigateDown => Some(Move::Down),
                Action::JumpTop => Some(Move::Top),
                Action::JumpBottom => Some(Move::Bottom),
                _ => None,
            }
        })
    }

    /// Take a key while the error log is up, and say whether it stays up. `c`
    /// clears it and closes it; `Esc`, `Ctrl+C`, and the keys for quitting and
    /// for the log close it; and the keys that move scroll it. Nothing else does
    /// anything.
    fn handle_errors_key(&mut self, scroll: &Scroll, key: KeyEvent) -> bool {
        if closes_popup(key) {
            return false;
        }
        if key.code == KeyCode::Char('c') && key.modifiers.is_empty() {
            self.errors.clear();
            return false;
        }
        if let Some(movement) = self.movement(key) {
            scroll.go(movement);
            return true;
        }
        !matches!(
            self.lists.shown().action_for(key),
            Some(Action::Quit | Action::ShowErrors)
        )
    }

    /// Take a key while the short help is up, and say whether it stays up.
    /// `Esc`, `Ctrl+C`, and the key for help close it, the keys that move scroll
    /// it where it doesn't all fit, and the key for another action it shows
    /// closes it and does that. Nothing else does anything, so trying keys out
    /// changes nothing, and nor does scrolling, which arrives as arrow keys.
    fn handle_help_key(&mut self, scroll: &Scroll, key: KeyEvent) -> bool {
        let action = self.lists.shown().action_for(key);
        if closes_popup(key) || action == Some(Action::Help) {
            return false;
        }
        if let Some(movement) = self.movement(key) {
            scroll.go(movement);
        } else if let Some(action) = action.filter(ui::popup::in_help) {
            self.dispatch_action(action);
            return false;
        }
        true
    }

    /// Open the filter prompt on the filter in effect.
    pub(crate) fn open_filter_prompt(&mut self) {
        self.withdraw_leave_warning();
        let text = self.lists.shown().filter_text().to_string();
        self.prompt = Some(Prompt::filter(self.theme.style("status"), text));
    }

    /// A view has just been opened, rather than gone back to.
    fn prompt_for_opened_view(&mut self) {
        if self.config.default_mode == DefaultMode::Filter && !self.lists.shown().showing_selected()
        {
            self.open_filter_prompt();
        }
    }

    /// Do what a built-in or view action says. Keys and the action picker both
    /// go through here.
    fn dispatch_action(&mut self, action: Action) {
        match action {
            Action::Nothing => {}
            Action::Quit => {
                if self.may_leave() {
                    self.running = false;
                }
            }
            Action::Clear if self.lists.shown().showing_selected() => {
                self.lists.shown_mut().leave_selected_only();
            }
            Action::Clear if self.lists.shown().loading() => self.lists.shown_mut().stop_loading(),
            Action::Clear => self.lists.shown_mut().clear(),
            Action::ClearFilter => {
                if !self.block_in_selected_only() && !self.lists.shown().filter_text().is_empty() {
                    self.lists.shown_mut().clear_filter();
                }
            }
            Action::ClearSearch => {
                if !self.block_in_selected_only() {
                    self.lists.shown_mut().clear_search();
                }
            }
            Action::Back => self.go_back(),
            Action::Forward => self.go_forward(),
            Action::NavigateDown => self.lists.shown_mut().step(1),
            Action::NavigateUp => self.lists.shown_mut().step(-1),
            Action::JumpTop => self.lists.shown_mut().go_to_top(),
            Action::JumpBottom => self.lists.shown_mut().jump_bottom(),

            Action::Help => self.popups.open(Popup::Help(Scroll::default())),
            Action::ShowErrors => self.open_errors(),
            Action::Filter => {
                if !self.block_in_selected_only() {
                    self.open_filter_prompt();
                }
            }
            Action::ToggleFilterOn => self.toggle_filter_on(),
            Action::Search => {
                if !self.block_in_selected_only() {
                    self.start_search(SearchDirection::Forward);
                }
            }
            Action::SearchBackward => {
                if !self.block_in_selected_only() {
                    self.start_search(SearchDirection::Backward);
                }
            }
            Action::SearchNext => {
                if !self.block_in_selected_only() {
                    self.step_search(false);
                }
            }
            Action::SearchPrevious => {
                if !self.block_in_selected_only() {
                    self.step_search(true);
                }
            }
            Action::NextSort => self.next_sort(),
            Action::SortPicker => self.open_sort_picker(),
            Action::Unsort => self.unsort(),
            Action::ViewPicker => self.open_view_picker(),
            Action::ThemePicker => self.open_theme_picker(),
            Action::ToggleSelect => self.lists.shown_mut().toggle_select(),
            Action::SelectRange => self.lists.shown_mut().select_range(),
            Action::ClearSelection => self.lists.shown_mut().clear_selection(),
            Action::ShowSelected => self.lists.shown_mut().toggle_show_selected(),
            Action::RefreshCurrent => self.lists.shown_mut().refresh_current(),
            Action::Refresh => self.refresh(),
            Action::Reload => self.lists.shown_mut().load(),
            Action::DefaultAction => {
                let actions = self.default_actions();
                if !actions.is_empty() {
                    self.run_first(&actions);
                } else if !self.lists.shown().view().config.actions.is_empty() {
                    // Only where there is something to act with.
                    self.open_action_picker();
                }
            }
            Action::ActionPicker => self.open_action_picker(),
            Action::Custom(_) => self.run_first(std::slice::from_ref(&action)),
            Action::FirstOf(actions) => self.run_first(&actions),
        }
    }

    /// Say that filtering and searching are off, if showing selected items only.
    fn block_in_selected_only(&mut self) -> bool {
        if self.lists.shown().showing_selected() {
            self.notice = Some(("Not while showing selected only".into(), Instant::now()));
            true
        } else {
            false
        }
    }

    /// The view's actions of these names.
    fn named_actions(&self, names: &[String]) -> Vec<Action> {
        let actions = &self.lists.shown().view().config.actions;
        names
            .iter()
            .filter_map(|name| actions.get(name).cloned().map(Action::Custom))
            .collect()
    }

    /// What `default_action` names.
    fn default_actions(&self) -> Vec<Action> {
        self.named_actions(&self.lists.shown().view().config.default_action.0)
    }

    /// Where an action applies now. Running, choosing from a list of actions,
    /// and the action picker all ask here, so they agree. A `using` one tries
    /// every row it would run on; a look at what there is leaves all that match
    /// to be tried then. A `selected` action with nothing selected doesn't
    /// apply, so a list moves on to the next action.
    fn applies(&self, action: &ActionConfig, using: bool) -> Result<Applies, Failure> {
        let list = self.lists.shown();
        let view = list.view();
        let args = view.current_args();
        let holds = |item: Option<&Item>| {
            let Some(when) = &action.when else {
                return Ok(true);
            };
            when.holds(&view.scope(item, &args)).map_err(|message| {
                let name = item.map_or(view.config.name.as_str(), Item::display_name);
                (name.to_string(), message)
            })
        };

        let ActionKind::Run(command) = &action.kind else {
            let item = list.current_item();
            let applies = (item.is_some() || !action.needs_item()) && holds(item)?;
            return Ok(match applies {
                true => Applies::Yes(Vec::new()),
                false => Applies::No,
            });
        };
        if command.run_on == RunOn::Selected && view.selected.is_empty() {
            return Ok(match using {
                true => Applies::NothingSelected,
                false => Applies::No,
            });
        }
        if command.run_on == RunOn::Matching
            && !list.showing_selected()
            && let Some(reason) = list.rows_unsure()
        {
            return Ok(Applies::Stopped(reason));
        }
        if !using && command.run_on == RunOn::Matching {
            return Ok(match list.has_matching() {
                true => Applies::Yes(Vec::new()),
                false => Applies::No,
            });
        }
        let mut items = list.targets(command.run_on);
        if items.is_empty() {
            return Ok(Applies::No);
        }
        if using || command.run_on != RunOn::Matching {
            let mut held = Vec::with_capacity(items.len());
            for item in items {
                if holds(Some(&item))? {
                    held.push(item);
                }
            }
            items = held;
        }
        Ok(match items.is_empty() {
            true => Applies::No,
            false => Applies::Yes(items),
        })
    }

    /// The first of these that applies, or whose `when` fails, with what
    /// `applies` said of it. An action with nothing selected is passed over
    /// for later ones, and reported only if none applies. A built-in one
    /// always applies.
    fn first_of<'a>(
        &self,
        actions: &'a [Action],
        using: bool,
    ) -> Option<(&'a Action, Result<Applies, Failure>)> {
        let mut nothing_selected = None;
        for action in actions {
            let applies = match action {
                Action::Custom(action) => self.applies(action, using),
                _ => Ok(Applies::Yes(Vec::new())),
            };
            match applies {
                Ok(Applies::No) => {}
                Ok(Applies::NothingSelected) => {
                    nothing_selected.get_or_insert((action, Ok(Applies::NothingSelected)));
                }
                applies => return Some((action, applies)),
            }
        }
        nothing_selected
    }

    /// Run the first of these that applies, if any does.
    fn run_first(&mut self, actions: &[Action]) {
        match self.first_of(actions, true) {
            Some((_, Err(failure))) => self.report_when(failure),
            Some((_, Ok(Applies::Stopped(reason)))) => {
                self.notice = Some((reason.into(), Instant::now()));
            }
            Some((_, Ok(Applies::NothingSelected))) => {
                self.notice = Some(("Nothing selected".into(), Instant::now()));
            }
            Some((Action::Custom(action), Ok(Applies::Yes(rows)))) => self.perform(action, rows),
            Some((builtin, _)) => self.dispatch_action(builtin.clone()),
            None => {}
        }
    }

    fn report_when(&mut self, (name, message): Failure) {
        self.report(name, &anyhow::anyhow!("when: {message}"));
    }

    /// Do what an action says, on the items it `applies` to. A command asks
    /// first if it says to.
    fn perform(&mut self, action: &ActionConfig, targets: Vec<Item>) {
        match &action.kind {
            ActionKind::Run(command) => match &command.confirm {
                Some(question) => self.ask(question, command, targets),
                None => self.run_confirmed(command, &targets),
            },
            ActionKind::Goto(goto) => self.goto(goto),
            ActionKind::Copy(value) => self.copy_value(value),
            ActionKind::Set(set) => self.set_vars(set),
        }
    }

    /// Copy a literal or expression for the current item to the clipboard.
    /// Copying is about one item, so it does nothing when there is none and
    /// failures go to the error log.
    fn copy_value(&mut self, value: &Argument) {
        let Some(item) = self.lists.shown().current_item().cloned() else {
            return;
        };
        self.lists.shown_mut().hold();
        let name = item.display_name().to_string();
        let view = self.lists.shown().view();
        let text = match value.evaluate(&view.scope(Some(&item), &view.current_args())) {
            Ok(text) => text,
            Err(message) => {
                return self.report(name, &anyhow::anyhow!("copy: {message}"));
            }
        };
        match self.clipboard.copy(&text) {
            Ok(()) => {
                self.notice = Some(("Copied".into(), Instant::now()));
                self.redraw = true;
            }
            Err(error) => {
                self.report(name, &anyhow::anyhow!("copy: {error}"));
            }
        }
    }

    /// Set vars of the view on screen, to what they come to as the vars are
    /// now. All of them are set or none.
    fn set_vars(&mut self, set: &BTreeMap<String, Argument>) {
        let item = self.lists.shown().current_item();
        let view = self.lists.shown().view();
        let args = view.current_args();
        let scope = view.scope(item, &args);
        // One written in the global keys couldn't be checked against the view.
        let values =
            check_set(set, &view.config).and_then(|()| var_values(set, &view.config.vars, &scope));
        match values {
            Ok(values) => self.lists.shown_mut().set_vars(values),
            Err(message) => {
                let name = view.config.name.clone();
                self.report(name, &anyhow::anyhow!("set.{message}"));
            }
        }
    }

    /// Put the question an action asks about these items on screen. The answer
    /// decides whether it runs.
    fn ask(&mut self, question: &Argument, action: &CommandConfig, targets: Vec<Item>) {
        let current = self
            .lists
            .shown()
            .current_item()
            .map(|item| item.id.clone());
        let item = targets
            .iter()
            .find(|item| Some(&item.id) == current.as_ref())
            .or_else(|| targets.first())
            .cloned();
        let name = item.as_ref().map_or_else(
            || self.lists.shown().view().config.name.clone(),
            |item| item.display_name().to_string(),
        );
        let asked = {
            let view = self.lists.shown().view();
            let args = view.current_args();
            question.ask_with_items(&view.scope(item.as_ref(), &args), targets.len(), &targets)
        };
        match asked {
            Ok(mut question) => {
                // The names of what it runs on, when there is more than one.
                if targets.len() >= 2 && action.run_on != RunOn::Current {
                    for item in &targets {
                        question.push('\n');
                        question.push_str(item.display_name());
                    }
                }
                // What it runs on is decided now, whatever the answer takes.
                self.popups.open(Popup::Confirm(Confirm {
                    question,
                    scroll: Scroll::default(),
                    action: action.clone(),
                    targets,
                }));
            }
            Err(message) => {
                self.report(name, &anyhow::anyhow!("confirm: {message}"));
            }
        }
    }

    /// Take an answer to a question: `Enter` and `y` are a yes, a key that moves
    /// scrolls it and is no answer, and anything else is a no. Says whether the
    /// question stays up.
    fn answer(&mut self, confirm: &Confirm, key: KeyEvent) -> bool {
        let yes = matches!(key.code, KeyCode::Enter | KeyCode::Char('y'))
            && !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        if !yes {
            let Some(movement) = self.movement(key) else {
                return false;
            };
            confirm.scroll.go(movement);
            return true;
        }
        self.run_confirmed(&confirm.action, &confirm.targets);
        false
    }

    /// Run a command against these items.
    fn run_confirmed(&mut self, action: &CommandConfig, targets: &[Item]) {
        self.lists.shown_mut().acting_on(action.run_on, targets);
        let made = self.row_commands(action, targets);
        if action.mode == ShellMode::Background {
            if action.unselect {
                self.lists.shown_mut().unselect(&made.rows);
            }
            self.lists.shown_mut().run_in_background(action, made.rows);
            return;
        }
        let rows = made.rows;
        if made.left_out {
            self.open_errors();
        }
        if action.mode == ShellMode::Handoff {
            // A handoff runs on the current row alone.
            if action.unselect && !rows.is_empty() {
                self.lists.shown_mut().unselect(&rows[..1]);
            }
            if let Some((target, _)) = rows.into_iter().next() {
                self.handoff(&target.item_id, &target.item_name, &target.command);
            }
        } else {
            if action.unselect {
                self.lists.shown_mut().unselect(&rows);
            }
            if !rows.is_empty() {
                self.pending_spawn = Some(PendingSpawn {
                    rows,
                    refresh: action.refresh,
                    foreground_pause: action.foreground_pause,
                });
            }
        }
    }

    /// Offer everything there is to do, with its keys, in tabs: on the current
    /// item, for the view or session, and app-wide. All of them show first.
    fn open_action_picker(&mut self) {
        let heading = self.lists.shown().current_item().map_or_else(
            || self.lists.shown().view().config.display_label().to_string(),
            |item| item.display_name().to_string(),
        );
        let keymap = self.keys_now();
        let mut entries = self.item_entries(&keymap);
        let has_details = self.lists.shown().view().config.details.is_some();
        for (_, action, group) in keymap::BUILTINS {
            if !has_details && matches!(action, Action::Refresh | Action::RefreshCurrent) {
                continue;
            }
            if let Some(group) = *group {
                entries.push(builtin_entry(&keymap, action.clone(), group));
            }
        }
        let mut menu = ActionMenu::new(heading, entries);
        menu.tabs = vec![
            MenuTab {
                label: "Item",
                group: Some(MenuGroup::Item),
            },
            MenuTab {
                label: "View",
                group: Some(MenuGroup::View),
            },
            MenuTab {
                label: "Global",
                group: Some(MenuGroup::Global),
            },
            MenuTab {
                label: "All",
                group: None,
            },
        ];
        menu.active_tab = 3;
        self.popups.open(Popup::Menu(menu));
    }

    /// The keys in effect, each bound to a list standing for what it would run
    /// now.
    fn keys_now(&self) -> HashMap<Key, Action> {
        let keymap = self.lists.shown().keymap().iter();
        keymap
            .map(|(key, action)| {
                let action = match action {
                    Action::FirstOf(actions) => self
                        .first_of(actions, false)
                        .map_or(Action::Nothing, |(first, _)| first.clone()),
                    action => action.clone(),
                };
                (*key, action)
            })
            .collect()
    }

    /// The action-picker entries for the current item: the view's actions that
    /// apply, the default one first, then those written where a key is bound.
    /// With no item, other actions can still apply: those that read none and
    /// `run` actions whose `run_on` takes the selection.
    fn item_entries(&self, keymap: &HashMap<Key, Action>) -> Vec<MenuEntry> {
        let entry = |label: String, keys: String, action: Action| MenuEntry {
            label,
            keys,
            target: MenuTarget::Action(action),
            group: Some(MenuGroup::Item),
            hidden: false,
        };
        let has_item = self.lists.shown().current_item().is_some();
        let has_selection = !self.lists.shown().view().selected.is_empty();
        let takes_selection = |action: &ActionConfig| match &action.kind {
            ActionKind::Run(command) => {
                has_selection
                    && matches!(command.run_on, RunOn::Selected | RunOn::SelectedOrCurrent)
            }
            _ => false,
        };
        // One whose `when` fails is listed, so choosing it says what's wrong.
        let offered = |action: &ActionConfig| {
            (has_item || !action.needs_item() || takes_selection(action))
                && !matches!(self.applies(action, false), Ok(Applies::No))
        };
        let view = &self.lists.shown().view().config;
        // The one the default action's key would run now.
        let defaults = self.default_actions();
        let default = self.first_of(&defaults, false).and_then(|(first, _)| {
            view.actions.iter().find_map(|(name, action)| {
                matches!(first, Action::Custom(first) if Arc::ptr_eq(first, action)).then_some(name)
            })
        });
        let mut actions: Vec<_> = view.actions.iter().collect();
        actions.sort_by_key(|(name, _)| Some(*name) != default);
        let mut entries = Vec::new();
        // What each does, whatever its `help` calls it.
        let mut named = HashSet::new();
        for (name, action) in actions {
            if !offered(action) {
                continue;
            }
            let keys = keymap::keys_for(keymap, |bound| match bound {
                Action::DefaultAction => Some(name) == default,
                Action::Custom(bound) => bound.does() == action.does(),
                _ => false,
            });
            named.insert(action.does());
            let label = action.help.clone().unwrap_or_else(|| name.clone());
            entries.push(entry(label, keys, Action::Custom(action.clone())));
        }
        for (action, keys) in keymap::bound_actions(keymap) {
            if !named.contains(&action.does()) && offered(action) {
                // A command of several lines is one entry.
                let label = action.desc();
                let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
                entries.push(entry(label, keys, Action::Custom(action.clone())));
            }
        }
        entries
    }

    /// Take a key while a picker is up, and say whether it stays up. What is
    /// picked may open another.
    fn handle_menu_key(&mut self, menu: &mut ActionMenu, key: KeyEvent) -> bool {
        let outcome = menu.handle_key(key);
        if self.theme_before_picker.is_some() {
            self.follow_theme_picker(menu, &outcome);
        }
        match outcome {
            MenuOutcome::Stay => return true,
            MenuOutcome::Close | MenuOutcome::Run(MenuTarget::Theme(_)) => {}
            MenuOutcome::Run(MenuTarget::Sort(name)) => {
                if let Some(sort) = self
                    .lists
                    .shown()
                    .view()
                    .config
                    .sorts
                    .iter()
                    .position(|(sort_name, _)| *sort_name == name)
                {
                    self.lists.shown_mut().apply_sort(Some(sort));
                }
            }
            MenuOutcome::Run(MenuTarget::View(name)) => self.open_view(&name),
            MenuOutcome::Run(MenuTarget::Action(action)) => self.dispatch_action(action),
        }
        false
    }

    /// Offer every view there is to open, by label, narrowed by typing. Tabs
    /// split your files from the built-ins, with all of them showing by default.
    /// Hidden views appear only when the show-hidden toggle is on.
    fn open_view_picker(&mut self) {
        let mut views: BTreeMap<String, ViewEntry> = match self.config.available_entries() {
            Ok(entries) => entries
                .into_iter()
                .map(|entry| (entry.name.clone(), entry))
                .collect(),
            Err(error) => return self.report("views".into(), &error),
        };
        // A view already read is shown as it was read, and one opened by its
        // path is listed too, to get back to it.
        for view in self.lists.configs_read() {
            let entry = ViewEntry {
                name: view.name.clone(),
                label: view.display_label().to_string(),
                origin: view.origin,
                hidden: view.hidden,
            };
            views.insert(entry.name.clone(), entry);
        }

        let current = self.lists.shown().view().config.name.clone();
        let entries: Vec<MenuEntry> = views
            .into_values()
            .map(|view| MenuEntry {
                keys: if view.name == current {
                    "(current)".into()
                } else {
                    String::new()
                },
                label: view.label,
                group: Some(MenuGroup::Origin(view.origin)),
                hidden: view.hidden,
                target: MenuTarget::View(view.name),
            })
            .collect();
        let selected = entries
            .iter()
            .filter(|entry| !entry.hidden)
            .position(|entry| matches!(&entry.target, MenuTarget::View(name) if name == &current));
        let mut menu = ActionMenu::new("Views".into(), entries);
        menu.tabs = vec![
            MenuTab {
                label: "Yours",
                group: Some(MenuGroup::Origin(ViewOrigin::Yours)),
            },
            MenuTab {
                label: "Built-in",
                group: Some(MenuGroup::Origin(ViewOrigin::Builtin)),
            },
            MenuTab {
                label: "All",
                group: None,
            },
        ];
        menu.active_tab = 2;
        menu.hidden_toggle = true;
        menu.selected = selected.unwrap_or_default();
        self.popups.open(Popup::Menu(menu));
    }

    /// Offer every theme there is, and show each as the cursor reaches it.
    /// Cancelling goes back to the theme in use.
    fn open_theme_picker(&mut self) {
        // `default` comes first, then the rest by name.
        let mut names: Vec<&String> = self.config.themes.keys().collect();
        names.sort_by_key(|name| (name.as_str() != DEFAULT_THEME, name.as_str()));
        let entries: Vec<MenuEntry> = names
            .into_iter()
            .map(|name| MenuEntry {
                keys: if *name == self.theme_name {
                    if self.theme_from_cli {
                        "(current, from --theme)".into()
                    } else {
                        "(current)".into()
                    }
                } else {
                    String::new()
                },
                label: self.config.themes[name].display_label(name).to_string(),
                target: MenuTarget::Theme(name.clone()),
                group: None,
                hidden: false,
            })
            .collect();
        let selected = entries.iter().position(
            |entry| matches!(&entry.target, MenuTarget::Theme(name) if name == &self.theme_name),
        );
        let mut menu = ActionMenu::new("Themes".into(), entries);
        menu.selected = selected.unwrap_or_default();
        self.popups.open(Popup::Menu(menu));
        self.theme_before_picker = Some(self.theme_name.clone());
    }

    /// Offer the view's sorts, by label, with the one in effect marked.
    fn open_sort_picker(&mut self) {
        if self.lists.shown().view().config.sorts.is_empty() {
            self.no_sorts();
            return;
        }
        let entries: Vec<MenuEntry> = self
            .lists
            .shown()
            .view()
            .config
            .sorts
            .iter()
            .enumerate()
            .map(|(index, (name, sort))| MenuEntry {
                keys: if self.lists.shown().view().active_sort == Some(index) {
                    "(current)".into()
                } else {
                    String::new()
                },
                label: sort.display_label(name).to_string(),
                target: MenuTarget::Sort(name.clone()),
                group: None,
                hidden: false,
            })
            .collect();
        let selected = self.lists.shown().view().active_sort;
        let mut menu = ActionMenu::new("Sorts".into(), entries);
        menu.selected = selected.unwrap_or_default();
        self.popups.open(Popup::Menu(menu));
    }

    /// Keep the screen in step with an open theme picker.
    fn follow_theme_picker(&mut self, menu: &ActionMenu, outcome: &MenuOutcome) {
        match outcome {
            MenuOutcome::Stay => {
                let highlighted = menu.highlighted().and_then(|entry| match &entry.target {
                    MenuTarget::Theme(name) => Some(name.clone()),
                    _ => None,
                });
                if let Some(name) = highlighted {
                    self.use_theme(&name);
                }
            }
            MenuOutcome::Close => {
                if let Some(name) = self.theme_before_picker.take() {
                    self.use_theme(&name);
                }
            }
            MenuOutcome::Run(target) => {
                let before = self.theme_before_picker.take();
                if let MenuTarget::Theme(name) = target {
                    let name = name.clone();
                    self.use_theme(&name);
                    match self.config.save_theme(&name) {
                        Ok(()) => self.theme_from_cli = false,
                        Err(error) => {
                            // A theme chosen in the picker didn't come from
                            // `--theme`, even when saving it failed.
                            if before.as_deref() != Some(name.as_str()) {
                                self.theme_from_cli = false;
                            }
                            self.report("theme".into(), &error);
                        }
                    }
                }
            }
        }
    }

    /// Show the screen in another theme.
    fn use_theme(&mut self, name: &str) {
        if name == self.theme_name {
            return;
        }
        self.theme = Theme::resolve(&self.config.themes, name);
        self.theme_name = name.to_string();
    }

    /// Show a view, as chosen in the picker.
    fn open_view(&mut self, name: &str) {
        if let Err(error) = self.lists.view_config(name, &self.config) {
            return self.report(name.into(), &error);
        }
        let target = Location {
            view: name.to_string(),
            args: Vec::new(),
        };
        self.visit(target, false, None);
    }

    /// Open another view, with its name and values worked out from the current
    /// item and this view's vars and name, and the cursor on the item `cursor`
    /// names.
    fn goto(&mut self, goto: &GotoConfig) {
        let GotoConfig { view, with, cursor } = goto;
        let item = self.lists.shown().current_item().cloned();
        let here = self.lists.shown().view();
        let current = here.current_args();
        let name = view
            .evaluate(&here.scope(item.as_ref(), &current))
            .and_then(|name| match name.is_empty() {
                true => Err("gave no name".to_string()),
                false => Ok(name),
            });
        let name = match name {
            Ok(name) => name,
            Err(message) => {
                return self.report(
                    here.config.name.clone(),
                    &anyhow::anyhow!("view: {message}"),
                );
            }
        };
        let target = match self.lists.view_config(&name, &self.config) {
            Ok(target) => target,
            Err(error) => return self.report(name, &error),
        };
        if let Some(var) = with.keys().find(|var| !target.vars.contains_key(*var)) {
            let vars = declared_vars(&target);
            let error = anyhow::anyhow!(
                "with.{var}: view `{name}` has no var `{var}`; its vars are {vars}"
            );
            return self.report(name, &error);
        }
        let scope = self.lists.shown().view().scope(item.as_ref(), &current);
        let args = match var_values(with, &target.vars, &scope) {
            Ok(args) => args,
            Err(message) => {
                return self.report(name, &anyhow::anyhow!("with.{message}"));
            }
        };
        // A cursor with nowhere to go is no reason to stay put.
        let value = |argument: &Argument| argument.evaluate_optional(&scope);
        let cursor = match cursor.as_ref().map(value).transpose() {
            Ok(cursor) => cursor.flatten(),
            Err(message) => {
                return self.report(name, &anyhow::anyhow!("cursor: {message}"));
            }
        };
        let target = Location { view: name, args };
        // Going somewhere lists it afresh; going back shows what was left.
        self.visit(target, true, cursor);
    }

    /// Go to a view, with the cursor on the item `cursor` names, even if the
    /// view is on screen already.
    fn visit(&mut self, target: Location, fresh: bool, cursor: Option<String>) {
        match self.lists.visit(target, fresh, &self.config) {
            Visit::Stayed(asked) => self.lists.shown_mut().set_vars(asked),
            Visit::Moved => {
                self.drop_what_was_about_the_view_left();
                self.prompt_for_opened_view();
            }
        }
        if let Some(id) = cursor {
            self.lists.shown_mut().place_cursor(id);
        }
    }

    fn go_back(&mut self) {
        if self.lists.go_back(&self.config) {
            self.drop_what_was_about_the_view_left();
        }
    }

    fn go_forward(&mut self) {
        if self.lists.go_forward(&self.config) {
            self.drop_what_was_about_the_view_left();
        }
    }

    fn drop_what_was_about_the_view_left(&mut self) {
        // What was said of it isn't about this one.
        self.notice = None;
        // Text that never applied stays behind, with its debounce.
        self.prompt = None;
    }

    fn report(&mut self, name: String, error: &anyhow::Error) {
        self.push_error(name, format!("{error:#}"));
        self.open_errors();
    }

    fn next_sort(&mut self) {
        if self.lists.shown().view().config.sorts.is_empty() {
            self.no_sorts();
            return;
        }
        let next = match self.lists.shown().view().active_sort {
            Some(active) => (active + 1) % self.lists.shown().view().config.sorts.len(),
            None => 0,
        };
        self.lists.shown_mut().apply_sort(Some(next));
    }

    fn no_sorts(&mut self) {
        self.notice = Some(("This view has no sorts".into(), Instant::now()));
    }

    /// Clear the active sort, cancelling any score command it was running.
    fn unsort(&mut self) {
        self.lists.shown_mut().apply_sort(None);
    }

    /// Whether to leave now. Leaving stops the actions still running and drops
    /// those yet to start, so the first attempt only says so.
    fn may_leave(&mut self) -> bool {
        if self.unfinished_actions() == 0 || self.leave_pending() {
            return true;
        }
        self.leave_warned = Some(Instant::now());
        false
    }

    /// Ask again the next time. At a prompt the keys are text, so there is no
    /// trying again and the warning would only be in the way.
    fn withdraw_leave_warning(&mut self) {
        self.leave_warned = None;
    }

    /// Whether a warning about leaving is waiting to be confirmed.
    fn leave_pending(&self) -> bool {
        self.leave_warned
            .is_some_and(|at| at.elapsed() < LEAVE_CONFIRM)
    }

    fn handoff(&mut self, item_id: &str, display_name: &str, command: &str) {
        if !self.may_leave() {
            return;
        }
        let Some(handoff_file) = self.handoff_file.clone() else {
            self.push_error(
                display_name.to_string(),
                r#"handoff needs shell integration: eval "$(portal --init zsh)""#.to_string(),
            );
            self.open_errors();
            return;
        };
        let script = commands::handoff_script(item_id, display_name, command);
        match std::fs::write(&handoff_file, script) {
            Ok(()) => self.running = false,
            Err(error) => {
                self.push_error(
                    display_name.to_string(),
                    format!("writing handoff file {}: {error}", handoff_file.display()),
                );
                self.open_errors();
            }
        }
    }

    /// Move the mistakes found in the view's expressions to the error list.
    pub(crate) fn collect_reports(&mut self) {
        for message in self.lists.shown().take_reports() {
            let name = self.lists.shown().view().config.name.clone();
            self.push_error(name, message);
        }
    }

    fn push_error(&mut self, name: String, message: String) {
        self.redraw = true;
        self.errors.push_back((name, message));
        if self.errors.len() > 100 {
            self.errors.pop_front();
        }
        // The new one is at the top of the log.
        if let Some(scroll) = self.popups.error_log() {
            scroll.to_top();
        }
    }
}

/// Where an action applies now.
enum Applies {
    /// Nowhere: its key does nothing.
    No,
    /// It would run, but the selection is empty, so later actions in a list
    /// may still apply; on its own it says so.
    NothingSelected,
    /// It would run, but something stops it, which this says.
    Stopped(&'static str),
    /// Here: a command on these items, and any other action on the current item.
    Yes(Vec<Item>),
}

/// An action's `when` that couldn't be worked out: what it was being worked out
/// for, and why.
type Failure = (String, String);

/// Whether an action is a command that leaves Portal without asking anything,
/// which is what is safe to run without showing anything.
fn leaves_unasked(action: &ActionConfig) -> bool {
    matches!(&action.kind, ActionKind::Run(command)
        if command.mode == ShellMode::Handoff && command.confirm.is_none())
}

/// A built-in action as an action-picker entry, with the keys bound to it.
fn builtin_entry(keymap: &HashMap<Key, Action>, action: Action, group: MenuGroup) -> MenuEntry {
    MenuEntry {
        label: action.desc(),
        keys: keymap::keys_for(keymap, |bound| *bound == action),
        target: MenuTarget::Action(action),
        group: Some(group),
        hidden: false,
    }
}

fn spinner_char() -> char {
    const SPINNER: &[char] = &['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
    let dur = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    SPINNER[(dur.as_millis() as u64 / SPINNER_STEP_MS) as usize % SPINNER.len()]
}

/// Whether a key closes the error log and the help whatever is bound: `Esc` or
/// `Ctrl+C`.
fn closes_popup(key: KeyEvent) -> bool {
    let ctrl_c = key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL);
    key.code == KeyCode::Esc || ctrl_c
}

/// Sleep for this long, or for ever if there's nothing to wake for.
async fn sleep_for(wait: Option<Duration>) {
    match wait {
        Some(wait) => tokio::time::sleep(wait).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
#[expect(
    clippy::unchecked_time_subtraction,
    reason = "a test may look back a few seconds"
)]
mod tests;
