/// Popup helpers: short help, progress notifications, confirmations.
use std::collections::{HashMap, VecDeque};

use crossterm::event::KeyCode;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Padding, Paragraph};

use crate::keymap::{self, Action, Key};
use crate::menu::ActionMenu;
use crate::ui;
use crate::ui::scroll::Scroll;
use crate::ui::theme::Theme;

/// A cell of the short help: an action, shown as the key it is bound to, and a
/// few words for it. With no action it is `<Esc>`, which always closes help.
type HelpCell = (Option<Action>, &'static str);

/// The short help: groups of rows, each of one cell or a pair. It shows these
/// words whatever view is on screen.
const HELP: &[&[&[HelpCell]]] = &[
    &[
        &[
            (Some(Action::NavigateUp), "up"),
            (Some(Action::JumpTop), "top"),
        ],
        &[
            (Some(Action::NavigateDown), "down"),
            (Some(Action::JumpBottom), "bottom"),
        ],
        &[
            (Some(Action::Search), "search"),
            (Some(Action::Filter), "filter"),
        ],
    ],
    &[
        &[(Some(Action::DefaultAction), "act on this row")],
        &[(Some(Action::ActionMenu), "all actions, and their keys")],
        &[(Some(Action::SelectView), "other things to look at")],
        &[(Some(Action::ShowErrors), "what went wrong")],
    ],
    &[&[(None, "close"), (Some(Action::Quit), "quit")]],
];

/// Whether the short help shows a key for this action.
pub fn in_help(action: &Action) -> bool {
    HELP.iter()
        .copied()
        .flatten()
        .copied()
        .flatten()
        .any(|(shown, _)| shown.as_ref() == Some(action))
}

/// Show the short help, with the keys of the live keymap.
pub fn help(
    frame: &mut Frame,
    area: Rect,
    keymap: &HashMap<Key, Action>,
    scroll: &Scroll,
    theme: &Theme,
) {
    const TITLE: &str = concat!(" Portal ", env!("CARGO_PKG_VERSION"), " ");

    // The room inside the border and padding.
    let room = usize::from(area.width.saturating_sub(4)).max(1);
    let mut groups = help_lines(keymap, room);
    groups.retain(|group| !group.is_empty());
    let rows: usize = groups.iter().map(Vec::len).sum();
    // Too tall with a blank line between groups, so without them.
    let spaced = rows + groups.len().saturating_sub(1) + 2 <= usize::from(area.height);
    let mut lines = Vec::new();
    for group in groups {
        if spaced && !lines.is_empty() {
            lines.push(Line::default());
        }
        lines.extend(group);
    }

    let content = lines.iter().map(Line::width).max().unwrap_or(0);
    let width = (content + 4).max(text_width(TITLE) + 2);
    let width = u16::try_from(width).unwrap_or(u16::MAX).min(area.width);
    let height = u16::try_from(lines.len() + 2)
        .unwrap_or(u16::MAX)
        .min(area.height);
    let popup_area = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    clear(frame, popup_area, theme);
    let block = Block::default()
        .borders(Borders::ALL)
        .padding(Padding::new(1, 1, 0, 0))
        .title(TITLE)
        .border_style(theme.style("popup"))
        .title_style(theme.style("popup"));
    let height = block.inner(popup_area).height.into();
    let (lines, block) = scrolled(lines, height, scroll, block);
    frame.render_widget(Paragraph::new(lines).block(block), popup_area);
}

/// The lines of a popup's text to draw in `height` rows, with its block, which
/// says in the bottom border how far down that is if they aren't all of them.
/// The lines are already wrapped to the popup's width.
fn scrolled<'a>(
    mut lines: Vec<Line<'static>>,
    height: usize,
    scroll: &Scroll,
    block: Block<'a>,
) -> (Vec<Line<'static>>, Block<'a>) {
    let all = lines.len();
    let window = scroll.window(all, height);
    let block = if all > height {
        with_place(block, window.end, all)
    } else {
        block
    };
    lines.truncate(window.end);
    lines.drain(..window.start);
    (lines, block)
}

