use ratatui::Frame;
/// Flat list view: all repos in a single filterable/sortable list.
use ratatui::layout::Rect;
use ratatui::widgets::{Block, Borders, Row, Table, TableState};

use crate::app::App;
use crate::ui;

/// Draw the flat repo list.
pub fn draw(frame: &mut Frame, area: Rect, app: &App) {
    if app.repos.is_empty() {
        if app.discovering {
            ui::centered_message(
                frame,
                area,
                &format!(
                    "Discovering repos... ({} found so far)",
                    app.discovery_count
                ),
            );
        } else {
            ui::centered_message(
                frame,
                area,
                "No repos found. Configure roots in ~/.config/workspace-browser/config.toml",
            );
        }
        return;
    }

    let indices = app.filtered_indices();

    let rows: Vec<Row> = indices
        .iter()
        .filter_map(|&i| app.repos.get(i))
        .map(|repo| {
            let branch = repo.branch.as_deref().unwrap_or("...");
            let ab = repo.ahead_behind.as_deref().unwrap_or("");
            let dirty_str = ui::dirty_indicator(&repo.dirty);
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
    let selected_row = indices.iter().position(|&i| i == app.flat_selected());
    table_state.select(selected_row);

    let table = Table::new(rows, widths)
        .header(header)
        .block(Block::default().borders(Borders::ALL).title(title(app)))
        .row_highlight_style(ui::theme::selected_style());

    frame.render_stateful_widget(table, area, &mut table_state);
}

pub(crate) fn title(app: &App) -> String {
    let count = app.filtered_indices().len();
    let total = app.repos.len();
    if app.filtering {
        format!(
            "Workspace Browser — filter: {}▏ (press Enter to confirm, Esc to clear)",
            app.filter
        )
    } else if app.filter.is_empty() {
        format!("Workspace Browser — {} repos", total)
    } else {
        format!(
            "Workspace Browser — {} / {} repos [filter: {}]",
            count, total, app.filter
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::config::Config;

    fn make_app(filtering: bool, filter: &str) -> App {
        let mut app = App::new(Config::default(), None);
        app.filtering = filtering;
        app.filter = filter.to_string();
        app
    }

    #[test]
    fn filtering_true_shows_filter_prompt() {
        let app = make_app(true, "");
        let t = title(&app);
        assert!(
            t.contains("filter:"),
            "expected 'filter:' in title, got: {t}"
        );
        assert!(t.contains('▏'), "expected '▏' cursor in title, got: {t}");
    }

    #[test]
    fn filtering_true_shows_typed_text() {
        let app = make_app(true, "abc");
        let t = title(&app);
        assert!(t.contains("filter: abc▏"), "got: {t}");
    }

    #[test]
    fn not_filtering_empty_filter_shows_repo_count() {
        let app = make_app(false, "");
        let t = title(&app);
        assert!(!t.contains("filter:"), "got: {t}");
        assert!(t.contains("repos"), "got: {t}");
    }

    #[test]
    fn not_filtering_active_filter_shows_bracket() {
        let app = make_app(false, "xyz");
        let t = title(&app);
        assert!(t.contains("[filter: xyz]"), "got: {t}");
    }
}
