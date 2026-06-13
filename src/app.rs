/// Top-level App struct and event loop.
///
/// Orchestrates: discovery → status → render → input.
use std::path::PathBuf;

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind};
use ratatui::{DefaultTerminal, Frame};

use crate::config::Config;
use crate::discovery::RepoEntry;
use crate::git::StatusUpdate;
use crate::ui::{self, View};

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
            self.handle_events()?;
        }

        Ok(())
    }

    /// Kick off background discovery + status tasks.
    async fn start_discovery(&mut self) -> Result<()> {
        // TODO: scan roots, populate self.repos, spawn git workers
        Ok(())
    }

    fn draw(&self, frame: &mut Frame) {
        let area = frame.area();
        match self.view {
            View::Flat => ui::list::draw(frame, area, self),
            View::Tree => ui::tree::draw(frame, area, self),
        }
    }

    fn handle_events(&mut self) -> Result<()> {
        if let Event::Key(key) = event::read()? {
            if key.kind == KeyEventKind::Press {
                self.handle_key(key);
            }
        }
        Ok(())
    }

    fn handle_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => {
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
