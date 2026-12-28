//! Showing only the selected rows with `*`, and what it puts in place of the
//! filter, search, and cursor.

use super::*;

/// The IDs of the rows shown now, in order.
fn displayed(app: &App) -> Vec<String> {
    app.lists
        .shown()
        .filtered_indices()
        .iter()
        .filter_map(|&index| app.lists.shown().item_at(index))
        .map(|item| item.id.clone())
        .collect()
}

fn lines(temp: &tempfile::TempDir, file: &str) -> Vec<String> {
    std::fs::read_to_string(temp.path().join(file))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

fn current_id(app: &App) -> Option<&str> {
    app.lists
        .shown()
        .current_item()
        .map(|item| item.id.as_str())
}

#[test]
fn star_shows_selected_items_in_order_and_puts_filter_and_search_aside() {
    let (mut app, _temp) = selecting_app(&FOUR);
    toggle(&mut app, &["delta", "charlie"]);
    app.apply_filter("e");
    cursor_on(&mut app, "charlie");
    app.lists.shown_mut().set_search_text("br");
    assert_eq!(displayed(&app), ["charlie", "delta"]);
    assert_eq!(current_id(&app), Some("charlie"));

    press(&mut app, KeyCode::Char('*'));
    assert!(app.lists.shown().showing_selected());
    assert_eq!(displayed(&app), ["delta", "charlie"]);
    assert_eq!(current_id(&app), Some("delta"));
    assert_eq!(app.lists.shown().filter_text(), "e");
    assert_eq!(app.lists.shown().search_text(), "br");
    assert_eq!(
        ui::bar::words(&app, ui::bar::Slot::Selected).as_deref(),
        Some("Selected only")
    );
    assert_eq!(ui::bar::words(&app, ui::bar::Slot::Filter), None);
    assert_eq!(ui::bar::words(&app, ui::bar::Slot::Search), None);

    // Filtering and searching are off while showing selected only.
    for key in ['=', '/'] {
        press(&mut app, KeyCode::Char(key));
        assert!(app.prompt().is_none(), "no prompt for {key:?}");
        assert_eq!(app.lists.shown().filter_text(), "e");
        assert_eq!(app.lists.shown().search_text(), "br");
        assert_eq!(
            app.notice.as_ref().map(|(notice, _)| notice.as_str()),
            Some("Not while showing selected only")
        );
    }

    // `*` leaves and puts everything back.
    app.notice = None;
    press(&mut app, KeyCode::Char('*'));
    assert!(!app.lists.shown().showing_selected());
    assert_eq!(app.lists.shown().filter_text(), "e");
    assert_eq!(app.lists.shown().search_text(), "br");
    assert_eq!(current_id(&app), Some("charlie"));

    // Esc leaves too, without clearing the filter or search.
    press(&mut app, KeyCode::Char('*'));
    assert!(app.lists.shown().showing_selected());
    press(&mut app, KeyCode::Esc);
    assert!(!app.lists.shown().showing_selected());
    assert_eq!(app.lists.shown().filter_text(), "e");
    assert_eq!(app.lists.shown().search_text(), "br");
    assert_eq!(current_id(&app), Some("charlie"));
    assert_eq!(displayed(&app), ["charlie", "delta"]);
}

#[test]
fn a_row_unselected_while_showing_selected_stays_until_leaving() {
    let (mut app, _temp) = selecting_app(&FOUR);
    toggle(&mut app, &["alpha", "bravo", "charlie"]);
    press(&mut app, KeyCode::Char('*'));
    assert_eq!(displayed(&app), ["alpha", "bravo", "charlie"]);

    app.lists.shown_mut().step(1);
    assert_eq!(current_id(&app), Some("bravo"));
    press(&mut app, KeyCode::Char('x'));
    assert_eq!(marked(&app), ["alpha", "charlie"]);
    assert_eq!(
        displayed(&app),
        ["alpha", "bravo", "charlie"],
        "the unselected row stays visible"
    );
    assert_eq!(current_id(&app), Some("bravo"));

    press(&mut app, KeyCode::Char('*'));
    assert_eq!(marked(&app), ["alpha", "charlie"]);
    assert_eq!(displayed(&app), ["alpha", "bravo", "charlie", "delta"]);
    press(&mut app, KeyCode::Char('*'));
    assert_eq!(
        displayed(&app),
        ["alpha", "charlie"],
        "leaving and returning drops the unselected row"
    );
}

#[test]
fn matching_in_selected_only_runs_on_the_rows_still_selected() {
    let (mut app, temp) = selecting_app(&FOUR);
    toggle(&mut app, &["alpha", "bravo", "charlie"]);
    press(&mut app, KeyCode::Char('*'));
    app.lists.shown_mut().step(1);
    assert_eq!(current_id(&app), Some("bravo"));
    press(&mut app, KeyCode::Char('x'));
    assert_eq!(marked(&app), ["alpha", "charlie"]);

    press(&mut app, KeyCode::Char('m'));
    run_waiting(&mut app);
    assert_eq!(lines(&temp, "log"), ["alpha", "charlie"]);

    // Selecting the row again puts it at the end of the selection, though it
    // stays where it is while showing selected only.
    press(&mut app, KeyCode::Char('x'));
    assert_eq!(marked(&app), ["alpha", "bravo", "charlie"]);
    assert_eq!(displayed(&app), ["alpha", "bravo", "charlie"]);
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('*'));
    assert_eq!(displayed(&app), ["alpha", "charlie", "bravo"]);
}

