/// Popup helpers: help screen, progress notifications, confirmations.
use std::collections::{HashMap, VecDeque};

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Clear, List, ListItem, ListState, Padding, Paragraph, Wrap,
};

use crate::keymap::{self, Action, Key};
use crate::menu::ActionMenu;
use crate::ui::theme::Theme;

/// Show a help popup with keybindings from the live keymap.
pub fn help(
    frame: &mut Frame,
    area: Rect,
    global: &HashMap<Key, Action>,
    view: &HashMap<Key, Action>,
    default_action: Option<&str>,
    theme: &Theme,
) {
    let sections = keymap::help_entries(global, view, default_action);
    let mut lines: Vec<String> = Vec::new();
    for (i, section) in sections.iter().enumerate() {
        if i > 0 {
            lines.push(String::new());
        }
        lines.push(format!("  {}", section.label));
        for (key, desc) in &section.entries {
            lines.push(format!("    {:14}  {}", key, desc));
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
    clear(frame, popup_area, theme);
    let body = lines.join("\n");

    let paragraph = Paragraph::new(body)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .padding(Padding::new(1, 1, 0, 0))
                .title(" Keybindings ")
                .border_style(theme.style("popup"))
                .title_style(theme.style("popup")),
        )
        .alignment(Alignment::Left)
        .wrap(Wrap { trim: true });

    frame.render_widget(paragraph, popup_area);
}

/// Show an error log popup with recent errors.
pub fn errors(frame: &mut Frame, area: Rect, errors: &VecDeque<(String, String)>, theme: &Theme) {
    if errors.is_empty() {
        return;
    }

    let popup_area = centered_rect(60, 70, area);
    clear(frame, popup_area, theme);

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
                .border_style(theme.style("error"))
                .title_style(theme.style("error")),
        )
        .wrap(Wrap { trim: false });

    frame.render_widget(paragraph, popup_area);
}

/// Ask a question that `Enter` or `y` answers and any other key declines.
pub fn confirm(frame: &mut Frame, area: Rect, question: &str, theme: &Theme) {
    let width = (area.width * 50 / 100).max(40).min(area.width);
    // The question wrapped to the room inside the border and padding, with a
    // line for the answers after a blank one.
    let room = usize::from(width.saturating_sub(4)).max(1);
    let lines = question
        .lines()
        .map(|line| line.chars().count().div_ceil(room).max(1))
        .sum::<usize>();
    let height = u16::try_from(lines + 4)
        .unwrap_or(u16::MAX)
        .min(area.height);
    let popup_area = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    );
    clear(frame, popup_area, theme);
    let body = vec![
        Line::from(question.to_string()),
        Line::default(),
        Line::styled("Enter or y: yes    any other key: no", theme.style("muted")),
    ];
    let paragraph = Paragraph::new(body)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .padding(Padding::new(1, 1, 0, 0))
                .title(" Confirm ")
                .border_style(theme.style("popup"))
                .title_style(theme.style("popup")),
        )
        .wrap(Wrap { trim: false });
    frame.render_widget(paragraph, popup_area);
}

/// Show a menu, with its tabs if it has any and a line for what's been typed.
pub fn action_menu(frame: &mut Frame, area: Rect, menu: &ActionMenu, theme: &Theme) {
    let entries = menu.visible();
    let tab_rows = usize::from(!menu.tabs.is_empty());
    let height = u16::try_from(entries.len().max(1) + 3 + tab_rows).unwrap_or(u16::MAX);
    let popup_area = centered_rect_with_height(58, height, area);
    clear(frame, popup_area, theme);
    let block = Block::default()
        .borders(Borders::ALL)
        .padding(Padding::new(1, 1, 0, 0))
        .title(format!(" {} ", menu.heading))
        .border_style(theme.style("border"));
    let inner = block.inner(popup_area);
    frame.render_widget(block, popup_area);
    let mut rows = Vec::with_capacity(3);
    if tab_rows > 0 {
        rows.push(Constraint::Length(1));
    }
    rows.push(Constraint::Length(1));
    rows.push(Constraint::Min(0));
    let areas = Layout::vertical(rows).split(inner);
    let mut row = 0;
    if !menu.tabs.is_empty() {
        let mut spans = Vec::new();
        for (index, tab) in menu.tabs.iter().enumerate() {
            if index > 0 {
                spans.push(Span::raw("  "));
            }
            let active = index == menu.active_tab;
            let text = if active {
                format!("[{}]", tab.label)
            } else {
                tab.label.to_string()
            };
            let style = if active {
                theme.style("accent")
            } else {
                theme.style("muted")
            };
            spans.push(Span::styled(text, style));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), areas[row]);
        row += 1;
    }
    frame.render_widget(Paragraph::new(format!("> {}", menu.query)), areas[row]);
    let list_area = areas[row + 1];

    let items: Vec<ListItem> = entries
        .iter()
        .map(|entry| {
            let mut spans = vec![Span::raw(entry.label.clone())];
            let notes = entry.notes();
            if !notes.is_empty() {
                spans.push(Span::styled(
                    format!("  {}", notes.join(" · ")),
                    theme.style("muted"),
                ));
            }
            ListItem::new(Line::from(spans))
        })
        .collect();
    let mut state = ListState::default();
    if !items.is_empty() {
        state.select(Some(menu.selected.min(items.len() - 1)));
    }
    let list = List::new(items)
        .highlight_style(theme.style("selected"))
        .highlight_symbol("› ");
    frame.render_stateful_widget(list, list_area, &mut state);
}

/// Blank a popup's area so what's under it doesn't show through, in the
/// theme's colors for the screen.
fn clear(frame: &mut Frame, area: Rect, theme: &Theme) {
    frame.render_widget(Clear, area);
    frame.render_widget(Block::default().style(theme.style("body")), area);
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
