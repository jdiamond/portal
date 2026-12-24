/// UI module: views and helpers.
pub mod elements;
pub mod list;
pub mod popup;
pub mod sync;
pub mod theme;

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};

use crate::config::ColumnDef;
use crate::expr::Rendered;
use crate::search;
use crate::ui::theme::Theme;

/// Render a column from its elements' text: join all non-empty ones with the
/// column's `joiner` (default: a space) and return a [`Line`] with the column's
/// alignment.
pub(crate) fn render_column(
    column: &ColumnDef,
    cells: &[Rendered],
    theme: &Theme,
) -> Line<'static> {
    let joiner = column.joiner.as_deref().unwrap_or(" ");
    let mut spans: Vec<Span> = Vec::new();
    for rendered in cells {
        let element_spans = elements::element_spans(rendered, theme);
        if element_spans.is_empty() {
            continue;
        }
        if !spans.is_empty() && !joiner.is_empty() {
            spans.push(Span::from(joiner.to_string()));
        }
        spans.extend(element_spans);
    }
    Line::from(spans).alignment(column.align.to_alignment())
}

/// The text of a column's cell, as [`render_column`] shows it.
fn column_text(column: &ColumnDef, cells: &[Rendered]) -> String {
    let joiner = column.joiner.as_deref().unwrap_or(" ");
    let texts: Vec<&str> = cells
        .iter()
        .map(|rendered| rendered.text.as_str())
        .filter(|text| !text.is_empty())
        .collect();
    texts.join(joiner)
}

/// Return the column's configured header as a [`Line`] with alignment.
/// (Validated non-empty at config load when `table.show_header` is true.)
pub(crate) fn column_header(column: &ColumnDef) -> Line<'static> {
    Line::from(column.header.clone().unwrap_or_default()).alignment(column.align.to_alignment())
}

/// How wide each column's header and cells are, at the widest.
pub(crate) fn content_widths(header_lines: &[Line], cell_lines: &[Vec<Line>]) -> Vec<usize> {
    (0..header_lines.len())
        .map(|ci| {
            cell_lines
                .iter()
                .filter_map(|row| row.get(ci))
                .chain(header_lines.get(ci))
                .map(line_width)
                .max()
                .unwrap_or(0)
        })
        .collect()
}

/// Resolve final column widths: `auto` columns are as wide as `widest` says
/// their content is (at least 3), and the others pass through their config
/// constraint unchanged.
pub(crate) fn resolve_widths(columns: &[ColumnDef], widest: &[usize]) -> Vec<Constraint> {
    columns
        .iter()
        .enumerate()
        .map(|(ci, col)| {
            if col.width.is_auto() {
                Constraint::Length((widest.get(ci).copied().unwrap_or(0) as u16).max(3))
            } else {
                col.width.to_constraint()
            }
        })
        .collect()
}

fn line_width(line: &Line) -> usize {
    line.spans.iter().map(|s| s.width()).sum()
}

pub(crate) fn draw_empty_state(frame: &mut Frame, area: Rect, app: &crate::app::App) -> bool {
    if app.view.items.is_empty() {
        let message = if app.view.loading {
            format!("Loading {}...", app.view.name)
        } else if app.view.list_failed {
            // Not the same as a list with nothing in it.
            format!("Listing '{}' failed", app.view.name)
        } else {
            format!("No items found for view '{}'.", app.view.name)
        };
        centered_message(frame, area, &message);
        true
    } else {
        false
    }
}

/// The left of the title bar: what the view is called, what it was opened with,
/// and how many items it shows.
pub(crate) fn view_title(app: &crate::app::App, count: usize) -> String {
    let (label, args, count) = title_parts(app, count);
    if args.is_empty() {
        format!("{label} · {count}")
    } else {
        format!("{label}: {args} · {count}")
    }
}

/// The same, within `width` cells. What the view was opened with gives way from
/// its start, since the end of a path says the most, and the counts stay. With
/// rows selected the label gives way too, from its end.
pub(crate) fn view_title_within(app: &crate::app::App, count: usize, width: usize) -> String {
    let full = view_title(app, count);
    let (label, args, count) = title_parts(app, count);
    let cells = |text: &str| Line::from(text).width();
    if cells(&full) <= width {
        return full;
    }
    let tail = format!(" · {count}");
    if !args.is_empty() {
        let head = format!("{label}: ");
        if let Some(room) = width.checked_sub(cells(&head) + cells(&tail) + 1) {
            let mut kept: Vec<char> = Vec::new();
            for c in args.chars().rev() {
                let mut next = vec![c];
                next.extend(&kept);
                if cells(&next.iter().collect::<String>()) > room {
                    break;
                }
                kept = next;
            }
            return format!("{head}…{}{tail}", kept.into_iter().collect::<String>());
        }
    }
    if app.view.marked.is_empty() {
        return full;
    }
    let start = |text: &str, room: usize| {
        let mut kept = String::new();
        for c in text.chars() {
            kept.push(c);
            if cells(&kept) > room {
                kept.pop();
                break;
            }
        }
        kept
    };
    let kept = start(&label, width.saturating_sub(cells(&tail) + 1));
    if !kept.trim_end().is_empty() {
        return format!("{}…{tail}", kept.trim_end());
    }
    // With no room for any of the label, the counts stand alone.
    if cells(&count) <= width {
        return count;
    }
    format!("{}…", start(&count, width.saturating_sub(1)).trim_end())
}

