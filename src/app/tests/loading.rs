use super::*;
use crate::item::FieldValue;

#[tokio::test]
async fn a_reload_keeps_the_rows_and_cursor_until_the_new_list_is_in() {
    let (mut app, temp) = file_app("b\nc\nd\n");
    finish_list(&mut app).await;
    app.schedule_details();
    finish_operations(&mut app).await;
    app.lists.shown_mut().step(1);

    std::fs::write(temp.path().join("list"), "a\nc\n").unwrap();
    app.lists.shown_mut().load();

    assert_eq!(shown(&app), ["b", "c", "d"]);
    assert_eq!(current(&app), "c");

    drain_until(&mut app, |app| !app.lists.shown().view().listing).await;

    assert_eq!(shown(&app), ["a", "c"]);
    assert_eq!(current(&app), "c");
    let kept = app.lists.shown().view().items[app.lists.shown().list_selected()].text("seen");
    assert_eq!(kept, Some("c"), "what was known stays until refetched");

    // With its item gone, the cursor stays at the same place in the list.
    reload_with(&mut app, &temp, "a\ne\nf\n").await;
    assert_eq!(current(&app), "e");
}

#[tokio::test]
async fn a_failed_reload_keeps_the_old_list() {
    let (mut app, temp) = file_app("a\nb\n");
    finish_list(&mut app).await;

    std::fs::remove_file(temp.path().join("list")).unwrap();
    finish_list(&mut app).await;

    assert_eq!(shown(&app), ["a", "b"]);
    assert_eq!(app.errors.len(), 1);
}

#[test]
fn selection_stays_on_top_while_items_stream_in_until_moved() {
    let mut app = app_with_repos(&[]);
    // The built-in view starts on frecency; score them in reverse path order.
    app.lists.shown_mut().view_mut().scores.insert(
        1,
        HashMap::from([("/c".into(), 1.0), ("/b".into(), 2.0), ("/a".into(), 0.5)]),
    );
    let (tx, rx) = updates::channel(&app.lists.shown().view().wake);
    app.lists.shown_mut().view_mut().list_rx = Some(rx);
    let arrive = |app: &mut App, path: &str| {
        let mut item = Item::new(path);
        item.set_value("path", serde_json::Value::String(path.into()));
        tx.send(StatusUpdate::ListItem { item }).unwrap();
        app.drain_status();
    };
    let selected = |app: &App| {
        app.lists.shown().view().items[app.lists.shown().list_selected()]
            .id
            .clone()
    };

    arrive(&mut app, "/c");
    arrive(&mut app, "/b");
    assert_eq!(selected(&app), "/b");

    app.lists.shown_mut().step(1);
    arrive(&mut app, "/a");
    assert_eq!(selected(&app), "/c");
}

