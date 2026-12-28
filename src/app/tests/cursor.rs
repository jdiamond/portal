//! Whether the cursor follows the top row or stays with its item. That shows
//! only once rows change, so these list again with a row that sorts first.

use super::*;

/// A view of the lines of a file, sorted by name, with the default keys. Its
/// list command waits while there is a file named `hold`. `format` goes with the
/// list command, to say what the lines are.
fn names_app(lines: &str, format: &str) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().display();
    std::fs::write(temp.path().join("list"), lines).unwrap();
    let config = Config::with_views(
        &format!(
            r"{defaults}
",
            defaults = include_str!("../../../config/defaults.toml")
        ),
        &[
            (
                "v",
                &format!(
                    r#"
default_sort = "name"

[list]
{format}
command = """while [ -e '{dir}/hold' ]; do sleep 0.01; done; cat '{dir}/list'"""

[sorts.name]
field = "name"
[sorts.reversed]
field = "name"
order = "desc"

[actions]
each = {{ run = "true", mode = "background", run_on = "selected_or_current" }}
away = {{ view = "w" }}

[keybindings]
"b" = "each"
"l" = "away"
"#
                ),
            ),
            (
                "w",
                r#"
default_sort = "name"

[list]
command = "printf 'y\\nz\\nx\\n'"

[sorts.name]
field = "name"
"#,
            ),
        ],
    )
    .unwrap();
    (App::new(config, None, None), temp)
}

async fn listed_names(lines: &str) -> (App, tempfile::TempDir) {
    let (mut app, temp) = names_app(lines, "");
    finish_list(&mut app).await;
    (app, temp)
}

/// The same with rows whose names a list can change while their IDs stay.
async fn listed_named() -> (App, tempfile::TempDir) {
    let (mut app, temp) = names_app(NAMED, "format = \"jsonl\"\nkey_field = \"id\"");
    finish_list(&mut app).await;
    (app, temp)
}

const THREE: &str = "charlie\nalpha\nbravo\n";
/// The same with one that sorts above them all.
const FOUR_NOW: &str = "charlie\nalpha\nbravo\naardvark\n";

fn under_cursor(app: &App) -> &str {
    &app.lists
        .shown()
        .current_item()
        .expect("the cursor is on a row")
        .id
}

/// List again with a new top row, and say where that leaves the cursor.
async fn after_a_new_top_row<'a>(app: &'a mut App, temp: &tempfile::TempDir) -> &'a str {
    reload_with(app, temp, FOUR_NOW).await;
    under_cursor(app)
}

#[tokio::test]
async fn going_to_the_top_follows_the_top_row_again() {
    let (mut app, temp) = listed_names(THREE).await;
    type_keys(&mut app, "jg");
    assert_eq!(after_a_new_top_row(&mut app, &temp).await, "aardvark");
}

#[tokio::test]
async fn selecting_a_range_keeps_the_cursor_on_its_row() {
    let (mut app, temp) = listed_names(THREE).await;
    type_keys(&mut app, "j g");
    // Back at the top, the range runs from the row toggled to here.
    type_keys(&mut app, "gX");
    assert_eq!(after_a_new_top_row(&mut app, &temp).await, "alpha");
}

#[tokio::test]
async fn an_action_on_rows_elsewhere_leaves_the_cursor_following_the_top() {
    // With its key, and picked from the action picker.
    let picked = [KeyCode::Char('a'), KeyCode::Char('e'), KeyCode::Enter];
    for keys in [&[KeyCode::Char('b')][..], &picked] {
        let (mut app, temp) = listed_names(THREE).await;
        type_keys(&mut app, "j g");
        press_all(&mut app, keys);
        assert!(app.menu().is_none(), "{keys:?}");
        finished(&mut app).await;
        assert_eq!(after_a_new_top_row(&mut app, &temp).await, "aardvark");
    }
}