/// What the title bar's left says, in pieces: the view's label, the values it
/// was opened with, and how many items it shows and has selected.
fn title_parts(app: &crate::app::App, count: usize) -> (String, String, String) {
    let total = app.view.items.len();
    // Where the list command filters, there's nothing to count but what it
    // listed.
    let filter_var = app.view.filter_var();
    let mut count = if filter_var.is_some() || !app.filtering && app.filter_text().is_empty() {
        total.to_string()
    } else {
        format!("{count} / {total}")
    };
    if !app.view.rows_match_filter() {
        count.push_str(" outdated");
    }
    let selected = app.view.marked.len();
    if selected > 0 {
        count.push_str(&format!(" · {selected} selected"));
        let hidden = app.hidden_selected();
        if hidden > 0 {
            count.push_str(&format!(", {hidden} hidden"));
        }
    }
    // What it was opened with says which one this is. The filter is left out:
    // it shows along the bottom, and may have changed since.
    let args: Vec<&str> = app
        .view
        .args
        .iter()
        .filter(|(var, _)| Some(var.as_str()) != filter_var)
        .map(|(_, arg)| arg.as_str())
        .collect();
    (app.view.label.clone(), args.join(", "), count)
}

/// The right of the title bar: the sort in effect, if the view has any.
pub(crate) fn sort_title(app: &crate::app::App) -> Option<String> {
    app.view.sort_label().map(|label| format!("sort: {label}"))
}

/// The visible text of a rendered line.
pub(crate) fn line_text(line: &Line) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