#[tokio::test]
async fn view_vars_reach_the_list_details_and_actions() {
    let config = Config::with_views(
        "",
        &[(
            "listed",
            r#"
[vars]
greeting = "hello"

[list]
command = 'echo "$greeting"'

[details]
command = 'printf "{\"branch\":\"%s\"}" "$greeting"'

[actions]
say = { run = 'echo "$greeting" >&2; exit 1', mode = "background" }

[keybindings]
"s" = "say"
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    app.schedule_details();
    finish_operations(&mut app).await;

    app.handle_key(KeyEvent::from(KeyCode::Char('s')));
    drain_until(&mut app, |app| !app.errors.is_empty()).await;

    assert_eq!(
        app.lists.shown().view().items[0].text("name"),
        Some("hello")
    );
    assert_eq!(
        app.lists.shown().view().items[0].text("branch"),
        Some("hello")
    );
    assert_eq!(app.errors[0].1, "hello");
}

#[tokio::test]
async fn reload_lists_a_command_view_items_again() {
    let temp = tempfile::tempdir().unwrap();
    let version_file = temp.path().join("version");
    std::fs::write(&version_file, "v1\n").unwrap();
    let config = Config::with_views(
        "[keybindings]\n\"L\" = \"reload\"\n",
        &[(
            "version",
            &format!("[list]\ncommand = \"cat {}\"\n", version_file.display()),
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);

    app.lists.shown_mut().load();
    wait_for_lists(&mut app).await;
    assert_eq!(app.lists.shown().view().items[0].text("name"), Some("v1"));

    std::fs::write(&version_file, "v2\n").unwrap();
    app.handle_key(KeyEvent::from(KeyCode::Char('L')));
    wait_for_lists(&mut app).await;

    assert_eq!(app.lists.shown().view().items.len(), 1);
    assert_eq!(app.lists.shown().view().items[0].text("name"), Some("v2"));
}

#[tokio::test]
async fn a_view_loads_when_first_shown_and_keeps_its_results() {
    let temp = tempfile::tempdir().unwrap();
    let runs = temp.path().join("runs");
    let list = |name: &str| format!("echo {name} >> '{}'; echo {name}", runs.display());
    let config = Config::with_views(
        r#"
[keybindings]
"[" = "back"
"]" = "forward"
"#,
        &[
            (
                "alpha",
                &format!(
                    r#"
[list]
command = """{}"""
[actions]
to_beta = {{ view = "beta" }}
[keybindings]
"b" = "to_beta"
"#,
                    list("alpha")
                ),
            ),
            (
                "beta",
                &format!(
                    r#"
[list]
command = """{}"""
"#,
                    list("beta")
                ),
            ),
        ],
    )
    .unwrap();
    let ran = || std::fs::read_to_string(&runs).unwrap();
    let mut app = App::new(config, None, None);

    app.lists.shown_mut().load();
    wait_for_lists(&mut app).await;
    assert_eq!(ran(), "alpha\n");
    assert!(app.other_lists.is_empty(), "beta waits until it's shown");

    press(&mut app, KeyCode::Char('b'));
    wait_for_lists(&mut app).await;
    assert_eq!(app.lists.shown().view().items[0].text("name"), Some("beta"));

    press_all(&mut app, &[KeyCode::Char('['), KeyCode::Char(']')]);
    wait_for_lists(&mut app).await;
    assert_eq!(app.lists.shown().view().items[0].text("name"), Some("beta"));
    assert_eq!(
        ran(),
        "alpha\nbeta\n",
        "going back and forward lists nothing"
    );
}

#[test]
fn worker_updates_are_scoped_to_their_view() {
    let config = Config::with_views(
        "",
        &[
            (
                "alpha",
                r#"
[list]
command = "true"
"#,
            ),
            (
                "beta",
                r#"
[list]
command = "true"
"#,
            ),
        ],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    app.view_config("beta").unwrap();
    let beta = Location {
        view: "beta".into(),
        args: Vec::new(),
    };
    let beta = app.instantiate(&beta).unwrap();
    app.other_lists.push(beta);
    app.lists
        .shown_mut()
        .view_mut()
        .upsert_item(Item::new("same-id"));
    app.other_lists[0]
        .view_mut()
        .upsert_item(Item::new("same-id"));

    let patch = |branch: &str| {
        let mut item = Item::new("same-id");
        item.set_value("branch", serde_json::Value::String(branch.into()));
        StatusUpdate::ListItem { item }
    };
    let (active_tx, active_rx) = tokio::sync::mpsc::unbounded_channel();
    let (other_tx, other_rx) = tokio::sync::mpsc::unbounded_channel();
    app.lists.shown_mut().view_mut().list_rx = Some(active_rx);
    app.other_lists[0].view_mut().list_rx = Some(other_rx);
    active_tx.send(patch("main")).unwrap();
    other_tx.send(patch("work")).unwrap();
    app.drain_status();

    assert_eq!(
        app.lists.shown().view().items[0].text("branch"),
        Some("main")
    );
    assert_eq!(
        app.other_lists[0].view().items[0].text("branch"),
        Some("work")
    );
}

#[tokio::test]
async fn rows_are_only_part_of_a_list_until_one_ends_without_failing() {
    let temp = tempfile::tempdir().unwrap();
    let config = Config::with_views("", &[("v", &format!(r#"
[vars]
dir = "{}"

[list]
command = 'echo ant; while [ -e "$dir/hold" ]; do sleep 0.01; done; [ ! -e "$dir/fail" ] || exit 1; echo bee'

[actions]
each = {{ run = 'true', mode = "background", run_on = "matching" }}
"#, temp.path().display()))])
        .unwrap();
    let mut app = App::new(config, None, None);
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    drain_until(&mut app, |app| !app.lists.shown().view().items.is_empty()).await;
    let refused = |app: &mut App| {
        assert_eq!(title_of(app), "v · 1+");
        app.notice = None;
        run_named(app, "each");
        assert_eq!(app.live_notice(), Some(ROWS_PARTIAL));
        assert!(app.lists.shown().view().actions_running.is_empty());
    };
    refused(&mut app);

    // A reload that cuts it off leaves what there was,
    app.dispatch_action(Action::Reload);
    refused(&mut app);
    // as one that fails does.
    flag(&temp, "fail");
    unflag(&temp, "hold");
    listed(&mut app).await;
    refused(&mut app);

    unflag(&temp, "fail");
    app.dispatch_action(Action::Reload);
    listed(&mut app).await;
    assert_eq!(app.live_notice(), None, "it no longer holds");
    assert_eq!(title_of(&app), "v · 2");
    run_named(&mut app, "each");
    assert_eq!(app.lists.shown().view().actions_running.len(), 2);

    // A reload over the whole list leaves it one, even if it fails.
    flag(&temp, "hold");
    flag(&temp, "fail");
    app.dispatch_action(Action::Reload);
    assert_eq!(app.lists.shown().rows_unsure(), None);
    unflag(&temp, "hold");
    listed(&mut app).await;
    assert_eq!(app.lists.shown().rows_unsure(), None);

    // With no rows to keep, the first one to fail leaves only part.
    let mut app = App::new(app.config, None, None);
    app.lists.shown_mut().load();
    listed(&mut app).await;
    refused(&mut app);
}

/// The numbers from 1 on, which never end.
const ENDLESS: &str = r#"awk 'BEGIN { while (1) print ++i }'"#;

/// The same, from a command that also starts a child, and says what processes
/// the two are. The child ends with the command, however that ends: when it's
/// killed, its group is, and otherwise it kills the child.
const ENDLESS_WITH_CHILD: &str = r#"
sleep 30 >/dev/null 2>&1 &
trap 'kill $!' EXIT
echo $$ $! > "$dir/processes"
awk 'BEGIN { while (1) print ++i }'"#;

/// A lazy view, whose list command does the filtering.
fn lazy_app_with(list: &str, view: &str) -> (App, tempfile::TempDir) {
    list_app_with(list, view, "lazy = true\nfilter_var = \"q\"")
}

async fn lazy_app(list: &str) -> (App, tempfile::TempDir) {
    let (mut app, temp) = lazy_app_with(list, "");
    app.lists.shown_mut().load();
    read_ahead(&mut app).await;
    (app, temp)
}

/// Wait until the list has been read as far as it's wanted, and see that it
/// can't be read any further.
async fn read_ahead(app: &mut App) {
    drain_until(app, |app| {
        !app.lists.shown().view().is_reading() && !app.lists.shown().view().is_relisting()
    })
    .await;
    assert!(!app.lists.shown().view().listing || app.lists.shown().view().is_held_back());
}

/// The processes of the last `ENDLESS_WITH_CHILD`: its own, and its child.
pub(super) fn list_processes(temp: &tempfile::TempDir) -> Vec<i32> {
    let processes = std::fs::read_to_string(temp.path().join("processes")).unwrap();
    processes
        .split_whitespace()
        .map(|process| process.parse().unwrap())
        .collect()
}

pub(super) async fn ended(app: &mut App, processes: Vec<i32>) {
    drain_until(app, |_| !processes.iter().any(|&process| alive(process))).await;
}

fn cursor(app: &App) -> &str {
    &app.lists
        .shown()
        .current_item()
        .expect("a row under the cursor")
        .id
}

fn said(app: &App) -> &str {
    app.live_notice().unwrap_or_default()
}

#[tokio::test]
async fn a_lazy_list_is_read_a_few_screens_past_the_cursor() {
    let (mut app, temp) = lazy_app(ENDLESS_WITH_CHILD).await;
    assert_eq!(title_of(&app), "v · 40+");
    assert!(list_processes(&temp).iter().all(|&process| alive(process)));

    // Steps within a screen read nothing, and the next screen one more.
    app.lists.shown_mut().step(9);
    read_ahead(&mut app).await;
    assert_eq!(title_of(&app), "v · 40+");
    app.lists.shown_mut().step(1);
    read_ahead(&mut app).await;
    assert_eq!((title_of(&app).as_str(), cursor(&app)), ("v · 50+", "11"));

    // As does a taller screen.
    app.lists.shown().set_rows_on_screen(20);
    read_ahead(&mut app).await;
    assert_eq!(title_of(&app), "v · 80+");

    // Moving up needs no more than there is.
    press(&mut app, KeyCode::Char('g'));
    read_ahead(&mut app).await;
    assert_eq!(title_of(&app), "v · 80+");
}

#[tokio::test]
async fn rows_and_not_lines_are_what_a_lazy_list_is_read_for() {
    // Each number three times, with blank lines between.
    let (mut app, _temp) =
        lazy_app(r#"awk 'BEGIN { while (1) print int(i++ / 3) (i % 2 ? "\\n" : "") }'"#).await;
    assert_eq!(title_of(&app), "v · 40+");
    app.lists.shown_mut().step(39);
    read_ahead(&mut app).await;
    assert_eq!((title_of(&app).as_str(), cursor(&app)), ("v · 70+", "39"));
}

#[tokio::test]
async fn a_list_that_waits_leaves_portal_idle() {
    let (mut app, _temp) = lazy_app(ENDLESS).await;
    assert!(app.lists.shown().view().listing);
    assert!(!app.lists.shown().loading());
    assert_eq!((app.activity(), app.next_wake()), (None, None));
    app.take_redraw();
    app.drain_status();
    assert!(!app.take_redraw());

    // Reading ahead isn't waited for, but a first screen is.
    app.lists.shown_mut().step(10);
    app.drain_status();
    assert!(app.lists.shown().view().is_reading() && !app.lists.shown().loading());
    let (mut app, _temp) = lazy_app_with(ENDLESS, "");
    app.lists.shown_mut().load();
    assert!(app.activity().unwrap().contains("Loading v..."));
}

#[tokio::test]
async fn only_moving_through_a_lazy_list_reads_more_of_it() {
    let (mut app, temp) = lazy_app(ENDLESS).await;
    let asks: [fn(&mut App); 3] = [
        |app| {
            type_keys(app, "/999");
            press(app, KeyCode::Enter);
        },
        |app| filter_by(app, "9"),
        |app| sort_by(app, "vars"),
    ];
    for ask in asks {
        ask(&mut app);
        read_ahead(&mut app).await;
        assert_eq!(title_of(&app), "v · 40+");
    }
    assert_eq!(filters(&temp), ["[]", "[9]", "[9down]"]);
}

#[tokio::test]
async fn the_bottom_of_a_lazy_list_is_the_last_row_loaded() {
    let (mut app, _temp) = lazy_app(ENDLESS).await;
    for (on, title) in [("40", "v · 70+"), ("70", "v · 100+")] {
        press(&mut app, KeyCode::Char('G'));
        assert_eq!(cursor(&app), on);
        read_ahead(&mut app).await;
        // It stays there as the next screens come.
        assert_eq!((title_of(&app).as_str(), cursor(&app)), (title, on));
    }
}

#[tokio::test]
async fn jump_bottom_goes_on_to_where_a_lazy_list_ends() {
    // The first forty are all that's wanted at first, so the end of either
    // isn't known until the bottom is asked for.
    for (list, end) in [("seq 40", "40"), ("seq 45", "45")] {
        let (mut app, _temp) = lazy_app(list).await;
        press(&mut app, KeyCode::Char('G'));
        assert_eq!(cursor(&app), "40", "{list}");
        listed(&mut app).await;
        press(&mut app, KeyCode::Char('G'));
        assert_eq!(cursor(&app), end, "{list}");
    }
}

#[tokio::test]
async fn jump_bottom_reads_on_after_a_stop_and_not_after_a_failure() {
    let (mut app, temp) = list_app_with(HELD, "", "");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    loaded(&mut app, 10).await;
    press(&mut app, KeyCode::Esc);
    assert!(app.lists.shown().view().stopped);
    press(&mut app, KeyCode::Char('G'));
    assert_eq!(
        (app.lists.shown().view().stopped, cursor(&app)),
        (false, "10")
    );
    unflag(&temp, "hold");

    let (mut app, _temp) = lazy_app("seq 50; exit 1").await;
    press(&mut app, KeyCode::Char('G'));
    listed(&mut app).await;
    app.dismiss_errors();
    press(&mut app, KeyCode::Char('G'));
    assert_eq!(
        (cursor(&app), app.lists.shown().view().listing),
        ("50", false)
    );
}

#[tokio::test]
async fn the_bottom_of_a_list_still_loading_is_the_last_row_so_far() {
    let (mut app, temp) = list_app_with(HELD, "", "");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    loaded(&mut app, 10).await;
    press(&mut app, KeyCode::Char('G'));
    assert_eq!(cursor(&app), "10");
    unflag(&temp, "hold");
    listed(&mut app).await;
    assert_eq!((title_of(&app).as_str(), cursor(&app)), ("v · 1000", "10"));
}

#[tokio::test]
async fn a_search_covers_the_rows_loaded_and_says_how_many() {
    let (mut app, _temp) = lazy_app("seq 1000").await;
    type_keys(&mut app, "/5");
    assert_eq!(cursor(&app), "5");
    // Nothing loaded has it, so the cursor is where it was, and while it is
    // being typed there is nothing to say.
    type_keys(&mut app, "55");
    assert_eq!((cursor(&app), app.live_notice()), ("1", None));
    press(&mut app, KeyCode::Enter);
    assert_eq!(said(&app), "No match below in 40 loaded rows");
    read_ahead(&mut app).await;
    assert_eq!(title_of(&app), "v · 40+", "it reads nothing more");

    // So moving to the end and looking again misses nothing.
    press(&mut app, KeyCode::Char('n'));
    for _ in 0..30 {
        if cursor(&app) == "555" {
            break;
        }
        press(&mut app, KeyCode::Char('G'));
        read_ahead(&mut app).await;
        press(&mut app, KeyCode::Char('n'));
    }
    assert_eq!(cursor(&app), "555");
    assert_eq!(app.live_notice(), None, "a match takes the notice down");

    // Nor does it go around to the end it can't know.
    press(&mut app, KeyCode::Char('g'));
    press(&mut app, KeyCode::Char('N'));
    assert_eq!(cursor(&app), "1");
    assert!(said(&app).starts_with("No match above in "));
    type_keys(&mut app, "?7");
    assert_eq!(cursor(&app), "1");
    press(&mut app, KeyCode::Enter);
    assert!(said(&app).starts_with("No match above in "));
}

#[tokio::test]
async fn a_search_of_a_list_that_has_ended_goes_around_it() {
    let (mut app, _temp) = lazy_app("seq 30").await;
    assert!(!app.lists.shown().view().listing);
    app.lists.shown_mut().step(20);
    type_keys(&mut app, "/5");
    press(&mut app, KeyCode::Enter);
    assert_eq!(cursor(&app), "25");
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(cursor(&app), "5", "around to the top");
    type_keys(&mut app, "/zzz");
    press(&mut app, KeyCode::Enter);
    assert_eq!((cursor(&app), app.live_notice()), ("5", None));
}

#[tokio::test]
async fn a_search_goes_around_a_whole_list_while_it_reloads() {
    let list = r#"while [ -e "$dir/hold" ]; do sleep 0.01; done; seq 40"#;
    let (mut app, temp) = list_app_with(list, "", "");
    app.lists.shown_mut().load();
    listed(&mut app).await;
    press(&mut app, KeyCode::Char('G'));
    flag(&temp, "hold");
    app.dispatch_action(Action::Reload);
    type_keys(&mut app, "/7");
    press(&mut app, KeyCode::Enter);
    assert!(app.lists.shown().view().listing);
    assert_eq!((cursor(&app), app.live_notice()), ("7", None));
    unflag(&temp, "hold");
}

#[tokio::test]
async fn a_list_that_failed_is_searched_no_further_than_it_got() {
    let (mut app, _temp) = list_app_with("seq 5; exit 1", "", "");
    app.lists.shown_mut().load();
    listed(&mut app).await;
    // The error log would take the keys.
    app.dismiss_errors();
    app.lists.shown_mut().step(2);
    type_keys(&mut app, "/1");
    press(&mut app, KeyCode::Enter);
    assert_eq!(cursor(&app), "3");
    assert_eq!(said(&app), "No match below in 5 loaded rows");

    // Nor does going to the bottom run it again.
    press(&mut app, KeyCode::Char('G'));
    assert_eq!(cursor(&app), "5");
    assert!(!app.lists.shown().view().listing);
}

#[tokio::test]
async fn the_bottom_of_a_list_a_dropped_reload_left_partly_read_lists_it_again() {
    let list = r#"while [ -e "$dir/hold" ]; do sleep 0.01; done; seq 1000"#;
    let (mut app, temp) = lazy_app(list).await;
    flag(&temp, "hold");
    app.dispatch_action(Action::Reload);
    press(&mut app, KeyCode::Esc);
    app.drain_status();
    assert_eq!(title_of(&app), "v · 40+");
    assert!(!app.lists.shown().view().listing);
    // There may be more, so a search says where it looked.
    type_keys(&mut app, "/555");
    press(&mut app, KeyCode::Enter);
    assert_eq!(said(&app), "No match below in 40 loaded rows");

    unflag(&temp, "hold");
    press(&mut app, KeyCode::Char('G'));
    assert_eq!(cursor(&app), "40");
    read_ahead(&mut app).await;
    assert_eq!((title_of(&app).as_str(), cursor(&app)), ("v · 70+", "40"));
}

#[tokio::test]
async fn details_are_fetched_again_after_a_reload_that_brought_no_rows() {
    let details = r#"details = { command = 'echo {{name}} >> "$dir/log"; echo "{}"' }"#;
    let list = r#"while [ -e "$dir/hold" ]; do sleep 0.01; done
[ ! -e "$dir/fail" ] || exit 1; seq 2"#;
    let (mut app, temp) = list_app_with(list, details, "");
    let settled = |app: &App| {
        !app.lists.shown().view().listing
            && app.lists.shown().view().stale.is_empty()
            && !app.lists.shown().view().is_busy()
    };
    app.lists.shown_mut().load();
    drain_until(&mut app, settled).await;
    assert_eq!(fetched(&temp), ["1", "2"]);

    // One that fails.
    flag(&temp, "fail");
    app.dispatch_action(Action::Reload);
    drain_until(&mut app, settled).await;
    assert_eq!(fetched(&temp), ["1", "2"]);

    // And one that is dropped.
    app.dismiss_errors();
    flag(&temp, "hold");
    app.dispatch_action(Action::Reload);
    press(&mut app, KeyCode::Esc);
    drain_until(&mut app, settled).await;
    assert_eq!(fetched(&temp), ["1", "2"]);
    unflag(&temp, "hold");
}

#[tokio::test]
async fn enter_at_a_search_prompt_looks_again_from_where_it_was_opened() {
    let (mut app, temp) = list_app_with(r#"cat "$dir/list""#, "", "");
    let list = temp.path().join("list");
    std::fs::write(&list, "ant\nbee\ncat\nox\n").unwrap();
    app.lists.shown_mut().load();
    listed(&mut app).await;
    type_keys(&mut app, "/x");
    assert_eq!(cursor(&app), "ox");

    // A nearer match is listed while the prompt is open.
    std::fs::write(&list, "ant\nfox\ncat\nox\n").unwrap();
    app.lists.shown_mut().load();
    listed(&mut app).await;
    assert_eq!(cursor(&app), "ox");
    press(&mut app, KeyCode::Enter);
    assert_eq!(cursor(&app), "fox");
}

#[tokio::test]
async fn a_search_of_an_ordinary_list_waits_for_no_rows_either() {
    let (mut app, temp) = list_app_with(HELD, "", "");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    loaded(&mut app, 10).await;
    type_keys(&mut app, "/555");
    press(&mut app, KeyCode::Enter);
    assert_eq!(said(&app), "No match below in 10 loaded rows");
    unflag(&temp, "hold");
    listed(&mut app).await;
    assert_eq!(cursor(&app), "1", "it stays until asked again");
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(cursor(&app), "555");
}

#[tokio::test]
async fn a_row_to_select_is_read_for_and_no_further() {
    let (mut app, _temp) = lazy_app(ENDLESS).await;
    run_named(&mut app, "away");
    listed(&mut app).await;
    run_named(&mut app, "back");
    drain_until(&mut app, |app| app.lists.shown().view().sought.is_none()).await;
    assert_eq!(cursor(&app), "300");
    read_ahead(&mut app).await;
    assert!(app.lists.shown().view().listing);
}

#[tokio::test]
async fn moving_the_cursor_or_escape_gives_up_on_a_row_to_select() {
    // One that waits for good after the rows the screen wants.
    let list = r#"seq 200; while [ -e "$dir/runs" ]; do sleep 0.01; done"#;
    for key in [KeyCode::Char('j'), KeyCode::Char('g'), KeyCode::Esc] {
        let (mut app, _temp) = lazy_app(list).await;
        run_named(&mut app, "away");
        listed(&mut app).await;
        run_named(&mut app, "back");
        loaded(&mut app, 200).await;
        assert!(app.lists.shown().loading(), "{key:?}");
        press(&mut app, key);
        app.drain_status();
        assert!(
            app.lists.shown().view().sought.is_none() && !app.lists.shown().loading(),
            "{key:?}"
        );
    }
}

#[tokio::test]
async fn escape_stops_a_list_before_its_first_screen_and_does_no_more() {
    let (mut app, temp) = lazy_app_with(
        r#"seq 5; while [ -e "$dir/hold" ]; do sleep 0.01; done; seq 6 1000; touch "$dir/printed""#,
        "",
    );
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    loaded(&mut app, 5).await;
    press(&mut app, KeyCode::Char(' '));
    type_keys(&mut app, "/3");
    press(&mut app, KeyCode::Enter);
    assert!(app.lists.shown().loading());

    press(&mut app, KeyCode::Esc);
    app.drain_status();
    assert!(!app.lists.shown().loading() && app.activity().is_none());
    assert_eq!(title_of(&app), "v · 5+ · 1 selected");
    assert_eq!(
        app.lists.shown().search_text(),
        "3",
        "nothing else is cleared"
    );

    // Moving down doesn't take it up again, though one line it was waiting
    // for comes.
    press(&mut app, KeyCode::Char('j'));
    unflag(&temp, "hold");
    drain_until(&mut app, |_| temp.path().join("printed").exists()).await;
    read_ahead(&mut app).await;
    assert!(
        app.lists.shown().view().loaded() <= 6,
        "{}",
        app.lists.shown().view().loaded()
    );
    assert!(app.lists.shown().view().listing);

    // Asking for the bottom does.
    press(&mut app, KeyCode::Char('G'));
    read_ahead(&mut app).await;
    assert_eq!(title_of(&app), "v · 40+ · 1 selected");

    // With nothing loading, it clears as it did.
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.lists.shown().search_text(), "");
    press(&mut app, KeyCode::Esc);
    assert!(app.lists.shown().view().marked.is_empty());
}

#[tokio::test]
async fn escape_stops_an_ordinary_list_until_more_is_asked_for() {
    let (mut app, temp) = list_app_with(HELD, "", "");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    loaded(&mut app, 10).await;
    filter_by(&mut app, "1");
    press(&mut app, KeyCode::Esc);
    app.drain_status();
    assert_eq!(
        (app.lists.shown().filter_text(), app.lists.shown().loading()),
        ("1", false)
    );
    assert_eq!(title_of(&app), "v · 2 / 10+");

    // Neither a move nor what Portal filters itself asks for more.
    press(&mut app, KeyCode::Char('j'));
    filter_by(&mut app, "");
    unflag(&temp, "hold");
    drain_until(&mut app, |_| temp.path().join("printed").exists()).await;
    read_ahead(&mut app).await;
    assert!(
        app.lists.shown().view().loaded() <= 11,
        "{}",
        app.lists.shown().view().loaded()
    );
    assert!(!app.lists.shown().loading());

    press(&mut app, KeyCode::Char('G'));
    app.drain_status();
    assert!(app.lists.shown().loading());
    listed(&mut app).await;
    assert_eq!(title_of(&app), "v · 1000");
}

#[tokio::test]
async fn escape_on_a_slow_filter_keeps_the_few_matches_it_found() {
    // Three come at once, and then it goes on looking.
    let list = r#"if [ -z "$q" ]; then seq 1000; else
seq $q $((q + 2)); while [ -e "$dir/hold" ]; do sleep 0.01; done; fi"#;
    let (mut app, temp) = lazy_app_with(list, "");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    read_ahead(&mut app).await;
    filter_by(&mut app, "7");
    loaded(&mut app, 3).await;
    assert_eq!(title_of(&app), "v · 3+");

    press(&mut app, KeyCode::Esc);
    app.drain_status();
    assert_eq!(app.lists.shown().filter_text(), "7");
    assert_eq!((title_of(&app).as_str(), cursor(&app)), ("v · 3+", "7"));
    assert!(app.lists.shown().view().listing && !app.lists.shown().loading());

    // A new filter is a new list, which loads.
    filter_by(&mut app, "8");
    app.drain_status();
    assert!(app.lists.shown().loading());
}

#[tokio::test]
async fn escape_before_the_first_row_of_a_new_list_drops_it() {
    // Every filtered run waits for good, with a child, until `hold` is gone.
    let list = r#"if [ -n "$q" ] && [ -e "$dir/hold" ]; then
sleep 10 >/dev/null 2>&1 & trap 'kill $!' EXIT
echo $$ $! > "$dir/processes"; wait; fi
seq 9"#;
    for keys in ["filter_var = \"q\"", "lazy = true\nfilter_var = \"q\""] {
        let (mut app, temp) = list_app_with(list, "", keys);
        app.lists.shown_mut().load();
        read_ahead(&mut app).await;
        app.lists.shown_mut().step(3);
        let asks: [fn(&mut App); 3] = [
            |app| press(app, KeyCode::Char('G')),
            |app| app.dispatch_action(Action::Reload),
            |app| filter_by(app, "8"),
        ];
        for (ask, filter) in asks.into_iter().zip(["7", "77", "777"]) {
            flag(&temp, "hold");
            filter_by(&mut app, filter);
            drain_until(&mut app, |_| temp.path().join("processes").exists()).await;
            press(&mut app, KeyCode::Esc);
            app.drain_status();
            // The rows are all there were, but for another filter.
            assert_eq!(title_of(&app), "v · 9 outdated");
            assert!(
                !app.lists.shown().view().listing
                    && app.lists.shown().view().whole
                    && !app.lists.shown().view().list_failed
            );
            ended(&mut app, list_processes(&temp)).await;
            std::fs::remove_file(temp.path().join("processes")).unwrap();

            unflag(&temp, "hold");
            ask(&mut app);
            assert!(app.lists.shown().view().listing, "{filter}");
            listed(&mut app).await;
            assert_eq!(title_of(&app), "v · 9");
        }
    }
}

#[tokio::test]
async fn escape_on_a_first_listing_with_no_rows_says_it_stopped() {
    let (mut app, temp) = lazy_app_with(
        r#"while [ -e "$dir/hold" ]; do sleep 0.01; done; seq 9"#,
        "",
    );
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    press(&mut app, KeyCode::Esc);
    app.drain_status();
    assert_eq!(title_of(&app), "v · 0+");
    let shown = screen(&mut app);
    assert!(shown.contains("Stopped loading v"), "{shown}");
    assert!(!shown.contains("No items found"), "{shown}");
    unflag(&temp, "hold");
}

#[tokio::test]
async fn new_rows_replace_outdated_ones_as_soon_as_the_first_arrives() {
    // A filtered or sorted run prints one row and then looks for more.
    let list = r#"if [ -z "$q$order" ]; then seq 30; else
echo 7; while [ -e "$dir/hold" ]; do sleep 0.01; done; seq 8 9; fi"#;
    let asks: [fn(&mut App); 2] = [|app| filter_by(app, "x"), |app| sort_by(app, "vars")];
    for keys in ["filter_var = \"q\"", "lazy = true\nfilter_var = \"q\""] {
        for ask in asks {
            let (mut app, temp) = list_app_with(list, "", keys);
            app.lists.shown_mut().load();
            read_ahead(&mut app).await;
            flag(&temp, "hold");
            ask(&mut app);
            loaded(&mut app, 1).await;
            assert_eq!((title_of(&app).as_str(), cursor(&app)), ("v · 1+", "7"));
            assert!(
                app.lists.shown().loading() && !app.lists.shown().view().is_relisting(),
                "{keys}"
            );
            unflag(&temp, "hold");
            listed(&mut app).await;
            assert_eq!(shown(&app), ["7", "8", "9"]);
            assert_eq!(title_of(&app), "v · 3");
        }
    }
}

#[tokio::test]
async fn a_new_list_that_fails_keeps_the_rows_it_brought() {
    let list = r#"if [ -z "$q" ]; then seq 30; else echo 7; exit 1; fi"#;
    let (mut app, _temp) = lazy_app_with(list, "");
    app.lists.shown_mut().load();
    read_ahead(&mut app).await;
    filter_by(&mut app, "x");
    listed(&mut app).await;
    assert_eq!(shown(&app), ["7"]);
    assert_eq!(title_of(&app), "v · 1+");
    assert!(app.lists.shown().view().list_failed);
}

/// Lists thirty rows, or when filtered the first of them and the rest once
/// `hold` is gone.
const REST_LATER: &str = r#"if [ -z "$q" ]; then seq 30; else
echo 1; while [ -e "$dir/hold" ]; do sleep 0.01; done; seq 2 30; fi"#;

#[tokio::test]
async fn the_cursor_goes_back_to_its_row_when_a_new_list_reaches_it() {
    let (mut app, temp) = lazy_app_with(REST_LATER, "");
    app.lists.shown_mut().load();
    read_ahead(&mut app).await;
    toggle(&mut app, &["9"]);
    press(&mut app, KeyCode::Char('g'));
    app.lists.shown_mut().step(4);
    flag(&temp, "hold");
    filter_by(&mut app, "x");
    loaded(&mut app, 1).await;
    assert_eq!(cursor(&app), "1");
    assert_eq!(title_of(&app), "v · 1+ · 1 selected, 1 hidden");
    unflag(&temp, "hold");
    listed(&mut app).await;
    assert_eq!(cursor(&app), "5");
    assert_eq!(title_of(&app), "v · 30 · 1 selected");
}

#[tokio::test]
async fn moving_the_cursor_gives_up_on_the_row_it_was_on() {
    for key in [KeyCode::Char('j'), KeyCode::Char('g'), KeyCode::Char(' ')] {
        let (mut app, temp) = lazy_app_with(REST_LATER, "");
        app.lists.shown_mut().load();
        read_ahead(&mut app).await;
        app.lists.shown_mut().step(4);
        flag(&temp, "hold");
        filter_by(&mut app, "x");
        loaded(&mut app, 1).await;
        press(&mut app, key);
        app.drain_status();
        unflag(&temp, "hold");
        listed(&mut app).await;
        assert_eq!(cursor(&app), "1", "{key:?}");
    }
}

#[tokio::test]
async fn the_row_the_cursor_was_on_is_not_read_for() {
    let list = r#"if [ -z "$q" ]; then seq 500 900; else seq 900; fi"#;
    let (mut app, _temp) = lazy_app_with(list, "");
    app.lists.shown_mut().load();
    read_ahead(&mut app).await;
    app.lists.shown_mut().step(1);
    filter_by(&mut app, "x");
    read_ahead(&mut app).await;
    assert_eq!((title_of(&app).as_str(), cursor(&app)), ("v · 40+", "1"));
}

#[tokio::test]
async fn leaving_a_view_keeps_the_row_the_cursor_was_on() {
    let list = r#"if [ -z "$q" ]; then seq 30; else
while [ -e "$dir/first" ]; do sleep 0.01; done; echo 1
while [ -e "$dir/hold" ]; do sleep 0.01; done; seq 2 30; fi"#;
    for (leave_after_first, return_after_rest) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let order = (leave_after_first, return_after_rest);
        let (mut app, temp) = lazy_app_with(list, "");
        app.lists.shown_mut().load();
        read_ahead(&mut app).await;
        app.lists.shown_mut().step(4);
        flag(&temp, "first");
        flag(&temp, "hold");
        filter_by(&mut app, "x");
        if leave_after_first {
            unflag(&temp, "first");
            loaded(&mut app, 1).await;
        }
        run_named(&mut app, "away");
        let left = app
            .other_lists
            .iter()
            .position(|list| list.view().config.name == "v");
        let left = left.unwrap();
        if !leave_after_first {
            unflag(&temp, "first");
            drain_until(&mut app, |app| app.other_lists[left].view().loaded() == 1).await;
        }
        if return_after_rest {
            unflag(&temp, "hold");
            drain_until(&mut app, |app| !app.other_lists[left].view().listing).await;
        }
        app.go_back();
        app.drain_status();
        if !return_after_rest {
            assert_eq!(cursor(&app), "1", "{order:?}");
            unflag(&temp, "hold");
        }
        listed(&mut app).await;
        assert_eq!(cursor(&app), "5", "{order:?}");
    }
}

#[tokio::test]
async fn acting_on_a_row_keeps_the_cursor_on_it() {
    for act in ["run", "copy"] {
        let (mut app, temp) = lazy_app_with(REST_LATER, "");
        app.clipboard = recording_clipboard().0;
        app.lists.shown_mut().load();
        read_ahead(&mut app).await;
        app.lists.shown_mut().step(4);
        flag(&temp, "hold");
        filter_by(&mut app, "x");
        loaded(&mut app, 1).await;
        match act {
            "copy" => app.copy_value(&Argument::compile("main").unwrap()),
            _ => run_named(&mut app, "one"),
        }
        finish_operations(&mut app).await;
        unflag(&temp, "hold");
        listed(&mut app).await;
        assert_eq!(cursor(&app), "1", "{act}");
    }
}

#[tokio::test]
async fn escape_keeps_the_cursor_on_a_match_of_a_list_not_ended() {
    let list = r#"if [ -z "$q" ]; then seq 100; else seq 11 100; fi"#;
    for enter in [true, false] {
        let (mut app, _temp) = lazy_app_with(list, "");
        app.lists.shown_mut().load();
        read_ahead(&mut app).await;
        app.lists.shown_mut().step(2);
        type_keys(&mut app, "=x");
        if enter {
            press(&mut app, KeyCode::Enter);
        } else {
            // As the end of the debounce does.
            app.apply_filter("x");
        }
        read_ahead(&mut app).await;
        assert!(
            app.lists.shown().view().listing && cursor(&app) == "11",
            "{enter}"
        );
        press(&mut app, KeyCode::Esc);
        read_ahead(&mut app).await;
        assert_eq!(cursor(&app), "11", "{enter}");
    }
}

#[tokio::test]
async fn a_notice_stays_behind_with_its_view() {
    let (mut app, _temp) = lazy_app(ENDLESS).await;
    type_keys(&mut app, "/zz");
    press(&mut app, KeyCode::Enter);
    assert_eq!(said(&app), "No match below in 40 loaded rows");
    run_named(&mut app, "away");
    assert_eq!(
        (app.lists.shown().view().config.name.as_str(), said(&app)),
        ("w", "")
    );
}

#[tokio::test]
async fn acting_on_all_matching_rows_leaves_the_cursor_at_the_top() {
    let list = r#"if [ -e "$dir/again" ]; then seq 3 -1 1; else seq 3; fi"#;
    let (mut app, temp) = list_app_with(list, "", "");
    app.lists.shown_mut().load();
    listed(&mut app).await;
    run_named(&mut app, "each");
    finish_operations(&mut app).await;
    flag(&temp, "again");
    app.dispatch_action(Action::Reload);
    listed(&mut app).await;
    assert_eq!(cursor(&app), "3");
}

#[tokio::test]
async fn a_row_asked_for_is_found_though_its_list_ended_while_away() {
    let list = r#"seq 10
while [ -e "$dir/hold" ]; do sleep 0.01; done
seq 11 300"#;
    let (mut app, temp) = list_app_with(list, "", "");
    app.lists.shown_mut().load();
    listed(&mut app).await;
    run_named(&mut app, "away");
    flag(&temp, "hold");
    run_named(&mut app, "back");
    loaded(&mut app, 10).await;
    run_named(&mut app, "away");
    unflag(&temp, "hold");
    let left = app
        .other_lists
        .iter()
        .position(|list| list.view().config.name == "v");
    let left = left.unwrap();
    drain_until(&mut app, |app| !app.other_lists[left].view().listing).await;
    app.go_back();
    app.drain_status();
    assert_eq!(
        (app.lists.shown().view().config.name.as_str(), cursor(&app)),
        ("v", "300")
    );
}

#[tokio::test]
async fn a_row_a_list_ends_without_is_not_gone_back_to() {
    let list = r#"if [ -z "$q" ]; then seq 10; else seq 3; fi"#;
    let (mut app, _temp) = lazy_app_with(list, "");
    app.lists.shown_mut().load();
    listed(&mut app).await;
    app.lists.shown_mut().step(4);
    filter_by(&mut app, "x");
    listed(&mut app).await;
    assert_eq!(cursor(&app), "1");
    filter_by(&mut app, "");
    listed(&mut app).await;
    assert_eq!((title_of(&app).as_str(), cursor(&app)), ("v · 10", "1"));
}

#[tokio::test]
async fn selected_rows_being_acted_on_stay_until_a_new_list_reaches_them() {
    let (mut app, temp) = lazy_app_with(REST_LATER, "");
    app.lists.shown_mut().load();
    read_ahead(&mut app).await;
    toggle(&mut app, &["4", "5", "6"]);
    flag(&temp, "busy");
    flag(&temp, "hold");
    run_named(&mut app, "remove");
    filter_by(&mut app, "x");
    loaded(&mut app, 1).await;
    assert_eq!(marked(&app), ["4", "5", "6"]);
    unflag(&temp, "hold");
    listed(&mut app).await;
    unflag(&temp, "busy");
    finish_operations(&mut app).await;
    listed(&mut app).await;
    assert_eq!(marked(&app), ["4", "5", "6"]);
}

#[tokio::test]
async fn rows_an_action_removed_leave_the_selection_of_a_list_read_in_part() {
    let list = r#"touch "$dir/gone"; seq 200 | grep -vxF -f "$dir/gone""#;
    let (mut app, _temp) = lazy_app(list).await;
    toggle(&mut app, &["4", "5"]);
    run_named(&mut app, "remove");
    finish_operations(&mut app).await;
    read_ahead(&mut app).await;
    assert_eq!(title_of(&app), "v · 40+");
    assert!(marked(&app).is_empty());
}

#[tokio::test]
async fn a_reload_read_in_part_keeps_where_a_range_starts() {
    let (mut app, _temp) = lazy_app("seq 100").await;
    app.lists.shown_mut().step(39);
    read_ahead(&mut app).await;
    app.lists.shown_mut().step(21);
    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Char('g'));
    app.dispatch_action(Action::Reload);
    read_ahead(&mut app).await;
    assert_eq!(title_of(&app), "v · 40+", "not as far as the range's start");
    app.lists.shown_mut().step(39);
    read_ahead(&mut app).await;
    app.lists.shown_mut().step(23);
    app.dispatch_action(Action::SelectRange);
    assert_eq!(marked(&app), ["61", "62", "63"]);
}

#[tokio::test]
async fn escape_drops_a_reload_and_leaves_the_rows_as_they_were() {
    // Each run after the first waits for good, with a child.
    let list = r#"if [ -e "$dir/again" ]; then
sleep 10 >/dev/null 2>&1 & trap 'kill $!' EXIT
echo $$ $! > "$dir/processes"; seq 5; wait; fi
seq 30"#;
    for keys in ["", "lazy = true\nfilter_var = \"q\""] {
        let (mut app, temp) = list_app_with(list, "", keys);
        app.lists.shown_mut().load();
        read_ahead(&mut app).await;
        app.lists.shown_mut().step(3);
        let title = title_of(&app);

        flag(&temp, "again");
        app.dispatch_action(Action::Reload);
        loaded(&mut app, 5).await;
        assert_eq!(title_of(&app), title, "the old rows stay meanwhile");
        drain_until(&mut app, |_| temp.path().join("processes").exists()).await;
        press(&mut app, KeyCode::Esc);
        app.drain_status();
        assert!(!app.lists.shown().view().is_relisting() && !app.lists.shown().view().listing);
        assert_eq!((title_of(&app), cursor(&app)), (title, "4"), "{keys}");
        assert!(app.errors.is_empty() && !app.lists.shown().view().list_failed);
        ended(&mut app, list_processes(&temp)).await;
    }
}

#[tokio::test]
async fn escape_takes_what_a_new_sort_has_listed() {
    let list = r#"if [ -z "$order" ]; then seq 30; else
seq 3 -1 1; while [ -e "$dir/hold" ]; do sleep 0.01; done; fi"#;
    let (mut app, temp) = list_app_with(list, "", "");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    listed(&mut app).await;
    app.lists.shown_mut().step(1);
    sort_by(&mut app, "vars");
    loaded(&mut app, 3).await;
    press(&mut app, KeyCode::Esc);
    app.drain_status();
    assert_eq!((title_of(&app).as_str(), cursor(&app)), ("v · 3+", "2"));
    assert_eq!(shown(&app), ["3", "2", "1"]);
}

#[tokio::test]
async fn escape_at_a_prompt_leaves_the_loading_alone() {
    let (mut app, temp) = list_app_with(HELD, "", "");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    loaded(&mut app, 10).await;
    type_keys(&mut app, "/5");
    press(&mut app, KeyCode::Esc);
    assert!(!app.searching() && app.lists.shown().loading());
}

#[tokio::test]
async fn rows_for_another_filter_count_from_the_top() {
    // What matches comes at once, and then it looks for more.
    let list = r#"if [ -z "$q" ]; then seq 3000; else seq 20 220; sleep 10; fi"#;
    for (row, stays, title) in [(10, "20", "v · 40+"), (35, "36", "v · 50+")] {
        let (mut app, _temp) = lazy_app_with(list, "");
        app.lists.shown_mut().load();
        read_ahead(&mut app).await;
        app.lists.shown_mut().step(row);
        read_ahead(&mut app).await;
        filter_by(&mut app, "x");
        assert!(title_of(&app).contains("outdated"));
        read_ahead(&mut app).await;
        assert_eq!((title_of(&app).as_str(), cursor(&app)), (title, stays));
    }
}

#[tokio::test]
async fn an_action_on_matching_rows_needs_all_of_a_lazy_list() {
    let (mut app, _temp) = lazy_app("seq 50").await;
    run_named(&mut app, "each");
    assert_eq!(app.live_notice(), Some(ROWS_PARTIAL));
    assert!(app.lists.shown().view().actions_running.is_empty());

    press(&mut app, KeyCode::Char('G'));
    listed(&mut app).await;
    run_named(&mut app, "each");
    assert_eq!(app.lists.shown().view().actions_running.len(), 50);
}

#[tokio::test]
async fn a_reload_of_a_lazy_list_swaps_in_as_much_as_is_wanted() {
    let (mut app, temp) = lazy_app(ENDLESS_WITH_CHILD).await;
    app.lists.shown_mut().step(25);
    read_ahead(&mut app).await;
    assert_eq!(title_of(&app), "v · 60+");

    let before = list_processes(&temp);
    app.dispatch_action(Action::Reload);
    assert_eq!(title_of(&app), "v · 60+", "the old rows stay meanwhile");
    assert!(app.activity().unwrap().contains("Reloading"));
    read_ahead(&mut app).await;
    assert_eq!((title_of(&app).as_str(), cursor(&app)), ("v · 60+", "26"));
    ended(&mut app, before).await;

    // The rest is added to those.
    app.lists.shown_mut().step(5);
    read_ahead(&mut app).await;
    assert_eq!(title_of(&app), "v · 70+");
}

#[tokio::test]
async fn a_reload_reads_as_far_as_the_selected_rows_were() {
    let (mut app, _temp) = lazy_app(ENDLESS).await;
    app.lists.shown_mut().step(400);
    app.lists.shown_mut().step(400);
    read_ahead(&mut app).await;
    app.lists.shown_mut().step(400);
    toggle(&mut app, &["70"]);
    press(&mut app, KeyCode::Char('g'));
    app.dispatch_action(Action::Reload);
    read_ahead(&mut app).await;
    // Row 70's screen and three more.
    assert!(
        app.lists.shown().view().loaded() >= 100,
        "{}",
        app.lists.shown().view().loaded()
    );
    assert_eq!(app.lists.shown().hidden_selected(), 0);
    assert!(app.lost_selected().is_none());
}

#[tokio::test]
async fn selected_rows_a_reload_hasnt_reached_stay_selected_and_hidden() {
    // From the second run on, the first rows come after a thousand others.
    let list = r#"if [ -e "$dir/again" ]; then seq 1001 2000; fi; seq 1000"#;
    let (mut app, temp) = lazy_app(list).await;
    app.lists
        .shown_mut()
        .view_mut()
        .marked
        .insert("no such row".into());
    toggle(&mut app, &["5"]);
    flag(&temp, "again");
    app.dispatch_action(Action::Reload);
    read_ahead(&mut app).await;
    assert!(
        app.lists.shown().view().loaded() < 100,
        "{}",
        app.lists.shown().view().loaded()
    );
    assert!(title_of(&app).ends_with("+ · 2 selected, 2 hidden"));
    assert!(app.lost_selected().is_none());

    // They turn up, or the whole list says they are gone.
    while app.lists.shown().view().listing {
        press(&mut app, KeyCode::Char('G'));
        read_ahead(&mut app).await;
    }
    assert_eq!(title_of(&app), "v · 2000 · 1 selected");
    assert_eq!(app.lost_selected(), Some(1));
}

#[tokio::test]
async fn rows_an_action_removed_leave_the_selection_without_a_word() {
    let (mut app, temp) = lazy_app_with(
        r#"touch "$dir/gone"; awk 'BEGIN { while (1) print ++i }' | grep --line-buffered -vxFf "$dir/gone""#,
        "",
    );
    app.lists.shown_mut().load();
    read_ahead(&mut app).await;
    toggle(&mut app, &["2", "33"]);
    press(&mut app, KeyCode::Char('g'));
    run_named(&mut app, "remove");
    drain_until(&mut app, |app| {
        app.lists.shown().view().index_of("33").is_none()
    })
    .await;
    read_ahead(&mut app).await;
    assert!(app.lists.shown().view().index_of("2").is_none());
    assert_eq!(title_of(&app), "v · 70+");
    assert!(app.lists.shown().view().marked.is_empty() && app.lost_selected().is_none());
    assert_eq!(filters(&temp).len(), 2);
}

#[tokio::test]
async fn details_are_fetched_for_the_rows_on_screen_while_a_list_waits() {
    let details = r#"details = { command = 'echo "{\"seen\":true}"' }"#;
    let (mut app, _temp) = lazy_app_with(ENDLESS, details);
    app.lists.shown_mut().load();
    let seen = |app: &App| {
        let items = app.lists.shown().view().items.iter();
        let seen = items.filter(|item| item.field("seen") == Some(&FieldValue::Value(true.into())));
        seen.map(|item| item.id.parse().unwrap())
            .collect::<Vec<usize>>()
    };
    drain_until(&mut app, |app| {
        seen(app).len() == 10 && !app.lists.shown().view().is_busy()
    })
    .await;
    assert_eq!(seen(&app), (1..=10).collect::<Vec<_>>());

    // As are those that come later.
    app.lists.shown_mut().step(39);
    read_ahead(&mut app).await;
    app.lists.shown_mut().step(5);
    drain_until(&mut app, |app| seen(app).contains(&45)).await;
    assert!(!seen(&app).contains(&46) && app.lists.shown().view().listing);

    // While rows are being waited for, those on screen may yet change.
    press(&mut app, KeyCode::Char('g'));
    app.dispatch_action(Action::Reload);
    app.lists.shown_mut().view_mut().ask_for_details([0]);
    app.drain_status();
    app.schedule_details();
    assert!(app.lists.shown().view().stale.contains("1"));

    // Nor are they all that match.
    filter_by(&mut app, "1");
    app.refresh();
    let notice = &app.notice.as_ref().unwrap().0;
    assert!(notice.starts_with("Refreshing "), "{notice}");
    assert!(!notice.contains("matching"), "{notice}");
}

#[tokio::test]
async fn history_keeps_a_waiting_list_and_goes_on_with_it() {
    let (mut app, temp) = lazy_app(ENDLESS_WITH_CHILD).await;
    app.lists.shown_mut().step(25);
    read_ahead(&mut app).await;
    run_named(&mut app, "away");
    listed(&mut app).await;
    app.go_back();
    assert_eq!((title_of(&app).as_str(), cursor(&app)), ("v · 60+", "26"));
    app.lists.shown_mut().step(30);
    read_ahead(&mut app).await;
    assert_eq!((title_of(&app).as_str(), cursor(&app)), ("v · 90+", "56"));
    assert_eq!(filters(&temp), ["[]"]);

    // Quitting drops the app, wherever the list is.
    let processes = list_processes(&temp);
    run_named(&mut app, "away");
    drop(app);
    let (mut other, _temp) = lazy_app_with("true", "");
    ended(&mut other, processes).await;
}

#[tokio::test]
async fn views_in_the_history_read_on_and_take_in_a_reload() {
    // More than one batch, so it has to be allowed the next.
    let (mut app, _temp) = list_app_with("seq 10000", "", "");
    app.lists.shown_mut().load();
    app.drain_status();
    run_named(&mut app, "away");
    drain_until(&mut app, |app| !app.other_lists[0].view().listing).await;
    app.go_back();
    assert_eq!(title_of(&app), "v · 10000");

    app.dispatch_action(Action::Reload);
    run_named(&mut app, "away");
    assert!(app.other_lists[0].view().is_relisting());
    drain_until(&mut app, |app| !app.other_lists[0].view().is_relisting()).await;
    app.go_back();
    assert_eq!(title_of(&app), "v · 10000");
}

#[tokio::test]
async fn a_stopped_list_in_the_history_stays_stopped_until_reloaded() {
    let (mut app, temp) = list_app_with(HELD, "", "");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    loaded(&mut app, 10).await;
    press(&mut app, KeyCode::Esc);
    run_named(&mut app, "away");
    unflag(&temp, "hold");
    drain_until(&mut app, |_| temp.path().join("printed").exists()).await;
    listed(&mut app).await;
    app.go_back();
    app.drain_status();
    assert!(!app.lists.shown().loading() && app.lists.shown().view().loaded() <= 11);

    app.dispatch_action(Action::Reload);
    listed(&mut app).await;
    assert_eq!(title_of(&app), "v · 1000");
}

#[tokio::test]
async fn widths_are_kept_until_a_row_moves() {
    let sort = "sorts.field = { field = \"name\", order = \"desc\" }";
    let (mut app, _temp) = list_app_with("seq 3", sort, "");
    app.lists.shown_mut().load();
    listed(&mut app).await;
    sort_by(&mut app, "field");
    assert_eq!(app.lists.shown().widest_content(vec![9]), [9]);
    for (name, widest) in [("0", 9), ("4", 1)] {
        let index = app
            .lists
            .shown_mut()
            .view_mut()
            .upsert_item(Item::new(name));
        app.lists.shown_mut().place_rows(&[index]);
        assert_eq!(
            app.lists.shown().widest_content(vec![1]),
            [widest],
            "{name}"
        );
    }
}

#[tokio::test]
async fn a_taller_terminal_reads_on_once_it_is_drawn() {
    let (mut app, _temp) = lazy_app(ENDLESS).await;
    // What woke it for those rows is over, and nothing else is to come.
    app.lists.shown().view().wake.clone().woken().await;
    let mut terminal = Terminal::new(TestBackend::new(60, 52)).unwrap();
    let mut events = no_events();
    while app.lists.shown().view().loaded() == 40 {
        let turn = app.turn(&mut terminal, &mut events);
        let turned = tokio::time::timeout(PROMPTLY, turn).await;
        assert!(turned.expect("drawing wakes it").unwrap());
    }
}

/// An app reading a list that never ends, once updates are streaming in,
/// and a terminal for it.
async fn streaming_app() -> (App, tempfile::TempDir, Terminal<TestBackend>) {
    let (mut app, temp) = list_app_with(ENDLESS, "", "");
    app.lists.shown_mut().load();
    let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
    let mut events = no_events();
    while app.lists.shown().view().loaded() < 10_000 {
        let turn = app.turn(&mut terminal, &mut events);
        let turned = tokio::time::timeout(PROMPTLY, turn).await;
        assert!(turned.expect("more rows come").unwrap());
    }
    (app, temp, terminal)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_is_taken_at_the_next_turn_while_rows_stream_in() {
    let (mut app, _temp, mut terminal) = streaming_app().await;
    let mut events = stream::iter([Ok(Event::Key(KeyEvent::from(KeyCode::Esc)))]);
    assert!(app.lists.shown().loading());
    app.turn(&mut terminal, &mut events).await.unwrap();
    assert!(!app.lists.shown().loading());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_held_down_keeps_no_rows_waiting() {
    let (mut app, _temp, mut terminal) = streaming_app().await;
    // One that does nothing is always ready.
    let mut events = stream::repeat_with(|| Ok(Event::Key(KeyEvent::from(KeyCode::F(9)))));
    let started = Instant::now();
    while app.lists.shown().view().loaded() < 50_000 {
        assert!(
            started.elapsed() < 5 * PROMPTLY,
            "{}",
            app.lists.shown().view().loaded()
        );
        app.turn(&mut terminal, &mut events).await.unwrap();
    }
}

#[tokio::test]
async fn a_lazy_list_that_fails_later_on_keeps_its_rows_and_says_so() {
    let (mut app, _temp) = lazy_app("seq 50; echo broke >&2; exit 1").await;
    assert!(app.errors.is_empty());
    press(&mut app, KeyCode::Char('G'));
    listed(&mut app).await;
    assert_eq!((title_of(&app).as_str(), cursor(&app)), ("v · 50+", "40"));
    assert!(app.errors[0].1.contains("broke"));

    // The same once a reload has put its first rows in place.
    app.dismiss_errors();
    press(&mut app, KeyCode::Char('g'));
    app.dispatch_action(Action::Reload);
    read_ahead(&mut app).await;
    assert_eq!(title_of(&app), "v · 40+");
    press(&mut app, KeyCode::Char('G'));
    listed(&mut app).await;
    assert_eq!(title_of(&app), "v · 50+");
}

#[tokio::test]
async fn a_field_a_new_list_leaves_out_stays_until_it_is_null() {
    let config = Config::with_views(
        "",
        &[(
            "v",
            r#"
[vars]
q = ""

[list]
filter_var = "q"
format = "jsonl"
key_field = "id"
command = '''
case $q in
  null) echo '{"id":"x","hit":null}' ;;
  out) echo '{"id":"x"}' ;;
  *) echo '{"id":"x","hit":"first"}' ;;
esac
'''
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    open(&mut app).await;
    for (filter, hit) in [("out", Some("first")), ("null", None)] {
        filter_by(&mut app, filter);
        listed(&mut app).await;
        assert_eq!(
            app.lists.shown().view().items[0].text("hit"),
            hit,
            "{filter}"
        );
    }
}

#[tokio::test]
async fn what_another_view_sends_leaves_the_rows_on_screen_alone() {
    let source = "[list]\ncommand = \"true\"\n[sorts.used]\nscore = \"true\"\n";
    let config = Config::with_views("", &[("v", source)]).unwrap();
    let mut app = App::new(
        Config::with_views("", &[("v", source)]).unwrap(),
        None,
        None,
    );
    let mut other = View::opened(
        config.active_view(),
        app.lists.shown().view().wake.clone(),
        Vec::new(),
    );
    other.upsert_item(Item::new("old"));
    other.begin_listing();
    let (tx, rx) = updates::channel(&app.lists.shown().view().wake);
    other.list_rx = Some(rx);
    let item = Item::new("new");
    tx.send(StatusUpdate::ListItem { item }).unwrap();
    tx.send(StatusUpdate::ListFinished { error: None }).unwrap();
    other
        .action_tx
        .send(StatusUpdate::Scores {
            sort: 0,
            result: Ok(HashMap::new()),
        })
        .unwrap();
    // A new row, rather than one of a list taking the rows' place.
    let mut filling = View::opened(
        config.active_view(),
        app.lists.shown().view().wake.clone(),
        Vec::new(),
    );
    let (tx, rx) = updates::channel(&app.lists.shown().view().wake);
    filling.list_rx = Some(rx);
    let item = Item::new("first");
    tx.send(StatusUpdate::ListItem { item }).unwrap();
    app.other_lists = vec![list_of(other), list_of(filling)];

    app.redraw = false;
    app.drain_status();

    assert!(app.redraw, "the bars may tell of it");
    assert!(
        app.lists.shown().view().items.is_empty()
            && app.lists.shown().filtered_indices().is_empty()
    );
    assert_eq!(
        app.other_lists[0].view().items[0].id,
        "new",
        "kept all the same"
    );
    assert_eq!(app.other_lists[1].view().items.len(), 1);

    app.redraw = false;
    tx.send(StatusUpdate::ListFinished { error: None }).unwrap();
    app.drain_status();
    assert!(app.redraw, "the bars may tell of it");
}

#[tokio::test]
async fn a_move_since_counts_before_a_new_list_is_judged_long_enough() {
    let config = Config::with_views(
        "",
        &[(
            "v",
            "[vars]\nq = \"\"\n[list]\nfilter_var = \"q\"\ncommand = \"true\"\nlazy = true\n",
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    app.lists.shown().set_rows_on_screen(10);
    for index in 0..100 {
        app.lists
            .shown_mut()
            .view_mut()
            .upsert_item(Item::new(index.to_string()));
    }
    app.lists.shown_mut().recompute_cache();
    app.lists.shown_mut().view_mut().begin_listing();
    let (tx, rx) = updates::channel(&app.lists.shown().view().wake);
    app.lists.shown_mut().view_mut().list_rx = Some(rx);
    app.lists.shown_mut().read_on();
    for index in 0..app.lists.shown().view().wanted {
        let item = Item::new(index.to_string());
        tx.send(StatusUpdate::ListItem { item }).unwrap();
    }

    // Far enough down that what has come is no longer enough.
    app.lists.shown_mut().step(90);
    app.drain_status();

    assert!(
        app.lists.shown().view().is_relisting(),
        "the old rows are still there"
    );
    assert_eq!(app.lists.shown().view().items.len(), 100);
}

#[tokio::test]
async fn moving_down_at_the_filter_prompt_reads_more_of_a_lazy_list() {
    let (mut app, _temp) = lazy_app(ENDLESS).await;
    press(&mut app, KeyCode::Char('='));
    for _ in 0..10 {
        press(&mut app, KeyCode::Down);
    }
    app.schedule_details();
    read_ahead(&mut app).await;
    assert_eq!((cursor(&app), title_of(&app).as_str()), ("11", "v · 50+"));
}
