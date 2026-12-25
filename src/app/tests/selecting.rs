use super::*;

/// A view of a file of names, less those in `gone`. `remove` adds to that
/// file and `touch` changes nothing, each listing again; `wait` runs for as
/// long as `hold` exists and lists nothing again.
fn removing_app() -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("list"), "ant\nbee\ncat\ndog\n").unwrap();
    std::fs::write(temp.path().join("gone"), "").unwrap();
    let dir = temp.path().display();
    let config = Config::from_str(&format!(
            r#"
[views.v.list]
command = "grep -vxFf '{dir}/gone' '{dir}/list'"

[views.v.actions]
remove = {{ run = """echo "$ITEM" >> '{dir}/gone'""", mode = "background", run_on = "selected", refresh = "list" }}
touch = {{ run = "true", mode = "background", refresh = "list" }}
wait = {{ run = """while [ -e '{dir}/hold' ]; do sleep 0.01; done""", mode = "background" }}
"#
        ))
        .unwrap();
    (App::new(config, None, None), temp)
}

#[tokio::test]
async fn removing_several_selected_rows_says_nothing_of_them() {
    let (mut app, _temp) = removing_app();
    finish_list(&mut app).await;
    select(&mut app, &["ant", "bee", "cat"]);
    run_named(&mut app, "remove");
    drain_until(&mut app, |app| {
        app.view.items.len() == 1 && !app.view.listing
    })
    .await;
    assert!(app.view.lost_selected.is_none());
    assert!(app.view.acted_on.is_empty());
}