/// Say at the right of a popup's bottom border that it's at `at` of `of`.
fn with_place(block: Block<'_>, at: usize, of: usize) -> Block<'_> {
    let place = format!(" {} ", ui::place(at, of));
    block.title_bottom(Line::from(place).right_aligned())
}

/// The short help's lines, a list for each group, to fit `room` columns. A cell
/// whose action has no key is left out, and a pair's other cell takes its
/// place. Pairs are two columns, or one where two don't fit.
fn help_lines(keymap: &HashMap<Key, Action>, room: usize) -> Vec<Vec<Line<'static>>> {
    let key_for = |action: &Option<Action>| match action {
        Some(action) => keymap::key_for(keymap, action),
        None => Some(keymap::key_display(&KeyCode::Esc.into())),
    };
    let groups: Vec<Vec<Vec<(String, &str)>>> = HELP
        .iter()
        .map(|group| {
            group
                .iter()
                .map(|row| {
                    row.iter()
                        .filter_map(|(action, word)| Some((key_for(action)?, *word)))
                        .collect::<Vec<_>>()
                })
                .filter(|row| !row.is_empty())
                .collect()
        })
        .collect();

    // Every key column is as wide as the widest key, so the words line up.
    let cells = || groups.iter().flatten().flatten();
    let key_width = cells().map(|(key, _)| text_width(key)).max().unwrap_or(0) + 2;
    let column_width = |column: usize| {
        let pairs = groups.iter().flatten().filter(|row| row.len() > 1);
        let widths = pairs.map(|row| key_width + text_width(row[column].1));
        widths.max().unwrap_or(0)
    };
    let (left, right) = (column_width(0), column_width(1));
    let two_columns = left + 2 + right <= room;
    let gap = room.saturating_sub(left + right).min(6);

    let key = |key: &str| format!("{key:key_width$}");
    groups
        .iter()
        .map(|group| {
            let mut lines = Vec::new();
            if two_columns {
                for row in group {
                    if let [(first, word), (second, other)] = row.as_slice() {
                        let first = format!("{}{word}", key(first));
                        let second = format!("{}{other}", key(second));
                        let width = left + gap;
                        lines.push(Line::from(format!("{first:width$}{second}")));
                    } else {
                        for (name, word) in row {
                            lines.extend(wrap_hanging(&key(name), word, room));
                        }
                    }
                }
            } else {
                // Down the first column and then the second.
                for column in 0..2 {
                    for (name, word) in group.iter().filter_map(|row| row.get(column)) {
                        lines.extend(wrap_hanging(&key(name), word, room));
                    }
                }
            }
            lines
        })
        .collect()
}

/// Show an error log popup with the errors, or that there are none.
pub fn errors(
    frame: &mut Frame,
    area: Rect,
    errors: &VecDeque<(String, String)>,
    scroll: &Scroll,
    theme: &Theme,
) {
    let (popup_area, lines, title) = if errors.is_empty() {
        let popup_area = centered_rect_with_height(13, 3, area);
        (popup_area, vec![Line::from("No errors")], " Errors ".into())
    } else {
        error_list(area, errors)
    };
    clear(frame, popup_area, theme);

    let block = Block::default()
        .borders(Borders::ALL)
        .padding(Padding::new(1, 1, 0, 0))
        .title(title)
        .border_style(theme.style("error"))
        .title_style(theme.style("error"));
    let height = block.inner(popup_area).height.into();
    let (lines, block) = scrolled(lines, height, scroll, block);

    frame.render_widget(Paragraph::new(lines).block(block), popup_area);
}