#[tokio::test]
async fn a_cancelled_search_leaves_the_cursor_following_the_top() {
    let (mut app, temp) = listed_names(THREE).await;
    type_keys(&mut app, "/char");
    assert_eq!(under_cursor(&app), "charlie");
    press(&mut app, KeyCode::Esc);
    assert_eq!(after_a_new_top_row(&mut app, &temp).await, "aardvark");
}

#[tokio::test]
async fn entering_a_search_with_no_match_leaves_the_cursor_as_it_was() {
    // Following the top, or staying with the row it was moved to.
    for (keys, after) in [("/zz", "aardvark"), ("j/zz", "bravo")] {
        let (mut app, temp) = listed_names(THREE).await;
        type_keys(&mut app, keys);
        press(&mut app, KeyCode::Enter);
        assert_eq!(after_a_new_top_row(&mut app, &temp).await, after);
    }
}

#[tokio::test]
async fn a_search_that_loses_its_row_does_not_send_a_held_cursor_to_the_top() {
    for undo in [KeyCode::Char('z'), KeyCode::Esc] {
        let (mut app, temp) = listed_names(THREE).await;
        type_keys(&mut app, "j/");
        reload_with(&mut app, &temp, "alpha\ncharlie\n").await;
        assert_eq!(under_cursor(&app), "charlie", "the same row down");
        press(&mut app, undo);
        assert_eq!(under_cursor(&app), "charlie", "{undo:?}");
    }
}

#[tokio::test]
async fn a_reload_that_drops_the_cursors_row_keeps_its_place_in_the_list() {
    let (mut app, temp) = listed_names(THREE).await;
    type_keys(&mut app, "jj");
    assert_eq!(under_cursor(&app), "charlie");
    reload_with(&mut app, &temp, "alpha\nbravo\ndelta\n").await;
    assert_eq!(under_cursor(&app), "delta");
}

const NAMED: &str = r#"{"id":"1","name":"ant"}
{"id":"2","name":"bran"}
{"id":"3","name":"cat"}
"#;

#[tokio::test]
async fn a_reload_that_takes_the_cursors_row_out_of_the_filter_moves_to_the_top() {
    let (mut app, temp) = listed_named().await;
    type_keys(&mut app, "=an");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('j'));
    assert_eq!(under_cursor(&app), "2");
    reload_with(&mut app, &temp, &NAMED.replace("bran", "bee")).await;
    assert_eq!(under_cursor(&app), "1");
}

#[tokio::test]
async fn a_filter_that_drops_the_cursors_row_follows_the_top() {
    let (mut app, temp) = listed_names(THREE).await;
    type_keys(&mut app, "j=al");
    press(&mut app, KeyCode::Enter);
    assert_eq!(under_cursor(&app), "alpha");
    reload_with(&mut app, &temp, "alpha\nbravo\nalef\n").await;
    assert_eq!(under_cursor(&app), "alef");
}

#[tokio::test]
async fn a_list_that_was_emptied_is_followed_from_the_top_again() {
    let (mut app, temp) = listed_names(THREE).await;
    press(&mut app, KeyCode::Char('j'));
    reload_with(&mut app, &temp, "").await;
    assert!(app.lists.shown().view().items.is_empty());
    reload_with(&mut app, &temp, THREE).await;
    assert_eq!(under_cursor(&app), "alpha");
}

#[tokio::test]
async fn a_reload_puts_a_cursor_that_is_not_held_on_the_top_row_at_once() {
    let (mut app, temp) = listed_names(THREE).await;
    // A search cancelled after a row arrived above the one it started on
    // leaves the cursor below the top, though nothing holds it there.
    press(&mut app, KeyCode::Char('/'));
    reload_with(&mut app, &temp, FOUR_NOW).await;
    press(&mut app, KeyCode::Esc);
    flag(&temp, "hold");
    app.dispatch_action(Action::Reload);
    assert_eq!(under_cursor(&app), "aardvark", "before the new list is in");
    unflag(&temp, "hold");
    listed(&mut app).await;
}