#[tokio::test]
async fn a_row_an_action_left_alone_is_missed_once_it_does_go() {
    let (mut app, temp) = removing_app();
    finish_list(&mut app).await;
    flag(&temp, "hold");
    app.selected = app.view.index_of("bee").unwrap();
    run_named(&mut app, "wait");
    app.selected = app.view.index_of("ant").unwrap();
    run_named(&mut app, "touch");
    // It lists again when it ends, with the other action still running.
    drain_until(&mut app, |app| {
        !app.view.actions_running.contains_key("ant") && !app.view.listing
    })
    .await;
    assert!(app.view.actions_running.contains_key("bee"));

    select(&mut app, &["ant"]);
    std::fs::write(temp.path().join("gone"), "ant\n").unwrap();
    finish_list(&mut app).await;
    assert_eq!(app.lost_selected(), Some(1));
    unflag(&temp, "hold");
    finish_operations(&mut app).await;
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
    press(&mut app, KeyCode::Esc);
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
    app.filter_textarea = filter_input(&app.theme, "ant".into());
    app.apply_filter();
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
    press(&mut app, KeyCode::Esc);
    toggle(&mut app, &["alpha"]);
    app.filter_textarea = filter_input(&app.theme, "delta".into());
    app.apply_filter();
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
fn selected_rows_run_in_the_order_shown_and_the_current_row_without_any() {
    let (mut app, _temp) = selecting_app(&FOUR);
    cursor_on(&mut app, "bravo");
    press(&mut app, KeyCode::Char('u'));
    assert_eq!(waiting(&app), ["bravo"]);

    app.pending_spawn = None;
    toggle(&mut app, &["delta", "alpha"]);
    cursor_on(&mut app, "bravo");
    press(&mut app, KeyCode::Char('u'));
    assert_eq!(waiting(&app), ["alpha", "delta"]);

    // Another sort, another order.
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
fn hidden_selected_rows_are_left_out_and_counted() {
    let (mut app, _temp) = selecting_app(&FOUR);
    toggle(&mut app, &["alpha", "bravo"]);
    assert_eq!(
        ui::bar::view_title(&app, app.filtered_indices().len()),
        "v · 4 · 2 selected"
    );

    app.filter_textarea = filter_input(&app.theme, "alpha".into());
    app.apply_filter();
    assert_eq!(
        ui::bar::view_title(&app, app.filtered_indices().len()),
        "v · 1 / 4 · 2 selected, 1 hidden"
    );
    press(&mut app, KeyCode::Char('u'));
    assert_eq!(waiting(&app), ["alpha"]);

    // With all of them hidden, nothing runs: not even on the current row.
    app.pending_spawn = None;
    app.filter_textarea = filter_input(&app.theme, "delta".into());
    app.apply_filter();
    for key in ['u', 'b', 'd'] {
        app.notice = None;
        press(&mut app, KeyCode::Char(key));
        assert!(app.pending_spawn.is_none(), "{key}");
        assert!(app.confirming().is_none(), "{key}");
        assert!(app.view.actions_running.is_empty(), "{key}");
        assert_eq!(app.notice.as_ref().unwrap().0, "Selected rows are hidden");
    }

    // Clearing the filter brings them back, still selected.
    press(&mut app, KeyCode::Esc);
    assert_eq!(marked(&app), ["alpha", "bravo"]);
    press(&mut app, KeyCode::Char('u'));
    assert_eq!(waiting(&app), ["alpha", "bravo"]);
}

#[test]
fn clear_drops_the_selection_only_once_there_is_no_filter_or_search() {
    let (mut app, _temp) = selecting_app(&FOUR);
    toggle(&mut app, &["alpha"]);
    app.filter_textarea = filter_input(&app.theme, "a".into());
    app.apply_filter();
    app.search_query = "br".into();

    press(&mut app, KeyCode::Esc);
    assert_eq!(app.filter_text(), "");
    assert_eq!(app.search_text(), "");
    assert_eq!(marked(&app), ["alpha"]);

    app.search_query = "br".into();
    press(&mut app, KeyCode::Esc);
    assert_eq!(marked(&app), ["alpha"], "the search went first");

    press(&mut app, KeyCode::Esc);
    assert!(marked(&app).is_empty());
    assert_eq!(app.view.anchor, None);
}

#[test]
fn a_reload_keeps_the_selection_of_the_rows_still_listed() {
    let (mut app, _temp) = selecting_app(&FOUR);
    toggle(&mut app, &["alpha", "charlie", "delta"]);

    list_again(&mut app, &["delta", "charlie", "bravo"]);

    assert_eq!(marked(&app), ["charlie", "delta"]);
    assert_eq!(app.view.anchor.as_deref(), Some("delta"));

    list_again(&mut app, &["charlie"]);
    assert_eq!(app.view.anchor, None);
    // Listed again, it is not selected again.
    list_again(&mut app, &["charlie", "delta"]);
    assert_eq!(marked(&app), ["charlie"]);
}

#[tokio::test]
async fn each_view_has_its_own_selection_and_keeps_it() {
    let config = Config::from_str(&format!(
        r#"{defaults}
[views.one]
[views.one.list]
command = "printf 'a\\nb\\n'"
[views.one.actions]
on = {{ view = "two" }}
[views.one.keybindings]
"l" = "on"
[views.two]
[views.two.list]
command = "printf 'a\\nb\\n'"
"#,
        defaults = include_str!("../../../config/defaults.toml"),
    ))
    .unwrap();
    let mut app = App::new(config, None, None);
    app.load_view();
    wait_for_lists(&mut app).await;
    press(&mut app, KeyCode::Char(' '));

    press(&mut app, KeyCode::Char('l'));
    wait_for_lists(&mut app).await;
    assert_eq!(app.view.name, "two");
    assert!(marked(&app).is_empty());

    press(&mut app, KeyCode::Char('['));
    assert_eq!(app.view.name, "one");
    assert_eq!(marked(&app), ["a"]);
}

#[test]
fn the_question_counts_the_rows_and_they_stand_until_answered() {
    let (mut app, _temp) = selecting_app(&FOUR);
    toggle(&mut app, &["charlie", "delta"]);

    // About a row it runs on, whichever the cursor is on.
    cursor_on(&mut app, "alpha");
    press(&mut app, KeyCode::Char('d'));
    assert_eq!(question(&app), Some("Do 2 from charlie?"));

    // Neither the selection, the filter, nor the order changes the rows.
    app.view.marked.clear();
    app.filter_textarea = filter_input(&app.theme, "alpha".into());
    app.apply_filter();
    press(&mut app, KeyCode::Char('y'));
    assert_eq!(waiting(&app), ["charlie", "delta"]);
}

#[test]
fn a_question_about_a_row_a_reload_dropped_runs_nothing() {
    let (mut app, _temp) = selecting_app(&FOUR);
    toggle(&mut app, &["charlie", "delta"]);
    press(&mut app, KeyCode::Char('d'));

    list_again(&mut app, &["alpha", "bravo", "charlie"]);
    press(&mut app, KeyCode::Char('y'));

    assert!(app.pending_spawn.is_none());
    let (_, message) = app.errors.back().unwrap();
    assert!(message.contains("the list changed"), "{message}");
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
    let config = Config::from_str(&format!(
        r#"{defaults}
[views.v]
[views.v.list]
command = "true"
[views.v.details]
command = "true"
[views.v.actions]
up = {{ run = "[ {{{{name}}}} != b ] || kill -INT $$", run_on = "selected", refresh = "details" }}
[views.v.keybindings]
"u" = "up"
"#,
        defaults = include_str!("../../../config/defaults.toml"),
    ))
    .unwrap();
    let mut app = App::new(config, None, None);
    for id in ["a", "b", "c"] {
        let mut item = Item::new(id);
        item.set_value("name", serde_json::Value::String(id.into()));
        app.view.upsert_item(item);
    }
    app.recompute_cache();
    toggle(&mut app, &["a", "b", "c"]);

    press(&mut app, KeyCode::Char('u'));
    run_waiting(&mut app);

    let mut stale: Vec<&String> = app.view.stale.iter().collect();
    stale.sort();
    assert_eq!(stale, ["a", "b"]);
}

#[test]
fn a_command_whose_reader_quit_counts_as_a_success() {
    let temp = tempfile::tempdir().unwrap();
    let log = temp.path().join("log").display().to_string();
    let config = Config::from_str(&format!(
            r#"{defaults}
[views.v]
[views.v.list]
command = "true"
[views.v.details]
command = "true"
[views.v.actions]
up = {{ run = "echo {{{{name}}}} >> '{log}'; case {{{{name}}}} in a) kill -PIPE $$ ;; b) exit 141 ;; c) exit 1 ;; esac", run_on = "selected", refresh = "details" }}
mark = {{ run = "kill -PIPE $$", invalidates = {{ view = "v", item = '{{item.name}}' }} }}
[views.v.keybindings]
"u" = "up"
"m" = "mark"
"#,
            defaults = include_str!("../../../config/defaults.toml"),
        ))
        .unwrap();
    let mut app = App::new(config, None, None);
    for id in ["a", "b", "c", "d"] {
        let mut item = Item::new(id);
        item.set_value("name", serde_json::Value::String(id.into()));
        app.view.upsert_item(item);
    }
    app.recompute_cache();
    toggle(&mut app, &["a", "b", "c", "d"]);

    press(&mut app, KeyCode::Char('u'));
    run_waiting(&mut app);

    assert_eq!(lines(&temp, "log"), ["a", "b", "c", "d"]);
    let failed: Vec<&String> = app.errors.iter().map(|(name, _)| name).collect();
    assert_eq!(failed, ["c"], "any other failure is still one");
    assert_eq!(app.notice, None);
    assert_eq!(app.view.stale.len(), 4);

    app.view.stale.clear();
    cursor_on(&mut app, "b");
    press(&mut app, KeyCode::Char('m'));
    run_waiting(&mut app);
    assert_eq!(app.view.stale.iter().collect::<Vec<_>>(), ["b"]);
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

/// Choose an action in the open picker, by its name.
fn pick(app: &mut App, name: &str) {
    type_keys(app, name);
    press(app, KeyCode::Enter);
    assert!(app.menu().is_none(), "{name} was chosen");
}

#[test]
fn a_picker_runs_nothing_once_a_reload_drops_a_selected_row() {
    // Some of them, all of them, and one that is listed again by then.
    let reloads: [&[&[&str]]; 3] = [
        &[&["bravo", "charlie", "delta"]],
        &[&["charlie", "delta"]],
        &[&["bravo", "charlie", "delta"], &FOUR],
    ];
    for reload in reloads {
        let (mut app, _temp) = selecting_app(&FOUR);
        toggle(&mut app, &["alpha", "bravo"]);
        cursor_on(&mut app, "charlie");
        press(&mut app, KeyCode::Char('a'));

        for listed in reload {
            list_again(&mut app, listed);
        }
        pick(&mut app, "up");

        assert!(app.pending_spawn.is_none(), "{reload:?}");
        assert_eq!(
            app.notice.as_ref().unwrap().0,
            "The list changed, so nothing ran"
        );
    }
}

#[test]
fn a_picker_runs_on_the_selected_rows_when_only_its_row_is_dropped() {
    let (mut app, _temp) = selecting_app(&FOUR);
    toggle(&mut app, &["alpha", "bravo"]);
    cursor_on(&mut app, "charlie");
    press(&mut app, KeyCode::Char('a'));

    list_again(&mut app, &["alpha", "bravo", "delta"]);
    pick(&mut app, "up");

    assert_eq!(waiting(&app), ["alpha", "bravo"]);
}

#[test]
fn a_picker_opened_with_nothing_selected_runs_only_on_its_row() {
    let (mut app, _temp) = selecting_app(&FOUR);
    cursor_on(&mut app, "bravo");
    press(&mut app, KeyCode::Char('a'));
    list_again(&mut app, &["alpha", "bravo"]);
    pick(&mut app, "up");
    assert_eq!(waiting(&app), ["bravo"]);

    app.pending_spawn = None;
    press(&mut app, KeyCode::Char('a'));
    list_again(&mut app, &["alpha"]);
    pick(&mut app, "up");
    assert!(app.pending_spawn.is_none());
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
