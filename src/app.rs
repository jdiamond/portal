/// Top-level App struct and event loop.
///
/// Orchestrates: discovery → status → render → input.
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind};
use ratatui::{DefaultTerminal, Frame};

use crate::config::Config;
use crate::discovery::{self, RepoEntry};
use crate::git::StatusUpdate;
use crate::keymap::{self, Action};
use crate::ui::tree::{self as tree_mod, FlatNode, TreeNode};
use crate::ui::{self, View};

const WORKER_CONCURRENCY: usize = 8;
const FETCH_CONCURRENCY: usize = 4;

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

/// Spawn background workers to refresh git status (local + remote) for the given repos.
fn spawn_status_workers(
    targets: Vec<(usize, PathBuf)>,
    tx: tokio::sync::mpsc::UnboundedSender<StatusUpdate>,
    concurrency: usize,
) {
    // Signal start for each target before spawning async work.
    for (i, _) in &targets {
        let _ = tx.send(StatusUpdate::OperationStarted { index: *i });
    }

    tokio::spawn(async move {
        let semaphore = Arc::new(tokio::sync::Semaphore::new(concurrency));
        let handles: Vec<_> = targets
            .into_iter()
            .map(|(i, repo_path)| {
                let tx = tx.clone();
                let sem = semaphore.clone();
                tokio::spawn(async move {
                    let _permit = match sem.acquire().await {
                        Ok(permit) => permit,
                        Err(_) => {
                            let _ = tx.send(StatusUpdate::OperationFinished { index: i });
                            return;
                        }
                    };
                    if let Ok((branch, dirty, stash_count)) =
                        RepoEntry::refresh_local(&repo_path).await
                    {
                        let _ = tx.send(StatusUpdate::Local {
                            index: i,
                            branch,
                            dirty,
                            stash_count,
                        });
                    }
                    if let Ok(ahead_behind) = RepoEntry::refresh_remote(&repo_path).await {
                        let _ = tx.send(StatusUpdate::Remote {
                            index: i,
                            ahead_behind,
                        });
                    }
                    let _ = tx.send(StatusUpdate::OperationFinished { index: i });
                })
            })
            .collect();
        for handle in handles {
            let _ = handle.await;
        }
    });
}

/// A command to spawn in a repo directory, suspending the TUI.
struct PendingSpawn {
    cwd: PathBuf,
    command: String,
    blocking: bool,
}

pub struct App {
    pub config: Config,
    pub repos: Vec<RepoEntry>,
    pub view: View,
    pub filter: String,
    pub outfile: Option<PathBuf>,
    pub running: bool,
    status_tx: Option<tokio::sync::mpsc::UnboundedSender<StatusUpdate>>,
    pub status_rx: Option<tokio::sync::mpsc::UnboundedReceiver<StatusUpdate>>,
    pub selected_index: usize,
    pub show_help: bool,
    pub show_errors: bool,
    pub filtering: bool,
    /// Indices of repos currently being operated on (fetch, pull, refresh).
    pub in_flight: HashSet<usize>,
    /// True while initial filesystem discovery is running.
    pub discovering: bool,
    /// Running count of repos found during discovery.
    pub discovery_count: usize,
    /// Ring buffer of recent errors: (repo_name, message).
    pub errors: Vec<(String, String)>,
    /// Timestamp when the last batch of operations finished, for footer linger.
    operations_done_at: Option<SystemTime>,
    // ── Tree view state ──────────────────────────────────────────
    pub(crate) tree_nodes: Vec<TreeNode>,
    pub(crate) tree_flat: Vec<FlatNode>,
    pub(crate) tree_selected: usize,
    /// Dir paths that are currently collapsed (absent = expanded).
    pub(crate) tree_collapsed: HashSet<String>,
    pending_spawn: Option<PendingSpawn>,
    keymap: HashMap<KeyCode, Action>,
}

