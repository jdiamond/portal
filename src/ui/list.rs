/// Flat list view: all repos in a single filterable/sortable list.
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::widgets::{Block, Borders, Padding, Row, Table, TableState};

use crate::app::{App, SortMode};
use crate::ui;

/// Draw the repo list.
pub fn draw(frame: &mut Frame, area: Rect, app: &App) {
    if ui::draw_empty_state(frame, area, app) {
        return;
    }

    let indices: &[usize] = if app.sort_mode == SortMode::Frecency {
        app.frecency_indices()
    } else {
        app.filtered_indices()
    };
    let suffix = if app.sort_mode == SortMode::Frecency && app.filter.is_empty() {
        " (frecency)"
    } else {
        ""
    };

    let rows: Vec<Row> = indices
        .iter()
        .filter_map(|&i| app.repos.get(i))
        .map(|repo| {
            let branch = repo.branch.as_deref().unwrap_or("...");
            let ab = repo.ahead_behind.as_deref().unwrap_or("");
            let dirty_str = ui::dirty_indicator(&repo.dirty);
            let stash = ui::stash_display(repo.stash_count);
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

    let selected_row = indices.iter().position(|&i| i == app.list_selected());
    let mut table_state = TableState::default();
    table_state.select(selected_row);

    let table = Table::new(rows, ui::TABLE_WIDTHS)
        .header(ui::table_header())
        .block(
            Block::default()
                .borders(Borders::ALL)
                .padding(Padding::new(1, 1, 0, 0))
                .title(title(app, indices.len(), suffix)),
        )
        .row_highlight_style(ui::theme::selected_style());

    frame.render_stateful_widget(table, area, &mut table_state);
}

pub(crate) fn title(app: &App, count: usize, suffix: &str) -> String {
    ui::title_string(count, app.repos.len(), &app.filter, app.filtering, suffix)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::config::Config;

    fn make_app(filtering: bool, filter: &str) -> App {
        let mut app = App::new(Config::default(), None, None);
        app.filtering = filtering;
        app.filter = filter.to_string();
        app
    }

    #[test]
    fn filtering_true_shows_filter_prompt() {
        let app = make_app(true, "");
        let t = title(&app, 0, "");
        assert!(
            t.contains("filter:"),
            "expected 'filter:' in title, got: {t}"
        );
        assert!(t.contains('│'), "expected '│' cursor in title, got: {t}");
    }

    #[test]
    fn filtering_true_shows_typed_text() {
        let app = make_app(true, "abc");
        let t = title(&app, 1, "");
        assert!(t.contains("filter: abc│"), "got: {t}");
    }

    #[test]
    fn not_filtering_empty_filter_shows_repo_count() {
        let app = make_app(false, "");
        let t = title(&app, 0, "");
        assert!(!t.contains("filter:"), "got: {t}");
        assert!(t.contains("repos"), "got: {t}");
    }

    #[test]
    fn not_filtering_active_filter_shows_bracket() {
        let app = make_app(false, "xyz");
        let t = title(&app, 1, "");
        assert!(t.contains("[filter: xyz]"), "got: {t}");
    }

    #[test]
    fn frecency_title_shows_suffix() {
        let app = make_app(false, "");
        let t = title(&app, 0, " (frecency)");
        assert!(t.contains("(frecency)"), "got: {t}");
    }
}