#[test]
fn selected_only_shows_selected_items_the_list_no_longer_has() {
    let (mut app, _temp) = selecting_app(&FOUR);
    toggle(&mut app, &["alpha"]);
    list_again(&mut app, &["charlie", "delta"]);
    assert_eq!(marked(&app), ["alpha"]);
    assert_eq!(app.lists.shown().hidden_selected(), 1);

    press(&mut app, KeyCode::Char('*'));
    assert_eq!(displayed(&app), ["alpha"]);
    assert_eq!(current_id(&app), Some("alpha"));
    let item = app.lists.shown().current_item().unwrap();
    assert_eq!(item.text("name"), Some("alpha"));

    press(&mut app, KeyCode::Esc);
    assert_eq!(marked(&app), ["alpha"]);
}

#[test]
fn toggling_selected_only_is_not_a_step_in_view_history() {
    let (mut app, _temp) = selecting_app(&FOUR);
    toggle(&mut app, &["alpha"]);
    press(&mut app, KeyCode::Char('*'));
    press(&mut app, KeyCode::Char('['));
    assert!(app.lists.shown().showing_selected());
    assert_eq!(app.lists.shown().view().config.name, "v");
    press(&mut app, KeyCode::Esc);
    assert!(!app.lists.shown().showing_selected());
}

#[test]
fn an_empty_selection_shows_nothing_selected_and_leaves_cleanly() {
    let (mut app, _temp) = selecting_app(&FOUR);
    cursor_on(&mut app, "bravo");
    press(&mut app, KeyCode::Char('*'));
    assert!(app.lists.shown().showing_selected());
    assert!(displayed(&app).is_empty());
    assert!(app.lists.shown().current_item().is_none());
    assert_eq!(
        ui::bar::words(&app, ui::bar::Slot::Selected).as_deref(),
        Some("Selected only")
    );
    press(&mut app, KeyCode::Esc);
    assert_eq!(current_id(&app), Some("bravo"));
}

/// Draw the app on a screen this size and return its lines.
fn drawn(app: &mut App, width: u16, height: u16) -> Vec<String> {
    app.take_redraw();
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
        .collect()
}

/// The row lines between the title and status bars.
fn body(lines: &[String]) -> &[String] {
    &lines[1..lines.len() - 1]
}

fn marked_row(line: &str) -> bool {
    line.starts_with('✓')
}

