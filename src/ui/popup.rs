/// Popup helpers: help screen, progress notifications, confirmations.
use std::collections::{HashMap, VecDeque};

use crossterm::event::KeyCode;
use ratatui::Frame;
use ratatui::layout::{Alignment, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Clear, List, ListItem, ListState, Padding, Paragraph, Wrap,
};

use crate::keymap::{self, Action};
use crate::ui;
use crate::ui::theme::Theme;

/// Show a help popup with keybindings from the live keymap.
pub fn help(
    frame: &mut Frame,
    area: Rect,
    view_name: &str,
    global: &HashMap<KeyCode, Action>,
    view: &HashMap<KeyCode, Action>,
) {
    let sections = keymap::help_entries(view_name, global, view);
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
    // As tall as the content, within the terminal.
    let height = u16::try_from(lines.len() + 2)
        .unwrap_or(u16::MAX)
        .min(area.height);
    let width = (area.width * 60 / 100).max(60).min(area.width);
    let popup_area = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, popup_area);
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

/// Show the configured views in a selectable modal picker.
pub fn view_picker(
    frame: &mut Frame,
    area: Rect,
    view_names: &[String],
    current: usize,
    selected: usize,
    theme: &Theme,
) {
    let desired_height = (view_names.len() as u16).saturating_add(2);
    let popup_area = centered_rect_with_height(58, desired_height, area);
    frame.render_widget(Clear, popup_area);

    let items = view_names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let mut spans = vec![Span::raw(name.clone())];
            if index == current {
                spans.push(Span::styled("  (current)", theme.style("even")));
            }
            ListItem::new(Line::from(spans))
        })
        .collect::<Vec<_>>();
    let mut state = ListState::default();
    if !items.is_empty() {
        state.select(Some(selected.min(items.len() - 1)));
    }

    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .padding(Padding::new(1, 1, 0, 0))
                .title(" Views (j/k or arrows · Enter · Esc) ")
                .border_style(theme.style("border")),
        )
        .highlight_style(theme.style("selected"))
        .highlight_symbol("› ");
    frame.render_stateful_widget(list, popup_area, &mut state);
}

/// Compute a centered rectangle of given percentage size within `area`.
fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let popup_width = (area.width * percent_x / 100).min(area.width);
    let popup_height = (area.height * percent_y / 100).min(area.height);
    let x = area.x + (area.width.saturating_sub(popup_width)) / 2;
    let y = area.y + (area.height.saturating_sub(popup_height)) / 2;
    Rect::new(x, y, popup_width, popup_height)
}

fn centered_rect_with_height(percent_x: u16, height: u16, area: Rect) -> Rect {
    let popup_width = (area.width * percent_x / 100).min(area.width);
    let max_height = (area.height * 70 / 100).max(3).min(area.height);
    let popup_height = height.min(max_height);
    let x = area.x + (area.width.saturating_sub(popup_width)) / 2;
    let y = area.y + (area.height.saturating_sub(popup_height)) / 2;
    Rect::new(x, y, popup_width, popup_height)
}
