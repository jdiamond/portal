//! Flat list view: all items in a single filterable/sortable list.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::widgets::{Block, BorderType, Borders, Cell, Padding, Row, Table, TableState};

use crate::app::App;
use crate::config::Border;
use crate::ui;

/// What marks a selected row, beside it. A mark rather than a color, so it
/// reads without one and apart from the row under the cursor.
const MARK: &str = "✓";

/// Draw the item list.
pub fn draw(frame: &mut Frame, area: Rect, app: &App) {
    let theme = app.theme();
    let border = app.border();
    let selecting = !app.lists.shown().view().selected.is_empty();
    let padding = padding(border, selecting);
    let block = frame_block(border)
        .border_style(theme.style("border"))
        .padding(padding)
        // Keeps the line for the title bar, which is drawn over it.
        .title_top("");

    // The frame, and the header if there is one, take from the rows that fit.
    let inner = block.inner(area);
    let header = u16::from(app.lists.shown().view().config.table.show_header);
    app.lists
        .shown()
        .set_rows_on_screen(usize::from(inner.height.saturating_sub(header)));

    let indices = app.lists.shown().filtered_indices();
    let columns = &app.lists.shown().view().config.table.columns;

    // Only the rows that show are prepared. Ratatui, given no offset, scrolls
    // as far as it takes to show the current row at the bottom, so do the same
    // here and hand it just the window.
    let window = app.lists.shown().window();
    let current = window
        .iter()
        .position(|&index| index == app.lists.shown().list_selected());

    // Phase 1: pre-compute cell lines for the rows in the window, highlighting
    // search matches in each cell.
    let list = app.lists.shown();
    let search = if list.showing_selected() {
        ""
    } else {
        list.search_text()
    };
    let highlight = app.theme().style("search");
    let cell_lines: Vec<Vec<ratatui::text::Line>> = window
        .iter()
        .filter_map(|&i| list.item_at(i))
        .map(|item| {
            columns
                .iter()
                .zip(app.lists.shown().cells(item).iter())
                .map(|(col, cells)| {
                    let line = ui::render_column(col, cells, app.theme());
                    ui::highlight_line(line, search, highlight)
                })
                .collect()
        })
        .collect();

    // Phase 2: pre-compute header lines.
    let header_lines: Vec<ratatui::text::Line> =
        columns.iter().map(|col| ui::column_header(col)).collect();

    // Phase 3: resolve widths. Auto columns fit the widest content that has been
    // on screen, so they grow as you scroll to wider rows and never shrink back
    // while you do, which would shift every column with each step.
    let widths = ui::resolve_widths(
        columns,
        &app.lists
            .shown()
            .widest_content(ui::content_widths(&header_lines, &cell_lines)),
    );

    // Phase 4: build rows from pre-computed lines.
    let rows: Vec<Row> = cell_lines
        .into_iter()
        .map(|cells| Row::new(cells.into_iter().map(Cell::from)))
        .collect();

    let mut table_state = TableState::default();
    table_state.select(current);

    let mut table = Table::new(rows, widths)
        .column_spacing(app.lists.shown().view().config.table.column_spacing)
        .block(block)
        .row_highlight_style(theme.style("current"));

    if app.lists.shown().view().config.table.show_header {
        table = table.header(
            Row::new(header_lines.into_iter().map(Cell::from).collect::<Vec<_>>())
                .style(theme.style("header")),
        );
    }

    frame.render_stateful_widget(table, area, &mut table_state);
    ui::bar::draw_title(frame, area, app);
    if indices.is_empty() {
        let rows = Rect {
            y: inner.y + header.min(inner.height),
            height: inner.height.saturating_sub(header),
            ..inner
        };
        ui::draw_empty_state(frame, rows, app);
    }

    // The marks go in the space left of the cells, which the table leaves be.
    if !selecting || padding.left == 0 {
        return;
    }
    let left = inner.x.saturating_sub(padding.left);
    let buffer = frame.buffer_mut();
    for (y, &index) in (inner.y + header..inner.bottom()).zip(window) {
        // Without a frame at the side, the cursor's row runs to the edge.
        if index == app.lists.shown().list_selected()
            && matches!(border, Border::Top | Border::None)
        {
            buffer.set_style(Rect::new(left, y, padding.left, 1), theme.style("current"));
        }
        let list = app.lists.shown();
        let marked = list
            .item_at(index)
            .is_some_and(|item| list.view().selected.contains(&item.id));
        if marked && let Some(cell) = buffer.cell_mut((left, y)) {
            cell.set_symbol(MARK)
                .set_style(theme.style("accent").add_modifier(Modifier::BOLD));
        }
    }
}

