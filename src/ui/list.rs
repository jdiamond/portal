/// Flat list view: all repos in a single filterable/sortable list.
use ratatui::layout::Rect;
use ratatui::widgets::{Block, Borders, Row, Table, TableState};
use ratatui::Frame;

use crate::app::App;
use crate::ui;

/// Draw the flat repo list.
pub fn draw(frame: &mut Frame, area: Rect, app: &App) {
    if app.repos.is_empty() {
        ui::centered_message(frame, area, "No repos found. Configure roots in ~/.config/workspace-browser/config.toml");
        return;
    }

    let rows: Vec<Row> = app
        .repos
        .iter()
        .map(|repo| {
            let branch = repo.branch.as_deref().unwrap_or("...");
            let ab = repo.ahead_behind.as_deref().unwrap_or("");
            let dirty_str = dirty_indicator(&repo.dirty);
            let stash = repo
                .stash_count
                .map(|n| if n > 0 { n.to_string() } else { String::new() })
                .unwrap_or_default();
            let fetch = repo
                .last_fetch
                .map(crate::app::format_relative)
                .unwrap_or_default();

            Row::new(vec![
                repo.display_name.clone(),
                branch.to_string(),
                ab.to_string(),
                dirty_str,
                stash,
                fetch,
            ])
        })
        .collect();

    let header = Row::new(["Name", "Branch", "Ahead/Behind", "Dirty", "Stash", "Fetch"])
        .style(ui::theme::header_style());

    let widths = [
        ratatui::layout::Constraint::Percentage(35),
        ratatui::layout::Constraint::Percentage(20),
        ratatui::layout::Constraint::Percentage(12),
        ratatui::layout::Constraint::Percentage(8),
        ratatui::layout::Constraint::Percentage(8),
        ratatui::layout::Constraint::Percentage(17),
    ];

    let mut table_state = TableState::default();
    table_state.select(Some(app.selected_index));

    let table = Table::new(rows, widths)
        .header(header)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(title(app)),
        )
        .row_highlight_style(ui::theme::selected_style());

    frame.render_stateful_widget(table, area, &mut table_state);
}

fn title(app: &App) -> String {
    let filter_hint = if app.filter.is_empty() {
        String::new()
    } else {
        format!(" [filter: {}]", app.filter)
    };
    format!("Workspace Browser — {} repos{}", app.repos.len(), filter_hint)
}

/// Compact dirty indicator: `M` for modified, `S` for staged, `U` for untracked, `!` for conflicts.
fn dirty_indicator(d: &crate::discovery::DirtyStatus) -> String {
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
    if s.is_empty() {
        s.push('·');
    }
    s
}
