/// Popup helpers: help screen, progress notifications, confirmations.
use ratatui::layout::{Alignment, Rect};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;

use crate::ui;

/// Show a help popup with keybindings.
pub fn help(frame: &mut Frame, _area: Rect) {
    let popup_area = centered_rect(50, 60, frame.area());
    frame.render_widget(Clear, popup_area);

    let text = [
        ("j/k or ↓/↑", "Navigate"),
        ("Enter", "Enter repo (cd + write outfile)"),
        ("g", "Launch lazygit in repo"),
        ("s", "Launch $SHELL in repo"),
        ("p", "git pull"),
        ("P", "git push"),
        ("f", "git fetch (this repo)"),
        ("F", "git fetch --all"),
        ("r", "Refresh status (this repo)"),
        ("R", "Refresh all"),
        ("/", "Filter repos by name/path"),
        ("t", "Toggle tree/flat view"),
        ("y", "Yank path to clipboard"),
        ("?", "This help"),
        ("Esc", "Clear filter / close popup"),
        ("q", "Quit"),
    ];

    let body: String = text
        .iter()
        .map(|(key, desc)| format!("  {:12}  {}", key, desc))
        .collect::<Vec<_>>()
        .join("\n");

    let paragraph = Paragraph::new(body)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Keybindings ")
                .style(ui::theme::popup_border_style()),
        )
        .alignment(Alignment::Left)
        .wrap(Wrap { trim: true });

    frame.render_widget(paragraph, popup_area);
}

/// Show a generic status/confirmation popup.
pub fn message(frame: &mut Frame, title: &str, body: &str) {
    let popup_area = centered_rect(50, 30, frame.area());
    frame.render_widget(Clear, popup_area);

    let paragraph = Paragraph::new(body.to_string())
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" {} ", title))
                .style(ui::theme::popup_border_style()),
        )
        .alignment(Alignment::Center)
        .wrap(Wrap { trim: true });

    let v_center = ratatui::layout::Layout::vertical([
        ratatui::layout::Constraint::Fill(1),
        ratatui::layout::Constraint::Length(3),
        ratatui::layout::Constraint::Fill(1),
    ])
    .split(popup_area);
    frame.render_widget(paragraph, v_center[1]);
}

/// Compute a centered rectangle of given percentage size within `area`.
fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let popup_width = (area.width * percent_x / 100).min(area.width);
    let popup_height = (area.height * percent_y / 100).min(area.height);
    let x = area.x + (area.width.saturating_sub(popup_width)) / 2;
    let y = area.y + (area.height.saturating_sub(popup_height)) / 2;
    Rect::new(x, y, popup_width, popup_height)
}
