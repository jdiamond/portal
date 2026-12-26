//! Top-level App struct and event loop.
//!
//! Orchestrates: list → details → render → input.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io;
use std::panic;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use anyhow::Result;
use crossterm::event::{
    self, DisableBracketedPaste, Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
};
use futures_util::{Stream, StreamExt};
use ratatui::backend::Backend;
use ratatui::{Frame, Terminal};

use crate::clipboard::{Clipboard, SystemClipboard};
use crate::commands::{self, PendingSpawn, Ran};
use crate::config::{
    Config, DEFAULT_THEME, DefaultMode, FilterOn, ViewConfig, ViewEntry, ViewOrigin,
    ViewStartupAction, declared_vars,
};
use crate::expr::Argument;
use crate::keymap::{
    self, Action, ActionConfig, CommandConfig, Does, GotoConfig, Key, RunOn, ShellMode,
};
use crate::list::{List, Look, News, ROWS_OUTDATED, ROWS_PARTIAL};
use crate::menu::{ActionMenu, MenuEntry, MenuGroup, MenuOutcome, MenuTab, MenuTarget};
use crate::open_lists::OpenLists;
use crate::popups::{Confirm, Popup, Popups};
use crate::process::Foreground;
use crate::prompt::{Prompt, PromptOutcome, one_line};
use crate::search::SearchDirection;
use crate::terminal::{AppTerminal, close_terminal, open_terminal, wait_to_go_back};
use crate::ui;
use crate::ui::scroll::{Move, Scroll};
use crate::ui::theme::Theme;
use crate::updates::Wake;
use crate::view::{Invalidation, Location, View};

/// How long typing pauses before a filter runs the list command, when no setting
/// says.
const LIST_FILTER_DEBOUNCE_MS: u64 = 250;