#[tokio::test]
async fn coming_back_to_a_view_keeps_the_cursor_on_its_row_for_good() {
    let (mut app, temp) = listed_names(THREE).await;
    type_keys(&mut app, "jl");
    wait_for_lists(&mut app).await;
    type_keys(&mut app, "[");
    assert_eq!(under_cursor(&app), "bravo");
    assert_eq!(after_a_new_top_row(&mut app, &temp).await, "bravo");
}

#[tokio::test]
async fn coming_back_to_a_view_left_at_the_top_shows_the_top_row() {
    let (mut app, _temp) = listed_names(THREE).await;
    type_keys(&mut app, "l");
    wait_for_lists(&mut app).await;
    type_keys(&mut app, "[");
    assert_eq!(under_cursor(&app), "alpha", "not the first one listed");
}

#[tokio::test]
async fn coming_back_to_a_row_the_filter_now_leaves_out_moves_to_the_top() {
    let (mut app, _temp) = listed_named().await;
    type_keys(&mut app, "=an");
    press(&mut app, KeyCode::Enter);
    type_keys(&mut app, "jl");
    wait_for_lists(&mut app).await;
    // Details arrive while the view is away.
    let away = app.lists.others().iter().map(List::view);
    let view = away
        .into_iter()
        .find(|view| view.config.name == "v")
        .unwrap();
    let mut patch = Item::new(view.items[1].id.clone());
    patch.set_value("name", serde_json::Value::String("bee".into()));
    let details = StatusUpdate::DetailsFinished {
        id: patch.id.clone(),
        result: Ok(Some(patch)),
    };
    view.action_tx.send(details).unwrap();
    app.drain_status();
    type_keys(&mut app, "[");
    assert_eq!(under_cursor(&app), "1");
}

#[tokio::test]
async fn a_new_order_keeps_a_cursor_that_is_not_held_on_the_top_row() {
    let (mut app, _temp) = listed_names(THREE).await;
    assert_eq!(under_cursor(&app), "alpha");
    press(&mut app, KeyCode::Char('s'));
    assert_eq!(under_cursor(&app), "charlie");
}

// A filter that hides every row hides the cursor's too, so clearing it shows
// where the cursor was left.

#[tokio::test]
async fn a_view_come_back_to_has_no_cursor_from_the_one_left() {
    let (mut app, _temp) = listed_names(THREE).await;
    type_keys(&mut app, "=zzz");
    press(&mut app, KeyCode::Enter);
    type_keys(&mut app, "l");
    wait_for_lists(&mut app).await;
    type_keys(&mut app, "jj[");
    press(&mut app, KeyCode::Esc);
    assert_eq!(under_cursor(&app), "alpha", "where this view's was");
}

#[tokio::test]
async fn a_list_that_was_emptied_has_no_cursor_from_before() {
    let (mut app, temp) = listed_names(THREE).await;
    type_keys(&mut app, "=br");
    press(&mut app, KeyCode::Enter);
    reload_with(&mut app, &temp, "").await;
    reload_with(&mut app, &temp, "foxtrot\ndelta\necho\n").await;
    press(&mut app, KeyCode::Esc);
    assert_eq!(under_cursor(&app), "foxtrot");
}

#[tokio::test]
async fn a_new_order_puts_a_cursor_left_on_a_hidden_row_back_on_one_that_shows() {
    let (mut app, _temp) = listed_named().await;
    type_keys(&mut app, "=an");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('j'));
    app.lists.shown_mut().rows_mut().put(2);
    press(&mut app, KeyCode::Char('s'));
    assert_eq!(under_cursor(&app), "1", "the top row");
}