#[test]
fn resizing_while_showing_selected_only_updates_the_rows_and_marks() {
    let (mut app, _temp) = selecting_app(&FOUR);
    toggle(&mut app, &FOUR);
    press(&mut app, KeyCode::Char('*'));

    // Two rows fit first, then four.
    let small = drawn(&mut app, 30, 4);
    assert_eq!(body(&small).len(), 2);
    assert!(body(&small)[0].contains("alpha"), "{small:?}");
    assert!(body(&small)[1].contains("bravo"), "{small:?}");

    let grown = drawn(&mut app, 30, 6);
    let rows = body(&grown);
    assert_eq!(rows.len(), 4);
    for (row, name) in rows.iter().zip(FOUR) {
        assert!(row.contains(name), "{name} is shown: {grown:?}");
        assert!(marked_row(row), "{name} is marked: {grown:?}");
    }

    // Shrinking scrolls to keep the cursor in view with the marks on the rows
    // they belong to.
    app.lists.shown_mut().step(2);
    let _ = drawn(&mut app, 30, 6);
    let shrunk = drawn(&mut app, 30, 4);
    assert!(body(&shrunk)[0].contains("bravo"), "{shrunk:?}");
    assert!(body(&shrunk)[1].contains("charlie"), "{shrunk:?}");
    assert!(marked_row(&body(&shrunk)[0]));
    assert!(marked_row(&body(&shrunk)[1]));

    // Unselecting the current row leaves it visible without its mark, and
    // moving on keeps marks beside their own rows.
    press(&mut app, KeyCode::Char('x'));
    let unselected = drawn(&mut app, 30, 4);
    assert!(marked_row(&body(&unselected)[0]), "{unselected:?}");
    assert!(!marked_row(&body(&unselected)[1]), "{unselected:?}");
    press(&mut app, KeyCode::Char('j'));
    let moved = drawn(&mut app, 30, 4);
    assert!(body(&moved)[0].contains("charlie"), "{moved:?}");
    assert!(body(&moved)[1].contains("delta"), "{moved:?}");
    assert!(!marked_row(&body(&moved)[0]), "{moved:?}");
    assert!(marked_row(&body(&moved)[1]), "{moved:?}");
}

#[tokio::test]
async fn leaving_selected_only_keeps_the_new_top_row_after_a_reload() {
    let temp = tempfile::tempdir().unwrap();
    let list = temp.path().join("list");
    std::fs::write(&list, "alpha\nbravo\ncharlie\ndelta\n").unwrap();
    let config = Config::with_views(
        include_str!("../../../config/defaults.toml"),
        &[(
            "v",
            &format!("[list]\ncommand = \"cat '{}'\"\n", list.display()),
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    toggle(&mut app, &["alpha", "bravo"]);
    press(&mut app, KeyCode::Char('g'));
    press(&mut app, KeyCode::Char('*'));
    assert_eq!(current_id(&app), Some("alpha"));

    std::fs::write(&list, "delta\nalpha\nbravo\ncharlie\n").unwrap();
    finish_list(&mut app).await;
    press(&mut app, KeyCode::Esc);

    assert_eq!(current_id(&app), Some("delta"));
}

#[test]
fn a_cursor_placement_made_while_showing_selected_only_stays_on_leaving() {
    let config = Config::with_views(
        include_str!("../../../config/defaults.toml"),
        &[(
            "v",
            r#"
[list]
command = "true"

[actions]
here = { view = "v", cursor = "delta" }

[keybindings]
"H" = "here"
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    for name in FOUR {
        let mut item = Item::new(name);
        item.set_value("name", serde_json::Value::String(name.into()));
        app.lists.shown_mut().view_mut().upsert_item(item);
    }
    app.lists.shown_mut().recompute_cache();
    app.lists.shown_mut().rows_mut().go_to_top();
    toggle(&mut app, &["alpha", "bravo"]);
    press(&mut app, KeyCode::Char('*'));
    assert_eq!(current_id(&app), Some("alpha"));

    press(&mut app, KeyCode::Char('H'));
    assert_eq!(
        current_id(&app),
        Some("alpha"),
        "still showing selected only"
    );
    press(&mut app, KeyCode::Esc);

    assert_eq!(current_id(&app), Some("delta"));
}

#[test]
fn hints_hide_search_and_filter_while_showing_selected_only() {
    let (mut app, _temp) = selecting_app(&FOUR);
    toggle(&mut app, &["alpha"]);
    let hints = |app: &App| ui::bar::words(app, ui::bar::Slot::Hints).unwrap_or_default();
    let normal = hints(&app);
    assert!(normal.contains("/ search"), "{normal}");
    assert!(normal.contains("= filter"), "{normal}");

    press(&mut app, KeyCode::Char('*'));
    let selected_only = hints(&app);
    assert!(!selected_only.contains("search"), "{selected_only}");
    assert!(!selected_only.contains("filter"), "{selected_only}");
    assert!(selected_only.contains("? help"), "{selected_only}");

    press(&mut app, KeyCode::Esc);
    assert_eq!(hints(&app), normal);
}