/// The block that frames a table.
fn frame_block(border: Border) -> Block<'static> {
    match border {
        Border::Full => Block::bordered(),
        Border::Rounded => Block::bordered().border_type(BorderType::Rounded),
        Border::Top => Block::default().borders(Borders::TOP),
        Border::None => Block::default(),
    }
}

/// Space between the frame and the cells. Without sides to the frame there is
/// nothing to keep the cells from, so they run to the edges, until there are
/// selected rows to mark beside them.
fn padding(border: Border, selecting: bool) -> Padding {
    match border {
        Border::Full | Border::Rounded => Padding::new(1, 1, 0, 0),
        Border::Top | Border::None if selecting => Padding::new(2, 0, 0, 0),
        Border::Top | Border::None => Padding::ZERO,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::config::Config;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    /// The header line of a view with two content-sized columns.
    fn header_line(table: &str) -> String {
        let config = Config::with_views(
            "",
            &[(
                "v",
                &format!(
                    r#"
[list]
command = "true"

[table]
{table}

[[table.columns]]
header = "One"
selector = "name"
width = "auto"

[[table.columns]]
header = "Two"
selector = "name"
width = "auto"
"#
                ),
            )],
        )
        .unwrap();
        let mut app = App::new(config, None, None);
        app.lists
            .shown_mut()
            .view_mut()
            .items
            .push(crate::item::Item::new("x"));
        app.lists.shown_mut().recompute_cache();
        let mut terminal = Terminal::new(TestBackend::new(20, 4)).unwrap();
        terminal
            .draw(|frame| draw(frame, frame.area(), &app))
            .unwrap();

        let buffer = terminal.backend().buffer();
        (0..20).map(|x| buffer[(x, 1)].symbol()).collect()
    }

    #[test]
    fn columns_are_two_cells_apart_unless_the_view_says_otherwise() {
        assert_eq!(header_line(""), "│ One  Two         │");
        assert_eq!(header_line("column_spacing = 1"), "│ One Two          │");
    }

    #[test]
    fn a_failing_expression_shows_a_marker_and_one_error_however_often_it_draws() {
        let config = Config::with_views(
            "",
            &[(
                "v",
                r#"
[list]
command = "true"

[table]
show_header = false

[[table.columns]]
selector = "{item.count + 1}"
width = "fill"
"#,
            )],
        )
        .unwrap();
        let mut app = App::new(config, None, None);
        app.lists
            .shown_mut()
            .view_mut()
            .items
            .push(crate::item::Item::new("x"));
        app.lists.shown_mut().recompute_cache();
        let mut terminal = Terminal::new(TestBackend::new(40, 4)).unwrap();
        for _ in 0..3 {
            terminal
                .draw(|frame| draw(frame, frame.area(), &app))
                .unwrap();
            app.collect_reports();
        }

        let buffer = terminal.backend().buffer();
        let row: String = (0..40).map(|x| buffer[(x, 1)].symbol()).collect();
        assert!(row.contains(crate::expr::ERROR_MARKER), "got: {row}");
        assert_eq!(app.errors.len(), 1);
        let (name, message) = &app.errors[0];
        assert_eq!(name, "v");
        assert!(
            message.starts_with("views.v.table.columns[0].selector: "),
            "got: {message}"
        );
    }

    /// An app listing these names, in a table of two auto columns with headers.
    fn named_app(names: &[String]) -> App {
        let config = Config::with_views(
            "",
            &[(
                "v",
                r#"
[list]
command = "true"

[table]
border = "none"

[[table.columns]]
header = "One"
selector = "name"
width = "auto"

[[table.columns]]
header = "Two"
selector = "name"
width = "auto"
"#,
            )],
        )
        .unwrap();
        let mut app = App::new(config, None, None);
        for name in names {
            let mut item = crate::item::Item::new(name);
            item.set_value("name", serde_json::Value::String(name.clone()));
            app.lists.shown_mut().view_mut().items.push(item);
        }
        app.lists.shown_mut().recompute_cache();
        app
    }

    /// The text of each line of a screen `height` lines tall.
    fn lines(app: &App, height: u16) -> Vec<String> {
        lines_of(app, 60, height)
    }

    fn lines_of(app: &App, width: u16, height: u16) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| draw(frame, frame.area(), app))
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
            .collect()
    }

    #[test]
    fn with_no_rows_the_title_and_headers_stay_and_say_why() {
        let mut app = named_app(&[]);
        let screen = lines(&app, 5);
        assert_eq!(screen[0].trim_end(), "v");
        assert_eq!(screen[1].trim_end(), "One  Two");
        assert_eq!(screen[3].trim(), "No items found for view 'v'.");

        app = named_app(&numbered(3));
        app.set_filter("zzz");
        app.lists.shown_mut().recompute_cache();
        let screen = lines(&app, 5);
        assert_eq!(screen[0].trim_end(), "v");
        assert_eq!(screen[1].trim_end(), "One  Two");
        assert_eq!(screen[3].trim(), "Nothing matches \"zzz\"");

        // A long one is cut to fit.
        app.set_filter(&"z".repeat(80));
        app.lists.shown_mut().recompute_cache();
        let screen = lines_of(&app, 40, 5);
        assert_eq!(
            screen[3],
            format!("Nothing matches \"{}…\"", "z".repeat(21))
        );
    }

    fn numbered(count: usize) -> Vec<String> {
        (0..count).map(|i| format!("item-{i:02}")).collect()
    }

    #[test]
    fn only_the_rows_that_show_are_prepared_and_the_cursor_stays_in_view() {
        let mut app = named_app(&numbered(50));
        // The title line, the header, and four rows.
        let screen = lines(&app, 6);
        assert!(screen[2].starts_with("item-00"), "got: {screen:?}");
        assert!(screen[5].starts_with("item-03"), "got: {screen:?}");
        assert_eq!(app.lists.shown().view().cells_ready(), 4);

        // A cursor past the bottom scrolls just far enough to show it there.
        app.put_cursor(20);
        let screen = lines(&app, 6);
        assert!(screen[2].starts_with("item-17"), "got: {screen:?}");
        assert!(screen[5].starts_with("item-20"), "got: {screen:?}");
        assert_eq!(app.lists.shown().view().cells_ready(), 8);

        // Moving up inside the window doesn't scroll it.
        app.put_cursor(18);
        let screen = lines(&app, 6);
        assert!(screen[2].starts_with("item-15"), "got: {screen:?}");
        assert!(screen[5].starts_with("item-18"), "got: {screen:?}");
    }

    #[test]
    fn auto_columns_grow_as_wider_rows_show_and_do_not_shrink_when_they_leave() {
        let mut names = numbered(10);
        names[8] = "a-much-longer-name".into();
        let mut app = named_app(&names);
        // Four rows show at first, and none of them is the long one.
        let narrow = lines(&app, 6)[1].clone();
        assert_eq!(narrow.find("Two"), Some(9), "got: {narrow}");

        app.put_cursor(8);
        let wide = lines(&app, 6)[1].clone();
        assert_eq!(wide.find("Two"), Some(20), "got: {wide}");

        // Scrolling back to short names keeps the width, so nothing shifts.
        app.put_cursor(3);
        let back = lines(&app, 6)[1].clone();
        assert_eq!(back.find("Two"), Some(20), "got: {back}");

        // Until the rows change, which measures them again.
        app.lists.shown_mut().recompute_cache();
        let measured = lines(&app, 6)[1].clone();
        assert_eq!(measured.find("Two"), Some(9), "got: {measured}");
    }

    /// The first rows of the screen for a view with a few items.
    fn screen(border: Option<&str>, height: u16) -> (Vec<String>, usize) {
        let setting = border
            .map(|b| format!("border = \"{b}\"\n"))
            .unwrap_or_default();
        let config = Config::with_views(
            &format!("{setting}[views.things]\nlabel = \"Things\"\ndefault_sort = \"name\"\n"),
            &[(
                "things",
                "[list]\ncommand = \"true\"\n[sorts.name]\nfield = \"name\"\nlabel = \"A to Z\"\n",
            )],
        )
        .unwrap();
        let mut app = App::new(config, None, None);
        for name in ["a", "b", "c", "d", "e", "f"] {
            let mut item = crate::item::Item::new(name);
            item.set_value("name", serde_json::Value::String(name.into()));
            app.lists.shown_mut().view_mut().items.push(item);
        }
        app.lists.shown_mut().recompute_cache();
        let mut terminal = Terminal::new(TestBackend::new(30, height)).unwrap();
        terminal
            .draw(|frame| draw(frame, frame.area(), &app))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let lines = (0..height)
            .map(|y| (0..30).map(|x| buffer[(x, y)].symbol()).collect())
            .collect();
        (lines, app.lists.shown().window().len())
    }

    #[test]
    fn a_table_is_framed_as_the_border_setting_says() {
        let (full, rows) = screen(None, 6);
        assert_eq!(full[0], "┌ Things ────── sort: A to Z ┐");
        assert_eq!(full[1], "│ a                          │");
        assert_eq!(rows, 4);

        let (rounded, _) = screen(Some("rounded"), 6);
        assert_eq!(rounded[0], "╭ Things ────── sort: A to Z ╮");

        let (top, rows) = screen(Some("top"), 6);
        assert_eq!(top[0], "Things ────────── sort: A to Z");
        assert_eq!(top[1], format!("{:<30}", "a"));
        assert_eq!(rows, 5);

        let (none, rows) = screen(Some("none"), 6);
        assert_eq!(none[0], "Things            sort: A to Z");
        assert_eq!(none[1], format!("{:<30}", "a"));
        assert_eq!(rows, 5);
    }

    #[test]
    fn without_sides_the_current_row_runs_to_the_edge() {
        let config = Config::with_views(
            "border = \"top\"\n",
            &[("v", "[list]\ncommand = \"true\"\n")],
        )
        .unwrap();
        let mut app = App::new(config, None, None);
        let mut item = crate::item::Item::new("a");
        item.set_value("name", serde_json::Value::String("a".into()));
        app.lists.shown_mut().view_mut().items.push(item);
        app.lists.shown_mut().recompute_cache();
        let mut terminal = Terminal::new(TestBackend::new(14, 4)).unwrap();
        terminal
            .draw(|frame| draw(frame, frame.area(), &app))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let current = app.theme().style("current").bg;
        assert_eq!(buffer[(13, 1)].bg, current.unwrap());
    }

    #[test]
    fn a_views_table_can_set_its_own_border() {
        let config = Config::with_views(
            "border = \"top\"\n",
            &[(
                "v",
                "[list]\ncommand = \"true\"\n[table]\nborder = \"none\"\n",
            )],
        )
        .unwrap();
        assert_eq!(App::new(config, None, None).border(), Border::None);
    }

    #[test]
    fn the_title_bar_calls_a_view_by_its_name_unless_it_has_a_label() {
        let config = Config::with_views("", &[("repos", "[list]\ncommand = \"true\"\n")]).unwrap();
        let app = App::new(config, None, None);
        assert_eq!(ui::bar::view_title(&app), "repos");
        let config = Config::with_views(
            "",
            &[(
                "repos",
                "label = \"Repositories\"\n[list]\ncommand = \"true\"\n",
            )],
        )
        .unwrap();
        assert_eq!(
            ui::bar::view_title(&App::new(config, None, None)),
            "Repositories"
        );
    }

    #[test]
    fn a_sort_is_called_by_its_name_unless_it_has_a_label() {
        let config = Config::with_views("", &[("v", "default_sort = \"name\"\n[list]\ncommand = \"true\"\n[sorts.name]\nfield = \"name\"\n[sorts.used]\nscore = \"x\"\nlabel = \"most used\"\n")])
        .unwrap();
        let mut app = App::new(config, None, None);
        assert_eq!(
            ui::bar::words(&app, ui::bar::Slot::Sort).as_deref(),
            Some("sort: name")
        );
        app.lists.shown_mut().view_mut().active_sort = Some(1);
        assert_eq!(
            ui::bar::words(&app, ui::bar::Slot::Sort).as_deref(),
            Some("sort: most used")
        );
        app.lists.shown_mut().view_mut().active_sort = None;
        assert_eq!(
            ui::bar::words(&app, ui::bar::Slot::Sort),
            None,
            "unsorted has no title text"
        );
    }

    #[test]
    fn a_blank_sort_label_falls_back_to_the_name_in_the_title_bar() {
        let config = Config::with_views("", &[("v", "default_sort = \"empty\"\n[list]\ncommand = \"true\"\n[sorts.empty]\nfield = \"name\"\nlabel = \"\"\n[sorts.spaces]\nfield = \"name\"\nlabel = \"   \"\n")])
        .unwrap();
        let mut app = App::new(config, None, None);
        assert_eq!(
            ui::bar::words(&app, ui::bar::Slot::Sort).as_deref(),
            Some("sort: empty")
        );
        app.lists.shown_mut().view_mut().active_sort = Some(1);
        assert_eq!(
            ui::bar::words(&app, ui::bar::Slot::Sort).as_deref(),
            Some("sort: spaces")
        );
    }

    #[test]
    fn an_unsorted_view_leaves_the_right_of_the_title_bar_empty() {
        let config = Config::with_views("border = \"top\"\n", &[("things", "label = \"Things\"\n[list]\ncommand = \"true\"\n[sorts.name]\nfield = \"name\"\nlabel = \"A to Z\"\n")])
        .unwrap();
        let mut app = App::new(config, None, None);
        assert_eq!(ui::bar::words(&app, ui::bar::Slot::Sort), None);
        let mut item = crate::item::Item::new("a");
        item.set_value("name", serde_json::Value::String("a".into()));
        app.lists.shown_mut().view_mut().items.push(item);
        app.lists.shown_mut().recompute_cache();
        let mut terminal = Terminal::new(TestBackend::new(30, 4)).unwrap();
        terminal
            .draw(|frame| draw(frame, frame.area(), &app))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let top: String = (0..30).map(|x| buffer[(x, 0)].symbol()).collect();
        assert!(top.starts_with("Things ─"), "got: {top}");
        assert!(!top.contains("sort"), "got: {top}");
    }

    /// Select these rows of an app's view.
    fn mark(app: &mut App, ids: &[&str]) {
        for id in ids {
            let item = app
                .lists
                .shown()
                .view()
                .items
                .iter()
                .find(|item| item.id == *id)
                .cloned()
                .unwrap_or_else(|| crate::item::Item::new(*id));
            app.lists.shown_mut().view_mut().selected.select(&item);
        }
    }

    #[test]
    fn selected_rows_are_marked_beside_the_cells_without_a_side_frame() {
        let mut app = named_app(&numbered(3));
        let before = lines(&app, 5);
        assert!(before[2].starts_with("item-00"), "got: {before:?}");

        mark(&mut app, &["item-01"]);
        let after = lines(&app, 5);

        assert_eq!(after[0], before[0], "the title counts nothing");
        assert!(after[1].starts_with("  One"), "{after:?}");
        assert!(after[2].starts_with("  item-00"), "{after:?}");
        assert!(after[3].starts_with("✓ item-01"), "{after:?}");

        // The cursor's row still runs to the edge, and is not marked by it.
        let mut terminal = Terminal::new(TestBackend::new(60, 5)).unwrap();
        terminal
            .draw(|frame| draw(frame, frame.area(), &app))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let current = app.theme().style("current").bg.unwrap();
        for x in [0, 1, 2, 59] {
            assert_eq!(buffer[(x, 2)].bg, current, "{x}");
            assert_ne!(buffer[(x, 3)].bg, current, "{x}");
        }
    }

    #[test]
    fn a_box_marks_selected_rows_in_its_padding_so_nothing_moves() {
        let config = Config::with_views(
            "border = \"full\"\n",
            &[("v", "[list]\ncommand = \"true\"\n")],
        )
        .unwrap();
        let mut app = App::new(config, None, None);
        for id in ["a", "b"] {
            let mut item = crate::item::Item::new(id);
            item.set_value("name", serde_json::Value::String(id.into()));
            app.lists.shown_mut().view_mut().items.push(item);
        }
        app.lists.shown_mut().recompute_cache();
        let before = lines(&app, 5);
        mark(&mut app, &["a"]);
        let after = lines(&app, 5);

        assert!(before[1].starts_with("│ a "), "{before:?}");
        assert!(after[1].starts_with("│✓a "), "{after:?}");
        assert_eq!(after[2], before[2]);
    }
}
