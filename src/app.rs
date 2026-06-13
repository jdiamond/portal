/// Top-level App struct and event loop.
///
/// Orchestrates: discovery → status → render → input.
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind};
use ratatui::{DefaultTerminal, Frame};

use crate::config::Config;
use crate::discovery::{self, RepoEntry};
use crate::git::StatusUpdate;
use crate::ui::{self, View};

const WORKER_CONCURRENCY: usize = 8;

pub struct App {
    pub config: Config,
    pub repos: Vec<RepoEntry>,
    pub view: View,
    pub filter: String,
    pub outfile: Option<PathBuf>,
    pub running: bool,
    pub status_rx: Option<tokio::sync::mpsc::UnboundedReceiver<StatusUpdate>>,
    pub selected_index: usize,
}

impl App {
    pub fn new(config: Config, outfile: Option<PathBuf>) -> Self {
        Self {
            config,
            repos: Vec::new(),
            view: View::Flat,
            filter: String::new(),
            outfile,
            running: true,
            status_rx: None,
            selected_index: 0,
        }
    }

    /// Run the main event loop.
    pub async fn run(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        self.start_discovery().await?;

        while self.running {
            terminal.draw(|frame| self.draw(frame))?;
            self.drain_status();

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
        self.repos = discovery::discover(&self.config).unwrap_or_default();

        if self.repos.is_empty() {
            return Ok(());
        }

        // Clone the list for the background task; indices match self.repos.
        let repos = self.repos.clone();

        // Unbounded channel: workers push status updates, main loop drains them.
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        self.status_rx = Some(rx);

        tokio::spawn(async move {
            let semaphore = Arc::new(tokio::sync::Semaphore::new(WORKER_CONCURRENCY));
            let mut handles = Vec::with_capacity(repos.len());

            for (i, repo) in repos.iter().enumerate() {
                let tx = tx.clone();
                let repo_path = repo.full_path.clone();
                let sem = semaphore.clone();

                let handle = tokio::spawn(async move {
                    let _permit = sem.acquire().await.unwrap();

                    // Local status: branch, dirty, stash.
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

                    // Remote status: ahead/behind (returns "—" if no upstream).
                    if let Ok(ahead_behind) = RepoEntry::refresh_remote(&repo_path).await {
                        let _ = tx.send(StatusUpdate::Remote {
                            index: i,
                            ahead_behind,
                        });
                    }
                });
                handles.push(handle);
            }

            // Wait for all workers to finish (best-effort, don't hold the runtime).
            for handle in handles {
                let _ = handle.await;
            }
        });

        Ok(())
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
                StatusUpdate::Remote { index, ahead_behind } => {
                    if let Some(repo) = self.repos.get_mut(index) {
                        repo.ahead_behind = Some(ahead_behind);
                    }
                }
                StatusUpdate::FetchComplete { index, success: _ } => {
                    if let Some(repo) = self.repos.get_mut(index) {
                        repo.last_fetch = Some("just now".into());
                    }
                }
            }
        }
    }

    fn draw(&self, frame: &mut Frame) {
        let area = frame.area();
        match self.view {
            View::Flat => ui::list::draw(frame, area, self),
            View::Tree => ui::tree::draw(frame, area, self),
        }
    }

    fn handle_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('q') => {
                self.running = false;
            }
            KeyCode::Esc => {
                self.running = false;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_selection(1);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_selection(-1);
            }
            KeyCode::Char('t') => {
                self.view.toggle();
            }
            KeyCode::Char('/') => {
                // TODO: enter filter mode
            }
            KeyCode::Enter => {
                self.enter_repo();
            }
            _ => {}
        }
    }

    fn move_selection(&mut self, delta: isize) {
        if self.repos.is_empty() {
            self.selected_index = 0;
            return;
        }
        let max = self.repos.len() - 1;
        let new = self.selected_index as isize + delta;
        self.selected_index = new.clamp(0, max as isize) as usize;
    }

    /// Write the selected repo path to outfile and exit (for shell cd).
    fn enter_repo(&mut self) {
        if let Some(repo) = self.repos.get(self.selected_index) {
            if let Some(ref outfile) = self.outfile {
                // Best effort: write path for shell wrapper to read.
                let _ = std::fs::write(outfile, repo.full_path.display().to_string());
            }
        }
        self.running = false;
    }
}
