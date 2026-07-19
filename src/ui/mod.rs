/// UI module: views and helpers.
pub mod list;
pub mod popup;
pub mod theme;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::Line;
use ratatui::widgets::{Block, Borders, Paragraph};

use crate::config::ColumnDef;
use crate::discovery::{self, AheadBehind, RepoEntry};

/// Map an element ID to its text content for a given repo.
/// Returns empty string for unknown elements or empty state.
pub(crate) fn element_text(
    element: &str,
    repo: &RepoEntry,
    strip_prefix: bool,
    base_prefixes: &[String],
) -> String {
    match element {
        "name" => {
            if strip_prefix {
                discovery::strip_display_prefix(&repo.display_name, base_prefixes)
            } else {
                repo.display_name.clone()
            }
        }
        "branch" => repo.branch.as_deref().unwrap_or("...").to_string(),
        "ahead_behind" => format_ahead_behind(repo.ahead_behind),
        "dirty" => dirty_indicator(&repo.dirty),
        "stash" => stash_display(repo.stash_count),
        _ => String::new(),
    }
}

/// Render a column: join all non-empty elements with a space, wrapped in a [`Line`]
/// that carries the column's alignment.
pub(crate) fn render_column(
    column: &ColumnDef,
    repo: &RepoEntry,
    strip_prefix: bool,
    base_prefixes: &[String],
) -> Line<'static> {
    let text = column
        .elements
        .iter()
        .map(|e| element_text(e, repo, strip_prefix, base_prefixes))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    Line::from(text).alignment(column.align.to_alignment())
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

/// Format an `Option<AheadBehind>` into a human-readable string.
/// Returns `"—"` for even with upstream, arrows with counts otherwise.
pub fn format_ahead_behind(counts: Option<AheadBehind>) -> String {
    match counts {
        None => String::new(),
        Some(AheadBehind {
            ahead: 0,
            behind: 0,
        }) => "—".into(),
        Some(AheadBehind { ahead, behind: 0 }) => format!("↑{}", ahead),
        Some(AheadBehind { ahead: 0, behind }) => format!("↓{}", behind),
        Some(AheadBehind { ahead, behind }) => format!("↑{} ↓{}", ahead, behind),
    }
}

pub(crate) fn stash_display(count: Option<usize>) -> String {
    count
        .filter(|&n| n > 0)
        .map(|n| n.to_string())
        .unwrap_or_default()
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
        let label = Paragraph::new("Filter: ").style(theme::footer_style());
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
        let paragraph = Paragraph::new(text).style(theme::footer_style());
        frame.render_widget(paragraph, area);
    }
}

/// Compact dirty indicator: `M` for modified, `S` for staged, `U` for untracked, `!` for conflicts.
/// Empty string for a clean repo (no more `·` placeholder — clean = empty).
pub(crate) fn dirty_indicator(d: &crate::discovery::DirtyStatus) -> String {
    let mut s = String::new();
    if d.staged {
        s.push('S');
    }
    if d.modified {
        s.push('M');
    }
    if d.untracked {
        s.push('U');
    }
    if d.conflicts {
        s.push('!');
    }
    s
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