impl App {
    pub fn new(config: Config, outfile: Option<PathBuf>) -> Self {
        let keymap = keymap::build_keymap(&config.keybindings);
        Self {
            config,
            repos: Vec::new(),
            view: View::Flat,
            filter: String::new(),
            outfile,
            running: true,
            status_tx: None,
            status_rx: None,
            selected_index: 0,
            show_help: false,
            show_errors: false,
            filtering: false,
            in_flight: HashSet::new(),
            discovering: false,
            discovery_count: 0,
            errors: Vec::new(),
            operations_done_at: None,
            tree_nodes: Vec::new(),
            tree_flat: Vec::new(),
            tree_selected: 0,
            tree_collapsed: HashSet::new(),
            pending_spawn: None,
            keymap,
        }
    }

    /// Run the main event loop.
    pub async fn run(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        self.start_discovery().await?;

        while self.running {
            terminal.draw(|frame| self.draw(frame))?;
            self.drain_status();

            // Suspend TUI to spawn an external command, then resume.
            if let Some(spawn) = self.pending_spawn.take() {
                if spawn.blocking {
                    ratatui::restore();
                    match std::process::Command::new(&spawn.command)
                        .current_dir(&spawn.cwd)
                        .status()
                    {
                        Ok(status) if !status.success() => {
                            self.errors
                                .push((spawn.command.clone(), format!("exited with {}", status)));
                        }
                        Err(e) => {
                            self.errors.push((spawn.command.clone(), e.to_string()));
                        }
                        _ => {}
                    }
                    *terminal = ratatui::init();
                    while event::poll(Duration::from_millis(0)).unwrap_or(false) {
                        let _ = event::read();
                    }
                } else {
                    if let Err(e) = std::process::Command::new(&spawn.command)
                        .current_dir(&spawn.cwd)
                        .spawn()
                    {
                        self.errors.push((spawn.command.clone(), e.to_string()));
                    }
                }
                // Cap error ring buffer.
                while self.errors.len() > 100 {
                    self.errors.remove(0);
                }
                continue;
            }

            // Non-blocking poll: check for input, 10ms cap so status drains frequently.
            if event::poll(Duration::from_millis(10))? {
                if let Event::Key(key) = event::read()? {
                    if key.kind == KeyEventKind::Press {
                        self.handle_key(key);
                    }
                }
            }
        }

        Ok(())
    }

    /// Discover repos and kick off background git status workers.
    async fn start_discovery(&mut self) -> Result<()> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        self.status_tx = Some(tx.clone());
        self.status_rx = Some(rx);

        self.discovering = true;
        self.repos = discovery::discover(&self.config, Some(&tx)).unwrap_or_default();
        self.discovering = false;
        self.drain_status(); // consume DiscoveryProgress / DiscoveryError

        if self.repos.is_empty() {
            return Ok(());
        }

        let repos = self.repos.clone();

        let targets: Vec<(usize, PathBuf)> = repos
            .iter()
            .enumerate()
            .map(|(i, r)| (i, r.full_path.clone()))
            .collect();

        spawn_status_workers(targets, tx, WORKER_CONCURRENCY);