/// How many places `back` can return to. Going further drops the oldest.
const MAX_HISTORY: usize = 100;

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
    /// The open views, which has the one on screen.
    pub(crate) lists: OpenLists,
    /// The views kept besides that: each opened view as it was left, and
    /// whatever history leads back to.
    other_lists: Vec<List>,
    /// The views read so far, by name, which are kept for the session.
    configs: HashMap<String, Arc<ViewConfig>>,
    /// Where to return to, most recent last, and where `back` returned from.
    back: Vec<Location>,
    forward: Vec<Location>,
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
        let first = config.active_view();
        let configs = HashMap::from([(first.name.clone(), first.clone())]);
        let view = View::opened(first, Wake::default(), Vec::new());
        let keymap = keymap_for_view(&config, &view);
        let mut list = List::new(view, keymap);
        // A startup filter is in effect from the start, whenever typed ones are.
        // Where the list command filters, it's told before it first runs, and
        // without one the var's own value is the filter.
        let startup_filter = initial_filter.as_ref().is_some_and(|text| !text.is_empty());
        if let Some(text) = initial_filter {
            list.start_with_filter(text);
        }
        let mut app = Self {
            config,
            theme,
            theme_name,
            theme_from_cli,
            theme_before_picker: None,
            lists: OpenLists::new(list),
            other_lists: Vec::new(),
            configs,
            back: Vec::new(),
            forward: Vec::new(),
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
        // Before `ratatui::init`, whose panic hook restores what it set and then
        // calls this one. The keyboard flags need nothing: they go with the
        // alternate screen.
        let hook = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            let _ = crossterm::execute!(io::stdout(), DisableBracketedPaste);
            hook(info);
        }));
        let mut terminal = open_terminal(enhanced);
        let result = self.run_event_loop(&mut terminal, enhanced).await;
        close_terminal(enhanced);
        result
    }

    /// The action a single startup match would run, before checking whether it
    /// is one that can run without showing the TUI. Precedence: CLI flag,
    /// global veto, per-view setting, global default, `default_action`.
    fn startup_action_name(&self) -> Option<&str> {
        if self.no_startup_actions || self.config.disable_startup_single_match_action {
            return None;
        }
        match &self.lists.shown().view().config.startup_single_match_action {
            Some(ViewStartupAction::Disabled) => None,
            Some(ViewStartupAction::Action(name)) => Some(name),
            None => match self.config.startup_single_match_action {
                Some(false) => None,
                Some(true) | None => self.lists.shown().view().config.default_action.as_deref(),
            },
        }
    }

    /// The startup action, if it leaves Portal without asking anything. Only
    /// unconfirmed handoff commands are safe to run without showing anything.
    fn jump_action(&self) -> Option<CommandConfig> {
        let name = self.startup_action_name()?;
        match &self.lists.shown().view().config.actions.get(name)?.does {
            Does::Run(command)
                if command.mode == ShellMode::Handoff && command.confirm.is_none() =>
            {
                Some(command.clone())
            }
            _ => None,
        }
    }

    /// Whether the initial filter settled on one item and jumped to it.
    fn jump_to_only_match(&mut self) -> bool {
        if !self.startup_filter
            || self.lists.shown().rows_unsure().is_some()
            || self.popups.error_log().is_some()
            || self.lists.shown().filtered_indices().len() != 1
        {
            return false;
        }
        let Some(action) = self.jump_action() else {
            return false;
        };
        self.lists.shown_mut().put_on_first_row();
        self.run_command(&action);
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
            self.lists.shown().view().wake.wake();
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
        let wake = self.lists.shown().view().wake.clone();
        tokio::select! {
            biased;
            event = events.next() => match event {
                Some(event) => self.handle_event(event?),
                None => return Ok(false),
            },
            _ = wake.woken() => {}
            _ = sleep_for(deadline) => {}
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
        {
            let elapsed = SystemTime::now()
                .duration_since(done_at)
                .unwrap_or_default();
            if let Some(left) = self.notice_duration().checked_sub(elapsed) {
                by(left);
            }
        }
        if let Some((_, since)) = &self.notice
            && let Some(left) = self.notice_duration().checked_sub(since.elapsed())
        {
            by(left);
        }
        if let Some((_, Some(since))) = &self.lists.shown().view().lost_selected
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
        // A notice of rows lost has its time from when its view is on screen.
        self.lists.shown_mut().see_lost_selected();
        let bars = ui::bar::contents(self);
        let changed = std::mem::take(&mut self.redraw) || bars != self.drawn_bars;
        self.drawn_bars = bars;
        changed
    }

    /// With an initial query, hold the TUI until the list command has printed
    /// everything, or until a second match rules out jumping directly.
    async fn await_direct_jump(&mut self) {
        if !self.startup_filter || self.jump_action().is_none() {
            return;
        }
        let wake = self.lists.shown().view().wake.clone();
        while self.lists.shown().view().listing && self.lists.shown().filtered_indices().len() < 2 {
            // Each item listed wakes this.
            wake.woken().await;
            self.drain_status();
            // Nothing is on screen, so these can't be seen to move.
            self.lists.shown_mut().place_unplaced();
        }
    }

    /// Start details commands for the items the view wants that are out of
    /// date, a few at a time, so rows scrolled past are never fetched. With
    /// none left to start, a run of commands may be over.
    fn schedule_details(&mut self) {
        // Not while loading, after which there may be more to run.
        if self.start_details() || self.lists.shown().loading() {
            return;
        }
        for list in self.lists_mut() {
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

    /// The view on screen and the others.
    fn lists(&self) -> impl Iterator<Item = &List> {
        std::iter::once(self.lists.shown()).chain(&self.other_lists)
    }

    fn lists_mut(&mut self) -> impl Iterator<Item = &mut List> {
        std::iter::once(self.lists.shown_mut()).chain(&mut self.other_lists)
    }

    /// An action's command for each of these rows. What can't be worked out
    /// is reported.
    fn row_commands(&mut self, action: &CommandConfig, indices: &[usize]) -> commands::RowCommands {
        let mut made = self.lists.shown_mut().row_commands(action, indices);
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
        self.lists.shown_mut().refresh_after(ran.refresh, ran.ids);
        if let Some(invalidation) = ran.invalidation {
            self.invalidate(invalidation);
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

    /// How many selected rows a new list dropped, while that's to be said.
    pub(crate) fn lost_selected(&self) -> Option<usize> {
        let (count, since) = self.lists.shown().view().lost_selected?;
        since
            .is_none_or(|at| at.elapsed() < self.notice_duration())
            .then_some(count)
    }

    /// How many background actions are running or waiting for a turn, in any
    /// view.
    fn unfinished_actions(&self) -> usize {
        self.lists()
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
            let spinner = self.spinner_char();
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
                self.spinner_char(),
                self.lists.shown().view().busy_items()
            ))
        } else {
            let elapsed = SystemTime::now()
                .duration_since(self.lists.shown().view().operations_done_at?)
                .unwrap_or_default();
            (elapsed < self.notice_duration()).then(|| "✓ Done".into())
        }
    }

    /// That a score command is running, once the rows it ranks are listed.
    pub(crate) fn sorting(&self) -> Option<String> {
        if self.lists.shown().loading() {
            return None;
        }
        let name = self.lists.shown().view().scoring_name()?;
        Some(format!("{} Sorting by {name}...", self.spinner_char()))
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
        for list in self.lists_mut() {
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
            self.invalidate(invalidation);
        }
        // Where the cursors are now, and what has been found, say how far to
        // read.
        for list in self.lists_mut() {
            list.read_on();
        }
    }

    /// Make stale what an action changed in a view, wherever it is open. A view
    /// that isn't open has nothing stale, so its file isn't read.
    fn invalidate(&mut self, invalidation: Invalidation) {
        for list in self.lists_mut() {
            list.invalidate(&invalidation);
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
                Popup::Menu(menu) => ui::popup::action_menu(frame, area, menu, &self.theme),
                Popup::Confirm(confirm) => {
                    let Confirm {
                        question, scroll, ..
                    } = confirm;
                    ui::popup::confirm(frame, area, question, scroll, &self.theme);
                }
            }
        }
    }

    fn spinner_char(&self) -> char {
        const SPINNER: &[char] = &['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
        let dur = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        SPINNER[(dur.as_millis() as u64 / SPINNER_STEP_MS) as usize % SPINNER.len()]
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
        let outcome = prompt.key(key, bound);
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
        if self.config.default_mode == DefaultMode::Filter {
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
            Action::Clear if self.lists.shown().loading() => self.lists.shown_mut().stop_loading(),
            Action::Clear => self.lists.shown_mut().clear(),
            Action::ClearFilter => {
                if !self.lists.shown().filter_text().is_empty() {
                    self.lists.shown_mut().clear_filter();
                }
            }
            Action::ClearSearch => self.lists.shown_mut().clear_search(),
            Action::Back => self.go_back(),
            Action::Forward => self.go_forward(),
            Action::NavigateDown => self.lists.shown_mut().step(1),
            Action::NavigateUp => self.lists.shown_mut().step(-1),
            Action::JumpTop => self.lists.shown_mut().go_to_top(),
            Action::JumpBottom => self.lists.shown_mut().jump_bottom(),

            Action::Help => self.popups.open(Popup::Help(Scroll::default())),
            Action::ShowErrors => self.open_errors(),
            Action::Filter => self.open_filter_prompt(),
            Action::ToggleFilterOn => self.toggle_filter_on(),
            Action::Search => self.start_search(SearchDirection::Forward),
            Action::SearchBackward => self.start_search(SearchDirection::Backward),
            Action::SearchNext => self.step_search(false),
            Action::SearchPrevious => self.step_search(true),
            Action::NextSort => self.next_sort(),
            Action::SelectSort => self.open_sort_picker(),
            Action::Unsort => self.unsort(),
            Action::SelectView => self.open_view_picker(),
            Action::SelectTheme => self.open_theme_picker(),
            Action::ToggleSelect => self.lists.shown_mut().toggle_select(),
            Action::SelectRange => self.lists.shown_mut().select_range(),
            Action::RefreshCurrent => self.lists.shown_mut().refresh_current(),
            Action::Refresh => self.refresh(),
            Action::Reload => self.lists.shown_mut().load(),
            Action::DefaultAction => match self.default_action() {
                Some(action) => self.run_action(&action),
                // Only where there is something to act with.
                None if !self.lists.shown().view().config.actions.is_empty() => {
                    self.open_action_menu()
                }
                None => {}
            },
            Action::ActionMenu => self.open_action_menu(),
            Action::Custom(action) => self.run_action(&action),
        }
    }

    fn default_action(&self) -> Option<Arc<ActionConfig>> {
        let name = self.lists.shown().view().config.default_action.as_deref()?;
        self.lists.shown().view().config.actions.get(name).cloned()
    }

    /// Do what an action says, for the current item.
    fn run_action(&mut self, action: &ActionConfig) {
        match &action.does {
            Does::Run(command) => self.run_command(command),
            Does::Goto(goto) => self.goto(goto),
            Does::Copy(value) => self.copy_value(value),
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
        let vars = &self.lists.shown().view().config.vars;
        let text =
            match value.evaluate(Some(&item), vars, &self.lists.shown().view().current_args()) {
                Ok(text) => text,
                Err(message) => {
                    return self.report(name, anyhow::anyhow!("copy: {message}"));
                }
            };
        match self.clipboard.copy(&text) {
            Ok(()) => {
                self.notice = Some(("Copied".into(), Instant::now()));
                self.redraw = true;
            }
            Err(error) => {
                self.report(name, anyhow::anyhow!("copy: {error}"));
            }
        }
    }

    /// Run a command against the rows its `run_on` names, after asking if it
    /// says to.
    fn run_command(&mut self, action: &CommandConfig) {
        if action.run_on == RunOn::Matching
            && let Some(reason) = self.lists.shown().rows_unsure()
        {
            self.notice = Some((reason.into(), Instant::now()));
            return;
        }
        let targets = self.lists.shown().targets(action.run_on);
        if targets.is_empty() {
            // Never the current row instead of a selection that doesn't show.
            if action.run_on == RunOn::Selected && !self.lists.shown().view().marked.is_empty() {
                self.notice = Some(("Selected rows are hidden".into(), Instant::now()));
            }
            return;
        }
        match &action.confirm {
            Some(question) => self.ask(question, action, targets),
            None => self.run_confirmed(action, &targets),
        }
    }

    /// Put the question an action asks about these rows on screen. The answer
    /// decides whether it runs.
    fn ask(&mut self, question: &Argument, action: &CommandConfig, targets: Vec<usize>) {
        let item = self.lists.shown().item_asked_about(&targets).cloned();
        let (vars, args) = (
            &self.lists.shown().view().config.vars,
            self.lists.shown().view().current_args(),
        );
        match question.ask(item.as_ref(), vars, &args, targets.len()) {
            Ok(question) => {
                // What it runs on is decided now, whatever the answer takes.
                self.popups.open(Popup::Confirm(Confirm {
                    question,
                    scroll: Scroll::default(),
                    action: action.clone(),
                    targets,
                }));
            }
            Err(message) => {
                let name = item.map_or_else(
                    || self.lists.shown().view().config.name.clone(),
                    |item| item.display_name().into(),
                );
                self.report(name, anyhow::anyhow!("confirm: {message}"));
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

    /// Run a command against these rows.
    fn run_confirmed(&mut self, action: &CommandConfig, targets: &[usize]) {
        self.lists.shown_mut().acting_on(action.run_on, targets);
        let made = self.row_commands(action, targets);
        if action.mode == ShellMode::Background {
            self.lists.shown_mut().run_in_background(action, made.rows);
            return;
        }
        let rows = made.rows;
        if made.left_out {
            self.open_errors();
        }
        if action.mode == ShellMode::Handoff {
            // A handoff runs on the current row alone.
            if let Some((target, _)) = rows.into_iter().next() {
                self.handoff(&target.item_id, &target.item_name, &target.command);
            }
        } else if !rows.is_empty() {
            self.pending_spawn = Some(PendingSpawn {
                rows,
                refresh: action.refresh,
                foreground_pause: action.foreground_pause,
            });
        }
    }

    /// Offer everything there is to do, with its keys, in tabs: on the current
    /// item, for the view or session, and app-wide. All of them show first.
    fn open_action_menu(&mut self) {
        let heading = self.lists.shown().current_item().map_or_else(
            || self.lists.shown().view().config.display_label().to_string(),
            |item| item.display_name().to_string(),
        );
        let mut entries = self.item_entries();
        let has_details = self.lists.shown().view().config.details.is_some();
        for (_, action, group) in keymap::BUILTINS {
            if !has_details && matches!(action, Action::Refresh | Action::RefreshCurrent) {
                continue;
            }
            if let Some(group) = *group {
                entries.push(self.builtin_entry(action.clone(), group));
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

    /// The action-picker entries for the current item: the view's actions, the
    /// default one first, then those written where a key is bound. With no item,
    /// only the `view` actions that read none can do anything.
    fn item_entries(&self) -> Vec<MenuEntry> {
        let entry = |label: String, keys: String, action: Action| MenuEntry {
            label,
            keys,
            target: MenuTarget::Action(action),
            group: Some(MenuGroup::Item),
            hidden: false,
        };
        // Only what goes elsewhere may do without an item.
        let has_item = self.lists.shown().current_item().is_some();
        let offered = |action: &ActionConfig| has_item || !action.needs_item();
        let default = self.lists.shown().view().config.default_action.as_ref();
        let mut actions: Vec<_> = self.lists.shown().view().config.actions.iter().collect();
        actions.sort_by_key(|(name, _)| Some(*name) != default);
        let mut entries = Vec::new();
        // What each does, whatever its `help` calls it.
        let mut named = HashSet::new();
        for (name, action) in actions {
            if !offered(action) {
                continue;
            }
            let keys = keymap::keys_for(self.lists.shown().keymap(), |bound| match bound {
                Action::DefaultAction => Some(name) == default,
                Action::Custom(bound) => bound.does == action.does,
                _ => false,
            });
            named.insert(&action.does);
            let label = action.help.clone().unwrap_or_else(|| name.clone());
            entries.push(entry(label, keys, Action::Custom(action.clone())));
        }
        for (action, keys) in keymap::bound_actions(self.lists.shown().keymap()) {
            if offered(action) && !named.contains(&action.does) {
                // A command of several lines is one entry.
                let label = action.desc();
                let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
                entries.push(entry(label, keys, Action::Custom(action.clone())));
            }
        }
        entries
    }

    /// A built-in action as an action-picker entry, with the keys the live
    /// keymap binds to it.
    fn builtin_entry(&self, action: Action, group: MenuGroup) -> MenuEntry {
        MenuEntry {
            label: action.desc(),
            keys: keymap::keys_for(self.lists.shown().keymap(), |bound| *bound == action),
            target: MenuTarget::Action(action),
            group: Some(group),
            hidden: false,
        }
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
            Err(error) => return self.report("views".into(), error),
        };
        // A view already read is shown as it was read, and one opened by its
        // path is listed too, to get back to it.
        for view in self.configs.values() {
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
                            self.report("theme".into(), error);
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

    /// A view's config, reading its file the first time.
    fn view_config(&mut self, name: &str) -> anyhow::Result<Arc<ViewConfig>> {
        if let Some(config) = self.configs.get(name) {
            return Ok(config.clone());
        }
        let config = self.config.open(name)?;
        self.configs.insert(name.to_string(), config.clone());
        Ok(config)
    }

    /// Show a view, as chosen in the picker.
    fn open_view(&mut self, name: &str) {
        if let Err(error) = self.view_config(name) {
            return self.report(name.into(), error);
        }
        let target = Location {
            view: name.to_string(),
            args: Vec::new(),
        };
        self.visit(target, false, None);
    }

    /// Open another view, with values worked out from the current item and this
    /// view's vars, and the cursor on the item `select` names.
    fn goto(&mut self, goto: &GotoConfig) {
        let GotoConfig { view, with, select } = goto;
        let item = self.lists.shown().current_item().cloned();
        if item.is_none() && goto.needs_item() {
            return;
        }
        let target = match self.view_config(view) {
            Ok(target) => target,
            Err(error) => return self.report(view.clone(), error),
        };
        if let Some(var) = with.keys().find(|var| !target.vars.contains_key(*var)) {
            let vars = declared_vars(&target);
            return self.report(
                view.clone(),
                anyhow::anyhow!(
                    "with.{var}: view `{view}` has no var `{var}`; its vars are {vars}"
                ),
            );
        }
        let mut args = BTreeMap::new();
        let (own, current) = (
            &self.lists.shown().view().config.vars,
            self.lists.shown().view().current_args(),
        );
        let value = |argument: &Argument| argument.evaluate_optional(item.as_ref(), own, &current);
        for (var, argument) in with {
            let message = match value(argument) {
                Ok(Some(value)) if value.contains('\0') => {
                    "holds a NUL, which can't be passed on".to_string()
                }
                Ok(Some(value)) => {
                    args.insert(var.clone(), value);
                    continue;
                }
                Ok(None) => "gave no value (`null`)".to_string(),
                Err(message) => message,
            };
            return self.report(view.clone(), anyhow::anyhow!("with.{var}: {message}"));
        }
        // A cursor with nowhere to go is no reason to stay put.
        let select = match select.as_ref().map(value).transpose() {
            Ok(select) => select.flatten(),
            Err(message) => {
                return self.report(view.clone(), anyhow::anyhow!("select: {message}"));
            }
        };
        let target = Location {
            view: view.to_string(),
            args: args.into_iter().collect(),
        };
        // Going somewhere lists it afresh; going back shows what was left.
        self.visit(target, true, select);
    }

    /// Go somewhere new, so that `back` returns here. Somewhere already open
    /// is shown as it was left, unless it's to be listed afresh.
    fn visit(&mut self, target: Location, fresh: bool, select: Option<String>) {
        let here = self.lists.shown().view().location();
        // What's on screen: the view as opened, but with the filter it has now.
        let current = Location {
            args: self.lists.shown().view().args_now(),
            ..here.clone()
        };
        if target == current {
            return;
        }
        if target == here {
            // The filter has changed since the view was opened with one.
            let asked = target
                .args
                .iter()
                .find(|(var, _)| Some(var.as_str()) == self.lists.shown().view().filter_var());
            if let Some((_, filter)) = asked {
                self.apply_filter(filter);
            }
            return;
        }
        if fresh {
            self.open_afresh(&target);
        }
        self.back.push(here);
        if self.back.len() > MAX_HISTORY {
            self.back.remove(0);
        }
        self.forward.clear();
        self.show_location(&target);
        self.prompt_for_opened_view();
        if let Some(id) = select {
            self.lists.shown_mut().select(id);
        }
        self.prune();
    }

    /// Put a new view in place of the one open there, if one is, which takes
    /// over the actions still running in it.
    fn open_afresh(&mut self, target: &Location) {
        let open = |list: &List| list.view().location() == *target;
        let Some(old) = self.other_lists.iter().position(open) else {
            return;
        };
        let old = self.other_lists.remove(old);
        if let Some(mut list) = self.instantiate(target) {
            list.take_over_actions(old);
            self.other_lists.push(list);
        }
    }

    fn go_back(&mut self) {
        if let Some(location) = self.back.pop() {
            self.forward.push(self.lists.shown().view().location());
            self.show_location(&location);
        }
    }

    fn go_forward(&mut self) {
        if let Some(location) = self.forward.pop() {
            self.back.push(self.lists.shown().view().location());
            self.show_location(&location);
        }
    }

    /// Let go of the views opened with values that history no longer leads to,
    /// which stops what they were running. A view still running an action is
    /// kept until it's done, so it can say how it went.
    fn prune(&mut self) {
        let (back, forward) = (&self.back, &self.forward);
        self.other_lists.retain(|list| {
            let view = list.view();
            view.args.is_empty()
                || !view.actions_running.is_empty()
                || back.iter().chain(forward).any(|at| *at == view.location())
        });
    }

    /// A view as it is when first opened, without its commands run.
    fn instantiate(&self, location: &Location) -> Option<List> {
        let config = self.configs.get(&location.view)?;
        let view = View::opened(
            config.clone(),
            self.lists.shown().view().wake.clone(),
            location.args.clone(),
        );
        let keymap = keymap_for_view(&self.config, &view);
        Some(List::new(view, keymap))
    }

    fn report(&mut self, name: String, error: anyhow::Error) {
        self.push_error(name, format!("{error:#}"));
        self.open_errors();
    }

    /// Put a view on screen, opening it if nothing has yet.
    fn show_location(&mut self, target: &Location) {
        // Nothing to do when it's already on screen.
        if self.lists.shown().view().location() == *target {
            return;
        }
        let open = |list: &List| list.view().location() == *target;
        let other = match self.other_lists.iter().position(open) {
            Some(other) => other,
            None => {
                let Some(list) = self.instantiate(target) else {
                    return;
                };
                self.other_lists.push(list);
                self.other_lists.len() - 1
            }
        };
        // What was said of the view being left isn't about this one.
        self.notice = None;
        // Text that never applied stays behind, with its debounce.
        self.prompt = None;
        let next = self.other_lists.remove(other);
        let left = std::mem::replace(self.lists.shown_mut(), next);
        self.lists.shown_mut().show_in_place_of(&left);
        self.other_lists.push(left);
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

    /// Move the mistakes found in element expressions to the error list.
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

/// The global keys and the view's own keys, both able to name the view's
/// actions. Refresh stays refresh and reload stays reload, even without details.
fn keymaps_for_view(config: &Config, view: &View) -> (HashMap<Key, Action>, HashMap<Key, Action>) {
    (
        keymap::build_keymap(&config.keybindings, &view.config.actions),
        keymap::build_keymap(&view.config.keybindings, &view.config.actions),
    )
}

/// The keys in effect for a view: its own take precedence over global ones.
fn keymap_for_view(config: &Config, view: &View) -> HashMap<Key, Action> {
    let (mut keys, own) = keymaps_for_view(config, view);
    keys.extend(own);
    keys
}

#[cfg(test)]
mod tests;
