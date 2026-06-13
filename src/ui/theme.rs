/// Theme: colors and styling for the TUI.
use ratatui::style::{Color, Modifier, Style};

pub fn header_style() -> Style {
    Style::default()
        .fg(Color::Cyan)
        .add_modifier(Modifier::BOLD)
}

pub fn selected_style() -> Style {
    Style::default()
        .fg(Color::Black)
        .bg(Color::Cyan)
        .add_modifier(Modifier::BOLD)
}

pub fn popup_border_style() -> Style {
    Style::default().fg(Color::Yellow)
}

/// Status indicator colors.
pub fn dirty_modified_style() -> Style {
    Style::default().fg(Color::Yellow)
}

pub fn dirty_staged_style() -> Style {
    Style::default().fg(Color::Green)
}

pub fn dirty_conflict_style() -> Style {
    Style::default().fg(Color::Red)
}

pub fn branch_style() -> Style {
    Style::default().fg(Color::Magenta)
}
