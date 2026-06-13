/// Top-level App struct and event loop.
///
/// Orchestrates: discovery → status → render → input.
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind};
use ratatui::{DefaultTerminal, Frame};

use crate::config::Config;
use crate::discovery::{self, RepoEntry};
use crate::git::StatusUpdate;
use crate::keymap::{self, Action};
use crate::ui;
use crate::ui::tree::{self as tree_mod, FlatNode, TreeNode};
use crate::workers;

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
    blocking: bool,
}

pub(crate) enum ViewState {
    Flat {
        selected: usize,
    },
    Tree {
        nodes: Vec<TreeNode>,
        flat: Vec<FlatNode>,
        selected: usize,
        collapsed: HashSet<String>,
    },
}

pub struct App {
    pub config: Config,
    pub repos: Vec<RepoEntry>,
    pub(crate) view: ViewState,
    pub filter: String,
    pub outfile: Option<PathBuf>,
    pub running: bool,
    status_tx: Option<tokio::sync::mpsc::UnboundedSender<StatusUpdate>>,
    pub status_rx: Option<tokio::sync::mpsc::UnboundedReceiver<StatusUpdate>>,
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
    pending_spawn: Option<PendingSpawn>,
    keymap: HashMap<KeyCode, Action>,
}

impl App {
    pub fn new(config: Config, outfile: Option<PathBuf>) -> Self {
        let keymap = keymap::build_keymap(&config.keybindings);
        Self {
            config,
            repos: Vec::new(),
            view: ViewState::Flat { selected: 0 },
            filter: String::new(),
            outfile,
            running: true,
            status_tx: None,
            status_rx: None,
            show_help: false,
            show_errors: false,
            filtering: false,
            in_flight: HashSet::new(),
            discovering: false,
            discovery_count: 0,
            errors: Vec::new(),
            operations_done_at: None,
            pending_spawn: None,
            keymap,
        }
    }

    pub fn is_tree_view(&self) -> bool {
        matches!(self.view, ViewState::Tree { .. })
    }

    /// The selected flat-list index (only valid in flat view).
    pub fn flat_selected(&self) -> usize {
        match &self.view {
            ViewState::Flat { selected } => *selected,
            ViewState::Tree { .. } => 0,
        }
    }

    /// The flattened tree nodes (only valid in tree view).
    pub(crate) fn tree_flat(&self) -> &[FlatNode] {
        match &self.view {
            ViewState::Tree { flat, .. } => flat,
            ViewState::Flat { .. } => &[],
        }
    }

