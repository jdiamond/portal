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

pub fn footer_style() -> Style {
    Style::default().fg(Color::White).bg(Color::DarkGray)
}

pub fn error_border_style() -> Style {
    Style::default().fg(Color::Red)
}

pub fn tree_dir_style() -> Style {
    Style::default()
        .fg(Color::Gray)
        .add_modifier(Modifier::BOLD)
}

pub fn filter_bar_style() -> Style {
    Style::default().fg(Color::White).bg(Color::DarkGray)
}
