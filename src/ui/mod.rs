/// UI module: views and helpers.
pub mod elements;
pub mod list;
pub mod popup;
pub mod theme;

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};

use crate::config::ColumnDef;
use crate::item::Item;
use crate::ui::theme::Theme;

/// Render a column: join all non-empty elements with the column's `joiner`
/// (default: a space) and return a [`Line`] with the column's alignment.
pub(crate) fn render_column(column: &ColumnDef, item: &Item, theme: &Theme) -> Line<'static> {
    let joiner = column.joiner.as_deref().unwrap_or(" ");
    let mut spans: Vec<Span> = Vec::new();
    for element in &column.elements {
        let element_spans = elements::render_element(element, item, theme);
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

/// Return the column's configured header as a [`Line`] with alignment.
/// (Validated non-empty at config load when `table.show_header` is true.)
pub(crate) fn column_header(column: &ColumnDef) -> Line<'static> {
    Line::from(column.header.clone().unwrap_or_default()).alignment(column.align.to_alignment())
}

/// Resolve final column widths, computing auto-sized columns from the widest
/// rendered content across all visible rows (including headers).
/// Columns without `auto` width pass through their config constraint unchanged.
pub(crate) fn resolve_widths(
    columns: &[ColumnDef],
    header_lines: &[Line],
    cell_lines: &[Vec<Line>],
) -> Vec<Constraint> {
    columns
        .iter()
        .enumerate()
        .map(|(ci, col)| {
            if col.width.is_auto() {
                let header_w = header_lines.get(ci).map(line_width).unwrap_or(0);
                let max_cell_w = cell_lines
                    .iter()
                    .filter_map(|row| row.get(ci))
                    .map(line_width)
                    .max()
                    .unwrap_or(0);
                Constraint::Length((header_w.max(max_cell_w) as u16).max(3))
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
        } else {
            format!("No items found for view '{}'.", app.view.name)
        };
        centered_message(frame, area, &message);
        true
    } else {
        false
    }
}

pub(crate) fn view_title(app: &crate::app::App, count: usize, suffix: &str) -> String {
    let total = app.view.items.len();
    let count = if !app.filtering && app.filter_text().is_empty() {
        total.to_string()
    } else {
        format!("{count} / {total}")
    };
    let position = match app.view_position() {
        Some((position, views)) => format!(" · {position} of {views}"),
        None => String::new(),
    };
    format!(" Portal — {count} {}{suffix}{position} ", app.view.name)
}

/// Draw the status bar (always visible).
pub fn render_status_bar(
    frame: &mut Frame,
    area: Rect,
    app: &crate::app::App,
    dynamic_text: Option<&str>,
) {
    if app.filtering {
        let layout = Layout::horizontal([
            Constraint::Length("Filter: ".len() as u16),
            Constraint::Min(1),
        ])
        .split(area);
        let label = Paragraph::new("Filter: ").style(app.theme.style("footer"));
        frame.render_widget(label, layout[0]);
        frame.render_widget(&app.filter_textarea, layout[1]);
        return;
    }

    let mut parts = Vec::new();
    if !app.filter_text().is_empty() {
        parts.push(format!("Filter: {}", app.filter_text()));
    }
    if let Some(text) = dynamic_text {
        parts.push(text.to_string());
    }
    if !parts.is_empty() {
        let text = parts.join(" │ ");
        let paragraph = Paragraph::new(text).style(app.theme.style("footer"));
        frame.render_widget(paragraph, area);
    }
}

/// Draw a small centered message (for empty states, loading, errors).
pub fn centered_message(frame: &mut Frame, area: ratatui::layout::Rect, message: &str) {
    let block = Block::default().borders(Borders::NONE);
    let paragraph = Paragraph::new(message.to_string())
        .alignment(Alignment::Center)
        .block(block);
    let v_center = ratatui::layout::Layout::vertical([
        ratatui::layout::Constraint::Fill(1),
        ratatui::layout::Constraint::Length(1),
        ratatui::layout::Constraint::Fill(1),
    ])
    .split(area);
    frame.render_widget(paragraph, v_center[1]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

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