/// Where the popup of a log with errors goes, what it lists, and its title.
fn error_list(
    area: Rect,
    errors: &VecDeque<(String, String)>,
) -> (Rect, Vec<Line<'static>>, String) {
    let popup_area = centered_rect(60, 70, area);

    // The room inside the border and padding, for hanging-indent wrapping.
    let inner_width = usize::from(popup_area.width.saturating_sub(4)).max(1);
    let mut lines = Vec::new();
    for (i, (name, msg)) in errors.iter().rev().enumerate() {
        let num = errors.len() - i;
        let prefix = format!("  {}. {}: ", num, name);
        lines.extend(wrap_hanging(&prefix, msg, inner_width));
    }

    let full_title = " Errors (c clears, Esc closes) ";
    let short_title = " Errors (c clears) ";
    let room = usize::from(popup_area.width.saturating_sub(2)).max(1);
    let title = if text_width(full_title) <= room {
        full_title.to_string()
    } else if text_width(short_title) <= room {
        short_title.to_string()
    } else {
        truncate_text(short_title, room)
    };

    (popup_area, lines, title)
}

/// Wrap a message after a prefix, such as an error's number and name,
/// indenting every continuation line to line up with the message. Explicit
/// newlines in the message also start indented lines. With no prefix it is
/// plain wrapping.
fn wrap_hanging(prefix: &str, message: &str, width: usize) -> Vec<Line<'static>> {
    let width = width.max(1);
    let prefix_width = text_width(prefix);
    // Hanging under the prefix is only useful if a reasonable block of message
    // text still fits on each line; otherwise the prefix gets its own line and
    // the message uses a small indent.
    let min_message = 8usize.min(width / 2).max(1);
    let fallback_indent = if width > 2 {
        "  ".to_string()
    } else {
        " ".repeat(width.saturating_sub(1))
    };
    let mut out: Vec<String> = Vec::new();
    let (indent, mut current, mut current_width, mut base_width, mut has_content) =
        if prefix_width + min_message <= width {
            let indent = " ".repeat(prefix_width);
            let started = !prefix.is_empty();
            (
                indent,
                prefix.to_string(),
                prefix_width,
                prefix_width,
                started,
            )
        } else {
            out.push(if prefix_width > width {
                truncate_text(prefix, width)
            } else {
                prefix.trim_end().to_string()
            });
            let indent = fallback_indent;
            let indent_width = text_width(&indent);
            (indent.clone(), indent, indent_width, indent_width, false)
        };
    let indent_width = text_width(&indent);
    let mut prefix_emitted = !out.is_empty();

    for (segment_index, segment) in message.split('\n').enumerate() {
        if segment_index > 0 {
            // In the fallback branch the prefix already ended its line; an
            // empty first segment must not add a blank indented line.
            if !prefix_emitted || has_content {
                out.push(std::mem::take(&mut current));
            }
            prefix_emitted = false;
            current = indent.clone();
            current_width = indent_width;
            base_width = indent_width;
            has_content = false;
        }
        let mut chars = segment.chars().peekable();
        while let Some(&first) = chars.peek() {
            let whitespace = first.is_whitespace();
            let mut token = String::new();
            while let Some(&ch) = chars.peek() {
                if ch.is_whitespace() != whitespace {
                    break;
                }
                token.push(ch);
                chars.next();
            }
            let token_width = text_width(&token);
            if current_width + token_width <= width {
                current.push_str(&token);
                current_width += token_width;
                has_content = true;
                continue;
            }
            if whitespace {
                // Wrapping before whitespace: start the next line at the hang.
                if has_content {
                    out.push(std::mem::take(&mut current));
                    current = indent.clone();
                    current_width = indent_width;
                    base_width = indent_width;
                    has_content = false;
                }
                continue;
            }
            if has_content {
                out.push(std::mem::take(&mut current));
                current = indent.clone();
                current_width = indent_width;
                base_width = indent_width;
                has_content = false;
            }
            if current_width + token_width <= width {
                current.push_str(&token);
                current_width += token_width;
                has_content = true;
                continue;
            }
            // A word longer than a line, or than what's left of this one:
            // break it by character.
            for ch in token.chars() {
                let ch_width = char_width(ch);
                if current_width + ch_width > width {
                    if has_content || current_width > base_width {
                        out.push(std::mem::take(&mut current));
                        current = indent.clone();
                        current_width = indent_width;
                        base_width = indent_width;
                        has_content = false;
                    }
                    if current_width + ch_width > width && !has_content && current_width > 0 {
                        // Even a fresh indented line can't fit this wide
                        // character; drop the indent to give it room.
                        current.clear();
                        current_width = 0;
                        base_width = 0;
                    }
                }
                current.push(ch);
                current_width += ch_width;
                has_content = true;
            }
        }
    }
    if has_content || out.is_empty() {
        out.push(current);
    }
    out.into_iter().map(Line::from).collect()
}