        Ok(())
    }

    /// Fetch a single repo (selected) or all repos.
    fn spawn_fetch(&self, all: bool) {
        let tx = match self.status_tx.clone() {
            Some(tx) => tx,
            None => return,
        };

        let targets: Vec<(usize, PathBuf)> = if all {
            self.visible_repo_indices()
                .into_iter()
                .filter_map(|i| self.repos.get(i).map(|r| (i, r.full_path.clone())))
                .collect()
        } else {
            self.current_repo_index()
                .and_then(|i| self.repos.get(i).map(|r| vec![(i, r.full_path.clone())]))
                .unwrap_or_default()
        };

        if targets.is_empty() {
            return;
        }

        for (i, _) in &targets {
            let _ = tx.send(StatusUpdate::OperationStarted { index: *i });
        }

        tokio::spawn(async move {
            let semaphore = Arc::new(tokio::sync::Semaphore::new(FETCH_CONCURRENCY));

            for (i, repo_path) in targets {
                let tx = tx.clone();
                let sem = semaphore.clone();

                tokio::spawn(async move {
                    let _permit = match sem.acquire().await {
                        Ok(permit) => permit,
                        Err(_) => {
                            let _ = tx.send(StatusUpdate::OperationFinished { index: i });
                            return;
                        }
                    };

                    match RepoEntry::fetch(&repo_path).await {
                        Ok(_) => {
                            if let Ok(ahead_behind) = RepoEntry::refresh_remote(&repo_path).await {
                                let _ = tx.send(StatusUpdate::Remote {
                                    index: i,
                                    ahead_behind,
                                });
                            }
                            let _ = tx.send(StatusUpdate::FetchComplete { index: i });
                        }
                        Err(e) => {
                            let _ = tx.send(StatusUpdate::OperationError {
                                index: i,
                                message: e.to_string(),
                            });
                        }
                    }
                    let _ = tx.send(StatusUpdate::OperationFinished { index: i });
                });
            }
        });
    }

    /// Pull a single repo (selected) or all repos (fast-forward only).
    fn spawn_pull(&self, all: bool) {
        let tx = match self.status_tx.clone() {
            Some(tx) => tx,
            None => return,
        };

        let targets: Vec<(usize, PathBuf)> = if all {
            self.visible_repo_indices()
                .into_iter()
                .filter_map(|i| self.repos.get(i).map(|r| (i, r.full_path.clone())))
                .collect()
        } else {
            self.current_repo_index()
                .and_then(|i| self.repos.get(i).map(|r| vec![(i, r.full_path.clone())]))
                .unwrap_or_default()
        };

        if targets.is_empty() {
            return;
        }

        for (i, _) in &targets {
            let _ = tx.send(StatusUpdate::OperationStarted { index: *i });
        }

        tokio::spawn(async move {
            let semaphore = Arc::new(tokio::sync::Semaphore::new(FETCH_CONCURRENCY));

            for (i, repo_path) in targets {
                let tx = tx.clone();
                let sem = semaphore.clone();

                tokio::spawn(async move {
                    let _permit = match sem.acquire().await {
                        Ok(permit) => permit,
                        Err(_) => {
                            let _ = tx.send(StatusUpdate::OperationFinished { index: i });
                            return;
                        }
                    };

                    match RepoEntry::pull(&repo_path).await {
                        Ok(_) => {
                            if let Ok((branch, dirty, stash_count)) =
                                RepoEntry::refresh_local(&repo_path).await
                            {
                                let _ = tx.send(StatusUpdate::Local {
                                    index: i,
                                    branch,
                                    dirty,
                                    stash_count,
                                });
                            }
                            if let Ok(ahead_behind) = RepoEntry::refresh_remote(&repo_path).await {
                                let _ = tx.send(StatusUpdate::Remote {
                                    index: i,
                                    ahead_behind,
                                });
                            }
                            let _ = tx.send(StatusUpdate::FetchComplete { index: i });
                        }
                        Err(e) => {
                            let _ = tx.send(StatusUpdate::OperationError {
                                index: i,
                                message: e.to_string(),
                            });
                        }
                    }
                    let _ = tx.send(StatusUpdate::OperationFinished { index: i });
                });
            }
        });
    }

    /// Refresh git status for selected repo or all repos (no network).
    fn spawn_refresh(&self, all: bool) {
        let tx = match self.status_tx.clone() {
            Some(tx) => tx,
            None => return,
        };

        let targets: Vec<(usize, PathBuf)> = if all {
            self.visible_repo_indices()
                .into_iter()
                .filter_map(|i| self.repos.get(i).map(|r| (i, r.full_path.clone())))
                .collect()
        } else {
            self.current_repo_index()
                .and_then(|i| self.repos.get(i).map(|r| vec![(i, r.full_path.clone())]))
                .unwrap_or_default()
        };

        if targets.is_empty() {
            return;
        }

        spawn_status_workers(targets, tx, WORKER_CONCURRENCY);
    }

    /// Drain all pending status updates from the channel without blocking.
    fn drain_status(&mut self) {
        let rx = match self.status_rx.as_mut() {
            Some(rx) => rx,
            None => return,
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
                    self.errors.push((name, message));
                    if self.errors.len() > 100 {
                        self.errors.remove(0);
                    }
                }
                StatusUpdate::DiscoveryProgress { found } => {
                    self.discovery_count = found;
                }
                StatusUpdate::DiscoveryError { path, message } => {
                    self.errors.push((path, message));
                    if self.errors.len() > 100 {
                        self.errors.remove(0);
                    }
                }
            }
        }
    }

    fn draw(&self, frame: &mut Frame) {
        let area = frame.area();

        // If there's footer text, reserve the bottom row.
        let footer = self.footer_text();
        let (main_area, footer_area) = if footer.is_some() {
            let chunks = ratatui::layout::Layout::vertical([
                ratatui::layout::Constraint::Min(0),
                ratatui::layout::Constraint::Length(1),
            ])
            .split(area);
            (chunks[0], Some(chunks[1]))
        } else {
            (area, None)
        };

        match self.view {
            View::Flat => ui::list::draw(frame, main_area, self),
            View::Tree => ui::tree::draw(frame, main_area, self),
        }

        if let (Some(fa), Some(text)) = (footer_area, &footer) {
            ui::render_footer(frame, fa, text);
        }

        if self.show_help {
            ui::popup::help(frame, area, &self.keymap);
        }
        if self.show_errors && !self.errors.is_empty() {
            ui::popup::errors(frame, area, &self.errors);
        }
    }

    /// Build the footer status line, if there's anything to show.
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
            let n = self.in_flight.len();
            parts.push(format!("{} {} operation(s) in progress...", spinner, n));
        } else if let Some(done_at) = self.operations_done_at {
            // Linger: show confirmation briefly after the last operation finishes.
            let elapsed = SystemTime::now()
                .duration_since(done_at)
                .unwrap_or_default();
            if elapsed < Duration::from_millis(1500) {
                parts.push("✓ Done".into());
            }
        }

        if !self.errors.is_empty() {
            let last = self.errors.last().unwrap();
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

    /// Return an animated spinner character based on wall-clock time.
    fn spinner_char(&self) -> char {
        const SPINNER: &[char] = &['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
        let dur = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        SPINNER[(dur.as_millis() / 120) as usize % SPINNER.len()]
    }

    /// Re-clamp selection after a filter change, rebuilding the tree if needed.
    fn after_filter_change(&mut self) {
        if self.view == View::Tree {
            self.rebuild_tree();
        } else {
            self.clamp_selection();
        }
    }

    fn handle_key(&mut self, key: KeyEvent) {
        // When help or error popup is open, any key dismisses it.
        if self.show_help {
            self.show_help = false;
            return;
        }
        if self.show_errors {
            self.show_errors = false;
            return;
        }

        // Filter mode: capture keystrokes; Esc clears, Enter confirms.
        if self.filtering {
            match key.code {
                KeyCode::Esc => {
                    self.filter.clear();
                    self.filtering = false;
                    self.after_filter_change();
                    return;
                }
                KeyCode::Enter => {
                    self.filtering = false;
                    self.after_filter_change();
                    return;
                }
                KeyCode::Backspace => {
                    self.filter.pop();
                    self.after_filter_change();
                    return;
                }
                KeyCode::Char(c) => {
                    self.filter.push(c);
                    self.after_filter_change();
                    return;
                }
                // Any other key exits filter mode and processes normally.
                _ => {
                    self.filtering = false;
                    self.after_filter_change();
                }
            }
        }

        match key.code {
            _ => {
                let action = self.keymap.get(&key.code).cloned();
                match action {
                    Some(Action::Quit) => {
                        if !self.filter.is_empty() {
                            self.filter.clear();
                            self.after_filter_change();
                        } else {
                            self.running = false;
                        }
                    }
                    Some(Action::NavigateDown) => self.move_selection(1),
                    Some(Action::NavigateUp) => self.move_selection(-1),
                    Some(Action::JumpTop) => self.jump_top(),
                    Some(Action::JumpBottom) => self.jump_bottom(),
                    Some(Action::EnterRepo) => self.enter_repo(),
                    Some(Action::Help) => self.show_help = true,
                    Some(Action::ShowErrors) => {
                        if !self.errors.is_empty() {
                            self.show_errors = true;
                        }
                    }
                    Some(Action::TreeExpand) => {
                        if self.view == View::Tree {
                            self.tree_expand();
                        }
                    }
                    Some(Action::TreeCollapse) => {
                        if self.view == View::Tree {
                            self.tree_collapse();
                        }
                    }
                    Some(Action::Filter) => {
                        self.filter.clear();
                        self.filtering = true;
                    }
                    Some(Action::ToggleView) => {
                        self.view.toggle();
                        if self.view == View::Tree {
                            if self.tree_nodes.is_empty() {
                                self.rebuild_tree();
                            } else {
                                self.rebuild_tree_flat();
                            }
                            // Try to select the same repo we had in flat view.
                            if let Some(pos) = self
                                .tree_flat
                                .iter()
                                .position(|n| n.repo_index == Some(self.selected_index))
                            {
                                self.tree_selected = pos;
                            } else if !self.tree_flat.is_empty() {
                                self.tree_selected = 0;
                            }
                        } else {
                            // Switching to flat: carry the repo index back.
                            if let Some(idx) = self
                                .tree_flat
                                .get(self.tree_selected)
                                .and_then(|n| n.repo_index)
                            {
                                self.selected_index = idx;
                            }
                            self.clamp_selection();
                        }
                    }
                    Some(Action::FetchSelected) => self.spawn_fetch(false),
                    Some(Action::FetchAll) => self.spawn_fetch(true),
                    Some(Action::PullSelected) => self.spawn_pull(false),
                    Some(Action::PullAll) => self.spawn_pull(true),
                    Some(Action::RefreshSelected) => self.spawn_refresh(false),
                    Some(Action::RefreshAll) => self.spawn_refresh(true),
                    Some(Action::Shell { command, blocking }) => {
                        if let Some(idx) = self.current_repo_index() {
                            if let Some(repo) = self.repos.get(idx) {
                                self.pending_spawn = Some(PendingSpawn {
                                    cwd: repo.full_path.clone(),
                                    command,
                                    blocking,
                                });
                            }
                        }
                    }
                    None => {}
                }
            }
        }
    }

    fn move_selection(&mut self, delta: isize) {
        if self.view == View::Tree {
            if self.tree_flat.is_empty() {
                self.tree_selected = 0;
                return;
            }
            let new = (self.tree_selected as isize + delta)
                .clamp(0, self.tree_flat.len() as isize - 1) as usize;
            self.tree_selected = new;
            return;
        }
        let indices = self.filtered_indices();
        if indices.is_empty() {
            self.selected_index = 0;
            return;
        }
        let pos = indices.iter().position(|&i| i == self.selected_index);
        let new_pos = match pos {
            Some(p) => {
                let n = p as isize + delta;
                n.clamp(0, indices.len() as isize - 1) as usize
            }
            None => 0,
        };
        self.selected_index = indices[new_pos];
    }

    /// Returns indices of repos matching the current filter.
    /// Case-insensitive substring match on display name and full path.
    pub fn filtered_indices(&self) -> Vec<usize> {
        if self.filter.is_empty() {
            return (0..self.repos.len()).collect();
        }
        let f = self.filter.to_lowercase();
        self.repos
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                r.display_name.to_lowercase().contains(&f)
                    || r.full_path
                        .display()
                        .to_string()
                        .to_lowercase()
                        .contains(&f)
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// Ensure selected_index points to a repo in the filtered set.
    fn clamp_selection(&mut self) {
        if self.view == View::Tree {
            if self.tree_flat.is_empty() {
                self.tree_selected = 0;
            } else if self.tree_selected >= self.tree_flat.len() {
                self.tree_selected = self.tree_flat.len() - 1;
            }
            return;
        }
        let indices = self.filtered_indices();
        if indices.is_empty() {
            self.selected_index = 0;
        } else if !indices.contains(&self.selected_index) {
            self.selected_index = indices[0];
        }
    }

    /// Jump to the first repo (respects filter).
    fn jump_top(&mut self) {
        if self.view == View::Tree {
            self.tree_selected = 0;
            return;
        }
        let indices = self.filtered_indices();
        if !indices.is_empty() {
            self.selected_index = indices[0];
        }
    }

    /// Jump to the last repo (respects filter).
    fn jump_bottom(&mut self) {
        if self.view == View::Tree {
            if !self.tree_flat.is_empty() {
                self.tree_selected = self.tree_flat.len() - 1;
            }
            return;
        }
        let indices = self.filtered_indices();
        if let Some(&last) = indices.last() {
            self.selected_index = last;
        }
    }

    /// Write the selected repo path to outfile and exit (for shell cd).
    fn enter_repo(&mut self) {
        if let Some(idx) = self.current_repo_index() {
            if let Some(repo) = self.repos.get(idx) {
                if let Some(ref outfile) = self.outfile {
                    let _ = std::fs::write(outfile, repo.full_path.display().to_string());
                }
            }
        }
        self.running = false;
    }

    // ── View-aware repo lookup ───────────────────────────────────

    fn current_repo_index(&self) -> Option<usize> {
        match self.view {
            View::Flat => self
                .repos
                .get(self.selected_index)
                .map(|_| self.selected_index),
            View::Tree => self
                .tree_flat
                .get(self.tree_selected)
                .and_then(|n| n.repo_index),
        }
    }

    fn visible_repo_indices(&self) -> Vec<usize> {
        match self.view {
            View::Flat => self.filtered_indices(),
            View::Tree => self.tree_flat.iter().filter_map(|n| n.repo_index).collect(),
        }
    }

    // ── Tree view helpers ────────────────────────────────────────

    fn rebuild_tree(&mut self) {
        let indices: Vec<usize> = if self.filter.is_empty() {
            (0..self.repos.len()).collect()
        } else {
            self.filtered_indices()
        };
        let repos: Vec<(usize, &RepoEntry)> =
            indices.iter().map(|&i| (i, &self.repos[i])).collect();
        self.tree_nodes = tree_mod::build_tree(&repos);
        self.rebuild_tree_flat();

        // Clamp selection.
        if self.tree_flat.is_empty() {
            self.tree_selected = 0;
        } else if self.tree_selected >= self.tree_flat.len() {
            self.tree_selected = self.tree_flat.len() - 1;
        }
    }

    fn rebuild_tree_flat(&mut self) {
        self.tree_flat = tree_mod::flatten(&self.tree_nodes, &self.tree_collapsed, "");
    }

    fn tree_expand(&mut self) {
        let node = match self.tree_flat.get(self.tree_selected) {
            Some(n) if n.is_dir && !n.expanded => n.clone(),
            _ => return,
        };
        self.tree_collapsed.remove(&node.path);
        self.rebuild_tree_flat();
        // Select first child — the node right after this dir.
        if let Some(pos) = self.find_dir_pos(&node.path) {
            self.tree_selected = (pos + 1).min(self.tree_flat.len().saturating_sub(1));
        }
    }

    fn tree_collapse(&mut self) {
        let target = self.collapse_target_path();
        if let Some(path) = target {
            self.tree_collapsed.insert(path.clone());
            self.rebuild_tree_flat();
            if let Some(pos) = self.find_dir_pos(&path) {
                self.tree_selected = pos;
            }
        }
    }

    /// Which dir path should be collapsed, given the current selection?
    fn collapse_target_path(&self) -> Option<String> {
        let node = self.tree_flat.get(self.tree_selected)?;
        if node.is_dir {
            if node.expanded {
                Some(node.path.clone())
            } else {
                // Already collapsed: collapse its parent.
                self.find_parent_dir_path(self.tree_selected)
            }
        } else {
            // Repo leaf: collapse parent.
            self.find_parent_dir_path(self.tree_selected)
        }
    }

    /// Walk backward from `idx` to find the nearest ancestor dir.
    fn find_parent_dir_path(&self, idx: usize) -> Option<String> {
        let node = self.tree_flat.get(idx)?;
        for i in (0..idx).rev() {
            if let Some(n) = self.tree_flat.get(i) {
                if n.is_dir && n.depth < node.depth {
                    return Some(n.path.clone());
                }
            }
        }
        None
    }

    fn find_dir_pos(&self, path: &str) -> Option<usize> {
        self.tree_flat
            .iter()
            .position(|n| n.is_dir && n.path == path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discovery::DirtyStatus;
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

    /// Build an App with the given display-name/path pairs.
    fn app_with_repos(names: &[(&str, &str)]) -> App {
        let config = Config::default();
        let mut app = App::new(config, None);
        for (name, path_str) in names {
            app.repos.push(RepoEntry {
                display_name: name.to_string(),
                full_path: PathBuf::from(path_str),
                branch: None,
                ahead_behind: None,
                dirty: DirtyStatus::default(),
                stash_count: None,
                last_fetch: None,
            });
        }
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
        assert_eq!(app.filtered_indices(), vec![0, 1, 2]);
    }

    #[test]
    fn filter_exact_display_name() {
        let app = app_with_repos(&[
            ("alpha", "/home/user/code/alpha"),
            ("beta", "/home/user/code/beta"),
        ]);
        let mut app = app;
        app.filter = "beta".into();
        assert_eq!(app.filtered_indices(), vec![1]);
    }

    #[test]
    fn filter_case_insensitive_display_name() {
        let app = app_with_repos(&[
            ("Alpha", "/home/user/code/alpha"),
            ("BETA", "/home/user/code/beta"),
        ]);
        let mut app = app;
        app.filter = "beta".into();
        assert_eq!(app.filtered_indices(), vec![1]);
    }

    #[test]
    fn filter_substring_display_name() {
        let app = app_with_repos(&[
            ("workspace-browser", "/home/user/code/workspace-browser"),
            ("workspace-api", "/home/user/code/workspace-api"),
            ("other-thing", "/home/user/code/other-thing"),
        ]);
        let mut app = app;
        app.filter = "workspace".into();
        assert_eq!(app.filtered_indices(), vec![0, 1]);
    }

    #[test]
    fn filter_by_path() {
        let app = app_with_repos(&[
            ("foo", "/home/user/work/foo"),
            ("bar", "/home/user/personal/bar"),
        ]);
        let mut app = app;
        app.filter = "personal".into();
        assert_eq!(app.filtered_indices(), vec![1]);
    }

    #[test]
    fn filter_case_insensitive_path() {
        let app = app_with_repos(&[("repo", "/home/user/GitHub/org/repo")]);
        let mut app = app;
        app.filter = "github".into();
        assert_eq!(app.filtered_indices(), vec![0]);
    }

    #[test]
    fn filter_no_matches() {
        let app = app_with_repos(&[
            ("alpha", "/home/user/code/alpha"),
            ("beta", "/home/user/code/beta"),
        ]);
        let mut app = app;
        app.filter = "zzz".into();
        assert!(app.filtered_indices().is_empty());
    }

    #[test]
    fn tree_rebuild_on_filter_clear() {
        // Repos with mixed hierarchy: one nested, two flat.
        let mut app = app_with_repos(&[
            ("GitHub/jdiamond/ccrpg", "/home/code/GitHub/jdiamond/ccrpg"),
            ("companions", "/home/code/companions"),
            ("beatgen", "/home/code/beatgen"),
        ]);

        // Switch to tree view — triggers rebuild.
        app.view = View::Tree;
        app.rebuild_tree();
        assert_eq!(app.tree_flat.len(), 5); // GitHub dir, jdiamond dir, ccrpg, companions, beatgen

        // Apply filter — only ccrpg matches.
        app.filter = "ccrpg".into();
        app.rebuild_tree();
        assert_eq!(app.tree_flat.len(), 3); // GitHub dir, jdiamond dir, ccrpg

        // Clear filter — all repos should come back.
        app.filter.clear();
        app.rebuild_tree();
        assert_eq!(app.tree_flat.len(), 5);

        // Verify root-level repos are present.
        let names: Vec<&str> = app
            .tree_flat
            .iter()
            .filter_map(|n| {
                if let Some(i) = n.repo_index {
                    Some(app.repos[i].display_name.as_str())
                } else {
                    None
                }
            })
            .collect();
        assert!(names.contains(&"GitHub/jdiamond/ccrpg"));
        assert!(names.contains(&"companions"));
        assert!(names.contains(&"beatgen"));
    }
}
