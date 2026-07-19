/// UI module: views and helpers.
pub mod list;
pub mod popup;
pub mod theme;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};

use crate::config::ColumnDef;
use crate::discovery::{self, AheadBehind, RepoEntry};
use crate::ui::theme::Theme;

/// Render a column: join all non-empty elements with a space, wrapping each
/// in styled [`Span`]s per the theme, and return a [`Line`] with the column's alignment.
pub(crate) fn render_column(
    column: &ColumnDef,
    repo: &RepoEntry,
    strip_prefix: bool,
    base_prefixes: &[String],
    theme: &Theme,
) -> Line<'static> {
    let mut spans: Vec<Span> = Vec::new();
    for element in &column.elements {
        let element_spans = render_element(element, repo, strip_prefix, base_prefixes, theme);
        if element_spans.is_empty() {
            continue;
        }
        if !spans.is_empty() {
            spans.push(Span::from(" "));
        }
        spans.extend(element_spans);
    }
    Line::from(spans).alignment(column.align.to_alignment())
}

/// Render a single element to styled [`Span`]s. Returns empty vec for unknown
/// element IDs or empty state.
fn render_element(
    element: &str,
    repo: &RepoEntry,
    strip_prefix: bool,
    base_prefixes: &[String],
    theme: &Theme,
) -> Vec<Span<'static>> {
    match element {
        "name" => {
            let text = if strip_prefix {
                discovery::strip_display_prefix(&repo.display_name, base_prefixes)
            } else {
                repo.display_name.clone()
            };
            vec![Span::from(text)]
        }
        "branch" => {
            let text = repo.branch.as_deref().unwrap_or("...").to_string();
            vec![Span::from(text)]
        }
        "ahead_behind" => ahead_behind_spans(repo.ahead_behind, theme),
        "dirty" => dirty_spans(&repo.dirty, theme),
        "stash" => stash_spans(repo.stash_count, theme),
        _ => Vec::new(),
    }
}

/// Return the human-readable title for a column as a [`Line`] with alignment.
pub(crate) fn column_title(column: &ColumnDef) -> Line<'static> {
    let title = if let Some(ref title) = column.title {
        title.clone()
    } else {
        column
            .elements
            .iter()
            .map(|e| element_label(e))
            .collect::<Vec<_>>()
            .join("/")
    };
    Line::from(title).alignment(column.align.to_alignment())
}

fn element_label(element: &str) -> &str {
    match element {
        "name" => "Name",
        "branch" => "Branch",
        "ahead_behind" => "Ahead/Behind",
        "dirty" => "Dirty",
        "stash" => "Stash",
        _ => element,
    }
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

/// Format ahead/behind counts as styled spans: `behind` for ↓, `ahead` for ↑,
/// `even` for the dash.
fn ahead_behind_spans(counts: Option<AheadBehind>, theme: &Theme) -> Vec<Span<'static>> {
    match counts {
        None => Vec::new(),
        Some(AheadBehind {
            ahead: 0,
            behind: 0,
        }) => vec![Span::styled("—", theme.style("even"))],
        Some(AheadBehind { ahead, behind: 0 }) => {
            vec![Span::styled(format!("↑{}", ahead), theme.style("ahead"))]
        }
        Some(AheadBehind { ahead: 0, behind }) => {
            vec![Span::styled(format!("↓{}", behind), theme.style("behind"))]
        }
        Some(AheadBehind { ahead, behind }) => vec![
            Span::styled(format!("↑{}", ahead), theme.style("ahead")),
            Span::from(" "),
            Span::styled(format!("↓{}", behind), theme.style("behind")),
        ],
    }
}

fn stash_spans(count: Option<usize>, theme: &Theme) -> Vec<Span<'static>> {
    match count {
        Some(n) if n > 0 => vec![Span::styled(n.to_string(), theme.style("stash"))],
        _ => Vec::new(),
    }
}

pub(crate) fn draw_empty_state(frame: &mut Frame, area: Rect, app: &crate::app::App) -> bool {
    if app.repos.is_empty() {
        if app.discovering {
            centered_message(
                frame,
                area,
                &format!(
                    "Discovering repos... ({} found so far)",
                    app.discovery_count
                ),
            );
        } else {
            centered_message(
                frame,
                area,
                "No repos found. Configure roots in ~/.config/portal/config.toml",
            );
        }
        true
    } else {
        false
    }
}

pub(crate) fn view_title(app: &crate::app::App, count: usize, suffix: &str) -> String {
    if !app.filtering && app.filter_text().is_empty() {
        format!(" Portal — {} repos{} ", app.repos.len(), suffix)
    } else {
        format!(" Portal — {} / {} repos{} ", count, app.repos.len(), suffix)
    }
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

/// Compact dirty indicator as styled spans.
/// `M` for modified, `S` for staged, `U` for untracked, `!` for conflicts
/// (styled with `conflict`). Clean repo = empty.
pub(crate) fn dirty_spans(d: &crate::discovery::DirtyStatus, theme: &Theme) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    if d.staged {
        spans.push(Span::from("S"));
    }
    if d.modified {
        spans.push(Span::from("M"));
    }
    if d.untracked {
        spans.push(Span::from("U"));
    }
    if d.conflicts {
        spans.push(Span::styled("!", theme.style("conflict")));
    }
    spans
}

/// Draw a small centered message (for empty states, loading, errors).
pub fn centered_message(frame: &mut Frame, area: ratatui::layout::Rect, message: &str) {
    let block = Block::default().borders(Borders::NONE);
    let paragraph = Paragraph::new(message.to_string()).block(block);
    let v_center = ratatui::layout::Layout::vertical([
        ratatui::layout::Constraint::Fill(1),
        ratatui::layout::Constraint::Length(1),
        ratatui::layout::Constraint::Fill(1),
    ])
    .split(area);
    frame.render_widget(paragraph, v_center[1]);
}
