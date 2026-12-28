use super::*;

/// A view of a file of names, less those in `gone`. `remove` adds to that
/// file and `touch` changes nothing, each listing again; `wait` runs for as
/// long as `hold` exists and lists nothing again.
fn removing_app() -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("list"), "ant\nbee\ncat\ndog\n").unwrap();
    std::fs::write(temp.path().join("gone"), "").unwrap();
    let dir = temp.path().display();
    let config = Config::with_views("", &[("v", &format!(r#"
[list]
command = "grep -vxFf '{dir}/gone' '{dir}/list'"

[actions]
remove = {{ run = """echo "$ITEM" >> '{dir}/gone'""", mode = "background", run_on = "selected", refresh = "list" }}
touch = {{ run = "true", mode = "background", refresh = "list" }}
wait = {{ run = """while [ -e '{dir}/hold' ]; do sleep 0.01; done""", mode = "background" }}
"#))])
        .unwrap();
    (App::new(config, None, None), temp)
}

#[tokio::test]
async fn removing_selected_rows_without_unselect_keeps_their_copies() {
    let (mut app, _temp) = removing_app();
    finish_list(&mut app).await;
    select(&mut app, &["ant", "bee", "cat"]);
    run_named(&mut app, "remove");
    drain_until(&mut app, |app| {
        app.lists.shown().view().items.len() == 1 && !app.lists.shown().view().listing
    })
    .await;
    assert_eq!(marked(&app), ["ant", "bee", "cat"]);
    assert_eq!(app.lists.shown().hidden_selected(), 3);
}

#[tokio::test]
async fn a_selected_row_that_goes_stays_selected_with_its_copy() {
    let (mut app, temp) = removing_app();
    finish_list(&mut app).await;
    select(&mut app, &["ant"]);
    std::fs::write(temp.path().join("gone"), "ant\n").unwrap();
    finish_list(&mut app).await;
    assert_eq!(marked(&app), ["ant"]);
    assert_eq!(app.lists.shown().hidden_selected(), 1);
}

/// The rows a waiting foreground action would run on.
fn waiting(app: &App) -> Vec<&str> {
    app.pending_spawn
        .as_ref()
        .map(|spawn| {
            spawn
                .rows
                .iter()
                .map(|(target, _)| target.id.as_str())
                .collect()
        })
        .unwrap_or_default()
}

fn lines(temp: &tempfile::TempDir, file: &str) -> Vec<String> {
    std::fs::read_to_string(temp.path().join(file))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn space_toggles_the_current_row_and_leaves_the_cursor_there() {
    let (mut app, _temp) = selecting_app(&FOUR);
    cursor_on(&mut app, "bravo");

    press(&mut app, KeyCode::Char(' '));
    assert_eq!(marked(&app), ["bravo"]);
    assert_eq!(current(&app), "bravo");

    press(&mut app, KeyCode::Char(' '));
    assert!(marked(&app).is_empty());
    assert_eq!(current(&app), "bravo");
}

#[test]
fn a_range_runs_from_the_last_row_toggled_in_the_order_shown() {
    let (mut app, _temp) = selecting_app(&FOUR);
    toggle(&mut app, &["charlie"]);
    cursor_on(&mut app, "alpha");
    press(&mut app, KeyCode::Char('X'));
    assert_eq!(marked(&app), ["alpha", "bravo", "charlie"]);

    // It adds to the selection, from the same row.
    cursor_on(&mut app, "delta");
    press(&mut app, KeyCode::Char('X'));
    assert_eq!(marked(&app), FOUR);

    // Sorted the other way, what lies between is what is shown between.
    ctrl(&mut app, 'x');
    toggle(&mut app, &["delta"]);
    press(&mut app, KeyCode::Char('s'));
    cursor_on(&mut app, "charlie");
    press(&mut app, KeyCode::Char('X'));
    assert_eq!(marked(&app), ["charlie", "delta"]);
}

#[test]
fn a_range_under_a_filter_takes_only_the_rows_it_shows() {
    let (mut app, _temp) = selecting_app(&["ant-1", "bee", "ant-2", "cat", "ant-3"]);
    toggle(&mut app, &["ant-1"]);
    app.apply_filter("ant");
    cursor_on(&mut app, "ant-3");

    press(&mut app, KeyCode::Char('X'));

    assert_eq!(marked(&app), ["ant-1", "ant-2", "ant-3"]);
}

#[test]
fn a_range_with_nowhere_to_start_is_the_current_row() {
    let (mut app, _temp) = selecting_app(&FOUR);
    cursor_on(&mut app, "bravo");
    press(&mut app, KeyCode::Char('X'));
    assert_eq!(marked(&app), ["bravo"], "nothing was toggled");

    // The row toggled is one the filter now hides.
    ctrl(&mut app, 'x');
    toggle(&mut app, &["alpha"]);
    app.apply_filter("delta");
    press(&mut app, KeyCode::Char('X'));
    assert_eq!(marked(&app), ["alpha", "delta"]);
}

#[test]
fn shift_space_selects_a_range_where_the_terminal_can_send_it() {
    let (mut app, _temp) = selecting_app(&FOUR);
    toggle(&mut app, &["alpha"]);
    cursor_on(&mut app, "charlie");

    app.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::SHIFT));

    assert_eq!(marked(&app), ["alpha", "bravo", "charlie"]);
}

#[test]
fn selected_rows_run_in_the_order_selected_and_alone_do_not_fall_back() {
    let (mut app, _temp) = selecting_app(&FOUR);
    cursor_on(&mut app, "bravo");
    press(&mut app, KeyCode::Char('u'));
    assert!(waiting(&app).is_empty());
    assert_eq!(
        app.notice.as_ref().map(|(notice, _)| notice.as_str()),
        Some("Nothing selected")
    );

    app.notice = None;
    toggle(&mut app, &["delta", "alpha"]);
    cursor_on(&mut app, "bravo");
    press(&mut app, KeyCode::Char('u'));
    assert_eq!(waiting(&app), ["delta", "alpha"]);

    // Another sort keeps the order selected in.
    app.pending_spawn = None;
    press(&mut app, KeyCode::Char('s'));
    press(&mut app, KeyCode::Char('u'));
    assert_eq!(waiting(&app), ["delta", "alpha"]);

    // Actions that don't opt in keep to the current row.
    app.pending_spawn = None;
    cursor_on(&mut app, "bravo");
    press(&mut app, KeyCode::Char('o'));
    assert_eq!(waiting(&app), ["bravo"]);
}

#[test]
fn matching_runs_every_row_shown_in_the_foreground_too() {
    let (mut app, _temp) = selecting_app(&FOUR);
    toggle(&mut app, &["alpha"]);

    press(&mut app, KeyCode::Char('m'));

    assert_eq!(waiting(&app), FOUR);
}

#[test]
fn hidden_selected_rows_still_run_and_are_counted_as_not_shown() {
    let (mut app, _temp) = selecting_app(&FOUR);
    toggle(&mut app, &["alpha", "bravo"]);
    assert_eq!(counts_of(&app), "2 selected │ 4");

    app.apply_filter("alpha");
    assert_eq!(
        counts_of(&app),
        "2 selected, 1 not shown · * to show │ 1 · 4 total"
    );
    press(&mut app, KeyCode::Char('u'));
    assert_eq!(waiting(&app), ["alpha", "bravo"]);

    // With all of them hidden by the filter, they still run.
    app.pending_spawn = None;
    app.apply_filter("delta");
    assert_eq!(
        counts_of(&app),
        "2 selected, 2 not shown · * to show │ 1 · 4 total"
    );
    press(&mut app, KeyCode::Char('u'));
    assert_eq!(waiting(&app), ["alpha", "bravo"]);

    // Clearing the filter brings them into view, still selected.
    app.pending_spawn = None;
    press(&mut app, KeyCode::Esc);
    assert_eq!(marked(&app), ["alpha", "bravo"]);
}

#[test]
fn the_show_selected_hint_drops_the_key_at_a_prompt() {
    let (mut app, _temp) = selecting_app(&FOUR);
    toggle(&mut app, &["alpha", "bravo"]);
    app.apply_filter("alpha");
    assert_eq!(
        counts_of(&app),
        "2 selected, 1 not shown · * to show │ 1 · 4 total"
    );

    app.open_filter_prompt();
    let counts = counts_of(&app);
    assert!(counts.starts_with("2 selected, 1 not shown │ "), "{counts}");
    assert!(!counts.contains("* to show"), "{counts}");
}

#[test]
fn clear_leaves_the_selection_and_ctrl_x_clears_it() {
    let (mut app, _temp) = selecting_app(&FOUR);
    toggle(&mut app, &["alpha"]);
    app.apply_filter("a");
    app.lists.shown_mut().set_search_text("br");

    press(&mut app, KeyCode::Esc);
    assert_eq!(app.lists.shown().filter_text(), "");
    assert_eq!(app.lists.shown().search_text(), "");
    assert_eq!(marked(&app), ["alpha"]);

    app.lists.shown_mut().set_search_text("br");
    press(&mut app, KeyCode::Esc);
    assert_eq!(marked(&app), ["alpha"], "the search went first");

    press(&mut app, KeyCode::Esc);
    assert_eq!(marked(&app), ["alpha"], "clear leaves the selection");

    ctrl(&mut app, 'x');
    assert!(marked(&app).is_empty());
    assert_eq!(app.lists.shown().view().anchor, None);
}

#[test]
fn a_reload_keeps_the_selection_of_rows_it_no_longer_lists() {
    let (mut app, _temp) = selecting_app(&FOUR);
    toggle(&mut app, &["alpha", "charlie", "delta"]);

    list_again(&mut app, &["delta", "charlie", "bravo"]);

    assert_eq!(marked(&app), ["alpha", "charlie", "delta"]);
    assert_eq!(app.lists.shown().view().anchor.as_deref(), Some("delta"));
    assert_eq!(app.lists.shown().hidden_selected(), 1);

    list_again(&mut app, &["charlie"]);
    assert_eq!(marked(&app), ["alpha", "charlie", "delta"]);
    assert_eq!(app.lists.shown().hidden_selected(), 2);
    // Listed again, it is still selected.
    list_again(&mut app, &["charlie", "delta"]);
    assert_eq!(marked(&app), ["alpha", "charlie", "delta"]);
    assert_eq!(app.lists.shown().hidden_selected(), 1);
}

#[tokio::test]
async fn each_view_has_its_own_selection_and_keeps_it() {
    let config = Config::with_views(
        &format!(
            r"{defaults}
",
            defaults = include_str!("../../../config/defaults.toml")
        ),
        &[
            (
                "one",
                r#"
[list]
command = "printf 'a\\nb\\n'"
[actions]
on = { view = "two" }
[keybindings]
"l" = "on"
"#,
            ),
            (
                "two",
                r#"
[list]
command = "printf 'a\\nb\\n'"
"#,
            ),
        ],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    app.lists.shown_mut().load();
    wait_for_lists(&mut app).await;
    press(&mut app, KeyCode::Char(' '));

    press(&mut app, KeyCode::Char('l'));
    wait_for_lists(&mut app).await;
    assert_eq!(app.lists.shown().view().config.name, "two");
    assert!(marked(&app).is_empty());

    press(&mut app, KeyCode::Char('['));
    assert_eq!(app.lists.shown().view().config.name, "one");
    assert_eq!(marked(&app), ["a"]);
}

#[test]
fn the_question_counts_the_rows_and_they_stand_until_answered() {
    let (mut app, _temp) = selecting_app(&FOUR);
    toggle(&mut app, &["charlie", "delta"]);

    // About a row it runs on, whichever the cursor is on.
    cursor_on(&mut app, "alpha");
    press(&mut app, KeyCode::Char('d'));
    assert_eq!(question(&app), Some("Do 2 from charlie?\ncharlie\ndelta"));

    // Neither the selection, the filter, nor the order changes the rows.
    app.lists.shown_mut().view_mut().selected.clear();
    app.apply_filter("alpha");
    press(&mut app, KeyCode::Char('y'));
    assert_eq!(waiting(&app), ["charlie", "delta"]);
}

#[tokio::test]
async fn a_failure_is_reported_the_rest_still_run_and_it_refreshes_once() {
    let (mut app, temp) = selecting_app(&FOUR);
    toggle(&mut app, &["alpha", "bravo", "charlie"]);

    press(&mut app, KeyCode::Char('f'));
    run_waiting(&mut app);
    wait_for_lists(&mut app).await;

    assert_eq!(lines(&temp, "log"), ["alpha", "bravo", "charlie"]);
    assert_eq!(lines(&temp, "listed").len(), 1);
    assert_eq!(app.errors.len(), 1);
    assert_eq!(app.errors[0].0, "bravo");
    assert!(app.errors[0].1.contains("exit"), "{}", app.errors[0].1);
    assert_eq!(app.notice, None);
    assert_eq!(marked(&app), ["alpha", "bravo", "charlie"], "it stays");
}

#[tokio::test]
async fn a_command_ended_by_ctrl_c_stops_the_rest() {
    let (mut app, temp) = selecting_app(&FOUR);
    toggle(&mut app, &["alpha", "bravo", "charlie", "delta"]);

    press(&mut app, KeyCode::Char('i'));
    run_waiting(&mut app);
    wait_for_lists(&mut app).await;

    assert_eq!(lines(&temp, "log"), ["alpha", "bravo"]);
    assert!(app.errors.is_empty(), "stopping it is not its failure");
    assert_eq!(app.notice.as_ref().unwrap().0, "Interrupted, 2 not run");
    assert_eq!(lines(&temp, "listed").len(), 1);
}

#[test]
fn ctrl_c_stops_the_rest_even_when_the_command_carries_on() {
    let (mut app, temp) = selecting_app(&FOUR);
    toggle(&mut app, &["alpha", "bravo", "charlie"]);

    // As the terminal does, the signal reaches Portal as well.
    press(&mut app, KeyCode::Char('p'));
    run_waiting(&mut app);

    assert_eq!(lines(&temp, "log"), ["alpha", "bravo"]);
    assert!(app.running);
    assert_eq!(app.notice.as_ref().unwrap().0, "Interrupted, 1 not run");
}

#[test]
fn details_are_refreshed_for_the_rows_that_ran() {
    let config = Config::with_views(
        &format!(
            r"{defaults}
",
            defaults = include_str!("../../../config/defaults.toml")
        ),
        &[(
            "v",
            r#"
[list]
command = "true"
[details]
command = "true"
[actions]
up = { run = "[ {{name}} != b ] || kill -INT $$", run_on = "selected", refresh = "details" }
[keybindings]
"u" = "up"
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    for id in ["a", "b", "c"] {
        let mut item = Item::new(id);
        item.set_value("name", serde_json::Value::String(id.into()));
        app.lists.shown_mut().view_mut().upsert_item(item);
    }
    app.lists.shown_mut().recompute_cache();
    toggle(&mut app, &["a", "b", "c"]);

    press(&mut app, KeyCode::Char('u'));
    run_waiting(&mut app);

    let mut stale: Vec<&String> = app.lists.shown().view().stale.iter().collect();
    stale.sort();
    assert_eq!(stale, ["a", "b"]);
}

#[test]
fn a_command_whose_reader_quit_counts_as_a_success() {
    let temp = tempfile::tempdir().unwrap();
    let log = temp.path().join("log").display().to_string();
    let config = Config::with_views(&format!(r"{defaults}
", defaults = include_str!("../../../config/defaults.toml")), &[("v", &format!(r#"
[list]
command = "true"
[details]
command = "true"
[actions]
up = {{ run = "echo {{{{name}}}} >> '{log}'; case {{{{name}}}} in a) kill -PIPE $$ ;; b) exit 141 ;; c) exit 1 ;; esac", run_on = "selected", refresh = "details" }}
mark = {{ run = "kill -PIPE $$", invalidates = {{ view = "v", item = '{{item.name}}' }} }}
[keybindings]
"u" = "up"
"m" = "mark"
"#))])
        .unwrap();
    let mut app = App::new(config, None, None);
    for id in ["a", "b", "c", "d"] {
        let mut item = Item::new(id);
        item.set_value("name", serde_json::Value::String(id.into()));
        app.lists.shown_mut().view_mut().upsert_item(item);
    }
    app.lists.shown_mut().recompute_cache();
    toggle(&mut app, &["a", "b", "c", "d"]);

    press(&mut app, KeyCode::Char('u'));
    run_waiting(&mut app);

    assert_eq!(lines(&temp, "log"), ["a", "b", "c", "d"]);
    let failed: Vec<&String> = app.errors.iter().map(|(name, _)| name).collect();
    assert_eq!(failed, ["c"], "any other failure is still one");
    assert_eq!(app.notice, None);
    assert_eq!(app.lists.shown().view().stale.len(), 4);

    app.lists.shown_mut().view_mut().stale.clear();
    cursor_on(&mut app, "b");
    press(&mut app, KeyCode::Char('m'));
    run_waiting(&mut app);
    assert_eq!(
        app.lists.shown().view().stale.iter().collect::<Vec<_>>(),
        ["b"]
    );
    assert_eq!(app.errors.len(), 1);
}

#[tokio::test]
async fn a_background_action_runs_on_the_selected_rows_shown() {
    let (mut app, temp) = selecting_app(&FOUR);
    toggle(&mut app, &["bravo", "delta"]);

    press(&mut app, KeyCode::Char('b'));
    finished(&mut app).await;

    let mut ran = lines(&temp, "log");
    ran.sort();
    assert_eq!(ran, ["bravo", "delta"]);
}

#[tokio::test]
async fn a_command_that_cannot_start_has_not_run() {
    let (mut app, temp) = selecting_app(&FOUR);
    toggle(&mut app, &["alpha"]);
    press(&mut app, KeyCode::Char('u'));
    let spawn = app.pending_spawn.as_mut().unwrap();
    spawn.rows[0].0.cwd = Some(temp.path().join("gone"));

    // Nothing changed, so there is nothing to list again.
    run_waiting(&mut app);
    wait_for_lists(&mut app).await;

    assert_eq!(app.errors.len(), 1);
    assert!(lines(&temp, "listed").is_empty());
}

#[test]
fn the_action_picker_selects_rows_from_its_view_tab() {
    let (mut app, _temp) = selecting_app(&FOUR);

    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "View");
    type_keys(&mut app, "toggle sel");
    press(&mut app, KeyCode::Enter);

    assert_eq!(marked(&app), ["alpha"]);
}

#[test]
fn x_toggles_the_current_row_without_moving_and_ctrl_x_clears_the_selection() {
    let (mut app, _temp) = selecting_app(&FOUR);
    cursor_on(&mut app, "bravo");

    press(&mut app, KeyCode::Char('x'));
    assert_eq!(marked(&app), ["bravo"]);
    assert_eq!(current(&app), "bravo");

    press(&mut app, KeyCode::Char('x'));
    assert!(marked(&app).is_empty());
    assert_eq!(current(&app), "bravo");

    toggle(&mut app, &["charlie", "delta"]);
    ctrl(&mut app, 'x');
    assert!(marked(&app).is_empty());
    assert_eq!(app.lists.shown().view().anchor, None);
}

#[tokio::test]
async fn selected_or_current_falls_back_to_the_current_row_only_when_none_selected() {
    let temp = tempfile::tempdir().unwrap();
    let log = temp.path().join("log").display().to_string();
    let config = Config::with_views(
        include_str!("../../../config/defaults.toml"),
        &[(
            "v",
            &format!(
                r#"
[list]
command = "printf 'alpha\\nbravo\\ncharlie\\ndelta\\n'"

[actions]
cur = {{ run = "echo {{{{name}}}} >> '{log}'", run_on = "selected_or_current" }}

[keybindings]
"c" = "cur"
"#
            ),
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;

    cursor_on(&mut app, "alpha");
    press(&mut app, KeyCode::Char('c'));
    run_waiting(&mut app);
    assert_eq!(lines(&temp, "log"), ["alpha"]);
    let _ = std::fs::remove_file(temp.path().join("log"));

    toggle(&mut app, &["alpha", "delta"]);
    cursor_on(&mut app, "bravo");
    press(&mut app, KeyCode::Char('c'));
    run_waiting(&mut app);
    assert_eq!(lines(&temp, "log"), ["alpha", "delta"]);
    let _ = std::fs::remove_file(temp.path().join("log"));

    // Selected rows hidden by the filter are still used, not the current row.
    app.apply_filter("bravo");
    press(&mut app, KeyCode::Char('c'));
    run_waiting(&mut app);
    assert_eq!(lines(&temp, "log"), ["alpha", "delta"]);

    // With no selection and no row shown, there is nothing to run.
    ctrl(&mut app, 'x');
    app.apply_filter("zzz");
    press(&mut app, KeyCode::Char('c'));
    assert!(app.pending_spawn.is_none());
}

#[tokio::test]
async fn with_no_current_row_the_picker_offers_selection_actions_and_their_keys_work() {
    let config = Config::with_views(
        r#"
[keybindings]
"a" = "action_picker"
"<Space>" = "toggle_select"
"<C-x>" = "clear_selection"
"s" = "sel"
"e" = "either"
"c" = "cur"
"m" = "every"
"#,
        &[(
            "v",
            r#"
[list]
command = "printf 'alpha\\nbravo\\n'"

[actions]
sel = { run = "echo selected {{name}}", run_on = "selected" }
either = { run = "echo either {{name}}", run_on = "selected_or_current" }
cur = { run = "echo current {{name}}", run_on = "current" }
every = { run = "echo every {{name}}", run_on = "matching" }
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    toggle(&mut app, &["alpha"]);
    app.apply_filter("zzz");
    assert!(app.lists.shown().current_item().is_none());

    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "Item");
    assert_eq!(
        offered(&app),
        [("sel".into(), "s".into()), ("either".into(), "e".into())],
        "only actions the selection can supply are offered"
    );
    press(&mut app, KeyCode::Esc);

    // The keys run the same actions on the selected row.
    press(&mut app, KeyCode::Char('s'));
    assert_eq!(waiting(&app), ["alpha"]);
    app.pending_spawn = None;
    press(&mut app, KeyCode::Char('e'));
    assert_eq!(waiting(&app), ["alpha"]);
    app.pending_spawn = None;

    // With no selection there is nothing for them to run on.
    ctrl(&mut app, 'x');
    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "Item");
    assert!(offered(&app).is_empty());
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('s'));
    assert!(app.pending_spawn.is_none());
    assert_eq!(
        app.notice.as_ref().map(|(notice, _)| notice.as_str()),
        Some("Nothing selected")
    );
}

#[tokio::test]
async fn list_results_update_the_copies_of_selected_items() {
    let temp = tempfile::tempdir().unwrap();
    let list = temp.path().join("list");
    let log = temp.path().join("log").display().to_string();
    std::fs::write(
        &list,
        "{\"id\":\"ant\",\"name\":\"ant\",\"branch\":\"old\"}\n{\"id\":\"bee\",\"name\":\"bee\",\"branch\":\"b1\"}\n",
    )
    .unwrap();
    let config = Config::with_views(
        include_str!("../../../config/defaults.toml"),
        &[(
            "v",
            &format!(
                r#"
[list]
format = "jsonl"
key_field = "id"
command = "cat '{}'"

[details]
command = "true"

[actions]
show = {{ run = "echo {{{{name}}}}:{{{{branch}}}} >> '{log}'", run_on = "selected" }}
"#,
                list.display()
            ),
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    toggle(&mut app, &["ant"]);
    let selected_branch = |app: &App| {
        app.lists
            .shown()
            .view()
            .selected
            .get("ant")
            .and_then(|item| item.text("branch"))
            .map(str::to_string)
    };
    assert_eq!(selected_branch(&app).as_deref(), Some("old"));

    // Listing it again replaces the copy, even while the filter hides it.
    reload_with(
        &mut app,
        &temp,
        "{\"id\":\"ant\",\"name\":\"ant-new\",\"branch\":\"new\"}\n{\"id\":\"bee\",\"name\":\"bee\",\"branch\":\"b1\"}\n",
    )
    .await;
    assert_eq!(selected_branch(&app).as_deref(), Some("new"));
    app.apply_filter("bee");
    run_named(&mut app, "show");
    run_waiting(&mut app);
    assert_eq!(lines(&temp, "log"), ["ant-new:new"]);
    let _ = std::fs::remove_file(temp.path().join("log"));

    // An item no longer listed keeps the copy it had.
    reload_with(
        &mut app,
        &temp,
        "{\"id\":\"bee\",\"name\":\"bee\",\"branch\":\"b1\"}\n",
    )
    .await;
    assert_eq!(marked(&app), ["ant"]);
    assert_eq!(selected_branch(&app).as_deref(), Some("new"));
    run_named(&mut app, "show");
    run_waiting(&mut app);
    assert_eq!(lines(&temp, "log"), ["ant-new:new"]);
}

#[tokio::test]
async fn details_updates_replace_selected_copies_and_hidden_ones_are_not_fetched() {
    let temp = tempfile::tempdir().unwrap();
    let list = temp.path().join("list");
    let branch = temp.path().join("branch");
    std::fs::write(
        &list,
        "{\"id\":\"ant\",\"name\":\"ant\"}\n{\"id\":\"bee\",\"name\":\"bee\"}\n",
    )
    .unwrap();
    std::fs::write(&branch, "old").unwrap();
    let config = Config::with_views(
        include_str!("../../../config/defaults.toml"),
        &[(
            "v",
            &format!(
                r#"
[list]
format = "jsonl"
key_field = "id"
command = "cat '{}'"

[details]
command = '''printf '{{"branch":"%s"}}' "$(cat '{}')"'''
"#,
                list.display(),
                branch.display()
            ),
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    app.schedule_details();
    finish_operations(&mut app).await;
    toggle(&mut app, &["ant"]);
    let selected_branch = |app: &App| {
        app.lists
            .shown()
            .view()
            .selected
            .get("ant")
            .and_then(|item| item.text("branch"))
            .map(str::to_string)
    };
    assert_eq!(selected_branch(&app).as_deref(), Some("old"));

    // Hide it, change what details report, and list again. Only the visible row
    // is fetched, so the hidden selected copy stays as it was.
    app.apply_filter("bee");
    std::fs::write(&branch, "new").unwrap();
    app.lists.shown_mut().load();
    listed(&mut app).await;
    finish_operations(&mut app).await;
    assert_eq!(selected_branch(&app).as_deref(), Some("old"));

    // Once it is shown again, its details update the copy.
    app.apply_filter("");
    finish_operations(&mut app).await;
    assert_eq!(selected_branch(&app).as_deref(), Some("new"));
}

fn unselecting_app() -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let template = r#"
[list]
format = "jsonl"
key_field = "id"
command = '''printf '{"id":"ant","name":"ant","kind":"file","branch":"main"}\n{"id":"src","name":"src","kind":"directory"}\n{"id":"bee","name":"bee","kind":"file"}\n{"id":"cat","name":"cat","kind":"file","branch":"dev"}\n' '''

[details]
command = "true"

[actions]
files = { run = "echo {{name}} >> 'DIR/log'", mode = "background", run_on = "selected", when = '{item.kind == "file"}', confirm = "Go?", unselect = true }
current = { run = "echo {{name}} >> 'DIR/log'", mode = "background", run_on = "current", unselect = true }
matching = { run = "echo {{name}} >> 'DIR/log'", mode = "background", run_on = "matching", unselect = true }
selcur = { run = "echo {{name}} >> 'DIR/log'", mode = "background", run_on = "selected_or_current", unselect = true }
slow = { run = "while [ -e 'DIR/hold' ]; do sleep 0.01; done; echo {{name}} >> 'DIR/log'", mode = "background", run_on = "selected", unselect = true }
all_fail = { run = "echo {{missing}} >> 'DIR/log'", mode = "background", run_on = "selected", unselect = true }
some_fail = { run = "echo {{name}}:{{branch}} >> 'DIR/log'", mode = "background", run_on = "selected", unselect = true }
fg_fail = { run = "echo {{missing}} >> 'DIR/log'", mode = "foreground", run_on = "selected", unselect = true }
fg_some = { run = "echo {{name}}:{{branch}} >> 'DIR/log'", mode = "foreground", run_on = "selected", unselect = true }
"#;
    let config = Config::with_views(
        include_str!("../../../config/defaults.toml"),
        &[(
            "v",
            &template.replace("DIR", &temp.path().display().to_string()),
        )],
    )
    .unwrap();
    (App::new(config, None, None), temp)
}

#[tokio::test]
async fn unselect_waits_for_confirm_and_removes_only_eligible_targets() {
    let (mut app, temp) = unselecting_app();
    finish_list(&mut app).await;
    toggle(&mut app, &["ant", "src", "bee"]);

    run_named(&mut app, "files");
    assert_eq!(question(&app), Some("Go?\nant\nbee"));
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(marked(&app), ["ant", "bee", "src"]);
    assert!(lines(&temp, "log").is_empty());

    run_named(&mut app, "files");
    press(&mut app, KeyCode::Char('y'));
    assert_eq!(marked(&app), ["src"], "the ineligible directory stays");
    finish_operations(&mut app).await;
    assert_eq!(lines(&temp, "log"), ["ant", "bee"]);

    // Nothing eligible: no question, nothing run, selection unchanged.
    app.notice = None;
    run_named(&mut app, "files");
    assert!(app.confirming().is_none());
    assert_eq!(marked(&app), ["src"]);
    assert!(lines(&temp, "log").len() == 2);
}

#[tokio::test]
async fn matching_unselect_leaves_selected_rows_that_dont_match() {
    let (mut app, temp) = unselecting_app();
    finish_list(&mut app).await;
    toggle(&mut app, &["ant", "bee"]);
    app.apply_filter("a");

    run_named(&mut app, "matching");
    finish_operations(&mut app).await;
    assert_eq!(marked(&app), ["bee"]);
    assert_eq!(lines(&temp, "log"), ["ant", "cat"]);
}

#[tokio::test]
async fn current_unselect_removes_only_the_current_row_and_only_if_selected() {
    let (mut app, temp) = unselecting_app();
    finish_list(&mut app).await;
    toggle(&mut app, &["ant", "bee"]);
    cursor_on(&mut app, "cat");
    run_named(&mut app, "current");
    finish_operations(&mut app).await;
    assert_eq!(marked(&app), ["ant", "bee"]);
    assert_eq!(lines(&temp, "log"), ["cat"]);
    let _ = std::fs::remove_file(temp.path().join("log"));

    cursor_on(&mut app, "bee");
    run_named(&mut app, "current");
    finish_operations(&mut app).await;
    assert_eq!(marked(&app), ["ant"]);
    assert_eq!(lines(&temp, "log"), ["bee"]);
}

#[tokio::test]
async fn selected_or_current_unselect_removes_the_selection_when_there_is_one() {
    let (mut app, temp) = unselecting_app();
    finish_list(&mut app).await;
    cursor_on(&mut app, "cat");
    run_named(&mut app, "selcur");
    finish_operations(&mut app).await;
    assert!(marked(&app).is_empty());
    assert_eq!(lines(&temp, "log"), ["cat"]);
    let _ = std::fs::remove_file(temp.path().join("log"));

    toggle(&mut app, &["ant", "bee"]);
    cursor_on(&mut app, "cat");
    run_named(&mut app, "selcur");
    finish_operations(&mut app).await;
    assert!(marked(&app).is_empty());
    assert_eq!(lines(&temp, "log"), ["ant", "bee"]);
}

#[tokio::test]
async fn unselect_happens_when_a_background_action_starts() {
    let (mut app, temp) = unselecting_app();
    finish_list(&mut app).await;
    flag(&temp, "hold");
    toggle(&mut app, &["ant"]);

    run_named(&mut app, "slow");
    assert!(marked(&app).is_empty(), "gone as it starts, not as it ends");
    assert!(app.lists.shown().view().actions_running.contains_key("ant"));

    unflag(&temp, "hold");
    finish_operations(&mut app).await;
    assert_eq!(lines(&temp, "log"), ["ant"]);
}

#[tokio::test]
async fn unselect_keeps_the_selection_when_no_command_can_be_built() {
    for (action, foreground) in [("all_fail", false), ("fg_fail", true)] {
        let (mut app, temp) = unselecting_app();
        finish_list(&mut app).await;
        toggle(&mut app, &["ant", "bee"]);

        run_named(&mut app, action);

        assert_eq!(marked(&app), ["ant", "bee"], "{action}: nothing ran");
        assert!(app.pending_spawn.is_none(), "{action}");
        assert!(
            app.lists.shown().view().actions_running.is_empty(),
            "{action}"
        );
        assert!(
            !app.errors.is_empty(),
            "{action}: the failures are reported"
        );
        assert_eq!(
            app.error_log().is_some(),
            foreground,
            "{action}: foreground opens the error log as before"
        );
        finish_operations(&mut app).await;
        assert!(lines(&temp, "log").is_empty(), "{action}");
    }
}

#[tokio::test]
async fn unselect_keeps_rows_whose_command_could_not_be_built() {
    for (action, foreground) in [("some_fail", false), ("fg_some", true)] {
        let (mut app, temp) = unselecting_app();
        finish_list(&mut app).await;
        toggle(&mut app, &["ant", "bee"]);

        run_named(&mut app, action);

        assert_eq!(
            marked(&app),
            ["bee"],
            "{action}: only the row that got a command is unselected"
        );
        assert_eq!(app.errors.len(), 1, "{action}");
        if foreground {
            assert_eq!(waiting(&app), ["ant"], "{action}");
            run_waiting(&mut app);
        } else {
            assert!(waiting(&app).is_empty(), "{action}");
        }
        finish_operations(&mut app).await;
        assert_eq!(lines(&temp, "log"), ["ant:main"], "{action}");
    }
}

#[tokio::test]
async fn each_views_selection_uses_that_views_vars_and_snapshot() {
    let temp = tempfile::tempdir().unwrap();
    let log = temp.path().join("log").display().to_string();
    let template = r#"
[vars]
tag = "TAG"

[list]
format = "tsv"
fields = ["id", "name"]
key_field = "id"
command = '''printf 'a\t%s\n' "$tag"'''

[actions]
say = { run = "echo {{name}}:$tag >> 'LOG'", mode = "background", run_on = "selected" }
"#;
    let one = format!(
        "{}\non = {{ view = \"two\" }}\n[keybindings]\n\"l\" = \"on\"\n\"s\" = \"say\"\n",
        template.replace("TAG", "one").replace("LOG", &log)
    );
    let two = format!(
        "{}\n[keybindings]\n\"s\" = \"say\"\n",
        template.replace("TAG", "two").replace("LOG", &log)
    );
    let config = Config::with_views(
        include_str!("../../../config/defaults.toml"),
        &[("one", &one), ("two", &two)],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    press(&mut app, KeyCode::Char(' '));
    assert_eq!(marked(&app), ["a"]);

    press(&mut app, KeyCode::Char('l'));
    wait_for_lists(&mut app).await;
    assert_eq!(app.lists.shown().view().config.name, "two");
    assert!(marked(&app).is_empty());
    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Char('s'));
    finish_operations(&mut app).await;
    assert_eq!(lines(&temp, "log"), ["two:two"]);

    press(&mut app, KeyCode::Char('['));
    assert_eq!(app.lists.shown().view().config.name, "one");
    assert_eq!(marked(&app), ["a"]);
    press(&mut app, KeyCode::Char('s'));
    finish_operations(&mut app).await;
    assert_eq!(lines(&temp, "log"), ["two:two", "one:one"]);
}

#[tokio::test]
async fn a_view_action_back_to_the_same_location_keeps_the_selection() {
    let config = Config::with_views(
        include_str!("../../../config/defaults.toml"),
        &[
            (
                "one",
                r#"
[list]
command = "printf 'a\\nb\\n'"

[actions]
to_two = { view = "two" }

[keybindings]
"l" = "to_two"
"#,
            ),
            (
                "two",
                r#"
[list]
command = "printf 'x\\ny\\n'"

[actions]
to_one = { view = "one" }

[keybindings]
"l" = "to_one"
"#,
            ),
        ],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    press(&mut app, KeyCode::Char(' '));
    assert_eq!(marked(&app), ["a"]);

    press(&mut app, KeyCode::Char('l'));
    wait_for_lists(&mut app).await;
    assert_eq!(app.lists.shown().view().config.name, "two");
    assert!(marked(&app).is_empty());

    press(&mut app, KeyCode::Char('l'));
    wait_for_lists(&mut app).await;
    assert_eq!(app.lists.shown().view().config.name, "one");
    assert_eq!(marked(&app), ["a"]);
}

#[tokio::test]
async fn a_selected_item_that_leaves_and_returns_hidden_keeps_its_details() {
    let temp = tempfile::tempdir().unwrap();
    let list = temp.path().join("list");
    let branch = temp.path().join("branch");
    std::fs::write(
        &list,
        "{\"id\":\"ant\",\"name\":\"ant\"}\n{\"id\":\"bee\",\"name\":\"bee\"}\n",
    )
    .unwrap();
    std::fs::write(&branch, "old").unwrap();
    let config = Config::with_views(
        include_str!("../../../config/defaults.toml"),
        &[(
            "v",
            &format!(
                r#"
[list]
format = "jsonl"
key_field = "id"
command = "cat '{}'"

[details]
command = '''printf '{{"branch":"%s"}}' "$(cat '{}')"'''
"#,
                list.display(),
                branch.display()
            ),
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    app.schedule_details();
    finish_operations(&mut app).await;
    toggle(&mut app, &["ant"]);
    let selected_branch = |app: &App| {
        app.lists
            .shown()
            .view()
            .selected
            .get("ant")
            .and_then(|item| item.text("branch"))
            .map(str::to_string)
    };
    assert_eq!(selected_branch(&app).as_deref(), Some("old"));

    // The item disappears from the list, keeping its selected copy.
    std::fs::write(&list, "{\"id\":\"bee\",\"name\":\"bee\"}\n").unwrap();
    finish_list(&mut app).await;
    assert_eq!(marked(&app), ["ant"]);
    assert_eq!(selected_branch(&app).as_deref(), Some("old"));

    // It returns hidden by the filter, with changed details that aren't fetched.
    std::fs::write(&branch, "new").unwrap();
    app.apply_filter("bee");
    std::fs::write(
        &list,
        "{\"id\":\"ant\",\"name\":\"ant\"}\n{\"id\":\"bee\",\"name\":\"bee\"}\n",
    )
    .unwrap();
    finish_list(&mut app).await;
    finish_operations(&mut app).await;
    assert_eq!(marked(&app), ["ant"]);
    assert_eq!(selected_branch(&app).as_deref(), Some("old"));
}

#[tokio::test]
async fn an_action_list_runs_the_next_action_when_a_selected_one_has_no_selection() {
    let temp = tempfile::tempdir().unwrap();
    let log = temp.path().join("log").display().to_string();
    let config = Config::with_views(
        include_str!("../../../config/defaults.toml"),
        &[(
            "v",
            &format!(
                r#"
[list]
command = "printf 'alpha\\nbravo\\n'"

[actions]
sel = {{ run = "echo sel {{{{name}}}} >> '{log}'", run_on = "selected" }}
cur = {{ run = "echo cur {{{{name}}}} >> '{log}'", run_on = "current" }}

[keybindings]
"P" = "sel"
"L" = ["sel", "cur"]
"#
            ),
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;

    // The picker leaves out the selected action and shows the list's key on
    // the current-row action it would run.
    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "Item");
    let entries = offered(&app);
    assert!(
        entries
            .iter()
            .any(|(label, keys)| label == "cur" && keys == "L"),
        "{entries:?}"
    );
    assert!(
        entries.iter().all(|(label, _)| label != "sel"),
        "{entries:?}"
    );
    press(&mut app, KeyCode::Esc);

    press(&mut app, KeyCode::Char('L'));
    run_waiting(&mut app);
    assert_eq!(lines(&temp, "log"), ["cur alpha"]);
    assert_eq!(app.notice, None);

    // Standing alone, a selected action says why it didn't run.
    press(&mut app, KeyCode::Char('P'));
    assert!(app.pending_spawn.is_none());
    assert_eq!(
        app.notice.as_ref().map(|(notice, _)| notice.as_str()),
        Some("Nothing selected")
    );

    // A list with no later action that applies says the same.
    app.notice = None;
    app.apply_filter("zzz");
    press(&mut app, KeyCode::Char('L'));
    assert!(app.pending_spawn.is_none());
    assert_eq!(lines(&temp, "log"), ["cur alpha"]);
    assert_eq!(
        app.notice.as_ref().map(|(notice, _)| notice.as_str()),
        Some("Nothing selected")
    );
}
