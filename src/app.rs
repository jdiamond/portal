/// Top-level App struct and event loop.
///
/// Orchestrates: discovery → status → render → input.
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind};
use ratatui::{DefaultTerminal, Frame};

use crate::config::{Config, DefaultSort, DefaultView};
use crate::discovery::{self, RepoEntry};
use crate::git::StatusUpdate;
use crate::keymap::{self, Action, ShellMode};
use crate::ui;
use crate::ui::tree::FlatNode;
use crate::view_state::{TreeState, ViewState};
use crate::workers;
use crate::zoxide;

use nucleo_matcher::Matcher as FuzzyMatcher;
use nucleo_matcher::pattern::{Atom, AtomKind, CaseMatching, Normalization};

/// How the list view is sorted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortMode {
    /// Alphabetical by full path (default).
    Alphabetical,
    /// By zoxide frecency score descending, unscored at bottom.
    Frecency,
}

impl SortMode {
    fn toggle(self) -> Self {
        match self {
            SortMode::Alphabetical => SortMode::Frecency,
            SortMode::Frecency => SortMode::Alphabetical,
        }
    }
}

/// Format a `SystemTime` as a human-readable relative string.
pub fn format_relative(time: SystemTime) -> String {
    let elapsed = match SystemTime::now().duration_since(time) {
        Ok(d) => d,
        Err(_) => return "now".into(),
    };
    format_duration(elapsed)
}

/// Format a `Duration` into a relative time label ("now", "5s ago", etc.).
fn format_duration(d: Duration) -> String {
    let secs = d.as_secs();
    match secs {
        0..=5 => "now".into(),
        6..=59 => format!("{}s ago", secs),
        60..=3599 => format!("{}m ago", secs / 60),
        3600..=86399 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86400),
    }
}

/// A command to spawn in a repo directory, suspending the TUI.
struct PendingSpawn {
    cwd: PathBuf,
    command: String,
    mode: ShellMode,
}

// ── App ───────────────────────────────────────────────────────────────

pub struct App {
    pub config: Config,
    pub repos: Vec<RepoEntry>,
    pub(crate) view: ViewState,
    pub filter_textarea: ratatui_textarea::TextArea<'static>,
    pub handoff_file: Option<PathBuf>,
    pub running: bool,
    pub filtering: bool,
    status_tx: Option<tokio::sync::mpsc::UnboundedSender<StatusUpdate>>,
    pub status_rx: Option<tokio::sync::mpsc::UnboundedReceiver<StatusUpdate>>,
    pub show_help: bool,
    pub show_errors: bool,
    /// Indices of repos currently being operated on (fetch, pull, refresh).
    pub in_flight: HashSet<usize>,
    /// True while initial filesystem discovery is running.
    pub discovering: bool,
    /// Running count of repos found during discovery.
    pub discovery_count: usize,
    /// Ring buffer of recent errors: (repo_name, message).
    pub errors: VecDeque<(String, String)>,
    /// Timestamp when the last batch of operations finished, for footer linger.
    operations_done_at: Option<SystemTime>,
    pending_spawn: Option<PendingSpawn>,
    keymap: HashMap<KeyCode, Action>,
    /// Whether to strip base prefixes from display names.
    pub(crate) strip_prefix: bool,
    /// Home-relative base prefixes extracted from include patterns.
    pub(crate) base_prefixes: Vec<String>,
    /// Current list sort mode (alphabetical or zoxide frecency).
    pub sort_mode: SortMode,
    /// Zoxide frecency scores, populated once at startup.
    zoxide_scores: HashMap<PathBuf, f64>,
    /// Fuzzy matching engine (from nucleo-matcher).
    fuzzy_matcher: FuzzyMatcher,
    /// Scratch buffer for UTF-32 encoding of matched strings.
    fuzzy_buf: Vec<char>,
    /// Cached filtered indices, sorted by fuzzy score (descending).
    filtered_cache: Vec<usize>,
    /// Cached frecency-sorted filtered indices.
    frecency_cache: Vec<usize>,
}

impl App {
    pub fn new(
        config: Config,
        handoff_file: Option<PathBuf>,
        initial_filter: Option<String>,
    ) -> Self {
        let keymap = keymap::build_keymap(&config.keybindings, &config.commands);
        let view = match config.settings.default_view {
            DefaultView::List => ViewState::List { selected: 0 },
            DefaultView::Tree => ViewState::Tree(TreeState::new()),
        };
        let sort_mode = match config.settings.default_sort {
            DefaultSort::Alphabetical => SortMode::Alphabetical,
            DefaultSort::Frecency => SortMode::Frecency,
        };
        let mut filter_textarea =
            ratatui_textarea::TextArea::new(vec![initial_filter.unwrap_or_default()]);
        filter_textarea.set_style(crate::ui::theme::footer_style());
        let strip_prefix = config.dirs.strip_prefix;
        let base_prefixes = discovery::base_prefixes(&config.dirs);
        Self {
            config,
            repos: Vec::new(),
            view,
            filter_textarea,
            handoff_file,
            running: true,
            status_tx: None,
            status_rx: None,
            show_help: false,
            show_errors: false,
            filtering: false,
            in_flight: HashSet::new(),
            discovering: false,
            discovery_count: 0,
            errors: VecDeque::new(),
            operations_done_at: None,
            pending_spawn: None,
            keymap,
            strip_prefix,
            base_prefixes,
            sort_mode,
            zoxide_scores: HashMap::new(),
            fuzzy_matcher: FuzzyMatcher::new(nucleo_matcher::Config::DEFAULT.match_paths()),
            fuzzy_buf: Vec::new(),
            filtered_cache: Vec::new(),
            frecency_cache: Vec::new(),
        }
    }

