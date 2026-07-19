/// UI module: views and helpers.
pub mod list;
pub mod popup;
pub mod theme;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::widgets::{Block, Borders, Paragraph, Row};

pub(crate) const TABLE_WIDTHS: [Constraint; 5] = [
    Constraint::Percentage(52),
    Constraint::Percentage(20),
    Constraint::Percentage(12),
    Constraint::Percentage(8),
    Constraint::Percentage(8),
];

pub(crate) fn table_header() -> Row<'static> {
    Row::new(["Name", "Branch", "Ahead/Behind", "Dirty", "Stash"]).style(theme::header_style())
}

/// Format an `Option<(behind, ahead)>` count pair into a human-readable string.
/// Returns `"—"` for even/no-upstream, arrows with counts otherwise.
pub fn format_ahead_behind(counts: Option<(i32, i32)>) -> String {
    match counts {
        None => String::new(),
        Some((0, 0)) => "—".into(),
        Some((0, b)) => format!("↓{}", b),
        Some((a, 0)) => format!("↑{}", a),
        Some((a, b)) => format!("↑{} ↓{}", a, b),
    }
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
                "No repos found. Configure roots in ~/.config/portal/config.toml",
            );
        }
        true
    } else {
        false
    }
}

pub(crate) fn view_title(app: &crate::app::App, count: usize, suffix: &str) -> String {
    if !app.filtering && app.filter_text().is_empty() {
        format!(" Portal — {} repos{} ", app.repos.len(), suffix)
    } else {
        format!(" Portal — {} / {} repos{} ", count, app.repos.len(), suffix)
    }
}

/// Draw the status bar (always visible).
pub fn render_status_bar(
    frame: &mut Frame,
    area: Rect,
    app: &crate::app::App,
    dynamic_text: Option<&str>,
) {
    if app.filtering {
        let layout = Layout::horizontal([
            Constraint::Length("Filter: ".len() as u16),
            Constraint::Min(1),
        ])
        .split(area);
        let label = Paragraph::new("Filter: ").style(theme::footer_style());
        frame.render_widget(label, layout[0]);
        frame.render_widget(&app.filter_textarea, layout[1]);
        return;
    }

    let mut parts = Vec::new();
    if !app.filter_text().is_empty() {
        parts.push(format!("Filter: {}", app.filter_text()));
    }
    if let Some(text) = dynamic_text {
        parts.push(text.to_string());
    }
    if !parts.is_empty() {
        let text = parts.join(" │ ");
        let paragraph = Paragraph::new(text).style(theme::footer_style());
        frame.render_widget(paragraph, area);
    }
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