/// Re-style the spans of a rendered line where an active search matches them.
pub(crate) fn highlight_line(line: Line<'static>, query: &str, highlight: Style) -> Line<'static> {
    if query.is_empty() {
        return line;
    }
    let ranges = search::match_ranges(&line_text(&line), query);
    if ranges.is_empty() {
        return line;
    }
    let mut chars: Vec<(char, Style)> = Vec::new();
    for span in &line.spans {
        for ch in span.content.chars() {
            chars.push((ch, span.style));
        }
    }
    let mut matched = vec![false; chars.len()];
    for (start, end) in ranges {
        for flag in &mut matched[start..end] {
            *flag = true;
        }
    }
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut buf = String::new();
    let mut buf_style: Option<Style> = None;
    for ((ch, base), is_match) in chars.into_iter().zip(matched) {
        let style = if is_match {
            base.patch(highlight)
        } else {
            base
        };
        if let Some(current) = buf_style
            && current != style
        {
            if !buf.is_empty() {
                spans.push(Span::styled(std::mem::take(&mut buf), current));
            }
            buf_style = Some(style);
        } else if buf_style.is_none() {
            buf_style = Some(style);
        }
        buf.push(ch);
    }
    if let Some(style) = buf_style
        && !buf.is_empty()
    {
        spans.push(Span::styled(buf, style));
    }
    let mut out = Line::from(spans);
    out.alignment = line.alignment;
    out.style = line.style;
    out
}

/// Whether an item's visible row text contains the search query (smart case).
pub(crate) fn item_matches_search(
    columns: &[ColumnDef],
    cells: &[Vec<Rendered>],
    query: &str,
) -> bool {
    !query.is_empty()
        && columns
            .iter()
            .zip(cells)
            .any(|(column, cells)| search::contains(&column_text(column, cells), query))
}

/// Status-bar label for the active search or prompt, with its direction arrow.
fn search_label(direction: crate::search::SearchDirection) -> String {
    format!("Search {}: ", direction.arrow())
}

/// Draw the status bar (always visible).
pub fn render_status_bar(
    frame: &mut Frame,
    area: Rect,
    app: &crate::app::App,
    dynamic_text: Option<&str>,
) {
    if app.searching {
        let label_text = search_label(app.search_direction);
        let layout = Layout::horizontal([
            Constraint::Length(label_text.chars().count() as u16),
            Constraint::Min(1),
        ])
        .split(area);
        let label = Paragraph::new(label_text).style(app.theme.style("status"));
        frame.render_widget(label, layout[0]);
        frame.render_widget(&app.search_textarea, layout[1]);
        return;
    }
    if app.filtering {
        let layout = Layout::horizontal([
            Constraint::Length("Filter: ".len() as u16),
            Constraint::Min(1),
        ])
        .split(area);
        let label = Paragraph::new("Filter: ").style(app.theme.style("status"));
        frame.render_widget(label, layout[0]);
        frame.render_widget(&app.filter_textarea, layout[1]);
        return;
    }

    let mut parts = Vec::new();
    if !app.filter_text().is_empty() {
        parts.push(format!("Filter: {}", app.filter_text()));
    }
    if !app.search_text().is_empty() {
        parts.push(format!(
            "{}{}",
            search_label(app.search_direction),
            app.search_text()
        ));
    }
    if let Some(text) = dynamic_text {
        match app.footer_leads() {
            true => parts.insert(0, text.to_string()),
            false => parts.push(text.to_string()),
        }
    }
    if parts.is_empty() {
        let hints = app
            .hints()
            .iter()
            .map(|(key, what)| format!("{key} {what}"))
            .collect::<Vec<_>>()
            .join(" · ");
        frame.render_widget(Paragraph::new(hints).style(app.theme.style("muted")), area);
        return;
    }
    let text = parts.join(" │ ");
    let paragraph = Paragraph::new(text.as_str()).style(app.theme.style("status"));
    frame.render_widget(paragraph, area);

    // The sign of an error is never cut off: if it would be, it takes the end
    // of the line.
    let sign = dynamic_text.and_then(|dynamic| dynamic.find('⚠').map(|at| &dynamic[at..]));
    let cut_off = sign
        .and_then(|sign| text.find(sign))
        .is_some_and(|at| Line::from(&text[..at]).width() + 2 > usize::from(area.width));
    if cut_off {
        let marker = Line::from(app.error_marker());
        let width = area.width.min(marker.width() as u16);
        let corner = Rect {
            x: area.right() - width,
            width,
            ..area
        };
        let paragraph = Paragraph::new(marker).style(app.theme.style("status"));
        frame.render_widget(paragraph, corner);
    }
}

/// Draw a small centered message (for empty states, loading, errors).
pub fn centered_message(frame: &mut Frame, area: ratatui::layout::Rect, message: &str) {
    let block = Block::default().borders(Borders::NONE);
    let paragraph = Paragraph::new(message.to_string())
        .alignment(Alignment::Center)
        .wrap(Wrap { trim: true })
        .block(block);
    let v_center = ratatui::layout::Layout::vertical([
        ratatui::layout::Constraint::Fill(1),
        ratatui::layout::Constraint::Length(1),
        ratatui::layout::Constraint::Fill(1),
    ])
    .split(area);
    // A message too long for the line carries on below it.
    let from_center = Rect {
        height: area.bottom() - v_center[1].y,
        ..v_center[1]
    };
    frame.render_widget(paragraph, from_center);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    #[test]
    fn search_status_label_shows_the_direction() {
        use crate::search::SearchDirection;
        assert_eq!(search_label(SearchDirection::Forward), "Search ↓: ");
        assert_eq!(search_label(SearchDirection::Backward), "Search ↑: ");
    }

    #[test]
    fn highlight_line_styles_only_matched_characters() {
        let base = Style::default().fg(ratatui::style::Color::Red);
        let highlight = Style::default()
            .fg(ratatui::style::Color::Black)
            .bg(ratatui::style::Color::Yellow);
        let line = Line::from(Span::styled("alpha beta", base));
        let out = highlight_line(line, "ph", highlight);
        let rendered: String = out.spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(rendered, "alpha beta");
        let marked: String = out
            .spans
            .iter()
            .filter(|span| span.style.bg == Some(ratatui::style::Color::Yellow))
            .map(|span| span.content.as_ref())
            .collect();
        assert_eq!(marked, "ph");
        let plain: String = out
            .spans
            .iter()
            .filter(|span| span.style.fg == Some(ratatui::style::Color::Red))
            .map(|span| span.content.as_ref())
            .collect();
        assert_eq!(plain, "ala beta");
    }

    #[test]
    fn centered_message_is_centered_both_ways() {
        let mut terminal = Terminal::new(TestBackend::new(11, 5)).unwrap();
        terminal
            .draw(|frame| centered_message(frame, frame.area(), "abc"))
            .unwrap();

        terminal.backend().assert_buffer_lines([
            "           ",
            "           ",
            "    abc    ",
            "           ",
            "           ",
        ]);
    }
}