    pub fn is_tree_view(&self) -> bool {
        matches!(self.view, ViewState::Tree(_))
    }

    /// The current filter text.
    pub fn filter_text(&self) -> &str {
        self.filter_textarea.lines()[0].as_str()
    }

    /// The selected list index (only valid in list view).
    pub fn list_selected(&self) -> usize {
        match &self.view {
            ViewState::List { selected } => *selected,
            ViewState::Tree(_) => 0,
        }
    }

    /// The flattened tree nodes (only valid in tree view).
    pub(crate) fn tree_flat(&self) -> &[FlatNode] {
        match &self.view {
            ViewState::Tree(state) => state.flat_nodes(),
            ViewState::List { .. } => &[],
        }
    }

    /// The selected tree row index (only valid in tree view).
    pub(crate) fn tree_selected_idx(&self) -> usize {
        match &self.view {
            ViewState::Tree(state) => state.selected_idx(),
            ViewState::List { .. } => 0,
        }
    }

    /// Run the main event loop. On a single match with the initial filter,
    /// executes the Enter action directly without starting the TUI.
    pub async fn run(&mut self) -> Result<()> {
        self.start_discovery().await?;

        // Fast path: exactly one repo matches the initial filter, and Enter is
        // bound to a shell action. Execute it without ever initializing the TUI.
        if self.filtered_indices().len() == 1
            && let Some(action) = self.keymap.get(&KeyCode::Enter).cloned()
            && let Action::Shell {
                command,
                mode,
                help: _,
            } = action
            && let Some(idx) = self.filtered_indices().first().copied()
            && let Some(repo) = self.repos.get(idx)
        {
            let cwd = repo.destination.work_dir();
            match mode {
                ShellMode::Handoff => {
                    let display_name = repo.display_name.clone();
                    if let Some(path) = cwd {
                        self.handoff(&path, &display_name, &command);
                    }
                }
                ShellMode::Foreground => {
                    let mut cmd = std::process::Command::new(&command);
                    if let Some(path) = &cwd {
                        cmd.current_dir(path);
                    }
                    cmd.status().ok();
                }
                ShellMode::Background => {
                    let mut cmd = std::process::Command::new(&command);
                    if let Some(path) = &cwd {
                        cmd.current_dir(path);
                    }
                    cmd.spawn().ok();
                }
            }
            return Ok(());
        }

        let mut terminal = ratatui::init();
        let result = self.run_event_loop(&mut terminal).await;
        ratatui::restore();
        result
    }

    async fn run_event_loop(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        while self.running {
            terminal.draw(|frame| self.draw(frame))?;
            self.drain_status();

            // Suspend TUI to spawn an external command, then resume.
            if let Some(spawn) = self.pending_spawn.take() {
                match spawn.mode {
                    ShellMode::Foreground => {
                        ratatui::restore();
                        match std::process::Command::new(&spawn.command)
                            .current_dir(&spawn.cwd)
                            .status()
                        {
                            Ok(status) if !status.success() => {
                                self.push_error(
                                    spawn.command.clone(),
                                    format!("exited with {}", status),
                                );
                            }
                            Err(e) => {
                                self.push_error(spawn.command.clone(), e.to_string());
                            }
                            _ => {}
                        }
                        *terminal = ratatui::init();
                        while event::poll(Duration::from_millis(0)).unwrap_or(false) {
                            let _ = event::read();
                        }
                    }
                    ShellMode::Background => {
                        if let Err(e) = std::process::Command::new(&spawn.command)
                            .current_dir(&spawn.cwd)
                            .spawn()
                        {
                            self.push_error(spawn.command.clone(), e.to_string());
                        }
                    }
                    ShellMode::Handoff => {
                        // Handoff is handled inline in handle_key, not via PendingSpawn.
                    }
                }
                continue;
            }

            // Non-blocking poll: 10ms cap so status drains frequently.
            if event::poll(Duration::from_millis(10))?
                && let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
            {
                self.handle_key(key);
            }
        }

        Ok(())
    }

    /// Discover repos and kick off background git status workers.
    async fn start_discovery(&mut self) -> Result<()> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        self.status_tx = Some(tx.clone());
        self.status_rx = Some(rx);

        self.zoxide_scores = zoxide::query_scores();