#[tokio::test]
async fn a_view_come_back_to_leaves_a_cursor_that_is_not_held_where_it_was() {
    let (mut app, temp) = listed_names(THREE).await;
    // A search cancelled after a row arrived above the one it started on
    // leaves the cursor below the top, though nothing holds it there.
    press(&mut app, KeyCode::Char('/'));
    reload_with(&mut app, &temp, FOUR_NOW).await;
    press(&mut app, KeyCode::Esc);

    type_keys(&mut app, "l");
    wait_for_lists(&mut app).await;
    type_keys(&mut app, "[");

    assert_eq!(under_cursor(&app), "alpha");
    assert!(!app.lists.shown().rows().is_held());
}

#[tokio::test]
async fn a_view_come_back_to_has_its_search_and_column_widths() {
    let (mut app, _temp) = listed_names(THREE).await;
    // No default key searches backward.
    app.dispatch_action(Action::SearchBackward);
    type_keys(&mut app, "br");
    press(&mut app, KeyCode::Enter);
    // As a row scrolled past would have left them.
    app.lists.shown().widest_content(vec![30]);

    type_keys(&mut app, "l");
    wait_for_lists(&mut app).await;
    assert_eq!(app.lists.shown().search_text(), "");
    type_keys(&mut app, "[");

    assert_eq!(app.lists.shown().search_text(), "br");
    assert_eq!(
        app.lists.shown().search_direction(),
        SearchDirection::Backward
    );
    assert_eq!(under_cursor(&app), "bravo");
    assert_eq!(app.lists.shown().widest_content(vec![1]), [30]);
}

#[tokio::test]
async fn a_search_still_being_typed_stays_as_far_as_it_got_when_the_view_changes() {
    let (mut app, _temp) = listed_names(THREE).await;
    type_keys(&mut app, "/br");

    // No key leaves a view from a prompt.
    run_named(&mut app, "away");
    assert!(app.prompt().is_none());
    wait_for_lists(&mut app).await;
    type_keys(&mut app, "[");

    assert!(app.prompt().is_none());
    assert_eq!(app.lists.shown().search_text(), "br");
    assert_eq!(under_cursor(&app), "bravo");
    // The next search starts from here, and not from where that one did.
    type_keys(&mut app, "/");
    press(&mut app, KeyCode::Esc);
    assert_eq!(under_cursor(&app), "bravo");
    assert_eq!(app.lists.shown().search_text(), "br");
}

#[tokio::test]
async fn a_reload_that_ends_while_away_and_drops_the_cursors_row_keeps_its_place() {
    let (mut app, temp) = listed_names("charlie\nalpha\nbravo\ndelta\n").await;
    press(&mut app, KeyCode::Char('j'));
    assert_eq!(under_cursor(&app), "bravo");
    std::fs::write(temp.path().join("list"), "charlie\nalpha\ndelta\n").unwrap();
    flag(&temp, "hold");
    app.dispatch_action(Action::Reload);

    type_keys(&mut app, "l");
    unflag(&temp, "hold");
    wait_for_lists(&mut app).await;
    type_keys(&mut app, "[");

    assert_eq!(under_cursor(&app), "charlie", "the second row still");
    assert!(app.lists.shown().rows().is_held());
}

#[tokio::test]
async fn rows_that_arrive_off_screen_are_placed_once_the_view_is_shown() {
    let (mut app, temp) = names_app(THREE, "");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    type_keys(&mut app, "l");
    unflag(&temp, "hold");
    wait_for_lists(&mut app).await;

    let left = &app.lists.others()[0];
    assert_eq!(left.view().items.len(), 3, "taken in all the same");
    assert!(left.filtered_indices().is_empty(), "not sorted while away");

    type_keys(&mut app, "[");
    assert_eq!(shown(&app), ["alpha", "bravo", "charlie"]);
    assert_eq!(under_cursor(&app), "alpha", "following the top row");
    assert!(!app.lists.shown().rows().is_held());
}

