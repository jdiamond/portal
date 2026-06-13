/// UI module: views and helpers.
pub mod list;
pub mod popup;
pub mod theme;
pub mod tree;

use ratatui::Frame;
use ratatui::widgets::{Block, Borders, Paragraph};

/// Which view mode we're in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Flat,
    Tree,
}

impl View {
    pub fn toggle(&mut self) {
        match self {
            View::Flat => *self = View::Tree,
            View::Tree => *self = View::Flat,
        }
    }
}

/// Draw a small centered message (for empty states, loading, errors).
pub fn centered_message(frame: &mut Frame, area: ratatui::layout::Rect, message: &str) {
    let block = Block::default().borders(Borders::NONE);
    let paragraph = Paragraph::new(message.to_string()).block(block);
    let v_center = ratatui::layout::Layout::vertical([
        ratatui::layout::Constraint::Fill(1),
        ratatui::layout::Constraint::Length(1),
        ratatui::layout::Constraint::Fill(1),
    ])
    .split(area);
    frame.render_widget(paragraph, v_center[1]);
}