/// The display width of text in columns.
fn text_width(text: &str) -> usize {
    Line::from(text).width()
}

/// The display width of one character in columns.
fn char_width(ch: char) -> usize {
    Span::raw(ch.to_string()).width()
}

/// Ask a question that `Enter` or `y` answers and any other key declines,
/// except those that scroll it.
pub fn confirm(frame: &mut Frame, area: Rect, question: &str, scroll: &Scroll, theme: &Theme) {
    let width = (area.width * 50 / 100).max(40).min(area.width);
    // The room inside the border and padding.
    let room = usize::from(width.saturating_sub(4)).max(1);
    let text = wrap_hanging("", question, room);
    let answers = wrap_hanging("", "Enter or y: yes    any other key: no", room);
    // The question, a blank line, the answers, and the border.
    let height = u16::try_from(text.len() + 1 + answers.len() + 2)
        .unwrap_or(u16::MAX)
        .min(area.height);
    let popup_area = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    );
    clear(frame, popup_area, theme);
    let block = Block::default()
        .borders(Borders::ALL)
        .padding(Padding::new(1, 1, 0, 0))
        .title(" Confirm ")
        .border_style(theme.style("popup"))
        .title_style(theme.style("popup"));
    let inner = block.inner(popup_area);
    // The answers always show. The question has the rows above them, less the
    // blank one where that leaves it any.
    let answers_height = u16::try_from(answers.len())
        .unwrap_or(u16::MAX)
        .min(inner.height);
    let above = inner.height - answers_height;
    let text_height = if above > 1 { above - 1 } else { above };
    let (text, block) = scrolled(text, text_height.into(), scroll, block);
    frame.render_widget(block, popup_area);
    let text_area = Rect {
        height: text_height,
        ..inner
    };
    frame.render_widget(Paragraph::new(text), text_area);
    let answers_area = Rect {
        y: inner.bottom() - answers_height,
        height: answers_height,
        ..inner
    };
    let answers = Paragraph::new(answers).style(theme.style("muted"));
    frame.render_widget(answers, answers_area);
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
    let mut block = Block::default()
        .borders(Borders::ALL)
        .padding(Padding::new(1, 1, 0, 0))
        .title(format!(" {} ", menu.heading))
        .border_style(theme.style("border"));
    let inner = block.inner(popup_area);
    // The list has what the tabs and the query leave.
    let above = u16::try_from(tab_rows + 1).unwrap_or(u16::MAX);
    let shown = usize::from(inner.height.saturating_sub(above));
    menu.shown.set(shown);
    let selected = menu.selected.min(entries.len().saturating_sub(1));
    if entries.len() > shown {
        block = with_place(block, selected + 1, entries.len());
    }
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
        state.select(Some(selected));
    }
    let list = List::new(items)
        .highlight_style(theme.style("current"))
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

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    /// The popup's text rows with the border and padding trimmed off.
    fn error_body(log: &[(String, String)], width: u16, height: u16) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut error_log = VecDeque::new();
        for (name, message) in log {
            error_log.push_back((name.clone(), message.clone()));
        }
        let theme = Theme::default();
        terminal
            .draw(|frame| errors(frame, frame.area(), &error_log, &Scroll::default(), &theme))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let cells: Vec<Vec<String>> = (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect()
            })
            .collect();
        let popup_width = (width * 60 / 100).min(width);
        let popup_height = (height * 70 / 100).min(height);
        let x = (width - popup_width) / 2;
        let y = (height - popup_height) / 2;
        let content_x = usize::from(x + 2);
        let inner = usize::from(popup_width.saturating_sub(4));
        (usize::from(y + 1)..usize::from(y + popup_height - 1))
            .map(|row| {
                cells[row][content_x..content_x + inner]
                    .concat()
                    .trim_end()
                    .to_string()
            })
            .collect()
    }

    #[test]
    fn long_single_line_errors_wrap_under_the_message() {
        let log = [(
            "alpha".to_string(),
            "one two three four five six seven eight nine ten".to_string(),
        )];
        let lines = error_body(&log, 40, 20);
        let shown: Vec<&str> = lines
            .iter()
            .map(String::as_str)
            .filter(|line| !line.is_empty())
            .collect();

        assert!(shown[0].starts_with("  1. alpha: one"), "got: {:?}", shown);
        // "  1. alpha: " is 12 columns, so continuation lines start at 12.
        assert!(shown.len() > 1, "the message wrapped: {:?}", shown);
        for line in &shown[1..] {
            assert!(
                line.starts_with(&" ".repeat(12)),
                "continuation not aligned: {:?}",
                line
            );
            assert!(!line.trim().is_empty(), "empty continuation: {:?}", shown);
        }
        let text = shown.join(" ");
        for word in "one two three four five six seven eight nine ten".split(' ') {
            assert!(text.contains(word), "{word} missing from {:?}", shown);
        }
        for line in &shown {
            assert!(line.chars().count() <= 20, "clipped line: {:?}", line);
        }
    }

    #[test]
    fn multi_line_errors_indent_every_continuation_line() {
        let log = [(
            "v".to_string(),
            "first line\nsecond line\nthird".to_string(),
        )];
        let lines = error_body(&log, 40, 20);
        let shown: Vec<&str> = lines
            .iter()
            .map(String::as_str)
            .filter(|line| !line.is_empty())
            .collect();

        assert_eq!(
            shown,
            ["  1. v: first line", "        second line", "        third"]
        );
    }

    #[test]
    fn multi_digit_error_numbers_wrap_under_the_message() {
        let mut log: Vec<(String, String)> = (0..11)
            .map(|i| ("v".to_string(), format!("error {i}")))
            .collect();
        log.push((
            "v".to_string(),
            "one two three four five six seven".to_string(),
        ));
        let lines = error_body(&log, 40, 20);
        let shown: Vec<&str> = lines
            .iter()
            .map(String::as_str)
            .filter(|line| !line.is_empty())
            .collect();

        assert!(shown[0].starts_with("  12. v: "), "got: {:?}", shown);
        // "  12. v: " is 9 columns.
        let indent = " ".repeat(9);
        let first_entry: Vec<&str> = shown[1..]
            .iter()
            .take_while(|line| !line.starts_with("  ") || line.starts_with(&indent))
            .copied()
            .collect();
        assert!(!first_entry.is_empty(), "the message wrapped: {:?}", shown);
        for line in first_entry {
            assert!(
                line.starts_with(&indent),
                "continuation not aligned: {:?}",
                line
            );
            assert!(!line.trim().is_empty());
        }
        for line in &shown {
            assert!(line.chars().count() <= 20, "clipped line: {:?}", line);
        }
    }

    #[test]
    fn long_prefix_starts_the_message_on_the_next_line_without_losing_text() {
        // "  1. 1234567890123: " is exactly the 20-column inner width of a
        // 40-column popup.
        let exact = [("1234567890123".to_string(), "hello world".to_string())];
        let shown: Vec<String> = error_body(&exact, 40, 20)
            .into_iter()
            .filter(|line| !line.is_empty())
            .collect();
        assert_eq!(shown, ["  1. 1234567890123:", "  hello world"]);

        // A prefix wider than the line is ellipsized, and the message still
        // starts fresh on the next line with its first character intact.
        let longer = [(
            "1234567890123456789012345".to_string(),
            "hello world".to_string(),
        )];
        let shown: Vec<String> = error_body(&longer, 40, 20)
            .into_iter()
            .filter(|line| !line.is_empty())
            .collect();
        assert!(shown[0].ends_with('…'), "got: {:?}", shown);
        assert!(text_width(&shown[0]) <= 20, "clipped row: {:?}", shown);
        assert_eq!(shown[1], "  hello world");
    }

    #[test]
    fn near_full_prefix_falls_back_to_a_small_indent_for_wide_text() {
        // "  1. 123456789012: " is 19 of the 20 columns, leaving no usable
        // hanging-indent room.
        let prefix = "  1. 123456789012: ";
        assert_eq!(text_width(prefix), 19);
        let message = "中文测试中文测试中文测试";
        let lines: Vec<String> = wrap_hanging(prefix, message, 20)
            .into_iter()
            .map(|line| line.to_string())
            .collect();

        assert_eq!(lines[0], "  1. 123456789012:");
        assert!(lines.len() > 2);
        for line in &lines[1..] {
            assert!(line.starts_with("  "), "bad indent: {:?}", lines);
            assert!(
                !line.starts_with("   "),
                "still using hanging indent: {:?}",
                lines
            );
            assert!(text_width(line) <= 20, "clipped line: {:?}", lines);
        }
        let text: String = lines[1..].iter().map(|line| line.trim_start()).collect();
        assert_eq!(text, message, "the wide text was clipped: {:?}", lines);
    }

    #[test]
    fn leading_newline_in_a_message_adds_no_blank_indented_line() {
        let lines: Vec<String> = wrap_hanging("  1. 123456789012: ", "\nsecond", 20)
            .into_iter()
            .map(|line| line.to_string())
            .collect();
        assert_eq!(lines, ["  1. 123456789012:", "  second"]);

        let lines: Vec<String> = wrap_hanging("  1. v: ", "\nsecond", 20)
            .into_iter()
            .map(|line| line.to_string())
            .collect();
        assert_eq!(lines, ["  1. v: ", "        second"]);
    }

    #[test]
    fn plain_wrapping_keeps_blank_lines_and_adds_none() {
        let wrapped = |text: &str| -> Vec<String> {
            let lines = wrap_hanging("", text, 8);
            lines.into_iter().map(|line| line.to_string()).collect()
        };
        assert_eq!(wrapped("abcdefghij k"), ["abcdefgh", "ij k"]);
        assert_eq!(wrapped("one\n\ntwo"), ["one", "", "two"]);
        assert_eq!(wrapped("\ntwo\n"), ["", "two"]);
    }

    #[test]
    fn every_error_is_listed_newest_first() {
        let log: Vec<(String, String)> = (1..=35)
            .map(|i| ("v".to_string(), format!("m{i}")))
            .collect();
        let lines = error_body(&log, 40, 60);
        let shown: Vec<&str> = lines
            .iter()
            .map(String::as_str)
            .filter(|line| !line.is_empty())
            .collect();

        assert_eq!(shown.len(), 35);
        assert!(shown[0].starts_with("  35. v: m35"), "got: {:?}", shown[0]);
        assert!(shown[34].starts_with("  1. v: m1"), "got: {:?}", shown[34]);
    }

    #[test]
    fn the_title_says_how_to_clear_and_close() {
        let mut terminal = Terminal::new(TestBackend::new(80, 20)).unwrap();
        let mut log = VecDeque::new();
        log.push_back(("v".to_string(), "broke".to_string()));
        let theme = Theme::default();
        terminal
            .draw(|frame| errors(frame, frame.area(), &log, &Scroll::default(), &theme))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let top: String = (0..80).map(|x| buffer[(x, 3)].symbol()).collect();
        assert!(top.contains("Errors (c clears, Esc closes)"), "got: {top}");
    }

    #[test]
    fn the_title_fits_a_40_column_popup() {
        let mut terminal = Terminal::new(TestBackend::new(40, 20)).unwrap();
        let mut log = VecDeque::new();
        log.push_back(("v".to_string(), "broke".to_string()));
        let theme = Theme::default();
        terminal
            .draw(|frame| errors(frame, frame.area(), &log, &Scroll::default(), &theme))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let top: String = (0..40).map(|x| buffer[(x, 3)].symbol()).collect();
        assert!(top.contains("Errors (c clears)"), "got: {top}");
        assert!(!top.contains("closes"), "got: {top}");
        assert!(!top.contains('…'), "title was clipped: {top}");
    }
}