        self.discovering = true;
        self.repos = discovery::discover(&self.config, Some(&tx)).unwrap_or_default();
        self.discovering = false;
        self.drain_status();

        // Snap selection to the top of the current view/sort order.
        self.recompute_cache();
        self.jump_top();

        if self.repos.is_empty() {
            return Ok(());
        }

        let targets: Vec<(usize, PathBuf)> = self
            .repos
            .iter()
            .enumerate()
            .filter(|(_, r)| r.destination.supports_git())
            .filter_map(|(i, r)| r.destination.work_dir().map(|p| (i, p)))
            .collect();

        workers::spawn_status_workers(targets, tx, workers::WORKER_CONCURRENCY);

        Ok(())
    }

    fn spawn_fetch(&self, all: bool) {
        let Some(tx) = self.status_tx.clone() else {
            return;
        };
        let targets = self.build_targets(all);
        if !targets.is_empty() {
            workers::spawn_fetch_workers(targets, tx, workers::FETCH_CONCURRENCY);
        }
    }

    fn spawn_pull(&self, all: bool) {
        let Some(tx) = self.status_tx.clone() else {
            return;
        };
        let targets = self.build_targets(all);
        if !targets.is_empty() {
            workers::spawn_pull_workers(targets, tx, workers::FETCH_CONCURRENCY);
        }
    }

    fn spawn_refresh(&self, all: bool) {
        let Some(tx) = self.status_tx.clone() else {
            return;
        };
        let targets = self.build_targets(all);
        if !targets.is_empty() {
            workers::spawn_status_workers(targets, tx, workers::WORKER_CONCURRENCY);
        }
    }

    /// Drain all pending status updates from the channel without blocking.
    fn drain_status(&mut self) {
        let Some(rx) = self.status_rx.as_mut() else {
            return;
        };

        while let Ok(update) = rx.try_recv() {
            match update {
                StatusUpdate::Local {
                    index,
                    branch,
                    dirty,
                    stash_count,
                } => {
                    if let Some(repo) = self.repos.get_mut(index) {
                        repo.branch = Some(branch);
                        repo.dirty = dirty;
                        repo.stash_count = (stash_count > 0).then_some(stash_count);
                    }
                }
                StatusUpdate::Remote {
                    index,
                    ahead_behind,
                } => {
                    if let Some(repo) = self.repos.get_mut(index) {
                        repo.ahead_behind = Some(ahead_behind);
                    }
                }
                StatusUpdate::FetchComplete { index } => {
                    if let Some(repo) = self.repos.get_mut(index) {
                        repo.last_fetch = Some(SystemTime::now());
                    }
                }
                StatusUpdate::OperationStarted { index } => {
                    self.in_flight.insert(index);
                    self.operations_done_at = None;
                }
                StatusUpdate::OperationFinished { index } => {
                    self.in_flight.remove(&index);
                    if self.in_flight.is_empty() {
                        self.operations_done_at = Some(SystemTime::now());
                    }
                }
                StatusUpdate::OperationError { index, message } => {
                    let name = self
                        .repos
                        .get(index)
                        .map(|r| r.display_name.clone())
                        .unwrap_or_else(|| format!("repo #{}", index));
                    self.errors.push_back((name, message));
                    if self.errors.len() > 100 {
                        self.errors.pop_front();
                    }
                }
                StatusUpdate::DiscoveryProgress { found } => {
                    self.discovery_count = found;
                }
                StatusUpdate::DiscoveryError { path, message } => {
                    self.errors.push_back((path, message));
                    if self.errors.len() > 100 {
                        self.errors.pop_front();
                    }
                }
            }
        }
    }

    fn draw(&self, frame: &mut Frame) {
        let area = frame.area();

        let chunks = ratatui::layout::Layout::vertical([
            ratatui::layout::Constraint::Min(0),
            ratatui::layout::Constraint::Length(1),
        ])
        .split(area);
        let (main_area, status_area) = (chunks[0], chunks[1]);

        match &self.view {
            ViewState::List { .. } => ui::list::draw(frame, main_area, self),
            ViewState::Tree(_) => ui::tree::draw(frame, main_area, self),
        }

        let dynamic_text = if self.filtering {
            None
        } else {
            self.footer_text()
        };
        ui::render_status_bar(frame, status_area, self, dynamic_text.as_deref());

        if self.show_help {
            ui::popup::help(frame, area, &self.keymap);
        }
        if self.show_errors && !self.errors.is_empty() {
            ui::popup::errors(frame, area, &self.errors);
        }
    }

    fn footer_text(&self) -> Option<String> {
        let mut parts = Vec::new();

        if self.discovering {
            let spinner = self.spinner_char();
            parts.push(format!(
                "{} Discovering repos... ({} found)",
                spinner, self.discovery_count
            ));
        } else if !self.in_flight.is_empty() {
            let spinner = self.spinner_char();
            parts.push(format!(
                "{} {} operation(s) in progress...",
                spinner,
                self.in_flight.len()
            ));
        } else if let Some(done_at) = self.operations_done_at {
            let elapsed = SystemTime::now()
                .duration_since(done_at)
                .unwrap_or_default();
            if elapsed < Duration::from_millis(1500) {
                parts.push("✓ Done".into());
            }
        }

        if !self.errors.is_empty() {
            let last = self.errors.back().unwrap();
            let msg = if last.1.len() > 40 {
                format!("{}…", &last.1[..39])
            } else {
                last.1.clone()
            };
            parts.push(format!(
                "⚠ {}: {} ({} total)",
                last.0,
                msg,
                self.errors.len()
            ));
        }

        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" │ "))
        }
    }

    fn spinner_char(&self) -> char {
        const SPINNER: &[char] = &['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
        let dur = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        SPINNER[(dur.as_millis() / 120) as usize % SPINNER.len()]
    }

    fn after_filter_change(&mut self) {
        self.recompute_cache();
        if self.is_tree_view() {
            self.rebuild_tree();
        } else {
            self.jump_top();
        }
    }

    fn handle_key(&mut self, key: KeyEvent) {
        if self.show_help {
            self.show_help = false;
            return;
        }
        if self.show_errors {
            self.show_errors = false;
            return;
        }

        if self.filtering {
            match key.code {
                KeyCode::Esc => {
                    self.filter_textarea = ratatui_textarea::TextArea::default();
                    self.filtering = false;
                    self.after_filter_change();
                    return;
                }
                KeyCode::Enter => {
                    self.filtering = false;
                    self.after_filter_change();
                    return;
                }
                _ => {
                    self.filter_textarea.input(key);
                    self.after_filter_change();
                    return;
                }
            }
        }

        let action = self.keymap.get(&key.code).cloned();
        match action {
            Some(Action::Quit) => {
                if !self.filter_text().is_empty() {
                    self.filter_textarea = ratatui_textarea::TextArea::default();
                    self.after_filter_change();
                } else {
                    self.running = false;
                }
            }
            Some(Action::NavigateDown) => self.move_selection(1),
            Some(Action::NavigateUp) => self.move_selection(-1),
            Some(Action::JumpTop) => self.jump_top(),
            Some(Action::JumpBottom) => self.jump_bottom(),

            Some(Action::Help) => self.show_help = true,
            Some(Action::ShowErrors) => {
                if !self.errors.is_empty() {
                    self.show_errors = true;
                }
            }
            Some(Action::TreeExpand) => {
                if let ViewState::Tree(state) = &mut self.view {
                    state.expand();
                }
            }
            Some(Action::TreeCollapse) => {
                if let ViewState::Tree(state) = &mut self.view {
                    state.collapse();
                }
            }
            Some(Action::Filter) => {
                self.filtering = true;
                self.after_filter_change();
            }
            Some(Action::ToggleView) => self.toggle_view(),
            Some(Action::TogglePrefix) => self.toggle_prefix(),
            Some(Action::ToggleSort) => self.toggle_sort(),
            Some(Action::FetchSelected) => self.spawn_fetch(false),
            Some(Action::FetchAll) => self.spawn_fetch(true),
            Some(Action::PullSelected) => self.spawn_pull(false),
            Some(Action::PullAll) => self.spawn_pull(true),
            Some(Action::RefreshSelected) => self.spawn_refresh(false),
            Some(Action::RefreshAll) => self.spawn_refresh(true),
            Some(Action::Shell {
                command,
                mode,
                help: _,
            }) => {
                if let Some(idx) = self.current_repo_index()
                    && let Some(repo) = self.repos.get(idx)
                    && let Some(cwd) = repo.destination.work_dir()
                {
                    if mode == ShellMode::Handoff {
                        let display_name = repo.display_name.clone();
                        self.handoff(&cwd, &display_name, &command);
                    } else {
                        self.pending_spawn = Some(PendingSpawn { cwd, command, mode });
                    }
                }
            }
            None => {}
        }
    }

    fn toggle_view(&mut self) {
        if matches!(self.view, ViewState::List { .. }) {
            let list_selected = self.list_selected();
            let indices = self.filtered_indices();
            let mut tree = TreeState::new();
            let stripped;
            let pairs: Vec<(usize, &str)> = if self.strip_prefix {
                stripped = indices
                    .iter()
                    .map(|&i| {
                        discovery::strip_display_prefix(
                            &self.repos[i].display_name,
                            &self.base_prefixes,
                        )
                    })
                    .collect::<Vec<_>>();
                indices
                    .iter()
                    .copied()
                    .zip(stripped.iter().map(|s| s.as_str()))
                    .collect()
            } else {
                indices
                    .iter()
                    .map(|&i| (i, self.repos[i].display_name.as_str()))
                    .collect()
            };
            tree.rebuild(&pairs);
            tree.sync_from_list_selected(list_selected);
            self.view = ViewState::Tree(tree);
        } else {
            let repo_idx = match &self.view {
                ViewState::Tree(state) => state.selected_repo_index(),
                _ => None,
            };
            self.view = ViewState::List {
                selected: repo_idx.unwrap_or(0),
            };
            self.clamp_selection();
        }
    }

    fn toggle_prefix(&mut self) {
        self.strip_prefix = !self.strip_prefix;
        if self.is_tree_view() {
            self.rebuild_tree();
        }
    }

    fn toggle_sort(&mut self) {
        self.sort_mode = self.sort_mode.toggle();
        // If in tree view, switch to list view so the sort is visible.
        if self.is_tree_view() {
            let repo_idx = match &self.view {
                ViewState::Tree(state) => state.selected_repo_index(),
                _ => None,
            };
            self.view = ViewState::List {
                selected: repo_idx.unwrap_or(0),
            };
        }
        self.clamp_selection();
    }

    fn move_selection(&mut self, delta: isize) {
        if let ViewState::Tree(state) = &mut self.view {
            state.move_selection(delta);
            return;
        }
        let current = self.list_selected();
        let indices = self.current_indices();
        let new_selected = if indices.is_empty() {
            0
        } else {
            let pos = indices.iter().position(|&i| i == current);
            let new_pos = match pos {
                Some(p) => (p as isize + delta).clamp(0, indices.len() as isize - 1) as usize,
                None => 0,
            };
            indices[new_pos]
        };
        if let ViewState::List { selected } = &mut self.view {
            *selected = new_selected;
        }
    }

    /// Returns indices of repos matching the current filter, sorted by fuzzy score
    /// (descending). When the filter is empty, returns all repos in order.
    pub fn filtered_indices(&self) -> &[usize] {
        &self.filtered_cache
    }

    /// Like `filtered_indices`, but sorted by zoxide frecency (descending).
    /// Repos not in the zoxide database sort to the bottom, alphabetically.
    pub fn frecency_indices(&self) -> &[usize] {
        &self.frecency_cache
    }

    /// Recompute both filtered and frecency caches from the current filter.
    fn recompute_cache(&mut self) {
        // Collect (index, fuzzy_score) for all repos. When the filter is
        // empty every repo gets a score of zero, so frecency ranking takes
        // over; when searching, zoxide acts as a tiebreaker within equal
        // fuzzy scores.
        let mut scored: Vec<(usize, u16)>;

        let filter = self.filter_text();
        if filter.is_empty() {
            scored = (0..self.repos.len()).map(|i| (i, 0)).collect();
        } else {
            let atom = Atom::new(
                filter,
                CaseMatching::Ignore,
                Normalization::Smart,
                AtomKind::Fuzzy,
                false, // multi-word
            );
            scored = Vec::with_capacity(self.repos.len());
            for (i, repo) in self.repos.iter().enumerate() {
                if let Some(score) = atom.score(
                    nucleo_matcher::Utf32Str::new(&repo.display_name, &mut self.fuzzy_buf),
                    &mut self.fuzzy_matcher,
                ) {
                    scored.push((i, score));
                }
            }
        }

        // Filtered (alphabetical mode): sort by fuzzy score descending.
        scored.sort_by_key(|b| std::cmp::Reverse(b.1));
        self.filtered_cache = scored.iter().map(|(i, _)| *i).collect();

        // Frecency: sort by (fuzzy score desc, then zoxide desc).
        scored.sort_by(|a, b| {
            b.1.cmp(&a.1).then_with(|| {
                let path_a = self.repos[a.0].destination.work_dir();
                let path_b = self.repos[b.0].destination.work_dir();
                let score_a = path_a.as_ref().and_then(|p| self.zoxide_scores.get(p));
                let score_b = path_b.as_ref().and_then(|p| self.zoxide_scores.get(p));
                match (score_a, score_b) {
                    (Some(sa), Some(sb)) => sb
                        .partial_cmp(sa)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| path_a.cmp(&path_b)),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => path_a.cmp(&path_b),
                }
            })
        });
        self.frecency_cache = scored.into_iter().map(|(i, _)| i).collect();
    }

    /// Visible repo indices for the current view and sort mode.
    fn current_indices(&self) -> Vec<usize> {
        match &self.view {
            ViewState::List { .. } if self.sort_mode == SortMode::Frecency => {
                self.frecency_indices().to_vec()
            }
            ViewState::List { .. } => self.filtered_indices().to_vec(),
            ViewState::Tree(state) => state.visible_repo_indices(),
        }
    }

    fn clamp_selection(&mut self) {
        if let ViewState::Tree(state) = &mut self.view {
            state.clamp();
            return;
        }
        let current = self.list_selected();
        let indices = self.current_indices();
        let new_selected = if indices.is_empty() {
            0
        } else if !indices.contains(&current) {
            indices[0]
        } else {
            current
        };
        if let ViewState::List { selected } = &mut self.view {
            *selected = new_selected;
        }
    }

    fn jump_top(&mut self) {
        if let ViewState::Tree(state) = &mut self.view {
            state.jump_top();
            return;
        }
        let indices = self.current_indices();
        if let Some(&first) = indices.first()
            && let ViewState::List { selected } = &mut self.view
        {
            *selected = first;
        }
    }

    fn jump_bottom(&mut self) {
        if let ViewState::Tree(state) = &mut self.view {
            state.jump_bottom();
            return;
        }
        let indices = self.current_indices();
        if let Some(&last) = indices.last()
            && let ViewState::List { selected } = &mut self.view
        {
            *selected = last;
        }
    }

    fn handoff(&mut self, full_path: &Path, display_name: &str, command: &str) {
        if let Some(ref handoff_file) = self.handoff_file {
            let script = format!(
                "REPO='{}'\nREPO_NAME='{}'\n{}\n",
                full_path.display(),
                display_name,
                command,
            );
            let _ = std::fs::write(handoff_file, script);
        }
        self.running = false;
    }

    // ── View-aware repo lookup ───────────────────────────────────

    fn current_repo_index(&self) -> Option<usize> {
        match &self.view {
            ViewState::List { selected } => self.repos.get(*selected).map(|_| *selected),
            ViewState::Tree(state) => state.selected_repo_index(),
        }
    }

    fn visible_repo_indices(&self) -> Vec<usize> {
        match &self.view {
            ViewState::List { .. } => self.filtered_indices().to_vec(),
            ViewState::Tree(state) => state.visible_repo_indices(),
        }
    }

    fn build_targets(&self, all: bool) -> Vec<(usize, PathBuf)> {
        if all {
            self.visible_repo_indices()
                .into_iter()
                .filter_map(|i| {
                    let r = self.repos.get(i)?;
                    if !r.destination.supports_git() {
                        return None;
                    }
                    r.destination.work_dir().map(|p| (i, p))
                })
                .collect()
        } else {
            self.current_repo_index()
                .and_then(|i| {
                    let r = self.repos.get(i)?;
                    if !r.destination.supports_git() {
                        return None;
                    }
                    r.destination.work_dir().map(|p| vec![(i, p)])
                })
                .unwrap_or_default()
        }
    }

    // ── Tree view ────────────────────────────────────────────────

    fn push_error(&mut self, name: String, message: String) {
        self.errors.push_back((name, message));
        if self.errors.len() > 100 {
            self.errors.pop_front();
        }
    }

    pub(crate) fn rebuild_tree(&mut self) {
        let indices = self.filtered_indices().to_vec();
        if let ViewState::Tree(state) = &mut self.view {
            let stripped;
            let pairs: Vec<(usize, &str)> = if self.strip_prefix {
                stripped = indices
                    .iter()
                    .map(|&i| {
                        discovery::strip_display_prefix(
                            &self.repos[i].display_name,
                            &self.base_prefixes,
                        )
                    })
                    .collect::<Vec<_>>();
                indices
                    .iter()
                    .copied()
                    .zip(stripped.iter().map(|s| s.as_str()))
                    .collect()
            } else {
                indices
                    .iter()
                    .map(|&i| (i, self.repos[i].display_name.as_str()))
                    .collect()
            };
            state.rebuild(&pairs);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discovery::{Destination, DirtyStatus};
    use std::time::Duration;

    // ── format_duration ──────────────────────────────────────────────

    #[test]
    fn duration_now() {
        assert_eq!(format_duration(Duration::from_secs(0)), "now");
        assert_eq!(format_duration(Duration::from_secs(3)), "now");
        assert_eq!(format_duration(Duration::from_secs(5)), "now");
    }

    #[test]
    fn duration_seconds() {
        assert_eq!(format_duration(Duration::from_secs(6)), "6s ago");
        assert_eq!(format_duration(Duration::from_secs(30)), "30s ago");
        assert_eq!(format_duration(Duration::from_secs(59)), "59s ago");
    }

    #[test]
    fn duration_minutes() {
        assert_eq!(format_duration(Duration::from_secs(60)), "1m ago");
        assert_eq!(format_duration(Duration::from_secs(90)), "1m ago");
        assert_eq!(format_duration(Duration::from_secs(600)), "10m ago");
        assert_eq!(format_duration(Duration::from_secs(3599)), "59m ago");
    }

    #[test]
    fn duration_hours() {
        assert_eq!(format_duration(Duration::from_secs(3600)), "1h ago");
        assert_eq!(format_duration(Duration::from_secs(7200)), "2h ago");
        assert_eq!(format_duration(Duration::from_secs(86399)), "23h ago");
    }

    #[test]
    fn duration_days() {
        assert_eq!(format_duration(Duration::from_secs(86400)), "1d ago");
        assert_eq!(format_duration(Duration::from_secs(172800)), "2d ago");
        assert_eq!(format_duration(Duration::from_secs(604800)), "7d ago");
    }

    // ── helpers ──────────────────────────────────────────────────────

    fn app_with_repos(names: &[(&str, &str)]) -> App {
        let config = Config::from_str(include_str!("defaults.toml")).unwrap();
        let mut app = App::new(config, None, None);
        for (name, path_str) in names {
            let path = PathBuf::from(path_str);
            app.repos.push(RepoEntry {
                display_name: name.to_string(),
                destination: Destination::Dir { path, is_git: true },
                branch: None,
                ahead_behind: None,
                dirty: DirtyStatus::default(),
                stash_count: None,
                last_fetch: None,
            });
        }
        app.recompute_cache();
        app
    }

    // ── filtered_indices ─────────────────────────────────────────────

    #[test]
    fn filter_empty_returns_all() {
        let app = app_with_repos(&[
            ("alpha", "/home/user/code/alpha"),
            ("beta", "/home/user/code/beta"),
            ("gamma", "/home/user/code/gamma"),
        ]);
        assert_eq!(app.filtered_indices(), [0usize, 1, 2]);
    }

    #[test]
    fn filter_exact_display_name() {
        let mut app = app_with_repos(&[
            ("alpha", "/home/user/code/alpha"),
            ("beta", "/home/user/code/beta"),
        ]);
        app.filter_textarea = ratatui_textarea::TextArea::new(vec!["beta".into()]);
        app.recompute_cache();
        assert_eq!(app.filtered_indices(), [1usize]);
    }

    #[test]
    fn filter_single_character() {
        let mut app = app_with_repos(&[
            ("alpha", "/home/user/code/alpha"),
            ("beta", "/home/user/code/beta"),
        ]);
        app.filter_textarea = ratatui_textarea::TextArea::new(vec!["b".into()]);
        app.recompute_cache();
        assert_eq!(app.filtered_indices(), [1usize]);
    }

    #[test]
    fn filter_two_characters() {
        let mut app = app_with_repos(&[
            ("alpha", "/home/user/code/alpha"),
            ("beta", "/home/user/code/beta"),
            ("bash", "/home/user/code/bash"),
        ]);
        app.filter_textarea = ratatui_textarea::TextArea::new(vec!["be".into()]);
        app.recompute_cache();
        // "beta" matches b-e, "bash" does not (no 'e' after 'b')
        assert_eq!(app.filtered_indices(), [1usize]);
    }

    #[test]
    fn filter_case_insensitive_display_name() {
        let mut app = app_with_repos(&[
            ("Alpha", "/home/user/code/alpha"),
            ("BETA", "/home/user/code/beta"),
        ]);
        app.filter_textarea = ratatui_textarea::TextArea::new(vec!["beta".into()]);
        app.recompute_cache();
        assert_eq!(app.filtered_indices(), [1usize]);
    }

    #[test]
    fn filter_substring_display_name() {
        let mut app = app_with_repos(&[
            ("portal", "/home/user/code/portal"),
            ("portal-api", "/home/user/code/portal-api"),
            ("other-thing", "/home/user/code/other-thing"),
        ]);
        app.filter_textarea = ratatui_textarea::TextArea::new(vec!["portal".into()]);
        app.recompute_cache();
        // Fuzzy matching: both "portal" and "portal-api" match.
        assert_eq!(app.filtered_indices(), [0usize, 1]);
    }

    #[test]
    fn filter_ignores_path() {
        let mut app = app_with_repos(&[
            ("foo", "/home/user/work/foo"),
            ("bar", "/home/user/personal/bar"),
        ]);
        // "personal" is in the path but not the display name.
        app.filter_textarea = ratatui_textarea::TextArea::new(vec!["personal".into()]);
        app.recompute_cache();
        assert!(app.filtered_indices().is_empty());
    }

    #[test]
    fn filter_no_matches() {
        let mut app = app_with_repos(&[
            ("alpha", "/home/user/code/alpha"),
            ("beta", "/home/user/code/beta"),
        ]);
        app.filter_textarea = ratatui_textarea::TextArea::new(vec!["zzz".into()]);
        app.recompute_cache();
        assert!(app.filtered_indices().is_empty());
    }

    // ── fuzzy matching ──────────────────────────────────────────────

    #[test]
    fn fuzzy_characters_in_order() {
        let mut app = app_with_repos(&[("portal", "/code/portal"), ("other", "/code/other")]);
        app.filter_textarea = ratatui_textarea::TextArea::new(vec!["prtl".into()]);
        app.recompute_cache();
        assert_eq!(app.filtered_indices(), [0usize]);
    }

    #[test]
    fn fuzzy_characters_out_of_order_no_match() {
        let mut app = app_with_repos(&[("portal", "/code/portal"), ("other", "/code/other")]);
        app.filter_textarea = ratatui_textarea::TextArea::new(vec!["latrop".into()]);
        app.recompute_cache();
        assert!(app.filtered_indices().is_empty());
    }

    #[test]
    fn fuzzy_case_insensitive() {
        let mut app = app_with_repos(&[("Portal", "/code/Portal"), ("other", "/code/other")]);
        app.filter_textarea = ratatui_textarea::TextArea::new(vec!["prtl".into()]);
        app.recompute_cache();
        assert_eq!(app.filtered_indices(), [0usize]);
    }

    #[test]
    fn fuzzy_scores_higher_for_better_match() {
        let mut app = app_with_repos(&[
            ("portal", "/code/portal"),
            ("p_o_r_t_a_l", "/code/p_o_r_t_a_l"),
        ]);
        app.filter_textarea = ratatui_textarea::TextArea::new(vec!["portal".into()]);
        app.recompute_cache();
        // Consecutive match "portal" scores higher than gapped "p_o_r_t_a_l".
        assert_eq!(app.filtered_indices(), [0usize, 1]);
    }

    #[test]
    fn fuzzy_only_matches_display_name() {
        // Portal matches against display_name only, not the hidden full path.
        let mut app = app_with_repos(&[
            ("portal", "/Users/jd/code/portal"),
            ("beatgen", "/Users/jd/code/beatgen"),
        ]);
        // 'e' is in "Users" (path) but not in "portal" (display).
        app.filter_textarea = ratatui_textarea::TextArea::new(vec!["e".into()]);
        app.recompute_cache();
        // Only "beatgen" has 'e' in its display name.
        assert_eq!(app.filtered_indices(), [1usize]);
    }

    #[test]
    fn fuzzy_excalidraw() {
        let mut app = app_with_repos(&[
            ("excalidraw-diagram-skill", "/code/excalidraw-diagram-skill"),
            ("portal", "/code/portal"),
            ("beatgen", "/code/beatgen"),
        ]);
        // 'e' matches excalidraw and beatgen, but not portal.
        app.filter_textarea = ratatui_textarea::TextArea::new(vec!["e".into()]);
        app.recompute_cache();
        assert_eq!(app.filtered_indices(), [0usize, 2]);

        // 'ed' only matches excalidraw (e then d in order).
        app.filter_textarea = ratatui_textarea::TextArea::new(vec!["ed".into()]);
        app.recompute_cache();
        assert_eq!(app.filtered_indices(), [0usize]);

        // 'eds' still matches excalidraw.
        app.filter_textarea = ratatui_textarea::TextArea::new(vec!["eds".into()]);
        app.recompute_cache();
        assert_eq!(app.filtered_indices(), [0usize]);
    }

    // ── tree rebuild on filter ──────────────────────────────────────

    #[test]
    fn tree_rebuild_on_filter_clear() {
        let mut app = app_with_repos(&[
            ("GitHub/jdiamond/ccrpg", "/home/code/GitHub/jdiamond/ccrpg"),
            ("companions", "/home/code/companions"),
            ("beatgen", "/home/code/beatgen"),
        ]);

        app.view = ViewState::Tree(TreeState::new());
        app.rebuild_tree();
        assert_eq!(app.tree_flat().len(), 5); // GitHub dir, jdiamond dir, ccrpg, companions, beatgen

        app.filter_textarea = ratatui_textarea::TextArea::new(vec!["ccrpg".into()]);
        app.recompute_cache();
        app.rebuild_tree();
        assert_eq!(app.tree_flat().len(), 3); // GitHub dir, jdiamond dir, ccrpg

        app.filter_textarea = ratatui_textarea::TextArea::default();
        app.recompute_cache();
        app.rebuild_tree();
        assert_eq!(app.tree_flat().len(), 5);

        let names: Vec<&str> = app
            .tree_flat()
            .iter()
            .filter_map(|n| n.repo_index.map(|i| app.repos[i].display_name.as_str()))
            .collect();
        assert!(names.contains(&"GitHub/jdiamond/ccrpg"));
        assert!(names.contains(&"companions"));
        assert!(names.contains(&"beatgen"));
    }

    #[test]
    fn filter_preserves_text_on_second_slash() {
        let mut app = app_with_repos(&[
            ("alpha", "/code/alpha"),
            ("beta", "/code/beta"),
            ("gamma", "/code/gamma"),
        ]);
        app.filter_textarea = ratatui_textarea::TextArea::new(vec!["alpha".into()]);
        app.recompute_cache();

        let key = KeyEvent::new(KeyCode::Char('/'), crossterm::event::KeyModifiers::NONE);
        app.handle_key(key);

        assert!(app.filtering, "should enter filtering mode");
        assert_eq!(
            app.filter_text(),
            "alpha",
            "filter text should be preserved"
        );
    }

    #[test]
    fn filter_pressing_slash_in_tree_view_rebuilds() {
        let mut app = app_with_repos(&[
            ("GitHub/jdiamond/ccrpg", "/code/GitHub/jdiamond/ccrpg"),
            ("companions", "/code/companions"),
            ("beatgen", "/code/beatgen"),
        ]);

        app.view = ViewState::Tree(TreeState::new());
        app.rebuild_tree();

        app.filter_textarea = ratatui_textarea::TextArea::new(vec!["ccrpg".into()]);
        app.recompute_cache();
        app.rebuild_tree();
        assert_eq!(app.tree_flat().len(), 3);

        let key = KeyEvent::new(KeyCode::Char('/'), crossterm::event::KeyModifiers::NONE);
        app.handle_key(key);

        assert!(app.filtering);
        assert_eq!(app.filter_text(), "ccrpg");
        assert_eq!(app.tree_flat().len(), 3);
    }
}
