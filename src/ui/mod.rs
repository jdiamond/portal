//! UI module: views and helpers.

pub mod bar;
pub mod elements;
pub mod list;
pub mod popup;
pub mod scroll;
pub mod sync;
pub mod theme;
pub(crate) mod width;

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};

use crate::config::{ColumnDef, Width};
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
            if col.width == Width::Auto {
                Constraint::Length((widest.get(ci).copied().unwrap_or(0) as u16).max(3))
            } else {
                col.width.to_constraint()
            }
        })
        .collect()
}

/// Say where `at` is among `of`, as in the status bar and a popup's border.
pub(crate) fn place(at: usize, of: usize) -> String {
    format!("{at} of {of}")
}

fn line_width(line: &Line) -> usize {
    line.spans.iter().map(|s| s.width()).sum()
}

/// Say why there are no rows, where they would be.
pub(crate) fn draw_empty_state(frame: &mut Frame, area: Rect, app: &crate::app::App) {
    let name = &app.lists.shown().view().config.name;
    let filter = app.lists.shown().filter_text();
    let message = if app.lists.shown().showing_selected() {
        "Nothing selected".to_string()
    } else if app.lists.shown().loading() {
        format!("Loading {name}...")
    } else if app.lists.shown().view().list_failed {
        // Not the same as a list with nothing in it.
        format!("Listing '{name}' failed")
    } else if app.lists.shown().rows_unsure().is_some() {
        // Nor is one that wasn't read to where it might have had something.
        format!("Stopped loading {name}")
    } else if !filter.is_empty() {
        bar::nothing_matches(filter, area.width.into())
    } else if let Some(empty) = &app.lists.shown().view().config.empty {
        empty.clone()
    } else {
        format!("No items found for view '{name}'.")
    };
    centered_message(frame, area, &message);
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
