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
    let entry_lines: Vec<Line> = entries
        .iter()
        .map(|entry| entry_line(&entry.label, &entry.notes(), usize::MAX, theme))
        .collect();
    let mut tab_tokens: Vec<(String, ratatui::style::Style)> = menu
        .tabs
        .iter()
        .enumerate()
        .map(|(index, tab)| {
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
            (text, style)
        })
        .collect();
    if menu.hidden_toggle {
        let text = if menu.show_hidden {
            "show hidden: on"
        } else {
            "show hidden: off"
        };
        let style = if menu.show_hidden {
            theme.style("accent")
        } else {
            theme.style("muted")
        };
        tab_tokens.push((text.to_string(), style));
    }
    let tab_width = if tab_tokens.is_empty() {
        0
    } else {
        tab_tokens
            .iter()
            .map(|(text, _)| Line::from(text.as_str()).width())
            .sum::<usize>()
            + (tab_tokens.len() - 1) * 2
    };
    let query_line = Line::from(format!("> {}", menu.query));

    // As wide as the longest tab or entry, with room for the border, padding,
    // and list highlight; never narrower than the old 58% or 30 columns.
    let content_width = entry_lines
        .iter()
        .map(Line::width)
        .chain(std::iter::once(tab_width))
        .chain(std::iter::once(query_line.width()))
        .max()
        .unwrap_or(0);
    let desired_width = u16::try_from(content_width.saturating_add(6)).unwrap_or(u16::MAX);
    let minimum_width = ((u32::from(area.width) * 58 / 100) as u16)
        .max(30)
        .min(area.width);
    let popup_width = desired_width.max(minimum_width).min(area.width);
    let inner_width = usize::from(popup_width.saturating_sub(4).max(1));
    let tab_lines = wrap_tab_lines(&tab_tokens, inner_width);
    let tab_rows = tab_lines.len();
    let height = u16::try_from(entries.len().max(1) + 3 + tab_rows).unwrap_or(u16::MAX);
    let popup_area = centered_rect_with_height(popup_width, height, area);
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
        rows.push(Constraint::Length(tab_rows as u16));
    }
    rows.push(Constraint::Length(1));
    rows.push(Constraint::Min(0));
    let areas = Layout::vertical(rows).split(inner);
    let mut row = 0;
    if !tab_lines.is_empty() {
        frame.render_widget(Paragraph::new(tab_lines), areas[row]);
        row += 1;
    }
    frame.render_widget(Paragraph::new(query_line), areas[row]);
    let list_area = areas[row + 1];

    let list_width = usize::from(inner.width.saturating_sub(2));
    let items: Vec<ListItem> = entries
        .iter()
        .map(|entry| ListItem::new(entry_line(&entry.label, &entry.notes(), list_width, theme)))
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

/// Build an entry's label and muted notes, cutting the label first when the
/// whole line won't fit so trailing notes and key hints stay visible.
fn entry_line(label: &str, notes: &[String], max: usize, theme: &Theme) -> Line<'static> {
    if max == 0 {
        return Line::default();
    }
    let note = if notes.is_empty() {
        String::new()
    } else {
        format!("  {}", notes.join(" · "))
    };
    let label_width = Line::from(label).width();
    let note_width = Line::from(note.as_str()).width();
    let full = || {
        let mut spans = vec![Span::raw(label.to_string())];
        if !note.is_empty() {
            spans.push(Span::styled(note.clone(), theme.style("muted")));
        }
        Line::from(spans)
    };
    if label_width + note_width <= max {
        return full();
    }
    if note_width > 0 && note_width < max {
        let cut = truncate_text(label, max - note_width);
        let mut spans = Vec::new();
        if !cut.is_empty() {
            spans.push(Span::raw(cut));
        }
        spans.push(Span::styled(note, theme.style("muted")));
        return Line::from(spans);
    }
    truncate_line(full(), max)
}

/// Cut text to fit `max` columns, ending in an ellipsis when it had to.
fn truncate_text(text: &str, max: usize) -> String {
    if Line::from(text).width() <= max {
        return text.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let mut cut = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let width = Span::raw(ch.to_string()).width();
        if used + width + 1 > max {
            break;
        }
        cut.push(ch);
        used += width;
    }
    cut.push('…');
    cut
}

/// Lay the tab tokens out in rows, wrapping between tokens when they won't fit.
fn wrap_tab_lines(tokens: &[(String, ratatui::style::Style)], max: usize) -> Vec<Line<'static>> {
    if tokens.is_empty() {
        return Vec::new();
    }
    let mut rows: Vec<Vec<Span<'static>>> = vec![Vec::new()];
    let mut used = 0;
    for (text, style) in tokens {
        let width = Line::from(text.as_str()).width();
        if used > 0 && used + 2 + width > max {
            rows.push(Vec::new());
            used = 0;
        }
        if used > 0 {
            rows.last_mut()
                .expect("a row is open")
                .push(Span::raw("  "));
            used += 2;
        }
        rows.last_mut()
            .expect("a row is open")
            .push(Span::styled(text.clone(), *style));
        used += width;
    }
    rows.into_iter().map(Line::from).collect()
}

/// Cut a line to fit `max` columns, ending in an ellipsis when it had to.
fn truncate_line(line: Line<'static>, max: usize) -> Line<'static> {
    if line.width() <= max {
        return line;
    }
    if max == 0 {
        return Line::default();
    }
    let mut spans = Vec::new();
    let mut used = 0;
    let mut style = ratatui::style::Style::default();
    for span in line.spans {
        style = span.style;
        let mut text = String::new();
        let mut fit = true;
        for ch in span.content.chars() {
            let width = Span::raw(ch.to_string()).width();
            if used + width + 1 > max {
                fit = false;
                break;
            }
            text.push(ch);
            used += width;
        }
        if !text.is_empty() {
            spans.push(Span::styled(text, style));
        }
        if !fit {
            break;
        }
    }
    spans.push(Span::styled("…", style));
    Line::from(spans)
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

fn centered_rect_with_height(width: u16, height: u16, area: Rect) -> Rect {
    let popup_width = width.min(area.width);
    let max_height = (area.height * 70 / 100).max(3).min(area.height);
    let popup_height = height.min(max_height);
    let x = area.x + (area.width.saturating_sub(popup_width)) / 2;
    let y = area.y + (area.height.saturating_sub(popup_height)) / 2;
    Rect::new(x, y, popup_width, popup_height)
}
