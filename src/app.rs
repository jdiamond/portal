/// Top-level App struct and event loop.
///
/// Orchestrates: discovery → status → render → input.
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind};
use ratatui::{DefaultTerminal, Frame};

use crate::config::{Config, DefaultSort};
use crate::discovery;
use crate::git::StatusUpdate;
use crate::item::Item;
use crate::keymap::{self, Action, ShellMode};
use crate::ui;
use crate::ui::theme::Theme;
use crate::view::View;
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

/// A command to spawn in a repo directory, suspending the TUI.
struct PendingSpawn {
    cwd: Option<PathBuf>,
    command: String,
    mode: ShellMode,
}

// ── App ───────────────────────────────────────────────────────────────

pub struct App {
    pub config: Config,
    pub(crate) theme: Theme,
    pub view: View,
    other_views: Vec<View>,
    pub(crate) selected: usize,
    pub filter_textarea: ratatui_textarea::TextArea<'static>,
    pub handoff_file: Option<PathBuf>,
    pub running: bool,
    pub filtering: bool,
    pub show_help: bool,
    pub show_errors: bool,
    /// Ring buffer of recent errors: (repo_name, message).
    pub errors: VecDeque<(String, String)>,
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
        let sort_mode = match config.settings.default_sort {
            DefaultSort::Alphabetical => SortMode::Alphabetical,
            DefaultSort::Frecency => SortMode::Frecency,
        };
        let theme = Theme::from_config(&config.theme);
        let mut view_configs = config.view_configs().into_iter().map(View::from_config);
        let view = view_configs
            .next()
            .expect("config always resolves to at least one view");
        let other_views = view_configs.collect();
        let mut filter_textarea =
            ratatui_textarea::TextArea::new(vec![initial_filter.unwrap_or_default()]);
        filter_textarea.set_style(theme.style("footer"));
        let strip_prefix = config.dirs.strip_prefix;
        let base_prefixes = discovery::base_prefixes(&config.dirs);
        Self {
            config,
            theme,
            view,
            other_views,
            selected: 0,
            filter_textarea,
            handoff_file,
            running: true,
            show_help: false,
            show_errors: false,
            filtering: false,
            errors: VecDeque::new(),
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

    /// The current filter text.
    pub fn filter_text(&self) -> &str {
        self.filter_textarea.lines()[0].as_str()
    }

    /// The selected list index.
    pub fn list_selected(&self) -> usize {
        self.selected
    }

    /// Access the resolved theme.
    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// Run the main event loop. On a single match with the initial filter,
    /// executes the Enter action directly without starting the TUI.
    pub async fn run(&mut self) -> Result<()> {
        self.start_discovery().await?;

        // Fast path: exactly one repo matches the initial filter, and Enter is
        // bound to a shell action. Execute it without ever initializing the TUI.
        if self.view.source_complete
            && self.filtered_indices().len() == 1
            && let Some(action) = self.keymap.get(&KeyCode::Enter).cloned()
            && let Action::Shell {
                command,
                mode,
                help: _,
            } = action
            && let Some(idx) = self.filtered_indices().first().copied()
            && let Some(item) = self.view.items.get(idx)
        {
            let cwd = item_path(item);
            let item_id = item_target(item).to_string();
            let display_name = item_display_name(item).to_string();
            match mode {
                ShellMode::Handoff => {
                    self.handoff(&item_id, &display_name, &command);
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
                        let mut command = std::process::Command::new(&spawn.command);
                        if let Some(cwd) = &spawn.cwd {
                            command.current_dir(cwd);
                        }
                        match command.status() {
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
                        let mut command = std::process::Command::new(&spawn.command);
                        if let Some(cwd) = &spawn.cwd {
                            command.current_dir(cwd);
                        }
                        if let Err(e) = command.spawn() {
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
        self.zoxide_scores = zoxide::query_scores();

        let config = &self.config;
        let mut source_errors = Vec::new();
        for view in std::iter::once(&mut self.view).chain(&mut self.other_views) {
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
            view.status_tx = Some(tx.clone());
            view.status_rx = Some(rx);
            view.discovering = true;
            view.source_complete = false;
            view.clear_items();

            if view.is_command_source() {
                if let Err(error) = view.start_command_source(tx) {
                    view.discovering = false;
                    view.source_complete = true;
                    source_errors.push((view.name.clone(), error.to_string()));
                }
            } else {
                match view.discover_repositories(config, Some(&tx)) {
                    Ok(items) => view.replace_items(items),
                    Err(error) => {
                        source_errors.push((view.name.clone(), error.to_string()));
                    }
                }
                view.discovering = false;
                view.source_complete = true;

                let targets: Vec<(usize, PathBuf)> = view
                    .items
                    .iter()
                    .enumerate()
                    .filter(|(_, item)| item_is_git(item))
                    .filter_map(|(index, item)| item_path(item).map(|path| (index, path)))
                    .collect();
                if !targets.is_empty() {
                    workers::spawn_status_workers(targets, tx, workers::WORKER_CONCURRENCY);
                }
            }
        }
        if !source_errors.is_empty() {
            self.show_errors = true;
            for (name, message) in source_errors {
                self.push_error(name, message);
            }
        }
        self.drain_status();

        // Snap selection to the top of the current view/sort order.
        self.recompute_cache();
        self.jump_top();

        Ok(())
    }

    fn spawn_fetch(&self, all: bool) {
        let Some(tx) = self.view.status_tx.clone() else {
            return;
        };
        let targets = self.build_targets(all);
        if !targets.is_empty() {
            workers::spawn_fetch_workers(targets, tx, workers::FETCH_CONCURRENCY);
        }
    }

    fn spawn_pull(&self, all: bool) {
        let Some(tx) = self.view.status_tx.clone() else {
            return;
        };
        let targets = self.build_targets(all);
        if !targets.is_empty() {
            workers::spawn_pull_workers(targets, tx, workers::FETCH_CONCURRENCY);
        }
    }

    fn spawn_refresh(&self, all: bool) {
        let Some(tx) = self.view.status_tx.clone() else {
            return;
        };
        let targets = self.build_targets(all);
        if !targets.is_empty() {
            workers::spawn_status_workers(targets, tx, workers::WORKER_CONCURRENCY);
        }
    }

    /// Drain all pending status updates from the channel without blocking.
    fn drain_status(&mut self) {
        let mut errors = Vec::new();
        let mut active_items_changed = false;
        let mut source_failed = false;
        for (view_index, view) in std::iter::once(&mut self.view)
            .chain(&mut self.other_views)
            .enumerate()
        {
            loop {
                let update = view.status_rx.as_mut().and_then(|rx| rx.try_recv().ok());
                let Some(update) = update else {
                    break;
                };
                match update {
                    StatusUpdate::Local {
                        index,
                        branch,
                        dirty,
                        stash_count,
                    } => {
                        if let Some(item) = view.items.get_mut(index) {
                            item.set_value("branch", serde_json::Value::String(branch));
                            set_flag(item, "staged", dirty.staged);
                            set_flag(item, "modified", dirty.modified);
                            set_flag(item, "untracked", dirty.untracked);
                            set_flag(item, "conflict", dirty.conflicts);
                            if stash_count > 0 {
                                item.set_value("stash", serde_json::Value::from(stash_count));
                            } else {
                                item.set_empty("stash");
                            }
                        }
                    }
                    StatusUpdate::Remote {
                        index,
                        upstream,
                        behind,
                        ahead,
                    } => {
                        if let Some(item) = view.items.get_mut(index) {
                            if let Some(upstream) = upstream {
                                item.set_value("upstream", serde_json::Value::String(upstream));
                                if ahead > 0 {
                                    item.set_value("ahead", serde_json::Value::from(ahead));
                                } else {
                                    item.set_empty("ahead");
                                }
                                if behind > 0 {
                                    item.set_value("behind", serde_json::Value::from(behind));
                                } else {
                                    item.set_empty("behind");
                                }
                                if ahead == 0 && behind == 0 {
                                    item.set_value("even", serde_json::Value::Bool(true));
                                } else {
                                    item.set_empty("even");
                                }
                            } else {
                                for field in ["upstream", "ahead", "behind", "even"] {
                                    item.set_empty(field);
                                }
                            }
                        }
                    }
                    StatusUpdate::OperationStarted { index } => {
                        view.in_flight.insert(index);
                        view.operations_done_at = None;
                    }
                    StatusUpdate::OperationFinished { index } => {
                        view.in_flight.remove(&index);
                        if view.in_flight.is_empty() {
                            view.operations_done_at = Some(SystemTime::now());
                        }
                    }
                    StatusUpdate::OperationError { index, message } => {
                        let name = view
                            .items
                            .get(index)
                            .map(item_display_name)
                            .unwrap_or("unknown item")
                            .to_string();
                        errors.push((name, message));
                    }
                    StatusUpdate::DiscoveryProgress { found } => {
                        view.discovery_count = found;
                    }
                    StatusUpdate::DiscoveryError { path, message } => {
                        errors.push((path, message));
                    }
                    StatusUpdate::SourceItem { item } => {
                        view.upsert_item(item);
                        view.discovery_count = view.items.len();
                        active_items_changed |= view_index == 0;
                    }
                    StatusUpdate::SourceFinished { error } => {
                        view.discovering = false;
                        view.source_complete = true;
                        if let Some(error) = error {
                            errors.push((view.name.clone(), error));
                            source_failed = true;
                        }
                    }
                }
            }
        }
        if active_items_changed {
            self.recompute_cache();
            self.clamp_selection();
        }
        if source_failed {
            self.show_errors = true;
        }
        for (name, message) in errors {
            self.push_error(name, message);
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

        ui::list::draw(frame, main_area, self);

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

        if self.view.discovering {
            let spinner = self.spinner_char();
            parts.push(format!(
                "{} Discovering repos... ({} found)",
                spinner, self.view.discovery_count
            ));
        } else if !self.view.in_flight.is_empty() {
            let spinner = self.spinner_char();
            parts.push(format!(
                "{} {} operation(s) in progress...",
                spinner,
                self.view.in_flight.len()
            ));
        } else if let Some(done_at) = self.view.operations_done_at {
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
        self.jump_top();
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
            Some(Action::Filter) => {
                self.filtering = true;
                self.after_filter_change();
            }
            Some(Action::TogglePrefix) => self.toggle_prefix(),
            Some(Action::ToggleSort) => self.toggle_sort(),
            Some(Action::NextView) => self.next_view(),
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
                    && let Some(item) = self.view.items.get(idx)
                {
                    let cwd = item_path(item);
                    if mode == ShellMode::Handoff {
                        let item_id = item_target(item).to_string();
                        let display_name = item_display_name(item).to_string();
                        self.handoff(&item_id, &display_name, &command);
                    } else {
                        self.pending_spawn = Some(PendingSpawn { cwd, command, mode });
                    }
                }
            }
            None => {}
        }
    }

    fn toggle_prefix(&mut self) {
        self.strip_prefix = !self.strip_prefix;
        for view in std::iter::once(&mut self.view).chain(&mut self.other_views) {
            for item in &mut view.items {
                if let Some(name) = item.text("search_name") {
                    let display_name = if self.strip_prefix {
                        discovery::strip_display_prefix(name, &self.base_prefixes)
                    } else {
                        name.to_string()
                    };
                    item.set_value("name", serde_json::Value::String(display_name));
                }
            }
        }
    }

    fn next_view(&mut self) {
        if self.other_views.is_empty() {
            return;
        }
        let next = self.other_views.remove(0);
        let current = std::mem::replace(&mut self.view, next);
        self.other_views.push(current);
        self.selected = 0;
        self.recompute_cache();
        self.jump_top();
    }

    fn toggle_sort(&mut self) {
        self.sort_mode = self.sort_mode.toggle();
        self.clamp_selection();
    }

    fn move_selection(&mut self, delta: isize) {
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
        self.selected = new_selected;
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
            scored = (0..self.view.items.len()).map(|i| (i, 0)).collect();
        } else {
            let atom = Atom::new(
                filter,
                CaseMatching::Ignore,
                Normalization::Smart,
                AtomKind::Fuzzy,
                false, // multi-word
            );
            scored = Vec::with_capacity(self.view.items.len());
            for (i, item) in self.view.items.iter().enumerate() {
                let Some(search_name) = item.text("search_name").or_else(|| item.text("name"))
                else {
                    continue;
                };
                if let Some(score) = atom.score(
                    nucleo_matcher::Utf32Str::new(search_name, &mut self.fuzzy_buf),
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
                let path_a = self.view.items.get(a.0).and_then(item_path);
                let path_b = self.view.items.get(b.0).and_then(item_path);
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

    /// Visible repo indices for the current sort mode.
    fn current_indices(&self) -> Vec<usize> {
        if self.sort_mode == SortMode::Frecency {
            self.frecency_indices().to_vec()
        } else {
            self.filtered_indices().to_vec()
        }
    }

    fn clamp_selection(&mut self) {
        let current = self.list_selected();
        let indices = self.current_indices();
        let new_selected = if indices.is_empty() {
            0
        } else if !indices.contains(&current) {
            indices[0]
        } else {
            current
        };
        self.selected = new_selected;
    }

    fn jump_top(&mut self) {
        let indices = self.current_indices();
        if let Some(&first) = indices.first() {
            self.selected = first;
        }
    }

    fn jump_bottom(&mut self) {
        let indices = self.current_indices();
        if let Some(&last) = indices.last() {
            self.selected = last;
        }
    }

    fn handoff(&mut self, item_id: &str, display_name: &str, command: &str) {
        if let Some(ref handoff_file) = self.handoff_file {
            let script = format!(
                "REPO={}\nREPO_NAME={}\n{}\n",
                shell_quote(item_id),
                shell_quote(display_name),
                command,
            );
            let _ = std::fs::write(handoff_file, script);
        }
        self.running = false;
    }

    // ── Current item lookup ──────────────────────────────────────

    fn current_repo_index(&self) -> Option<usize> {
        self.view.items.get(self.selected).map(|_| self.selected)
    }

    fn visible_repo_indices(&self) -> Vec<usize> {
        self.filtered_indices().to_vec()
    }

    fn build_targets(&self, all: bool) -> Vec<(usize, PathBuf)> {
        if all {
            self.visible_repo_indices()
                .into_iter()
                .filter_map(|i| {
                    let item = self.view.items.get(i)?;
                    if !item_is_git(item) {
                        return None;
                    }
                    item_path(item).map(|path| (i, path))
                })
                .collect()
        } else {
            self.current_repo_index()
                .and_then(|i| {
                    let item = self.view.items.get(i)?;
                    if !item_is_git(item) {
                        return None;
                    }
                    item_path(item).map(|path| vec![(i, path)])
                })
                .unwrap_or_default()
        }
    }

    fn push_error(&mut self, name: String, message: String) {
        self.errors.push_back((name, message));
        if self.errors.len() > 100 {
            self.errors.pop_front();
        }
    }
}

fn item_path(item: &Item) -> Option<PathBuf> {
    item.text("path").map(PathBuf::from)
}

fn item_target(item: &Item) -> &str {
    item.text("path").unwrap_or(&item.id)
}

fn item_display_name(item: &Item) -> &str {
    item.text("search_name")
        .or_else(|| item.text("name"))
        .unwrap_or(&item.id)
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn item_is_git(item: &Item) -> bool {
    item.boolean("is_git").unwrap_or(false)
}

fn set_flag(item: &mut Item, name: &str, present: bool) {
    if present {
        item.set_value(name, serde_json::Value::Bool(true));
    } else {
        item.set_empty(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── helpers ──────────────────────────────────────────────────────

    fn app_with_repos(names: &[(&str, &str)]) -> App {
        let config = Config::from_str(include_str!("defaults.toml")).unwrap();
        let mut app = App::new(config, None, None);
        for (name, path_str) in names {
            let mut item = Item::new(*path_str);
            item.set_value("name", serde_json::Value::String((*name).into()));
            item.set_value("search_name", serde_json::Value::String((*name).into()));
            item.set_value("path", serde_json::Value::String((*path_str).into()));
            item.set_value("is_git", serde_json::Value::Bool(true));
            app.view.items.push(item);
        }
        app.recompute_cache();
        app
    }

    #[test]
    fn prefix_toggle_updates_item_field_without_changing_search_name() {
        let mut app = app_with_repos(&[("portal", "/home/user/code/portal")]);
        app.base_prefixes = vec!["code/".into()];
        app.view.items[0].set_value(
            "search_name",
            serde_json::Value::String("code/portal".into()),
        );

        app.toggle_prefix();
        assert_eq!(app.view.items[0].text("name"), Some("code/portal"));
        assert_eq!(app.view.items[0].text("search_name"), Some("code/portal"));

        app.toggle_prefix();
        assert_eq!(app.view.items[0].text("name"), Some("portal"));
    }

    #[test]
    fn handoff_quotes_source_item_ids_as_shell_strings() {
        let temp = tempfile::tempdir().unwrap();
        let handoff_file = temp.path().join("handoff");
        let mut app = App::new(Config::default(), Some(handoff_file.clone()), None);

        app.handoff("repo's path", "repo's name", "z \"$REPO\"");

        let script = std::fs::read_to_string(handoff_file).unwrap();
        assert!(script.contains("REPO='repo'\\''s path'"));
        assert!(script.contains("REPO_NAME='repo'\\''s name'"));
        assert!(script.ends_with("z \"$REPO\"\n"));
    }

    #[test]
    fn command_view_handoff_uses_item_id_when_path_field_is_absent() {
        let config = Config::from_str(
            r#"
[[views]]
name = "directories"
[views.source]
command = "printf item"

[commands.enter]
run = 'z "$REPO"'
mode = "handoff"

[keybindings]
"<Enter>" = "enter"
"#,
        )
        .unwrap();
        let temp = tempfile::tempdir().unwrap();
        let handoff_file = temp.path().join("handoff");
        let mut app = App::new(config, Some(handoff_file.clone()), None);
        let mut item = Item::new("/tmp/repo's directory");
        item.set_value("name", serde_json::Value::String("repo's directory".into()));
        app.view.items.push(item);

        app.handle_key(KeyEvent::new(
            KeyCode::Enter,
            crossterm::event::KeyModifiers::NONE,
        ));

        let script = std::fs::read_to_string(handoff_file).unwrap();
        assert!(script.contains("REPO='/tmp/repo'\\''s directory'"));
        assert!(script.contains("REPO_NAME='repo'\\''s directory'"));
    }

    #[tokio::test]
    async fn tab_cycles_between_views_with_independent_sources() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let mut config = Config::from_str(
            r#"
[[views]]
name = "repos"
[views.source]
kind = "repos"
[views.table]
show_header = false

[[views]]
name = "beta"
[views.source]
command = "printf beta"
[views.table]
show_header = false

[keybindings]
"<Tab>" = "next_view"
"#,
        )
        .unwrap();
        config.dirs.includes = vec![project.to_string_lossy().into_owned()];
        let mut app = App::new(config, None, None);
        app.start_discovery().await.unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            while app.view.discovering || app.other_views.iter().any(|view| view.discovering) {
                app.drain_status();
                tokio::task::yield_now().await;
            }
            app.drain_status();
        })
        .await
        .unwrap();
        assert_eq!(app.view.items[0].text("name"), Some("project"));
        assert_eq!(app.other_views[0].items[0].text("name"), Some("beta"));

        let tab = KeyEvent::new(KeyCode::Tab, crossterm::event::KeyModifiers::NONE);
        app.handle_key(tab);
        assert_eq!(app.view.name, "beta");
        assert_eq!(app.view.items[0].text("name"), Some("beta"));
        app.handle_key(tab);
        assert_eq!(app.view.name, "repos");
        assert_eq!(app.view.items[0].text("name"), Some("project"));
    }

    #[test]
    fn worker_updates_are_scoped_to_their_view() {
        let config = Config::from_str(
            r#"
[[views]]
name = "repos"
[views.source]
kind = "repos"

[[views]]
name = "branches"
[views.source]
kind = "repos"
"#,
        )
        .unwrap();
        let mut app = App::new(config, None, None);
        let mut item = Item::new("/home/user/repo");
        item.set_value("name", serde_json::Value::String("repo".into()));
        item.set_value("search_name", serde_json::Value::String("repo".into()));
        item.set_value("path", serde_json::Value::String("/home/user/repo".into()));
        app.view.items.push(item.clone());
        app.other_views[0].items.push(item);

        let (active_tx, active_rx) = tokio::sync::mpsc::unbounded_channel();
        let (other_tx, other_rx) = tokio::sync::mpsc::unbounded_channel();
        app.view.status_rx = Some(active_rx);
        app.other_views[0].status_rx = Some(other_rx);
        active_tx
            .send(StatusUpdate::Local {
                index: 0,
                branch: "main".into(),
                dirty: crate::discovery::DirtyStatus::default(),
                stash_count: 0,
            })
            .unwrap();
        other_tx
            .send(StatusUpdate::Local {
                index: 0,
                branch: "work".into(),
                dirty: crate::discovery::DirtyStatus::default(),
                stash_count: 0,
            })
            .unwrap();
        app.drain_status();

        assert_eq!(app.view.items[0].text("branch"), Some("main"));
        assert_eq!(app.other_views[0].items[0].text("branch"), Some("work"));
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
}