    /// The selected tree row index (only valid in tree view).
    pub(crate) fn tree_selected_idx(&self) -> usize {
        match &self.view {
            ViewState::Tree { selected, .. } => *selected,
            ViewState::Flat { .. } => 0,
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
                while self.errors.len() > 100 {
                    self.errors.remove(0);
                }
                continue;
            }

            // Non-blocking poll: 10ms cap so status drains frequently.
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
        self.drain_status();

        if self.repos.is_empty() {
            return Ok(());
        }

        let targets: Vec<(usize, PathBuf)> = self
            .repos
            .iter()
            .enumerate()
            .map(|(i, r)| (i, r.full_path.clone()))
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

        match &self.view {
            ViewState::Flat { .. } => ui::list::draw(frame, main_area, self),
            ViewState::Tree { .. } => ui::tree::draw(frame, main_area, self),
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

    fn spinner_char(&self) -> char {
        const SPINNER: &[char] = &['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
        let dur = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        SPINNER[(dur.as_millis() / 120) as usize % SPINNER.len()]
    }

    fn after_filter_change(&mut self) {
        if self.is_tree_view() {
            self.rebuild_tree();
        } else {
            self.clamp_selection();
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
                _ => {
                    self.filtering = false;
                    self.after_filter_change();
                }
            }
        }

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
                if self.is_tree_view() {
                    self.tree_expand();
                }
            }
            Some(Action::TreeCollapse) => {
                if self.is_tree_view() {
                    self.tree_collapse();
                }
            }
            Some(Action::Filter) => {
                self.filtering = true;
                self.after_filter_change();
            }
            Some(Action::ToggleView) => self.toggle_view(),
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

    fn toggle_view(&mut self) {
        if matches!(self.view, ViewState::Flat { .. }) {
            let flat_selected = self.flat_selected();
            self.view = ViewState::Tree {
                nodes: Vec::new(),
                flat: Vec::new(),
                selected: 0,
                collapsed: HashSet::new(),
            };
            self.rebuild_tree();
            if let ViewState::Tree { flat, selected, .. } = &mut self.view {
                if let Some(pos) = flat
                    .iter()
                    .position(|n| n.repo_index == Some(flat_selected))
                {
                    *selected = pos;
                } else if !flat.is_empty() {
                    *selected = 0;
                }
            }
        } else {
            let repo_idx = match &self.view {
                ViewState::Tree { flat, selected, .. } => {
                    flat.get(*selected).and_then(|n| n.repo_index)
                }
                _ => None,
            };
            self.view = ViewState::Flat {
                selected: repo_idx.unwrap_or(0),
            };
            self.clamp_selection();
        }
    }

    fn move_selection(&mut self, delta: isize) {
        if matches!(self.view, ViewState::Tree { .. }) {
            if let ViewState::Tree { flat, selected, .. } = &mut self.view {
                *selected = if flat.is_empty() {
                    0
                } else {
                    (*selected as isize + delta).clamp(0, flat.len() as isize - 1) as usize
                };
            }
            return;
        }
        let current = self.flat_selected();
        let indices = self.filtered_indices();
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
        if let ViewState::Flat { selected } = &mut self.view {
            *selected = new_selected;
        }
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

    fn clamp_selection(&mut self) {
        if matches!(self.view, ViewState::Tree { .. }) {
            if let ViewState::Tree { flat, selected, .. } = &mut self.view {
                if flat.is_empty() {
                    *selected = 0;
                } else if *selected >= flat.len() {
                    *selected = flat.len() - 1;
                }
            }
            return;
        }
        let current = self.flat_selected();
        let indices = self.filtered_indices();
        let new_selected = if indices.is_empty() {
            0
        } else if !indices.contains(&current) {
            indices[0]
        } else {
            current
        };
        if let ViewState::Flat { selected } = &mut self.view {
            *selected = new_selected;
        }
    }

    fn jump_top(&mut self) {
        if matches!(self.view, ViewState::Tree { .. }) {
            if let ViewState::Tree { selected, .. } = &mut self.view {
                *selected = 0;
            }
            return;
        }
        let indices = self.filtered_indices();
        if let Some(&first) = indices.first() {
            if let ViewState::Flat { selected } = &mut self.view {
                *selected = first;
            }
        }
    }

    fn jump_bottom(&mut self) {
        if matches!(self.view, ViewState::Tree { .. }) {
            if let ViewState::Tree { flat, selected, .. } = &mut self.view {
                if !flat.is_empty() {
                    *selected = flat.len() - 1;
                }
            }
            return;
        }
        let indices = self.filtered_indices();
        if let Some(&last) = indices.last() {
            if let ViewState::Flat { selected } = &mut self.view {
                *selected = last;
            }
        }
    }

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
        match &self.view {
            ViewState::Flat { selected } => self.repos.get(*selected).map(|_| *selected),
            ViewState::Tree { flat, selected, .. } => {
                flat.get(*selected).and_then(|n| n.repo_index)
            }
        }
    }

    fn visible_repo_indices(&self) -> Vec<usize> {
        match &self.view {
            ViewState::Flat { .. } => self.filtered_indices(),
            ViewState::Tree { flat, .. } => flat.iter().filter_map(|n| n.repo_index).collect(),
        }
    }

    fn build_targets(&self, all: bool) -> Vec<(usize, PathBuf)> {
        if all {
            self.visible_repo_indices()
                .into_iter()
                .filter_map(|i| self.repos.get(i).map(|r| (i, r.full_path.clone())))
                .collect()
        } else {
            self.current_repo_index()
                .and_then(|i| self.repos.get(i).map(|r| vec![(i, r.full_path.clone())]))
                .unwrap_or_default()
        }
    }

    // ── Tree view helpers ────────────────────────────────────────

    pub(crate) fn rebuild_tree(&mut self) {
        let indices: Vec<usize> = if self.filter.is_empty() {
            (0..self.repos.len()).collect()
        } else {
            self.filtered_indices()
        };
        let new_nodes = {
            let repos: Vec<(usize, &RepoEntry)> =
                indices.iter().map(|&i| (i, &self.repos[i])).collect();
            tree_mod::build_tree(&repos)
        };
        if let ViewState::Tree {
            nodes,
            flat,
            selected,
            collapsed,
        } = &mut self.view
        {
            *nodes = new_nodes;
            *flat = tree_mod::flatten(nodes, collapsed, "");
            if flat.is_empty() {
                *selected = 0;
            } else if *selected >= flat.len() {
                *selected = flat.len() - 1;
            }
        }
    }

    fn rebuild_tree_flat(&mut self) {
        if let ViewState::Tree {
            nodes,
            flat,
            collapsed,
            ..
        } = &mut self.view
        {
            *flat = tree_mod::flatten(nodes, collapsed, "");
        }
    }

    fn tree_expand(&mut self) {
        let path = {
            let ViewState::Tree { flat, selected, .. } = &self.view else {
                return;
            };
            match flat.get(*selected) {
                Some(n) if n.is_dir && !n.expanded => n.path.clone(),
                _ => return,
            }
        };
        if let ViewState::Tree { collapsed, .. } = &mut self.view {
            collapsed.remove(&path);
        }
        self.rebuild_tree_flat();
        if let Some(pos) = self.find_dir_pos(&path) {
            if let ViewState::Tree { flat, selected, .. } = &mut self.view {
                *selected = (pos + 1).min(flat.len().saturating_sub(1));
            }
        }
    }

    fn tree_collapse(&mut self) {
        let Some(path) = self.collapse_target_path() else {
            return;
        };
        if let ViewState::Tree { collapsed, .. } = &mut self.view {
            collapsed.insert(path.clone());
        }
        self.rebuild_tree_flat();
        if let Some(pos) = self.find_dir_pos(&path) {
            if let ViewState::Tree { selected, .. } = &mut self.view {
                *selected = pos;
            }
        }
    }

    fn collapse_target_path(&self) -> Option<String> {
        let (is_dir, expanded, path, idx) = match &self.view {
            ViewState::Tree { flat, selected, .. } => {
                let node = flat.get(*selected)?;
                (node.is_dir, node.expanded, node.path.clone(), *selected)
            }
            ViewState::Flat { .. } => return None,
        };
        if is_dir {
            if expanded {
                Some(path)
            } else {
                self.find_parent_dir_path(idx)
            }
        } else {
            self.find_parent_dir_path(idx)
        }
    }

    fn find_parent_dir_path(&self, idx: usize) -> Option<String> {
        let flat = match &self.view {
            ViewState::Tree { flat, .. } => flat.as_slice(),
            ViewState::Flat { .. } => return None,
        };
        let node_depth = flat.get(idx)?.depth;
        for i in (0..idx).rev() {
            if let Some(n) = flat.get(i) {
                if n.is_dir && n.depth < node_depth {
                    return Some(n.path.clone());
                }
            }
        }
        None
    }

    fn find_dir_pos(&self, path: &str) -> Option<usize> {
        let flat = match &self.view {
            ViewState::Tree { flat, .. } => flat.as_slice(),
            ViewState::Flat { .. } => return None,
        };
        flat.iter().position(|n| n.is_dir && n.path == path)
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
        let mut app = app_with_repos(&[
            ("alpha", "/home/user/code/alpha"),
            ("beta", "/home/user/code/beta"),
        ]);
        app.filter = "beta".into();
        assert_eq!(app.filtered_indices(), vec![1]);
    }

    #[test]
    fn filter_case_insensitive_display_name() {
        let mut app = app_with_repos(&[
            ("Alpha", "/home/user/code/alpha"),
            ("BETA", "/home/user/code/beta"),
        ]);
        app.filter = "beta".into();
        assert_eq!(app.filtered_indices(), vec![1]);
    }

    #[test]
    fn filter_substring_display_name() {
        let mut app = app_with_repos(&[
            ("workspace-browser", "/home/user/code/workspace-browser"),
            ("workspace-api", "/home/user/code/workspace-api"),
            ("other-thing", "/home/user/code/other-thing"),
        ]);
        app.filter = "workspace".into();
        assert_eq!(app.filtered_indices(), vec![0, 1]);
    }

    #[test]
    fn filter_by_path() {
        let mut app = app_with_repos(&[
            ("foo", "/home/user/work/foo"),
            ("bar", "/home/user/personal/bar"),
        ]);
        app.filter = "personal".into();
        assert_eq!(app.filtered_indices(), vec![1]);
    }

    #[test]
    fn filter_case_insensitive_path() {
        let mut app = app_with_repos(&[("repo", "/home/user/GitHub/org/repo")]);
        app.filter = "github".into();
        assert_eq!(app.filtered_indices(), vec![0]);
    }

    #[test]
    fn filter_no_matches() {
        let mut app = app_with_repos(&[
            ("alpha", "/home/user/code/alpha"),
            ("beta", "/home/user/code/beta"),
        ]);
        app.filter = "zzz".into();
        assert!(app.filtered_indices().is_empty());
    }

    #[test]
    fn tree_rebuild_on_filter_clear() {
        let mut app = app_with_repos(&[
            ("GitHub/jdiamond/ccrpg", "/home/code/GitHub/jdiamond/ccrpg"),
            ("companions", "/home/code/companions"),
            ("beatgen", "/home/code/beatgen"),
        ]);

        app.view = ViewState::Tree {
            nodes: Vec::new(),
            flat: Vec::new(),
            selected: 0,
            collapsed: HashSet::new(),
        };
        app.rebuild_tree();
        assert_eq!(app.tree_flat().len(), 5); // GitHub dir, jdiamond dir, ccrpg, companions, beatgen

        app.filter = "ccrpg".into();
        app.rebuild_tree();
        assert_eq!(app.tree_flat().len(), 3); // GitHub dir, jdiamond dir, ccrpg

        app.filter.clear();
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
        app.filter = "alpha".into();

        // Press "/" — should preserve filter text, just enter filtering mode.
        let key = KeyEvent::new(KeyCode::Char('/'), crossterm::event::KeyModifiers::NONE);
        app.handle_key(key);

        assert!(app.filtering, "should enter filtering mode");
        assert_eq!(app.filter, "alpha", "filter text should be preserved");
    }

    #[test]
    fn filter_pressing_slash_in_tree_view_rebuilds() {
        let mut app = app_with_repos(&[
            ("GitHub/jdiamond/ccrpg", "/code/GitHub/jdiamond/ccrpg"),
            ("companions", "/code/companions"),
            ("beatgen", "/code/beatgen"),
        ]);

        app.view = ViewState::Tree {
            nodes: Vec::new(),
            flat: Vec::new(),
            selected: 0,
            collapsed: HashSet::new(),
        };
        app.rebuild_tree();

        // Filter to just ccrpg.
        app.filter = "ccrpg".into();
        app.rebuild_tree();
        assert_eq!(app.tree_flat().len(), 3); // GitHub dir, jdiamond dir, ccrpg

        // Press "/" to re-enter filtering — should rebuild tree with
        // current filter preserved, not show stale pre-filter nodes.
        let key = KeyEvent::new(KeyCode::Char('/'), crossterm::event::KeyModifiers::NONE);
        app.handle_key(key);

        assert!(app.filtering);
        assert_eq!(app.filter, "ccrpg");
        // Tree should still reflect the filter (only ccrpg visible).
        assert_eq!(app.tree_flat().len(), 3);
    }
}
