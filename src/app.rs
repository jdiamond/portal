/// Top-level App struct and event loop.
///
/// Orchestrates: list → details → render → input.
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use anyhow::Result;
use crossterm::event::{
    self, Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
    KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use futures_util::{Stream, StreamExt};
use ratatui::backend::{Backend, CrosstermBackend};
use ratatui::{Frame, Terminal};
use rustix::termios::{QueueSelector, tcflush};

use crate::clipboard::{Clipboard, SystemClipboard};
use crate::config::{
    Config, DEFAULT_THEME, DetailsLoad, FilterOn, ViewConfig, ViewOrigin, ViewStartupAction,
};
use crate::expr::Argument;
use crate::item::{FieldValue, Item};
use crate::keymap::{self, Action, ActionConfig, CommandConfig, Key, Refresh, RunOn, ShellMode};
use crate::menu::{ActionMenu, MenuEntry, MenuGroup, MenuOutcome, MenuTab, MenuTarget};
use crate::process::{self, Foreground};
use crate::rows::Rows;
use crate::search::SearchDirection;
use crate::ui;
use crate::ui::scroll::{Move, Scroll};
use crate::ui::sync::SyncWriter;
use crate::ui::theme::Theme;
use crate::updates::Wake;
use crate::view::{Invalidation, Location, Place, Sought, StatusUpdate, View};
use crate::workers;

use nucleo_matcher::Matcher as FuzzyMatcher;
use nucleo_matcher::pattern::{Atom, AtomKind, CaseMatching, Normalization};

/// How long typing pauses before a filter runs the list command, when no setting
/// says.
const LIST_FILTER_DEBOUNCE_MS: u64 = 250;

/// Why an action on the matching rows didn't run.
const ROWS_OUTDATED: &str = "Rows outdated, nothing ran";
const ROWS_PARTIAL: &str = "List not complete, nothing ran";

/// How many screens past the cursor's a lazy list is read.
const SCREENS_AHEAD: usize = 3;

/// How many places `back` can return to. Going further drops the oldest.
const MAX_HISTORY: usize = 100;

/// How long a warning about leaving waits to be confirmed.
const LEAVE_CONFIRM: Duration = Duration::from_secs(5);

/// How long the cursor rests on a row before a view that loads only the
/// current item fetches it, so scrolling past starts nothing.
const CURSOR_REST: Duration = Duration::from_millis(150);
/// How long a notice or "Done" stays in the status bar, when no setting says.
const NOTICE_DURATION_MS: u64 = 3000;
/// How long each step of the spinner lasts.
const SPINNER_STEP_MS: u64 = 120;

/// The active search before a prompt opened, restored when it is cancelled.
struct SearchPromptState {
    query: String,
    /// The ID of the row the cursor was on, which a new list may move.
    origin: Option<String>,
    selection_moved: bool,
    direction: SearchDirection,
}

/// A question waiting for an answer before an action runs.
struct Confirm {
    question: String,
    /// How far down a long question is read.
    scroll: Scroll,
    /// What to run on a yes, with no question left to ask.
    action: CommandConfig,
    /// The IDs of the rows it was asked about, in the order to run them,
    /// which stand whatever the list does before the answer.
    targets: Vec<String>,
}

/// An action's command for one row, with what it makes stale in another view.
type RowCommand = (workers::ActionTarget, Option<Invalidation>);

/// A foreground action waiting for the terminal: its command for each row, to
/// run in turn with the TUI suspended.
struct PendingSpawn {
    rows: Vec<RowCommand>,
    refresh: Refresh,
    pause: bool,
}

/// What running a foreground action left to do once back in the TUI.
struct Ran {
    refresh: Refresh,
    /// The rows whose command was started.
    ids: Vec<String>,
    /// What those made stale in another view.
    invalidation: Option<Invalidation>,
    /// How many rows were left when `Ctrl+C` stopped them.
    interrupted: Option<usize>,
    /// Whether to wait for `Enter` before going back to the TUI.
    pause: bool,
}

/// A view file that has been opened, which any of its views can be shown from.
struct OpenFile {
    name: String,
    /// What the view picker shows for the file.
    label: String,
    /// Whether the file is yours or built in.
    origin: ViewOrigin,
    /// Its views, in the order written, including hidden ones. The first
    /// visible view is the one that opens; hidden views remain for `goto`.
    views: Vec<ViewConfig>,
}

// ── App ───────────────────────────────────────────────────────────────

pub struct App {
    pub config: Config,
    pub(crate) theme: Theme,
    /// The theme in use, and the one to return to if the picker is cancelled.
    theme_name: String,
    /// Whether the theme in use came from `--theme` and not the config.
    theme_from_cli: bool,
    theme_before_picker: Option<String>,
    pub view: View,
    /// The views kept besides the one on screen: each opened view as it was
    /// left, and whatever history leads back to.
    other_views: Vec<View>,
    open_files: Vec<OpenFile>,
    /// Where to return to, most recent last, and where `back` returned from.
    back: Vec<Location>,
    forward: Vec<Location>,
    pub(crate) selected: usize,
    /// What has been typed at the filter prompt, which may not be in effect yet.
    pub filter_textarea: ratatui_textarea::TextArea<'static>,
    /// The filter in effect, which is all that rows and actions follow.
    applied_filter: String,
    /// Whether Portal was started with a filter, which a single match may act on.
    startup_filter: bool,
    /// When the typed filter last changed, while it waits out a debounce.
    filter_typed_at: Option<tokio::time::Instant>,
    /// What the toggle chose for this session, over every setting.
    session_filter_on: Option<FilterOn>,
    pub search_textarea: ratatui_textarea::TextArea<'static>,
    pub handoff_file: Option<PathBuf>,
    /// Where a copy action sends its text.
    clipboard: Box<dyn Clipboard>,
    /// The CLI's `--no-startup-actions`: never run an action at startup.
    no_startup_actions: bool,
    pub running: bool,
    pub filtering: bool,
    pub searching: bool,
    pub search_direction: SearchDirection,
    /// The short help, while it is up.
    pub help: Option<Scroll>,
    pub menu: Option<ActionMenu>,
    confirming: Option<Confirm>,
    /// The error log, while it is up.
    pub error_log: Option<Scroll>,
    /// Ring buffer of recent errors: (item name, message).
    pub errors: VecDeque<(String, String)>,
    pending_spawn: Option<PendingSpawn>,
    keymap: HashMap<Key, Action>,
    /// Set once the user moves the cursor; until then it stays on the top row
    /// while listed items stream in.
    selection_moved: bool,
    /// How many rows fit, as of the last draw.
    pub(crate) rows_on_screen: Cell<usize>,
    /// How wide each column's content has been, at the widest, since the rows
    /// last changed, with the name of the view it is for.
    auto_widths: RefCell<(String, Vec<usize>)>,
    /// Mistakes in element expressions, found while preparing rows.
    pub(crate) reports: crate::expr::Reports,
    /// The item under the cursor, and since when.
    cursor: Option<(String, Instant)>,
    /// An item whose refresh was asked for, so it needn't wait for the cursor.
    requested: Option<String>,
    /// Background actions waiting for a turn.
    queued_actions: Arc<AtomicUsize>,
    /// When leaving was last refused because of them.
    leave_warned: Option<Instant>,
    /// Something to tell the user for a moment.
    notice: Option<(String, Instant)>,
    /// Something happened since the screen was last drawn.
    redraw: bool,
    /// What the bars said when the screen was last drawn. They are where time
    /// passing shows, as a spinner turns or a message expires.
    drawn_bars: Vec<ui::bar::Piece>,
    /// Fuzzy matching engine (from nucleo-matcher).
    fuzzy_matcher: FuzzyMatcher,
    /// Scratch buffer for UTF-32 encoding of matched strings.
    fuzzy_buf: Vec<char>,
    /// The items to show, in order.
    rows: Rows,
    /// The committed or being-previewed incremental search query.
    search_query: String,
    /// What to restore when the search prompt is cancelled.
    search_prompt: Option<SearchPromptState>,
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
        let open_file = OpenFile::new(
            &config.file,
            config.view_configs(),
            config.file_label.clone(),
            config.file_origin,
        );
        let mut view = View::with_wake(config.active_view(), Wake::default());
        view.file = config.file.clone();
        let keymap = keymap_for_view(&config, &view);
        // A startup filter is in effect from the start, whenever typed ones are.
        // Where the list command filters, it's told before it first runs, and
        // without one the var's own value is the filter.
        let startup_filter = initial_filter.as_ref().is_some_and(|text| !text.is_empty());
        if let Some(text) = &initial_filter {
            view.set_filter(text);
        }
        let applied_filter = view
            .filter_value()
            .map(str::to_string)
            .or(initial_filter)
            .unwrap_or_default();
        let filter_textarea = filter_input(&theme, applied_filter.clone());
        let search_textarea = filter_input(&theme, String::new());
        Self {
            config,
            theme,
            theme_name,
            theme_from_cli,
            theme_before_picker: None,
            view,
            other_views: Vec::new(),
            open_files: vec![open_file],
            back: Vec::new(),
            forward: Vec::new(),
            selected: 0,
            filter_textarea,
            applied_filter,
            startup_filter,
            filter_typed_at: None,
            session_filter_on: None,
            search_textarea,
            handoff_file,
            clipboard: Box::new(SystemClipboard::default()),
            no_startup_actions: false,
            running: true,
            help: None,
            menu: None,
            confirming: None,
            rows_on_screen: Cell::new(0),
            auto_widths: RefCell::default(),
            reports: crate::expr::Reports::default(),
            cursor: None,
            requested: None,
            notice: None,
            redraw: true,
            drawn_bars: Vec::new(),
            queued_actions: Arc::default(),
            leave_warned: None,
            error_log: None,
            filtering: false,
            searching: false,
            search_direction: SearchDirection::Forward,
            errors: VecDeque::new(),
            pending_spawn: None,
            keymap,
            selection_moved: false,
            fuzzy_matcher: FuzzyMatcher::new(nucleo_matcher::Config::DEFAULT.match_paths()),
            fuzzy_buf: Vec::new(),
            rows: Rows::default(),
            search_query: String::new(),
            search_prompt: None,
        }
    }

    /// Turn off running a startup single match's action for this run, as the
    /// `--no-startup-actions` flag does.
    pub fn without_startup_actions(mut self) -> Self {
        self.no_startup_actions = true;
        self
    }

    /// The filter in effect.
    pub fn filter_text(&self) -> &str {
        &self.applied_filter
    }

    /// What the filter prompt holds.
    fn typed_filter(&self) -> &str {
        self.filter_textarea.lines()[0].as_str()
    }

    /// When a typed filter applies: the session's toggle, else the view's
    /// setting, else the config's, else as it is typed.
    fn filter_on(&self) -> FilterOn {
        self.session_filter_on
            .or(self.view.filter_on)
            .or(self.config.filter_on)
            .unwrap_or_default()
    }

    /// How long a notice stays.
    fn notice_duration(&self) -> Duration {
        Duration::from_millis(self.config.notice_duration.unwrap_or(NOTICE_DURATION_MS))
    }

    /// How long typing pauses before the filter applies as you type.
    fn filter_debounce(&self) -> Duration {
        let milliseconds = self.view.filter_debounce.or(self.config.filter_debounce);
        // Running the list command for every key is worth a pause by itself.
        let unset = match self.view.filter_var() {
            Some(_) => LIST_FILTER_DEBOUNCE_MS,
            None => 0,
        };
        Duration::from_millis(milliseconds.unwrap_or(unset))
    }

    /// Whether the prompt holds text that isn't in effect.
    fn filter_unapplied(&self) -> bool {
        self.typed_filter() != self.applied_filter
    }

    /// The typed filter changed: apply it now, later, or leave it for `Enter`.
    fn filter_edited(&mut self) {
        self.filter_typed_at = None;
        if self.filter_on() == FilterOn::Enter || !self.filter_unapplied() {
            return;
        }
        if self.filter_debounce().is_zero() {
            self.apply_filter();
        } else {
            self.filter_typed_at = Some(tokio::time::Instant::now());
        }
    }

    /// Apply a filter whose debounce is over.
    fn apply_due_filter(&mut self) {
        if self
            .filter_typed_at
            .is_some_and(|at| at.elapsed() >= self.filter_debounce())
        {
            self.apply_filter();
        }
    }

    /// The active incremental search query, empty when there is none.
    pub fn search_text(&self) -> &str {
        &self.search_query
    }

    /// The list index of the current item.
    pub fn list_selected(&self) -> usize {
        self.selected
    }

    /// What to press, for the line along the bottom.
    pub(crate) fn hints(&self) -> Vec<(String, &'static str)> {
        keymap::hints(&self.keymap)
    }

    /// How the table is framed: the view's choice, else the config's.
    pub(crate) fn border(&self) -> crate::config::Border {
        self.view.table.border.unwrap_or(self.config.border)
    }

    /// Access the resolved theme.
    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// Run the main event loop. A single match with the initial filter runs a
    /// handoff startup action without starting the TUI.
    pub async fn run(&mut self) -> Result<()> {
        // Other views wait until they are first shown.
        self.load_view();
        self.await_direct_jump().await;
        if self.jump_to_only_match() {
            return Ok(());
        }

        let enhanced = crossterm::terminal::supports_keyboard_enhancement().unwrap_or(false);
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
        match &self.view.startup_single_match_action {
            Some(ViewStartupAction::Disabled) => None,
            Some(ViewStartupAction::Action(name)) => Some(name),
            None => match self.config.startup_single_match_action {
                Some(false) => None,
                Some(true) | None => self.view.default_action.as_deref(),
            },
        }
    }

    /// The startup action, if it leaves Portal without asking anything. Only
    /// unconfirmed handoff commands are safe to run without showing anything.
    fn jump_action(&self) -> Option<CommandConfig> {
        let name = self.startup_action_name()?;
        match self.command(name)? {
            ActionConfig::Shell(command)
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
            || self.rows_unsure().is_some()
            || self.error_log.is_some()
            || self.filtered_indices().len() != 1
        {
            return false;
        }
        let Some(action) = self.jump_action() else {
            return false;
        };
        self.selected = self.filtered_indices()[0];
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
                let ran = self.run_rows(spawn, &foreground);
                if ran.pause {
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
            self.view.wake.wake();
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
        let wake = self.view.wake.clone();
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
            Event::Resize(..) => self.redraw = true,
            _ => {}
        }
    }

    /// How long until something on screen changes with nothing to say so:
    /// a spinner's next step, or a message that has had its time, which the
    /// bars show, and the moment the cursor has rested long enough for its
    /// details to be fetched.
    fn next_wake(&self) -> Option<Duration> {
        let mut soonest: Option<Duration> = None;
        let mut by = |wait: Duration| soonest = Some(soonest.map_or(wait, |s| s.min(wait)));

        let busy = self.view.is_busy();
        if self.loading() || busy || self.view.scoring_name().is_some() {
            let now = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            by(Duration::from_millis(
                SPINNER_STEP_MS - now % SPINNER_STEP_MS,
            ));
        }
        if !self.loading()
            && !busy
            && let Some(done_at) = self.view.operations_done_at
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
        if let Some((_, Some(since))) = &self.view.lost_selected
            && let Some(left) = self.notice_duration().checked_sub(since.elapsed())
        {
            by(left);
        }
        if self.queued_actions.load(Ordering::Relaxed) > 0
            && let Some(at) = self.leave_warned
            && let Some(left) = LEAVE_CONFIRM.checked_sub(at.elapsed())
        {
            by(left);
        }
        if matches!(self.view.details_load, DetailsLoad::Current)
            && let Some((_, since)) = &self.cursor
            && let Some(left) = CURSOR_REST.checked_sub(since.elapsed())
        {
            by(left);
        }
        if let Some(at) = self.filter_typed_at {
            by(self.filter_debounce().saturating_sub(at.elapsed()));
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
        // A notice of rows lost has its time from when it can be seen, which is
        // once its view is on screen.
        if let Some((_, since @ None)) = &mut self.view.lost_selected {
            *since = Some(Instant::now());
        }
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
        let wake = self.view.wake.clone();
        while self.view.listing && self.filtered_indices().len() < 2 {
            // Each item listed wakes this.
            wake.woken().await;
            self.drain_status();
        }
    }

    /// Start details commands for the items the view wants that are out of
    /// date, a few at a time, so rows scrolled past are never fetched. With
    /// none left to start, a run of commands may be over.
    fn schedule_details(&mut self) {
        // Not while loading, after which there may be more to run.
        if self.start_details() || self.loading() {
            return;
        }
        for view in std::iter::once(&mut self.view).chain(&mut self.other_views) {
            view.settle_operations();
        }
    }

    /// Start the next details commands, returning whether there were any to.
    fn start_details(&mut self) -> bool {
        let current = self.current_item().map(|item| item.id.clone());
        if self.cursor.as_ref().map(|(id, _)| id) != current.as_ref() {
            self.cursor = current.clone().map(|id| (id, Instant::now()));
        }
        // While rows are being waited for, those on screen may yet change.
        if self.view.details.is_none() || self.view.stale.is_empty() || self.loading() {
            return false;
        }
        let free = workers::DETAILS_CONCURRENCY.saturating_sub(self.view.details_running.len());
        let mut chosen = HashSet::new();
        let wanted: Vec<usize> = self
            .wanted_details()
            .into_iter()
            .filter(|&index| {
                let id = &self.view.items[index].id;
                self.view.stale.contains(id)
                    && !self.view.details_running.contains(id)
                    && chosen.insert(index)
            })
            .take(free)
            .collect();
        if wanted.is_empty() {
            return false;
        }
        // Rows show a placeholder while their details are fetched.
        self.redraw = true;
        for (name, message) in spawn_details(&mut self.view, wanted) {
            self.push_error(name, message);
        }
        true
    }

    /// The items the view's load setting asks for, most urgent first.
    fn wanted_details(&self) -> Vec<usize> {
        match self.view.details_load {
            DetailsLoad::Visible => self.on_screen().to_vec(),
            DetailsLoad::All => {
                let mut indices = self.on_screen().to_vec();
                indices.extend(0..self.view.items.len());
                indices
            }
            DetailsLoad::Current => {
                let rested = self.cursor.as_ref().is_some_and(|(id, since)| {
                    since.elapsed() >= CURSOR_REST || self.requested.as_ref() == Some(id)
                });
                match self.current_item() {
                    Some(_) if rested => vec![self.selected],
                    _ => Vec::new(),
                }
            }
        }
    }

    /// The filtered rows the list is showing, which scrolls only as far as it
    /// must to keep the cursor in view.
    fn on_screen(&self) -> &[usize] {
        let rows = self.rows_on_screen.get();
        let shown = self.rows.indices();
        let start = (self.cursor_row() + 1).saturating_sub(rows);
        let end = (start + rows).min(shown.len());
        &shown[start.min(end)..end]
    }

    /// Which of the rows shown the cursor is on.
    fn cursor_row(&self) -> usize {
        self.current_row().unwrap_or_default()
    }

    /// The row the cursor is on, if its item is among those shown.
    pub(crate) fn current_row(&self) -> Option<usize> {
        self.rows.position(self.selected)
    }

    /// The item under the cursor, if it is one of those shown.
    fn current_item(&self) -> Option<&Item> {
        if !self.rows.contains(self.selected) {
            return None;
        }
        self.view.items.get(self.selected)
    }

    /// An action's command for each of these rows. What can't be worked out
    /// is reported, and a row with no command is left out; the flag says
    /// whether any was.
    fn row_commands(
        &mut self,
        action: &CommandConfig,
        indices: &[usize],
    ) -> (Vec<RowCommand>, bool) {
        let mut rows = Vec::new();
        let mut errors = Vec::new();
        let mut left_out = false;
        for &index in indices {
            let Some(item) = self.view.items.get(index) else {
                continue;
            };
            let name = item.display_name().to_string();
            let invalidation = self.invalidation(action, item).unwrap_or_else(|error| {
                errors.push((name.clone(), error));
                None
            });
            match interpolate_command(&action.run, item) {
                Ok(command) => {
                    let target = workers::ActionTarget {
                        id: item.id.clone(),
                        env: self.view.env(),
                        item_id: item_target(item).to_string(),
                        item_name: name,
                        command,
                        cwd: item_path(item),
                    };
                    rows.push((target, invalidation));
                }
                Err(error) => {
                    errors.push((name, error.to_string()));
                    left_out = true;
                }
            }
        }
        for (name, message) in errors {
            self.view.operation_failed();
            self.push_error(name, message);
        }
        (rows, left_out)
    }

    /// Run a background action on these rows.
    fn run_in_background(&mut self, action: &CommandConfig, indices: &[usize]) {
        let (rows, _) = self.row_commands(action, indices);
        let mut invalidation = None;
        let targets: Vec<workers::ActionTarget> = rows
            .into_iter()
            .map(|(target, more)| {
                invalidation = merge(invalidation.take(), more);
                target
            })
            .collect();
        if action.refresh == Refresh::List {
            let ids = targets.iter().map(|target| target.id.clone());
            self.view.acted_on.extend(ids);
        }
        for target in &targets {
            *self
                .view
                .actions_running
                .entry(target.id.clone())
                .or_default() += 1;
            self.view.operation_started();
        }
        workers::spawn_action_workers(
            targets,
            self.view.action_tx.clone(),
            action.refresh == Refresh::Details,
            action.refresh == Refresh::List,
            invalidation,
            workers::ACTION_CONCURRENCY,
            &self.queued_actions,
        );
    }

    /// Run a foreground action's commands one row after another, on the
    /// terminal Portal has left. A failure is reported and the rest still run;
    /// `Ctrl+C` stops them all.
    fn run_rows(&mut self, spawn: PendingSpawn, foreground: &Foreground) -> Ran {
        let mut ran = Ran {
            refresh: spawn.refresh,
            ids: Vec::new(),
            invalidation: None,
            interrupted: None,
            pause: false,
        };
        let total = spawn.rows.len();
        for (row, (target, invalidation)) in spawn.rows.into_iter().enumerate() {
            // Pressed between one command and the next.
            if foreground.interrupted() {
                ran.interrupted = Some(total - row);
                break;
            }
            let mut command = shell_command(
                &target.command,
                &target.item_id,
                &target.item_name,
                target.cwd.as_deref(),
            );
            command.envs(target.env.iter().map(|(name, value)| (name, value)));
            let status = command.status();
            // One that couldn't be started has changed nothing.
            if status.is_ok() {
                ran.ids.push(target.id);
                ran.invalidation = merge(ran.invalidation.take(), invalidation);
            }
            let stopped = status
                .as_ref()
                .is_ok_and(|status| process::ended_by_interrupt(*status));
            if stopped || foreground.interrupted() {
                ran.interrupted = Some(total - row - 1);
                break;
            }
            match status {
                // Leaving a pager early is no failure of what fed it.
                Ok(status) if !status.success() && !process::ended_by_broken_pipe(status) => {
                    self.push_error(target.item_name, format!("exited with {status}"));
                }
                Err(error) => self.push_error(target.item_name, error.to_string()),
                Ok(_) => {}
            }
        }
        // Not after `Ctrl+C`: they asked to get out.
        ran.pause = spawn.pause && ran.interrupted.is_none();
        ran
    }

    /// Catch up with what a foreground action did, once for all of its rows.
    fn after_foreground(&mut self, ran: Ran) {
        if !ran.ids.is_empty() {
            match ran.refresh {
                Refresh::List => {
                    self.view.acted_on.extend(ran.ids.iter().cloned());
                    self.load_view();
                }
                Refresh::Details => {
                    let indices: Vec<usize> = ran
                        .ids
                        .iter()
                        .filter_map(|id| self.view.index_of(id))
                        .collect();
                    self.view.mark_stale(indices);
                }
                Refresh::None => {}
            }
        }
        if let Some(invalidation) = ran.invalidation {
            let file = self.view.file.clone();
            self.invalidate(&file, invalidation);
        }
        if let Some(left) = ran.interrupted {
            let message = match left {
                0 => "Interrupted".to_string(),
                left => format!("Interrupted, {left} not run"),
            };
            self.notice = Some((message, Instant::now()));
        }
    }

    /// Run the list command of the view on screen. Anything already listed stays,
    /// with the cursor, until the new list takes its place, which it does at its
    /// first row where the rows were listed for other vars.
    fn load_view(&mut self) {
        let name = self.view.name.clone();
        if let Err(error) = self.view.start_listing() {
            self.show_list_failure();
            self.push_error(name, error.to_string());
        }
        if self.view.items.is_empty() {
            self.selected = 0;
            self.selection_moved = false;
        }
        self.recompute_cache();
        if !self.selection_moved {
            self.jump_top();
        }
        self.want_rows();
        self.view.read_on();
    }

    // ── how much of the list to read ──

    /// Work out how many rows the view on screen wants: all of them if it isn't
    /// lazy or is looking for a row to select, or else a few screens past the
    /// cursor. It goes by whole screens, so that not every step reads.
    fn want_rows(&mut self) {
        // Moving the cursor gives up on a row to select, or to go back to.
        if self.selection_moved {
            self.view.sought = None;
        }
        let read_for = self.view.sought.as_ref().is_some_and(|sought| sought.read);
        self.view.wanted = if !self.view.is_lazy() || read_for {
            usize::MAX
        } else {
            let screen = self.screen();
            (self.depth() / screen + 1 + SCREENS_AHEAD) * screen
        };
    }

    /// How many rows down the cursor is, or in a reload the furthest down of it
    /// and the selected rows. Places among rows listed for other vars say
    /// nothing about the ones to come, so then it's the top.
    fn depth(&self) -> usize {
        let view = &self.view;
        if view.outdated() {
            return 0;
        }
        // Only rows that stay on screen through a reload have an old place.
        let selected = view.is_relisting().then_some(&view.marked);
        let places = selected.into_iter().flatten();
        places
            .filter_map(|id| view.index_of(id))
            .fold(self.cursor_row(), usize::max)
    }

    /// How many rows make a screenful, which is one until it has been drawn.
    fn screen(&self) -> usize {
        self.rows_on_screen.get().max(1)
    }

    /// Whether the user is waiting for rows: the first screen of them, a new
    /// list, or all of them. Reading ahead of the cursor isn't worth a word.
    /// While they are, `clear` stops the loading.
    pub(crate) fn loading(&self) -> bool {
        let view = &self.view;
        let waited_for =
            view.wanted == usize::MAX || view.is_relisting() || view.loaded() < self.screen();
        view.is_reading() && waited_for
    }

    /// Stop the loading the status bar reports, and give up on a row to select.
    fn stop_loading(&mut self) {
        self.view.sought.take_if(|sought| sought.read);
        self.view.stop_loading();
    }

    /// Why the rows on screen can't be taken for all that match, if they can't:
    /// they were listed for other vars, or are only part of a list.
    pub(crate) fn rows_unsure(&self) -> Option<&'static str> {
        if self.view.outdated() {
            Some(ROWS_OUTDATED)
        } else if !self.view.whole {
            Some(ROWS_PARTIAL)
        } else {
            None
        }
    }

    /// Open the error log for a list that failed, which can happen at any
    /// moment. At a prompt it would take the next key, so there the error only
    /// waits in the log.
    fn show_list_failure(&mut self) {
        if !self.filtering && !self.searching {
            self.open_errors();
        }
    }

    /// Put the error log up, at the top where the newest is.
    fn open_errors(&mut self) {
        self.error_log.get_or_insert_default();
    }

    /// The notice to show, while it still says something.
    pub(crate) fn live_notice(&self) -> Option<&str> {
        let (message, since) = self.notice.as_ref()?;
        // Nothing is left to explain once the rows are all there.
        let explains = [ROWS_OUTDATED, ROWS_PARTIAL].contains(&message.as_str());
        let answered = explains && self.rows_unsure().is_none();
        (since.elapsed() < self.notice_duration() && !answered).then_some(message.as_str())
    }

    /// How many selected rows a new list dropped, while that's to be said.
    pub(crate) fn lost_selected(&self) -> Option<usize> {
        let (count, since) = self.view.lost_selected?;
        since
            .is_none_or(|at| at.elapsed() < self.notice_duration())
            .then_some(count)
    }

    /// How many queued actions another try at leaving would drop, while the
    /// warning about that waits to be confirmed.
    pub(crate) fn leave_warning(&self) -> Option<usize> {
        let queued = self.queued_actions.load(Ordering::Relaxed);
        (queued > 0 && self.leave_pending()).then_some(queued)
    }

    /// The key that opens the error log, if one does.
    pub(crate) fn show_errors_key(&self) -> Option<String> {
        keymap::key_for(&self.keymap, &Action::ShowErrors)
    }

    /// What the view on screen is doing, or has just done.
    pub(crate) fn activity(&self) -> Option<String> {
        if self.loading() {
            let spinner = self.spinner_char();
            let loaded = self.view.loaded();
            // A reload's count would sit oddly under the rows already listed.
            Some(if self.view.items.len() > loaded {
                format!("{spinner} Reloading {}...", self.view.name)
            } else {
                format!("{spinner} Loading {}... ({loaded} found)", self.view.name)
            })
        } else if self.view.is_busy() {
            Some(format!(
                "{} {} operation(s) in progress...",
                self.spinner_char(),
                self.view.busy_items()
            ))
        } else {
            let elapsed = SystemTime::now()
                .duration_since(self.view.operations_done_at?)
                .unwrap_or_default();
            (elapsed < self.notice_duration()).then(|| "✓ Done".into())
        }
    }

    /// That a score command is running, once the rows it ranks are listed.
    pub(crate) fn sorting(&self) -> Option<String> {
        if self.loading() {
            return None;
        }
        let name = self.view.scoring_name()?;
        Some(format!("{} Sorting by {name}...", self.spinner_char()))
    }

    /// Put the cursor on the row it's to be put on, as soon as the list has it.
    /// Where the cursor has been moved since it stays.
    fn apply_select(&mut self) {
        let Some(sought) = &self.view.sought else {
            return;
        };
        if let Some(index) = self.view.index_of(&sought.id)
            && self.rows.contains(index)
        {
            let id = sought.id.clone();
            self.selected = index;
            self.selection_moved = true;
            self.view.sought = None;
            // A search opened before the row was listed returns to it.
            if let Some(saved) = &mut self.search_prompt {
                saved.origin = Some(id);
                saved.selection_moved = true;
            }
        }
    }

    /// Refresh the details of the item under the cursor. Without details there
    /// is nothing to refresh, so this does nothing.
    fn refresh_current(&mut self) {
        if self.view.details.is_none() {
            return;
        }
        let Some(id) = self.current_item().map(|item| item.id.clone()) else {
            return;
        };
        self.view.mark_stale([self.selected]);
        self.requested = Some(id);
    }

    /// Refresh details of the filtered items, or of all items when no filter is
    /// on, without listing again. Without details there is nothing
    /// to refresh, so this does nothing.
    fn refresh(&mut self) {
        if self.view.details.is_none() {
            return;
        }
        let matching = self.rows.indices().to_vec();
        let filtered = !self.filter_text().is_empty();
        let count = matching.len();
        self.view.mark_stale(matching);
        self.requested = self.current_item().map(|item| item.id.clone());
        if filtered {
            let matching = match self.rows_unsure() {
                Some(_) => "",
                None => " matching",
            };
            let message = format!("Refreshing {count}{matching}, list not reloaded");
            self.notice = Some((message, Instant::now()));
        }
    }

    /// Drain all pending status updates without blocking.
    fn drain_status(&mut self) {
        // Where the cursor is, in case a reload reorders or drops rows.
        let selected_id = self
            .view
            .items
            .get(self.selected)
            .map(|item| item.id.clone());
        let selected_row = self.cursor_row();
        let outdated = self.view.outdated();
        // A key since may have changed how many rows are enough.
        self.want_rows();

        let mut errors = Vec::new();
        // The active view's items that are new or changed, and whether its rows
        // are to be worked out from scratch.
        let mut changed = Vec::new();
        let mut reorder = false;
        let mut active_rows_replaced = false;
        let mut list_failed = false;
        let mut received = false;
        let mut reload_active = false;
        let mut invalidations = Vec::new();
        for (view_index, view) in std::iter::once(&mut self.view)
            .chain(&mut self.other_views)
            .enumerate()
        {
            let active = view_index == 0;
            let mut stale = Vec::new();
            let mut reload = false;
            loop {
                let update = view
                    .list_rx
                    .as_mut()
                    .and_then(|rx| rx.try_recv().ok())
                    .or_else(|| view.status_rx.as_mut()?.try_recv().ok())
                    .or_else(|| view.action_rx.try_recv().ok());
                let Some(update) = update else {
                    break;
                };
                received = true;
                match update {
                    StatusUpdate::Scores { sort, result } => {
                        if view.scoring.as_ref().is_some_and(|(run, _)| *run == sort) {
                            view.scoring = None;
                        }
                        match result {
                            Ok(scores) => {
                                view.scores.insert(sort, scores);
                                view.scored.insert(sort);
                                reorder |= active;
                            }
                            Err(message) => {
                                let name = &view.sorts[sort].0;
                                errors
                                    .push((view.name.clone(), format!("sort `{name}`: {message}")));
                            }
                        }
                    }
                    StatusUpdate::DetailsFinished { id, result } => {
                        view.details_running.remove(&id);
                        view.fetched.insert(id.clone());
                        let index = view.index_of(&id);
                        match result {
                            Ok(Some(patch)) => {
                                if let Some(index) = index {
                                    view.items[index].merge_fields_from(patch);
                                    changed.extend(Some(index).filter(|_| active));
                                }
                            }
                            Ok(None) => {}
                            Err(message) => {
                                view.operation_failed();
                                let name = index
                                    .map(|index| view.items[index].display_name().to_string())
                                    .unwrap_or_else(|| id.clone());
                                errors.push((name, message));
                            }
                        }
                    }
                    StatusUpdate::ActionFinished {
                        id,
                        name,
                        error,
                        refresh_details,
                        reload: reload_list,
                        invalidates,
                    } => {
                        reload |= reload_list;
                        if let Some(invalidation) = invalidates {
                            invalidations.push((view.file.clone(), *invalidation));
                        }
                        finish(&mut view.actions_running, &id);
                        if let Some(message) = error {
                            view.operation_failed();
                            errors.push((name, message));
                        }
                        if refresh_details {
                            stale.push(id);
                        }
                    }
                    StatusUpdate::ListItem { item } => {
                        let index = view.list_item(item);
                        changed.extend(index.filter(|_| active));
                    }
                    StatusUpdate::ListFinished { error } => {
                        active_rows_replaced |= view.finish_listing(error.is_none()) && active;
                        if let Some(error) = error {
                            errors.push((view.name.clone(), error));
                            list_failed = true;
                        }
                    }
                }
            }
            active_rows_replaced |= view.swap_if_ready() && active;
            let stale: Vec<usize> = stale.iter().filter_map(|id| view.index_of(id)).collect();
            view.mark_stale(stale);
            if reload && active {
                reload_active = true;
            } else if reload && let Err(error) = view.start_listing() {
                errors.push((view.name.clone(), error.to_string()));
            }
        }
        self.redraw |= received;
        if active_rows_replaced || reorder || !changed.is_empty() {
            let kept = selected_id.as_deref().and_then(|id| self.view.index_of(id));
            if active_rows_replaced && let Some(index) = kept {
                self.selected = index;
            }
            if active_rows_replaced || reorder {
                self.recompute_cache();
            } else {
                changed.sort_unstable();
                changed.dedup();
                self.place_rows(&changed);
            }
            let gone = active_rows_replaced && kept.is_none();
            if !self.selection_moved || (gone && outdated) {
                // Its place among rows listed for other vars means nothing
                // here, though the row itself may yet be listed.
                if self.selection_moved {
                    self.view.sought = selected_id.map(|id| Sought { id, read: false });
                }
                self.jump_top();
            } else if gone {
                // Stay at the same place in the list.
                let shown = self.rows.indices();
                let row = selected_row.min(shown.len().saturating_sub(1));
                self.selected = shown.get(row).copied().unwrap_or(0);
            } else {
                self.clamp_selection();
            }
            self.apply_select();
        }
        if !self.view.listing {
            self.view.sought = None;
        }
        if list_failed {
            self.show_list_failure();
        }
        for (name, message) in errors {
            self.push_error(name, message);
        }
        if reload_active {
            self.load_view();
        }
        for (file, invalidation) in invalidations {
            self.invalidate(&file, invalidation);
        }
        // Where the cursor is now, and what has been found, say how far to read.
        self.want_rows();
        for view in std::iter::once(&self.view).chain(&self.other_views) {
            view.read_on();
        }
    }

    /// What an action on `item` makes stale in another view, if it says so.
    fn invalidation(
        &self,
        action: &CommandConfig,
        item: &Item,
    ) -> Result<Option<Invalidation>, String> {
        let Some(invalidates) = &action.invalidates else {
            return Ok(None);
        };
        let Some(source) = &invalidates.item else {
            return Ok(Some(Invalidation {
                view: invalidates.view.clone(),
                items: None,
            }));
        };
        let argument = Argument::compile(source, "invalidates.item").map_err(|e| e.to_string())?;
        let ids = argument
            .evaluate_ids(Some(item), &self.own_vars(), &self.view.current_args())
            .map_err(|message| format!("invalidates.item: {message}"))?;
        Ok(Some(Invalidation {
            view: invalidates.view.clone(),
            items: Some(ids),
        }))
    }

    /// Make stale what an action changed in the views of its file, wherever
    /// they are: the rows to run again, or the whole list.
    fn invalidate(&mut self, file: &str, invalidation: Invalidation) {
        let named = |view: &View| view.file == file && view.name == invalidation.view;
        let rows = |view: &mut View, ids: &[String]| {
            let indices: Vec<usize> = ids.iter().filter_map(|id| view.index_of(id)).collect();
            view.mark_stale(indices);
        };
        if named(&self.view) {
            match &invalidation.items {
                None => self.load_view(),
                Some(ids) => rows(&mut self.view, ids),
            }
        }
        for view in self.other_views.iter_mut().filter(|view| named(view)) {
            match &invalidation.items {
                None => view.reload_on_return = true,
                Some(ids) => rows(view, ids),
            }
        }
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

        if let Some(scroll) = &self.help {
            ui::popup::help(frame, area, &self.keymap, scroll, &self.theme);
        }
        if let Some(scroll) = &self.error_log {
            ui::popup::errors(frame, area, &self.errors, scroll, &self.theme);
        }
        if let Some(menu) = &self.menu {
            ui::popup::action_menu(frame, area, menu, &self.theme);
        }
        if let Some(confirm) = &self.confirming {
            let Confirm {
                question, scroll, ..
            } = confirm;
            ui::popup::confirm(frame, area, question, scroll, &self.theme);
        }
    }

    fn spinner_char(&self) -> char {
        const SPINNER: &[char] = &['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
        let dur = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        SPINNER[(dur.as_millis() as u64 / SPINNER_STEP_MS) as usize % SPINNER.len()]
    }

    /// Put the typed filter in effect, dropping any debounce. Every change to
    /// the filter in effect on this view goes through here.
    fn set_applied_filter(&mut self) {
        self.filter_typed_at = None;
        if self.filter_unapplied() {
            self.applied_filter = self.typed_filter().to_string();
        }
        // Where the list command filters, a new filter is a new list.
        if self.view.filter_var().is_some() {
            let filter = self.applied_filter.clone();
            self.relist_with(|view| view.set_filter(&filter));
        } else {
            self.recompute_cache();
        }
        self.redraw = true;
    }

    /// Make a change to the view on screen and, if that changed any var's value,
    /// list it again. That cancels the listing in progress, along with its
    /// processes and whatever it has sent that hasn't been read.
    fn relist_with(&mut self, change: impl FnOnce(&mut View)) {
        let before = self.view.env();
        change(&mut self.view);
        if self.view.env() != before {
            self.load_view();
        }
    }

    /// Apply the typed filter, keeping the cursor's row if it still matches.
    fn apply_filter(&mut self) {
        self.set_applied_filter();
        if !self.rows.contains(self.selected) {
            self.jump_top();
        }
    }

    /// What a key is bound to. A shifted key with no binding of its own acts as
    /// the unshifted one.
    fn action_for(&self, key: KeyEvent) -> Option<Action> {
        let key = Key::from(key);
        let unshifted = Key {
            shift: false,
            ..key
        };
        self.keymap
            .get(&key)
            .or_else(|| self.keymap.get(&unshifted))
            .cloned()
    }

    fn clear_filter(&mut self) {
        let had_filter = !self.filter_text().is_empty();
        self.filter_textarea = filter_input(&self.theme, String::new());
        self.set_applied_filter();
        if had_filter && self.rows.contains(self.selected) {
            self.selection_moved = true;
        } else {
            self.clamp_selection();
        }
    }

    fn toggle_filter_on(&mut self) {
        let (next, message) = match self.filter_on() {
            FilterOn::Change => (FilterOn::Enter, "Filtering on Enter"),
            FilterOn::Enter => (FilterOn::Change, "Filtering as you type"),
        };
        self.session_filter_on = Some(next);
        self.notice = Some((message.into(), Instant::now()));
    }

    fn clear_selection(&mut self) {
        self.view.marked.clear();
        self.view.anchor = None;
    }

    /// Select the current row, or unselect it, without moving.
    fn toggle_select(&mut self) {
        let Some(id) = self.current_item().map(|item| item.id.clone()) else {
            return;
        };
        if !self.view.marked.remove(&id) {
            self.view.marked.insert(id.clone());
        }
        self.view.anchor = Some(id);
        // The cursor was used where it is, so it stays with that row.
        self.selection_moved = true;
    }

    /// Select the rows shown from the last one toggled to the cursor, or only
    /// the current one when that row isn't shown.
    fn select_range(&mut self) {
        let Some(to) = self.rows.position(self.selected) else {
            return;
        };
        let from = self
            .view
            .anchor
            .as_deref()
            .and_then(|id| self.view.index_of(id))
            .and_then(|anchor| self.rows.position(anchor))
            .unwrap_or(to);
        for &index in &self.rows.indices()[from.min(to)..=from.max(to)] {
            self.view.marked.insert(self.view.items[index].id.clone());
        }
        self.selection_moved = true;
    }

    /// How many selected rows aren't shown: the filter hides them, or a new list
    /// hasn't come to them yet.
    pub(crate) fn hidden_selected(&self) -> usize {
        let marked = self.view.marked.iter();
        marked
            .filter(|&id| self.shown_row(Some(id)).is_none())
            .count()
    }

    fn clear_search(&mut self) {
        self.search_query.clear();
        self.search_direction = SearchDirection::Forward;
    }

    fn start_search(&mut self, direction: SearchDirection) {
        self.withdraw_leave_warning();
        self.searching = true;
        self.search_prompt = Some(SearchPromptState {
            query: self.search_query.clone(),
            origin: self.current_item().map(|item| item.id.clone()),
            selection_moved: self.selection_moved,
            direction: self.search_direction,
        });
        self.search_direction = direction;
        self.search_textarea = filter_input(&self.theme, String::new());
    }

    /// Preview the typed search from where the prompt opened, without narrowing
    /// the list.
    fn update_search_preview(&mut self) {
        self.search_query = self.search_textarea.lines()[0].to_string();
        self.search_from_origin();
    }

    /// Look for the search from where its prompt opened, and go back there if
    /// nothing matches. Returns whether something did.
    fn search_from_origin(&mut self) -> bool {
        let Some(saved) = self.search_prompt.as_ref() else {
            return false;
        };
        let origin_moved = saved.selection_moved;
        let origin = self.shown_row(saved.origin.as_deref());
        let from = origin.unwrap_or(self.selected);
        let found = self.look_for(from, true, self.search_direction);
        if !found {
            self.return_to(origin, origin_moved);
        }
        found
    }

    /// The list index of the row with this ID, if it's one of those shown.
    fn shown_row(&self, id: Option<&str>) -> Option<usize> {
        let index = self.view.index_of(id?)?;
        self.rows.contains(index).then_some(index)
    }

    /// Put the cursor back where a search started. If that row has gone, or
    /// there was none, a cursor that had been moved stays where it is, on a row
    /// that shows.
    fn return_to(&mut self, origin: Option<usize>, moved: bool) {
        match origin {
            Some(index) => {
                self.selected = index;
                self.selection_moved = moved;
            }
            // A cursor never moved belongs at the top, as when no row had been
            // listed to start from.
            None if !moved => self.jump_top(),
            None => self.clamp_selection(),
        }
    }

    fn finish_search_prompt(&mut self) {
        self.search_query = self.search_textarea.lines()[0].to_string();
        // Rows may have come since the last key, and only now is it time to say
        // that there is no match.
        let missed = !self.search_query.is_empty() && !self.search_from_origin();
        self.searching = false;
        self.search_prompt = None;
        self.search_textarea = filter_input(&self.theme, String::new());
        if missed {
            self.say_no_match(self.search_direction);
        }
    }

    fn cancel_search_prompt(&mut self) {
        self.searching = false;
        let Some(saved) = self.search_prompt.take() else {
            return;
        };
        self.search_query = saved.query;
        self.search_direction = saved.direction;
        let origin = self.shown_row(saved.origin.as_deref());
        self.return_to(origin, saved.selection_moved);
        self.search_textarea = filter_input(&self.theme, String::new());
    }

    /// The first of the rows shown that matches the active search, looking from
    /// the item `from`, or from an end of the list if that isn't shown. It goes
    /// around the end only where the rows are a whole list.
    fn find_search_match(
        &self,
        from: usize,
        including: bool,
        direction: SearchDirection,
    ) -> Option<usize> {
        let indices = self.rows.indices();
        if self.search_query.is_empty() {
            return None;
        }
        let from = self.rows.position(from);
        // The rows from the start of the look on, and those before it.
        let (ahead, behind) = match direction {
            SearchDirection::Forward => {
                let start = from.map_or(0, |row| row + usize::from(!including));
                let (behind, ahead) = indices.split_at(start);
                (ahead, behind)
            }
            SearchDirection::Backward => {
                let end = from.map_or(indices.len(), |row| row + usize::from(including));
                indices.split_at(end)
            }
        };
        let behind = if self.view.whole { behind } else { &[] };
        let matches = |&index: &&usize| {
            let cells = self.view.cells(&self.view.items[*index], &self.reports);
            ui::item_matches_search(&self.view.table.columns, &cells, &self.search_query)
        };
        let found = match direction {
            SearchDirection::Forward => ahead.iter().chain(behind).find(matches),
            SearchDirection::Backward => behind.iter().chain(ahead).rfind(matches),
        };
        found.copied()
    }

    /// Move to a match of the active search among the rows there are. Returns
    /// whether there was one.
    fn look_for(&mut self, from: usize, including: bool, direction: SearchDirection) -> bool {
        let Some(found) = self.find_search_match(from, including, direction) else {
            return false;
        };
        self.selected = found;
        self.selection_moved = true;
        // Whatever was said of an earlier look no longer holds.
        self.notice = None;
        true
    }

    /// Say that a search found nothing, where that isn't the last word: the
    /// rows may be only part of a list, so say how many it had to look in. In a
    /// whole list it has been around them all, and there is nothing to add.
    fn say_no_match(&mut self, direction: SearchDirection) {
        if self.view.whole {
            return;
        }
        let side = match direction {
            SearchDirection::Forward => "below",
            SearchDirection::Backward => "above",
        };
        let count = self.rows.indices().len();
        let rows = if count == 1 { "row" } else { "rows" };
        let message = format!("No match {side} in {count} loaded {rows}");
        self.notice = Some((message, Instant::now()));
    }

    /// Move to the next or previous match of the active search.
    fn step_search(&mut self, direction: SearchDirection) {
        if !self.search_query.is_empty() && !self.look_for(self.selected, false, direction) {
            self.say_no_match(direction);
        }
    }

    fn handle_key(&mut self, key: KeyEvent) {
        self.redraw = true;
        if let Some(confirm) = self.confirming.take() {
            self.answer(confirm, key);
            return;
        }
        if self.menu.is_some() {
            self.handle_menu_key(key);
            return;
        }
        // The error log is drawn over the help, so it takes the keys first.
        if self.error_log.is_some() {
            self.handle_errors_key(key);
            return;
        }
        if self.help.is_some() {
            self.handle_help_key(key);
            return;
        }

        if self.searching {
            let text = matches!(key.code, KeyCode::Char(_))
                && !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
            if key.code == KeyCode::Esc
                || (!text
                    && matches!(
                        self.action_for(key),
                        Some(Action::Clear | Action::ClearFilter | Action::ClearSearch)
                    ))
            {
                self.cancel_search_prompt();
            } else if key.code == KeyCode::Enter {
                self.finish_search_prompt();
            } else {
                self.search_textarea.input(key);
                self.update_search_preview();
            }
            return;
        }

        if self.filtering {
            // Typed characters are text, so only other keys can cancel.
            let text = matches!(key.code, KeyCode::Char(_))
                && !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
            if !text
                && matches!(
                    self.action_for(key),
                    Some(Action::Clear | Action::ClearFilter)
                )
            {
                self.filtering = false;
                self.clear_filter();
            } else if key.code == KeyCode::Enter {
                self.filtering = false;
                self.apply_filter();
            } else {
                // The text is compared because `input` doesn't report every
                // change, and so that moving the cursor restarts no debounce.
                let before = self.typed_filter().to_string();
                self.filter_textarea.input(key);
                if self.typed_filter() != before {
                    self.filter_edited();
                }
            }
            return;
        }

        if let Some(action) = self.action_for(key) {
            self.dispatch_action(action);
        }
    }

    /// The move through a popup that a key asks for: one that means it in every
    /// popup, or one bound to moving through the list.
    fn movement(&self, key: KeyEvent) -> Option<Move> {
        let plain = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        Move::of(key.code)
            .filter(|_| plain)
            .or_else(|| match self.action_for(key)? {
                Action::NavigateUp => Some(Move::Up),
                Action::NavigateDown => Some(Move::Down),
                Action::JumpTop => Some(Move::Top),
                Action::JumpBottom => Some(Move::Bottom),
                _ => None,
            })
    }

    /// Take a key while the error log is up. `c` clears it and closes it;
    /// `Esc`, `Ctrl+C`, and the keys for quitting and for the log close it; and
    /// the keys that move scroll it. Nothing else does anything.
    fn handle_errors_key(&mut self, key: KeyEvent) {
        if closes_popup(key) {
            self.error_log = None;
        } else if key.code == KeyCode::Char('c') && key.modifiers.is_empty() {
            self.errors.clear();
            self.error_log = None;
        } else if let Some(movement) = self.movement(key) {
            if let Some(scroll) = &self.error_log {
                scroll.go(movement);
            }
        } else if matches!(
            self.action_for(key),
            Some(Action::Quit | Action::ShowErrors)
        ) {
            self.error_log = None;
        }
    }

    /// Take a key while the short help is up. `Esc`, `Ctrl+C`, and the key for
    /// help close it, the keys that move scroll it where it doesn't all fit,
    /// and the key for another action it shows closes it and does that. Nothing
    /// else does anything, so trying keys out changes nothing, and nor does
    /// scrolling, which arrives as arrow keys.
    fn handle_help_key(&mut self, key: KeyEvent) {
        let action = self.action_for(key);
        if closes_popup(key) || action == Some(Action::Help) {
            self.help = None;
        } else if let Some(movement) = self.movement(key) {
            if let Some(scroll) = &self.help {
                scroll.go(movement);
            }
        } else if let Some(action) = action.filter(ui::popup::in_help) {
            self.help = None;
            self.dispatch_action(action);
        }
    }

    /// Do what a built-in or view action says. Keys and the action picker both
    /// go through here.
    fn dispatch_action(&mut self, action: Action) {
        match action {
            Action::Quit => {
                if self.may_leave() {
                    self.running = false;
                }
            }
            Action::Clear if self.loading() => self.stop_loading(),
            // The selection goes only once there is nothing else to clear.
            Action::Clear => {
                if self.filter_text().is_empty() && self.search_query.is_empty() {
                    self.clear_selection();
                } else {
                    self.clear_search();
                    if !self.filter_text().is_empty() {
                        self.clear_filter();
                    }
                }
            }
            Action::ClearFilter => {
                if !self.filter_text().is_empty() {
                    self.clear_filter();
                }
            }
            Action::ClearSearch => self.clear_search(),
            Action::Back => self.go_back(),
            Action::Forward => self.go_forward(),
            Action::NavigateDown => self.move_selection(1),
            Action::NavigateUp => self.move_selection(-1),
            Action::JumpTop => {
                self.view.sought = None;
                self.jump_top();
            }
            Action::JumpBottom => self.jump_bottom(),

            Action::Help => self.help = Some(Scroll::default()),
            Action::ShowErrors => self.open_errors(),
            Action::Filter => {
                self.withdraw_leave_warning();
                self.filtering = true;
            }
            Action::ToggleFilterOn => self.toggle_filter_on(),
            Action::Search => self.start_search(SearchDirection::Forward),
            Action::SearchBackward => self.start_search(SearchDirection::Backward),
            Action::SearchNext => self.step_search(self.search_direction),
            Action::SearchPrevious => self.step_search(self.search_direction.opposite()),
            Action::NextSort => self.next_sort(),
            Action::SelectSort => self.open_sort_picker(),
            Action::Unsort => self.unsort(),
            Action::SelectView => self.open_view_picker(),
            Action::SelectTheme => self.open_theme_picker(),
            Action::ToggleSelect => self.toggle_select(),
            Action::SelectRange => self.select_range(),
            Action::RefreshCurrent => self.refresh_current(),
            Action::Refresh => self.refresh(),
            Action::Reload => self.load_view(),
            Action::DefaultAction => match self.default_action() {
                Some(action) => self.run_action(&action),
                // Only where there is something to act with.
                None if !self.view.actions.is_empty() => self.open_action_menu(),
                None => {}
            },
            Action::ActionMenu => self.open_action_menu(),
            Action::Goto {
                view, with, select, ..
            } => self.goto(&view, &with, select.as_deref()),
            Action::Copy { value, .. } => self.copy_value(&value),
            Action::Shell {
                command,
                mode,
                refresh,
                run_on,
                confirm,
                pause,
                invalidates,
                help,
            } => self.run_command(&CommandConfig {
                run: command,
                mode,
                refresh,
                run_on,
                confirm,
                pause,
                invalidates,
                help,
            }),
        }
    }

    /// An action of the current view.
    fn command(&self, name: &str) -> Option<&ActionConfig> {
        self.view.actions.get(name)
    }

    fn default_action(&self) -> Option<ActionConfig> {
        let name = self.view.default_action.as_deref()?;
        self.command(name).cloned()
    }

    /// Do what an action says, for the current item.
    fn run_action(&mut self, action: &ActionConfig) {
        match action {
            ActionConfig::Shell(command) => self.run_command(command),
            ActionConfig::Goto(goto) => self.goto(&goto.view, &goto.with, goto.select.as_deref()),
            ActionConfig::Copy(copy) => self.copy_value(&copy.copy),
        }
    }

    /// Copy a literal or expression for the current item to the clipboard.
    /// Copying is about one item, so it does nothing when there is none and
    /// failures go to the error log.
    fn copy_value(&mut self, source: &str) {
        let Some(item) = self.current_item().cloned() else {
            return;
        };
        // The cursor was used where it is, so it stays with that row.
        self.selection_moved = true;
        let name = item.display_name().to_string();
        let argument = match Argument::compile(source, "copy") {
            Ok(argument) => argument,
            Err(error) => return self.report(name, error),
        };
        let vars = self.own_vars();
        let text = match argument.evaluate(Some(&item), &vars, &self.view.current_args()) {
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

    /// The rows an action would run on now, in the order shown. There are none
    /// when rows are selected and the filter hides them all.
    fn targets(&self, run_on: RunOn) -> Vec<usize> {
        match run_on {
            RunOn::Matching => self.rows.indices().to_vec(),
            RunOn::Selected if !self.view.marked.is_empty() => self
                .rows
                .indices()
                .iter()
                .copied()
                .filter(|&index| self.view.marked.contains(&self.view.items[index].id))
                .collect(),
            RunOn::Current | RunOn::Selected => self
                .current_item()
                .map(|_| self.selected)
                .into_iter()
                .collect(),
        }
    }

    /// Run a command against the rows its `run_on` names, after asking if it
    /// says to.
    fn run_command(&mut self, action: &CommandConfig) {
        if action.run_on == RunOn::Matching
            && let Some(reason) = self.rows_unsure()
        {
            self.notice = Some((reason.into(), Instant::now()));
            return;
        }
        let targets = self.targets(action.run_on);
        if targets.is_empty() {
            // Never the current row instead of a selection that doesn't show.
            if action.run_on == RunOn::Selected && !self.view.marked.is_empty() {
                self.notice = Some(("Selected rows are hidden".into(), Instant::now()));
            }
            return;
        }
        if action.confirm.is_some() {
            return self.ask(action, &targets);
        }
        self.run_confirmed(action, &targets);
    }

    /// Put the question an action asks about these rows on screen. The answer
    /// decides whether it runs.
    fn ask(&mut self, action: &CommandConfig, targets: &[usize]) {
        let Some(question) = &action.confirm else {
            return;
        };
        // About the current item if the action runs on it, or else the first
        // row it will run on.
        let about = if targets.contains(&self.selected) {
            Some(self.selected)
        } else {
            targets.first().copied()
        };
        let item = about.and_then(|index| self.view.items.get(index)).cloned();
        let text = match Argument::question(question, "confirm") {
            Ok(question) => {
                let (vars, args) = (self.own_vars(), self.view.current_args());
                question.ask(item.as_ref(), &vars, &args, targets.len())
            }
            Err(error) => Err(error.to_string()),
        };
        match text {
            Ok(question) => {
                // What it runs on is decided now, whatever the answer takes.
                let action = CommandConfig {
                    confirm: None,
                    ..action.clone()
                };
                let targets = targets
                    .iter()
                    .filter_map(|&index| Some(self.view.items.get(index)?.id.clone()))
                    .collect();
                self.confirming = Some(Confirm {
                    question,
                    scroll: Scroll::default(),
                    action,
                    targets,
                });
            }
            Err(message) => {
                let name =
                    item.map_or_else(|| self.view.name.clone(), |item| item.display_name().into());
                self.report(name, anyhow::anyhow!("confirm: {message}"));
            }
        }
    }

    /// Take an answer to a question: `Enter` and `y` are a yes, a key that moves
    /// scrolls it and is no answer, and anything else is a no.
    fn answer(&mut self, confirm: Confirm, key: KeyEvent) {
        let yes = matches!(key.code, KeyCode::Enter | KeyCode::Char('y'))
            && !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        if !yes {
            if let Some(movement) = self.movement(key) {
                confirm.scroll.go(movement);
                self.confirming = Some(confirm);
            }
            return;
        }
        // A reload may have dropped a row that was asked about.
        let targets: Option<Vec<usize>> = confirm
            .targets
            .iter()
            .map(|id| self.view.index_of(id))
            .collect();
        let Some(targets) = targets else {
            let error = anyhow::anyhow!("the list changed while asking, so nothing ran");
            return self.report(self.view.name.clone(), error);
        };
        self.run_confirmed(&confirm.action, &targets);
    }

    /// Run a command against these rows.
    fn run_confirmed(&mut self, action: &CommandConfig, targets: &[usize]) {
        // A cursor whose row is acted on stays with it. An action on all that
        // match is about no row in particular.
        self.selection_moved |=
            action.run_on != RunOn::Matching && targets.contains(&self.selected);
        if action.mode == ShellMode::Background {
            self.run_in_background(action, targets);
            return;
        }
        let (rows, left_out) = self.row_commands(action, targets);
        if left_out {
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
                pause: action.pause,
            });
        }
    }

    /// Offer everything there is to do, with its keys, in tabs: on the current
    /// item, for the view or session, and app-wide. All of them show first.
    fn open_action_menu(&mut self) {
        let item = self.current_item().cloned();
        let mut entries = self.item_entries();
        let has_details = self.view.details.is_some();
        for (_, action, group) in keymap::BUILTINS {
            if !has_details && matches!(action, Action::Refresh | Action::RefreshCurrent) {
                continue;
            }
            if let Some(group) = *group {
                entries.push(self.builtin_entry(action.clone(), group));
            }
        }
        let (item_id, heading) = match item {
            Some(item) => {
                let heading = item.display_name().to_string();
                (Some(item.id), heading)
            }
            None => (None, self.view.label.clone()),
        };
        let mut menu = ActionMenu::new(heading, entries);
        menu.item = item_id;
        menu.marked = self.view.marked.clone();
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
        self.menu = Some(menu);
    }

    /// The action-picker entries for the current item: the view's actions, the
    /// default one first, then the commands bound straight to a key. With no
    /// item, only the `view` actions that read none can do anything.
    fn item_entries(&self) -> Vec<MenuEntry> {
        let entry = |label: String, keys: String, action: Action| MenuEntry {
            label,
            keys,
            target: MenuTarget::Action(action),
            group: Some(MenuGroup::Item),
            hidden: false,
        };
        let has_item = self.current_item().is_some();
        let default = self.view.default_action.as_ref();
        let mut names: Vec<&String> = self.view.actions.keys().collect();
        names.sort_by_key(|name| Some(*name) != default);
        let mut entries = Vec::new();
        let mut named = HashSet::new();
        for name in names {
            let Some(command) = self.command(name) else {
                continue;
            };
            let goes_without_item = || match command {
                ActionConfig::Goto(goto) => goto_arguments(&goto.with, goto.select.as_deref())
                    .is_ok_and(|(_, needs_item)| !needs_item),
                ActionConfig::Shell(_) | ActionConfig::Copy(_) => false,
            };
            if !has_item && !goes_without_item() {
                continue;
            }
            let action = Action::from(command);
            // Two actions may share a script and differ in how it runs.
            let does = action.clone().unlabelled();
            let keys = keymap::keys_for(&self.keymap, |bound| match bound {
                Action::DefaultAction => Some(name) == default,
                bound => bound.clone().unlabelled() == does,
            });
            named.insert(does);
            let label = command.help().map_or_else(|| name.clone(), str::to_string);
            entries.push(entry(label, keys, action));
        }
        for (action, keys) in keymap::bound_commands(&self.keymap) {
            if has_item && !named.contains(&action.clone().unlabelled()) {
                // A command of several lines is one entry.
                let label = action.desc();
                let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
                entries.push(entry(label, keys, action.clone()));
            }
        }
        entries
    }

    /// A built-in action as an action-picker entry, with the keys the live
    /// keymap binds to it.
    fn builtin_entry(&self, action: Action, group: MenuGroup) -> MenuEntry {
        MenuEntry {
            label: action.desc(),
            keys: keymap::keys_for(&self.keymap, |bound| *bound == action),
            target: MenuTarget::Builtin(action),
            group: Some(group),
            hidden: false,
        }
    }

    fn handle_menu_key(&mut self, key: KeyEvent) {
        let Some(menu) = self.menu.as_mut() else {
            return;
        };
        let outcome = menu.handle_key(key);
        if self.theme_before_picker.is_some() {
            self.follow_theme_picker(&outcome);
        }
        match outcome {
            MenuOutcome::Stay => {}
            MenuOutcome::Close => self.menu = None,
            MenuOutcome::Run(MenuTarget::Theme(_)) => self.menu = None,
            MenuOutcome::Run(MenuTarget::Sort(name)) => {
                self.menu = None;
                if let Some(sort) = self
                    .view
                    .sorts
                    .iter()
                    .position(|(sort_name, _)| *sort_name == name)
                {
                    self.apply_sort(Some(sort));
                }
            }
            MenuOutcome::Run(MenuTarget::View(name)) => {
                self.menu = None;
                self.open_view(&name);
            }
            MenuOutcome::Run(MenuTarget::Action(action)) => {
                if let Some(menu) = self.menu.take() {
                    self.run_picked(action, menu.item.as_deref(), &menu.marked);
                }
            }
            MenuOutcome::Run(MenuTarget::Builtin(action)) => {
                self.menu = None;
                self.dispatch_action(action);
            }
        }
    }

    /// Run an action chosen from the picker on what it was opened for: a reload
    /// since then may have dropped rows, and it must not move onto others.
    fn run_picked(&mut self, action: Action, item: Option<&str>, marked: &HashSet<String>) {
        let for_selection = !marked.is_empty()
            && matches!(
                action,
                Action::Shell {
                    run_on: RunOn::Selected,
                    ..
                }
            );
        if for_selection && !marked.is_subset(&self.view.marked) {
            self.notice = Some(("The list changed, so nothing ran".into(), Instant::now()));
            return;
        }
        // Opened with no item, what it listed reads none, whatever rows have
        // come since.
        if let Some(item) = item {
            if let Some(index) = self.view.index_of(item) {
                self.selected = index;
            } else if !for_selection {
                return;
            }
        }
        self.dispatch_action(action);
    }

    /// Offer every view there is to open, by label, narrowed by typing. Tabs
    /// split your files from the built-ins, with all of them showing by default.
    /// Hidden files appear only when the show-hidden toggle is on.
    fn open_view_picker(&mut self) {
        let mut views: BTreeMap<String, (String, ViewOrigin, bool)> =
            match self.config.available_entries_with_hidden() {
                Ok(entries) => entries
                    .into_iter()
                    .map(|(name, label, origin, hidden)| (name, (label, origin, hidden)))
                    .collect(),
                Err(error) => return self.report("views".into(), error),
            };
        // A file opened by its path is listed too, to get back to it.
        for file in &self.open_files {
            let hidden = file.views.iter().all(|view| view.hidden);
            views.insert(file.name.clone(), (file.label.clone(), file.origin, hidden));
        }

        let current = self.view.file.clone();
        let entries: Vec<MenuEntry> = views
            .into_iter()
            .map(|(name, (label, origin, hidden))| MenuEntry {
                keys: if name == current {
                    "(current)".into()
                } else {
                    String::new()
                },
                target: MenuTarget::View(name),
                label,
                group: Some(MenuGroup::Origin(origin)),
                hidden,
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
        self.menu = Some(menu);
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
        self.menu = Some(menu);
        self.theme_before_picker = Some(self.theme_name.clone());
    }

    /// Offer the view's sorts, by label, with the one in effect marked.
    fn open_sort_picker(&mut self) {
        if self.view.sorts.is_empty() {
            self.no_sorts();
            return;
        }
        let entries: Vec<MenuEntry> = self
            .view
            .sorts
            .iter()
            .enumerate()
            .map(|(index, (name, sort))| MenuEntry {
                keys: if self.view.active_sort == Some(index) {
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
        let selected = self.view.active_sort;
        let mut menu = ActionMenu::new("Sorts".into(), entries);
        menu.selected = selected.unwrap_or_default();
        self.menu = Some(menu);
    }

    /// Keep the screen in step with an open theme picker.
    fn follow_theme_picker(&mut self, outcome: &MenuOutcome) {
        match outcome {
            MenuOutcome::Stay => {
                let highlighted = self
                    .menu
                    .as_ref()
                    .and_then(|menu| menu.highlighted())
                    .and_then(|entry| match &entry.target {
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
        self.filter_textarea.set_style(self.theme.style("status"));
        self.search_textarea.set_style(self.theme.style("status"));
    }

    /// Show a view file's first visible view, loading the file the first time.
    fn open_view(&mut self, name: &str) {
        let file = match self.open_files.iter().find(|file| file.name == name) {
            Some(file) => file.name.clone(),
            None => {
                let origin = self.config.origin_of(name).unwrap_or(ViewOrigin::Yours);
                match self.config.open_with_label(name) {
                    Ok((file, configs, label)) => {
                        if !configs.iter().any(|view| !view.hidden) {
                            return self.report(
                                file.clone(),
                                anyhow::anyhow!("every view in view file `{file}` is hidden"),
                            );
                        }
                        if !self.open_files.iter().any(|open| open.name == file) {
                            self.open_files
                                .push(OpenFile::new(&file, configs, label, origin));
                        }
                        file
                    }
                    Err(error) => return self.report(name.into(), error),
                }
            }
        };
        let first = match self.open_file(&file).first_visible() {
            Some(view) => view.name.clone(),
            None => {
                return self.report(
                    file.clone(),
                    anyhow::anyhow!("every view in view file `{file}` is hidden"),
                );
            }
        };
        let target = Location {
            file,
            view: first,
            args: Vec::new(),
        };
        self.visit(target, false, None);
    }

    /// An opened file, by name. Every location names one.
    fn open_file(&self, name: &str) -> &OpenFile {
        self.open_files
            .iter()
            .find(|file| file.name == name)
            .expect("a location's file is open")
    }

    /// The vars of the view on screen, as its file defines them.
    fn own_vars(&self) -> toml::Table {
        self.open_file(&self.view.file)
            .views
            .iter()
            .find(|candidate| candidate.name == self.view.name)
            .map(|config| config.vars.clone())
            .unwrap_or_default()
    }

    /// Open another view of this file, with values worked out from the current
    /// item and this view's vars, and the cursor on the item `select` names.
    fn goto(&mut self, view: &str, with: &BTreeMap<String, String>, select: Option<&str>) {
        let file = self.view.file.clone();
        let Some(target) = self
            .open_file(&file)
            .views
            .iter()
            .find(|candidate| candidate.name == view)
        else {
            return self.report(view.into(), anyhow::anyhow!("there is no view `{view}`"));
        };
        // What this view was opened with carries over to the ones it declares.
        let carried = self.view.carried_args();
        let opened_with = |var: &str| self.view.args.iter().any(|(name, _)| name == var);
        let mut args: BTreeMap<String, String> = carried
            .iter()
            .filter(|(var, _)| opened_with(var) && target.vars.contains_key(var))
            .cloned()
            .collect();
        let (arguments, needs_item) = match goto_arguments(with, select) {
            Ok(compiled) => compiled,
            Err(error) => return self.report(view.into(), error),
        };
        let item = self.current_item().cloned();
        if item.is_none() && needs_item {
            return;
        }
        let own = self.own_vars();
        let current = self.view.current_args();
        let mut select = None;
        for (path, var, argument) in arguments {
            let value = match argument.evaluate_optional(item.as_ref(), &own, &current) {
                Ok(value) => value,
                Err(message) => {
                    return self.report(view.into(), anyhow::anyhow!("{path}: {message}"));
                }
            };
            // A cursor with nowhere to go is no reason to stay put.
            let Some(var) = var else {
                select = value;
                continue;
            };
            let message = match value {
                None => "gave no value (`null`)",
                Some(value) if value.contains('\0') => "holds a NUL, which can't be passed on",
                Some(value) => {
                    args.insert(var.clone(), value);
                    continue;
                }
            };
            return self.report(view.into(), anyhow::anyhow!("{path}: {message}"));
        }
        let target = Location {
            file,
            view: view.to_string(),
            args: args.into_iter().collect(),
        };
        // Going somewhere lists it afresh; going back shows what was left.
        self.visit(target, true, select);
    }

    /// Go somewhere new, so that `back` returns here. Somewhere already open
    /// is shown as it was left, unless it's to be listed afresh.
    fn visit(&mut self, target: Location, fresh: bool, select: Option<String>) {
        let here = self.view.location();
        // What's on screen: the view as opened, but with the filter it has now.
        let current = Location {
            args: self.view.carried_args(),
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
                .find(|(var, _)| Some(var.as_str()) == self.view.filter_var());
            if let Some((_, filter)) = asked {
                self.filter_textarea = filter_input(&self.theme, filter.clone());
                self.apply_filter();
            }
            return;
        }
        if fresh {
            self.other_views.retain(|view| view.location() != target);
        }
        self.back.push(here);
        if self.back.len() > MAX_HISTORY {
            self.back.remove(0);
        }
        self.forward.clear();
        self.show_location(&target);
        if let Some(id) = select {
            self.view.sought = Some(Sought { id, read: true });
        }
        self.prune();
    }

    fn go_back(&mut self) {
        if let Some(location) = self.back.pop() {
            self.forward.push(self.view.location());
            self.show_location(&location);
        }
    }

    fn go_forward(&mut self) {
        if let Some(location) = self.forward.pop() {
            self.back.push(self.view.location());
            self.show_location(&location);
        }
    }

    /// Let go of the views opened with values that history no longer leads to,
    /// which stops what they were running. A view still running an action is
    /// kept until it's done, so it can say how it went.
    fn prune(&mut self) {
        let (back, forward) = (&self.back, &self.forward);
        self.other_views.retain(|view| {
            view.args.is_empty()
                || !view.actions_running.is_empty()
                || back.iter().chain(forward).any(|at| *at == view.location())
        });
    }

    /// A view as it is when first opened, without its commands run.
    fn instantiate(&self, location: &Location) -> Option<View> {
        let config = self
            .open_files
            .iter()
            .find(|file| file.name == location.file)?
            .views
            .iter()
            .find(|view| view.name == location.view)?;
        let mut view = View::opened(
            config.clone(),
            self.view.wake.clone(),
            location.args.clone(),
        );
        view.file = location.file.clone();
        Some(view)
    }

    fn report(&mut self, name: String, error: anyhow::Error) {
        self.push_error(name, format!("{error:#}"));
        self.open_errors();
    }

    /// Put a view on screen, opening it if nothing has yet.
    fn show_location(&mut self, target: &Location) {
        // Nothing to do when it's already on screen.
        if self.view.location() == *target {
            return;
        }
        let other = match self
            .other_views
            .iter()
            .position(|view| view.location() == *target)
        {
            Some(other) => other,
            None => {
                let Some(view) = self.instantiate(target) else {
                    return;
                };
                self.other_views.push(view);
                self.other_views.len() - 1
            }
        };
        // A row the cursor has yet to go back to is still its place. One that
        // is read for stays with the view as it is.
        let sought = self.view.sought.take_if(|sought| !sought.read);
        self.view.place = Place {
            filter: self.filter_text().to_string(),
            search: self.search_query.clone(),
            search_direction: self.search_direction,
            cursor: self
                .view
                .items
                .get(self.selected)
                .filter(|_| self.selection_moved)
                .map(|item| item.id.clone())
                .or(sought.map(|sought| sought.id)),
        };
        // What was said of the view being left isn't about this one.
        self.notice = None;
        let next = self.other_views.remove(other);
        let current = std::mem::replace(&mut self.view, next);
        self.other_views.push(current);
        self.keymap = keymap_for_view(&self.config, &self.view);
        let reload = std::mem::take(&mut self.view.reload_on_return);

        let Place {
            filter,
            search,
            search_direction,
            cursor,
        } = std::mem::take(&mut self.view.place);
        // Where the list command filters, the var says what the filter is,
        // whether the view was here before or has just been opened with it.
        let filter = self.view.filter_value().map_or(filter, str::to_string);
        // Text that never applied stays behind, with its debounce.
        self.filtering = false;
        self.filter_typed_at = None;
        self.filter_textarea = filter_input(&self.theme, filter.clone());
        self.applied_filter = filter;
        self.search_query = search;
        self.search_direction = search_direction;
        self.searching = false;
        self.search_prompt = None;
        self.search_textarea = filter_input(&self.theme, String::new());
        self.selected = 0;
        self.selection_moved = false;
        if self.view.status_tx.is_none() {
            self.load_view();
            return;
        }
        self.recompute_cache();
        match cursor.as_deref().and_then(|id| self.view.index_of(id)) {
            Some(index) => {
                self.selected = index;
                self.selection_moved = true;
                self.clamp_selection();
            }
            None => {
                // A new list may yet come to it.
                if let Some(id) = cursor {
                    self.view.sought = Some(Sought { id, read: false });
                }
                self.jump_top();
                // One read for may have come while the view was away.
                self.apply_select();
            }
        }
        if reload {
            self.load_view();
        }
    }

    fn next_sort(&mut self) {
        if self.view.sorts.is_empty() {
            self.no_sorts();
            return;
        }
        let next = match self.view.active_sort {
            Some(active) => (active + 1) % self.view.sorts.len(),
            None => 0,
        };
        self.apply_sort(Some(next));
    }

    fn no_sorts(&mut self) {
        self.notice = Some(("This view has no sorts".into(), Instant::now()));
    }

    /// Clear the active sort, cancelling any score command it was running.
    fn unsort(&mut self) {
        if self.view.active_sort.is_none() {
            return;
        }
        self.apply_sort(None);
    }

    /// Put a sort in effect, or none. Choosing the sort already in effect does
    /// nothing, so its score command doesn't run again.
    fn apply_sort(&mut self, sort: Option<usize>) {
        if self.view.active_sort == sort {
            return;
        }
        // A sort that sets vars, or the one left behind, lists again.
        self.relist_with(|view| view.active_sort = sort);
        // Listing again has started the score command, if the sort has one.
        self.view.score_active_sort();
        self.recompute_cache();
        if self.selection_moved {
            self.clamp_selection();
        } else {
            self.jump_top();
        }
    }

    fn move_selection(&mut self, delta: isize) {
        let shown = self.rows.indices();
        let last = shown.len().saturating_sub(1);
        let row = match self.rows.position(self.selected) {
            Some(row) => row.saturating_add_signed(delta).min(last),
            None => 0,
        };
        self.selected = shown.get(row).copied().unwrap_or(0);
        self.selection_moved = true;
    }

    /// The items matching the current filter, best matches first and otherwise
    /// in the view's sort order.
    pub fn filtered_indices(&self) -> &[usize] {
        self.rows.indices()
    }

    /// The widest each column's content has been, counting these widths.
    pub(crate) fn widest_content(&self, now: Vec<usize>) -> Vec<usize> {
        let mut seen = self.auto_widths.borrow_mut();
        if seen.0 != self.view.name {
            *seen = (self.view.name.clone(), Vec::new());
        }
        seen.1.resize(now.len(), 0);
        for (seen, now) in seen.1.iter_mut().zip(now) {
            *seen = (*seen).max(now);
        }
        seen.1.clone()
    }

    /// Work out from scratch which rows to show, for a new filter, sort, or list.
    pub(crate) fn recompute_cache(&mut self) {
        self.rows.clear();
        // The rows are about to change, so what was widest may not be.
        self.auto_widths.get_mut().1.clear();
        let all: Vec<usize> = (0..self.view.items.len()).collect();
        self.place_rows(&all);
    }

    /// Put these items, which are new or have changed, where they belong among
    /// the rows shown, if the filter leaves them there.
    fn place_rows(&mut self, items: &[usize]) {
        let view = &self.view;
        // Where the list command filters, every row it listed matches.
        let filter = Some(self.applied_filter.as_str())
            .filter(|filter| !filter.is_empty() && view.filter_var().is_none())
            .map(|filter| {
                Atom::new(
                    filter,
                    CaseMatching::Ignore,
                    Normalization::Smart,
                    AtomKind::Fuzzy,
                    false, // multi-word
                )
            });
        let (matcher, buffer) = (&mut self.fuzzy_matcher, &mut self.fuzzy_buf);
        let score = |index: usize| match &filter {
            Some(filter) => view.match_score(&view.items[index], filter, matcher, buffer),
            // All the same, so the view's sort decides the whole order.
            None => Some(0),
        };
        let stayed = self.rows.place(
            items,
            score,
            |index| view.sort_key(index),
            |a, b| view.compare(a, b),
        );
        if !stayed {
            self.auto_widths.get_mut().1.clear();
        }
    }

    fn clamp_selection(&mut self) {
        if !self.rows.contains(self.selected) {
            self.selected = self.rows.indices().first().copied().unwrap_or(0);
        }
    }

    fn jump_top(&mut self) {
        self.selection_moved = false;
        if let Some(&first) = self.rows.indices().first() {
            self.selected = first;
        }
    }

    /// Put the cursor on the last row loaded. Going there asks for more, so a
    /// list that was stopped goes on being read, and rows that are partial or
    /// outdated with no command to go on from, as after a dropped new list, are
    /// listed again.
    fn jump_bottom(&mut self) {
        self.view.stopped = false;
        if let Some(&last) = self.rows.indices().last() {
            self.selected = last;
            self.selection_moved = true;
        }
        if self.rows_unsure().is_some() && !self.view.listing && !self.view.list_failed {
            self.load_view();
        }
    }

    /// Whether to leave now. Leaving drops actions that haven't started, so the
    /// first attempt only says so.
    fn may_leave(&mut self) -> bool {
        if self.queued_actions.load(Ordering::Relaxed) == 0 || self.leave_pending() {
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
        let script = format!(
            "ITEM={}\nITEM_NAME={}\n{}\n",
            shell_quote(item_id),
            shell_quote(display_name),
            command,
        );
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
        for message in self.reports.take() {
            let name = self.view.name.clone();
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
        if let Some(scroll) = &self.error_log {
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

/// A compiled `with` or `select` value of a `view` action: its path, the var it
/// sets, if it's a `with` value, and the expression.
type GotoArgument<'a> = (String, Option<&'a String>, Argument);

/// The `with` and `select` values of a `view` action, compiled. The flag says
/// whether any reads the current item, so that the action can't go anywhere
/// without one.
fn goto_arguments<'a>(
    with: &'a BTreeMap<String, String>,
    select: Option<&str>,
) -> Result<(Vec<GotoArgument<'a>>, bool)> {
    let mut arguments = Vec::new();
    for (var, source) in with {
        let path = format!("with.{var}");
        let argument = Argument::compile(source, &path)?;
        arguments.push((path, Some(var), argument));
    }
    if let Some(select) = select {
        let argument = Argument::compile(select, "select")?;
        arguments.push(("select".to_string(), None, argument));
    }
    let needs_item = arguments
        .iter()
        .any(|(_, _, argument)| argument.needs_item());
    Ok((arguments, needs_item))
}

/// Join what several items of one action make stale: the rows of the same view,
/// or all of it.
fn merge(so_far: Option<Invalidation>, more: Option<Invalidation>) -> Option<Invalidation> {
    match (so_far, more) {
        (None, other) | (other, None) => other,
        (Some(mut first), Some(second)) => {
            first.items = match (first.items, second.items) {
                (Some(mut ids), Some(more)) => {
                    for id in more {
                        if !ids.contains(&id) {
                            ids.push(id);
                        }
                    }
                    Some(ids)
                }
                _ => None,
            };
            Some(first)
        }
    }
}

/// Sleep for this long, or for ever if there's nothing to wake for.
async fn sleep_for(wait: Option<Duration>) {
    match wait {
        Some(wait) => tokio::time::sleep(wait).await,
        None => std::future::pending().await,
    }
}

/// Start the view's details command for each of these items. Returns the items
/// whose command could not be built.
fn spawn_details(view: &mut View, indices: Vec<usize>) -> Vec<(String, String)> {
    let mut errors = Vec::new();
    let (Some(template), Some(tx)) = (view.details.clone(), view.status_tx.clone()) else {
        return errors;
    };
    let env = view.env();
    let mut targets = Vec::new();
    for index in indices {
        let Some(item) = view.items.get_mut(index) else {
            continue;
        };
        match interpolate_command(&template, item) {
            Ok(command) => {
                view.stale.remove(&item.id);
                view.details_running.insert(item.id.clone());
                targets.push(workers::DetailsTarget {
                    env: env.clone(),
                    item_id: item.id.clone(),
                    command,
                    cwd: item_path(item),
                });
            }
            Err(error) => {
                view.stale.remove(&item.id);
                errors.push((item.display_name().to_string(), error.to_string()));
                view.operation_failed();
            }
        }
    }
    if !targets.is_empty() {
        view.operation_started();
    }
    workers::spawn_details_workers(targets, tx, workers::DETAILS_CONCURRENCY);
    errors
}

/// Drop one running command for an item. Returns whether others remain.
fn finish(running: &mut HashMap<String, usize>, id: &str) -> bool {
    let Some(count) = running.get_mut(id) else {
        return false;
    };
    *count -= 1;
    if *count == 0 {
        running.remove(id);
        return false;
    }
    true
}

fn item_path(item: &Item) -> Option<PathBuf> {
    item.text("path").map(PathBuf::from)
}

/// The global keys and the view's own keys, both able to name the view's
/// actions. Refresh stays refresh and reload stays reload, even without details.
fn keymaps_for_view(config: &Config, view: &View) -> (HashMap<Key, Action>, HashMap<Key, Action>) {
    (
        keymap::build_keymap(&config.keybindings, &view.actions),
        keymap::build_keymap(&view.keybindings, &view.actions),
    )
}

impl OpenFile {
    fn new(name: &str, views: Vec<ViewConfig>, label: String, origin: ViewOrigin) -> Self {
        Self {
            name: name.into(),
            label,
            origin,
            views,
        }
    }

    /// The view that opens normally, skipping hidden ones.
    fn first_visible(&self) -> Option<&ViewConfig> {
        self.views.iter().find(|view| !view.hidden)
    }
}

/// The filter's input, ready to type at the end of `text`.
fn filter_input(theme: &Theme, text: String) -> ratatui_textarea::TextArea<'static> {
    let mut input = ratatui_textarea::TextArea::new(vec![text]);
    input.set_style(theme.style("status"));
    input.move_cursor(ratatui_textarea::CursorMove::End);
    input
}

/// The keys in effect for a view: its own take precedence over global ones.
fn keymap_for_view(config: &Config, view: &View) -> HashMap<Key, Action> {
    let (mut keys, own) = keymaps_for_view(config, view);
    keys.extend(own);
    keys
}

fn item_target(item: &Item) -> &str {
    item.text("path").unwrap_or(&item.id)
}

fn interpolate_command(command: &str, item: &Item) -> Result<String> {
    let mut expanded = String::new();
    let mut remaining = command;
    while let Some(open) = remaining.find("{{") {
        let (prefix, rest) = remaining.split_at(open);
        expanded.push_str(prefix);
        let placeholder = &rest[2..];
        let Some(close) = placeholder.find("}}") else {
            anyhow::bail!("unclosed item field placeholder");
        };
        let field = placeholder[..close].trim();
        if field.is_empty() {
            anyhow::bail!("item field placeholder cannot be empty");
        }
        let value = if field == "id" && item.field(field).is_none() {
            item.id.clone()
        } else {
            template_value(field, item.field(field))?
        };
        expanded.push_str(&shell_quote(&value));
        remaining = &placeholder[close + 2..];
    }
    if remaining.contains("}}") {
        anyhow::bail!("unmatched closing item field placeholder");
    }
    expanded.push_str(remaining);
    Ok(expanded)
}

fn template_value(field: &str, value: Option<&FieldValue>) -> Result<String> {
    match value {
        None => anyhow::bail!("item has no field `{field}`"),
        Some(FieldValue::Empty) => Ok(String::new()),
        Some(FieldValue::Value(serde_json::Value::String(value))) => Ok(value.clone()),
        Some(FieldValue::Value(serde_json::Value::Number(value))) => Ok(value.to_string()),
        Some(FieldValue::Value(serde_json::Value::Bool(value))) => Ok(value.to_string()),
        Some(FieldValue::Value(serde_json::Value::Null)) => Ok(String::new()),
        Some(FieldValue::Value(
            value @ (serde_json::Value::Array(_) | serde_json::Value::Object(_)),
        )) => Ok(value.to_string()),
    }
}

fn shell_command(
    command: &str,
    item_id: &str,
    item_name: &str,
    cwd: Option<&Path>,
) -> std::process::Command {
    let mut process = std::process::Command::new("/bin/sh");
    process
        .arg("-c")
        .arg(command)
        .env("ITEM", item_id)
        .env("ITEM_NAME", item_name);
    if let Some(cwd) = cwd {
        process.current_dir(cwd);
    }
    process
}

/// The terminal Portal draws on, which shows each frame at once.
type AppTerminal = Terminal<CrosstermBackend<SyncWriter<std::io::Stdout>>>;

/// Start the TUI, asking the terminal to report keys such as Shift+Enter
/// distinctly if it can.
fn open_terminal(enhanced: bool) -> AppTerminal {
    // Raw mode, the alternate screen, and restoring both if Portal panics.
    drop(ratatui::init());
    let terminal = Terminal::new(CrosstermBackend::new(SyncWriter::new(std::io::stdout())))
        .expect("Failed to initialize terminal");
    if enhanced {
        let flags = KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES;
        let _ = crossterm::execute!(std::io::stdout(), PushKeyboardEnhancementFlags(flags));
    }
    terminal
}

fn close_terminal(enhanced: bool) {
    if enhanced {
        let _ = crossterm::execute!(std::io::stdout(), PopKeyboardEnhancementFlags);
    }
    ratatui::restore();
}

/// Keep what commands printed on screen until `Enter` or `Ctrl+C`. This reads
/// the terminal itself, since crossterm reads one that has gone away forever.
fn wait_to_go_back() -> io::Result<()> {
    let mut terminal = File::open("/dev/tty")?;
    enable_raw_mode()?;
    let waited = (|| {
        // What was typed while the commands ran is no answer.
        tcflush(&terminal, QueueSelector::IFlush)?;
        let mut out = io::stdout();
        // A blank line first, or just the end of a line the command left open.
        write!(out, "\r\nPress Enter to go back to Portal")?;
        out.flush()?;
        read_until_answered(&mut terminal);
        // So that what runs next starts on a line of its own.
        write!(out, "\r\n")
    })();
    disable_raw_mode().and(waited)
}

/// Read keys until `Enter` or `Ctrl+C`, which in raw mode is only a key, or
/// until there is no more to read.
fn read_until_answered(input: &mut impl Read) {
    let mut key = [0];
    while input.read_exact(&mut key).is_ok() && !matches!(key[0], b'\r' | b'\n' | 3) {}
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(test)]
mod perf;

#[cfg(test)]
mod tests;
