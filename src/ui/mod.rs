/// UI module: views and helpers.
pub mod list;
pub mod popup;
pub mod theme;
pub mod tree;

use ratatui::Frame;
use ratatui::layout::{Constraint, Rect};
use ratatui::widgets::{Block, Borders, Paragraph, Row};

pub(crate) const TABLE_WIDTHS: [Constraint; 6] = [
    Constraint::Percentage(35),
    Constraint::Percentage(20),
    Constraint::Percentage(12),
    Constraint::Percentage(8),
    Constraint::Percentage(8),
    Constraint::Percentage(17),
];

pub(crate) fn table_header() -> Row<'static> {
    Row::new(["Name", "Branch", "Ahead/Behind", "Dirty", "Stash", "Fetch"])
        .style(theme::header_style())
}

pub(crate) fn stash_display(count: Option<usize>) -> String {
    count
        .filter(|&n| n > 0)
        .map(|n| n.to_string())
        .unwrap_or_default()
}

pub(crate) fn draw_empty_state(frame: &mut Frame, area: Rect, app: &crate::app::App) -> bool {
    if app.repos.is_empty() {
        if app.discovering {
            centered_message(
                frame,
                area,
                &format!(
                    "Discovering repos... ({} found so far)",
                    app.discovery_count
                ),
            );
        } else {
            centered_message(
                frame,
                area,
                "No repos found. Configure roots in ~/.config/workspace-browser/config.toml",
            );
        }
        true
    } else {
        false
    }
}

pub(crate) fn title_string(
    count: usize,
    total: usize,
    filter: &str,
    filtering: bool,
    suffix: &str,
) -> String {
    let cursor = if filtering { "│" } else { "" };
    if filter.is_empty() && !filtering {
        format!(" Workspace Browser — {} repos{} ", total, suffix)
    } else {
        format!(
            " Workspace Browser — {} / {} repos [filter: {}{}]{} ",
            count, total, filter, cursor, suffix
        )
    }
}

/// Draw a one-line footer / status bar.
pub fn render_footer(frame: &mut Frame, area: Rect, text: &str) {
    let paragraph = Paragraph::new(text.to_string()).style(theme::footer_style());
    frame.render_widget(paragraph, area);
}

/// Compact dirty indicator: `M` for modified, `S` for staged, `U` for untracked, `!` for conflicts.
pub(crate) fn dirty_indicator(d: &crate::discovery::DirtyStatus) -> String {
    let mut s = String::new();
    if d.staged {
        s.push('S');
    }
    if d.modified {
        s.push('M');
    }
    if d.untracked {
        s.push('U');
    }
    if d.conflicts {
        s.push('!');
    }
    if s.is_empty() {
        s.push('·');
    }
    s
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