/// A view that goes to another, with the cursor on `c`. That one lists once
/// there is no file named `hold`, and goes on running while there is one named
/// `end`. `touch` makes it stale.
fn going_to_c() -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().display();
    std::fs::write(temp.path().join("list"), "a\nb\nc\n").unwrap();
    let config = Config::with_views(
        include_str!("../../../config/defaults.toml"),
        &[
            (
                "w",
                r#"
[list]
command = "echo x"

[actions]
go = { view = "v", cursor = "c" }
touch = { run = "true", mode = "background", invalidates = { view = "v" } }

[keybindings]
"l" = "go"
"b" = "touch"
"#,
            ),
            (
                "v",
                &format!(
                    r#"
[list]
command = """while [ -e '{dir}/hold' ]; do sleep 0.01; done; cat '{dir}/list'
while [ -e '{dir}/end' ]; do sleep 0.01; done"""
"#
                ),
            ),
        ],
    )
    .unwrap();
    (App::new(config, None, None), temp)
}

/// Go there and type a filter that hides every row before any come, then take it
/// back out once they have, which leaves the cursor following the top.
async fn a_filter_typed_before_c_came_and_cleared(app: &mut App, temp: &tempfile::TempDir) {
    open(app).await;
    flag(temp, "hold");
    flag(temp, "end");
    type_keys(app, "l=zz");
    unflag(temp, "hold");
    drain_until(app, |app| app.lists.shown().view().items.len() == 3).await;
    press(app, KeyCode::Backspace);
    press(app, KeyCode::Backspace);
    press(app, KeyCode::Enter);
}

#[tokio::test]
async fn clearing_the_filter_that_hid_a_row_for_the_cursor_goes_to_it() {
    let (mut app, temp) = going_to_c();
    a_filter_typed_before_c_came_and_cleared(&mut app, &temp).await;
    app.drain_status();
    assert_eq!(under_cursor(&app), "c");
    unflag(&temp, "end");
}

#[tokio::test]
async fn coming_back_goes_to_a_row_for_the_cursor_that_a_filter_hid() {
    let (mut app, temp) = going_to_c();
    a_filter_typed_before_c_came_and_cleared(&mut app, &temp).await;
    // Left before another turn, and the list ends with no more rows.
    type_keys(&mut app, "[");
    unflag(&temp, "end");
    wait_for_lists(&mut app).await;
    type_keys(&mut app, "]");
    assert_eq!(under_cursor(&app), "c");
}

#[tokio::test]
async fn a_reload_on_return_still_looks_for_the_row_for_the_cursor() {
    let (mut app, temp) = going_to_c();
    open(&mut app).await;
    std::fs::write(temp.path().join("list"), "a\nb\n").unwrap();
    flag(&temp, "hold");
    type_keys(&mut app, "l[");
    unflag(&temp, "hold");
    wait_for_lists(&mut app).await;
    std::fs::write(temp.path().join("list"), "a\nb\nc\n").unwrap();
    type_keys(&mut app, "b");
    finished(&mut app).await;
    type_keys(&mut app, "]");
    wait_for_lists(&mut app).await;
    assert_eq!(under_cursor(&app), "c");
}

#[tokio::test]
async fn a_new_list_that_comes_while_away_forgets_rows_waiting_to_be_placed() {
    let (mut app, temp) = listed_names(THREE).await;
    std::fs::write(temp.path().join("list"), "alpha\n").unwrap();
    flag(&temp, "hold");
    app.dispatch_action(Action::Reload);
    type_keys(&mut app, "l");
    // Details for the last row, which the new list is too short to have.
    let view = app.lists.others()[0].view();
    let id = view.items[2].id.clone();
    let details = StatusUpdate::DetailsFinished {
        id: id.clone(),
        result: Ok(Some(Item::new(id))),
    };
    view.action_tx.send(details).unwrap();
    app.drain_status();
    unflag(&temp, "hold");
    wait_for_lists(&mut app).await;
    type_keys(&mut app, "[");
    assert_eq!(shown(&app), ["alpha"]);
}
