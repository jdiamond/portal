/// Popup helpers: help screen, progress notifications, confirmations.
use std::collections::{HashMap, VecDeque};

use crossterm::event::KeyCode;
use ratatui::Frame;
use ratatui::layout::{Alignment, Rect};
use ratatui::widgets::{Block, Borders, Clear, Padding, Paragraph, Wrap};

use crate::keymap::{self, Action};
use crate::ui;

/// Show a help popup with keybindings from the live keymap.
pub fn help(frame: &mut Frame, _area: Rect, keymap: &HashMap<KeyCode, Action>) {
    let popup_area = centered_rect(52, 65, frame.area());
    frame.render_widget(Clear, popup_area);

    let sections = keymap::help_entries(keymap);
    let mut lines: Vec<String> = Vec::new();
    for (i, section) in sections.iter().enumerate() {
        if i > 0 {
            lines.push(String::new());
        }
        lines.push(format!("  {}", section.label));
        for (key, desc) in &section.entries {
            lines.push(format!("    {:12}  {}", key, desc));
        }
    }
    let body = lines.join("\n");

    let paragraph = Paragraph::new(body)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .padding(Padding::new(1, 1, 0, 0))
                .title(" Keybindings ")
                .style(ui::theme::popup_border_style()),
        )
        .alignment(Alignment::Left)
        .wrap(Wrap { trim: true });

    frame.render_widget(paragraph, popup_area);
}

/// Show an error log popup with recent errors.
pub fn errors(frame: &mut Frame, area: Rect, errors: &VecDeque<(String, String)>) {
    if errors.is_empty() {
        return;
    }

    let popup_area = centered_rect(60, 70, area);
    frame.render_widget(Clear, popup_area);

    let body: String = errors
        .iter()
        .rev()
        .take(30)
        .enumerate()
        .map(|(i, (name, msg))| {
            let num = errors.len() - i;
            format!("  {}. {}: {}", num, name, msg)
        })
        .collect::<Vec<_>>()
        .join("\n");

    let paragraph = Paragraph::new(body)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .padding(Padding::new(1, 1, 0, 0))
                .title(" Errors (press any key to dismiss) ")
                .style(ui::theme::error_border_style()),
        )
        .wrap(Wrap { trim: false });

    frame.render_widget(paragraph, popup_area);
}

/// Compute a centered rectangle of given percentage size within `area`.
fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let popup_width = (area.width * percent_x / 100).min(area.width);
    let popup_height = (area.height * percent_y / 100).min(area.height);
    let x = area.x + (area.width.saturating_sub(popup_width)) / 2;
    let y = area.y + (area.height.saturating_sub(popup_height)) / 2;
    Rect::new(x, y, popup_width, popup_height)
}
