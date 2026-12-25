use futures_util::stream;
use ratatui::backend::TestBackend;

use super::*;
use crate::updates;

impl App {
    /// Type and apply a filter without the prompt, leaving the rows for
    /// the caller to work out.
    pub(crate) fn set_filter(&mut self, text: &str) {
        self.filter_textarea = filter_input(&self.theme, text.into());
        self.applied_filter = text.into();
    }
}

// ── helpers ──────────────────────────────────────────────────────

fn app_with_repos(names: &[(&str, &str)]) -> App {
    let config = Config::from_str(concat!(
        include_str!("../../config/defaults.toml"),
        include_str!("../../config/views/repos.toml")
    ))
    .unwrap();
    let mut app = App::new(config, None, None);
    for (name, path_str) in names {
        let mut item = Item::new(*path_str);
        item.set_value("name", serde_json::Value::String((*name).into()));
        item.set_value("search_name", serde_json::Value::String((*name).into()));
        item.set_value("path", serde_json::Value::String((*path_str).into()));
        app.view.items.push(item);
    }
    app.recompute_cache();
    app
}

async fn wait_for_lists(app: &mut App) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while app.view.listing || app.other_views.iter().any(|view| view.listing) {
            app.drain_status();
            tokio::task::yield_now().await;
        }
        app.drain_status();
    })
    .await
    .unwrap();
}

/// A view with a sort by a field and one by a command's scores.
fn sorted_app(extra: &str) -> App {
    let config = Config::from_str(&format!(
        r#"
[views.v]
{extra}

[views.v.list]
command = """printf 'beta\\ncharlie\\nalpha\\n'"""

[views.v.sorts.name]
label = "A to Z"
field = "name"

[views.v.sorts.used]
label = "Popular"
score = "printf '1 beta\\n9 alpha\\n'"
order = "desc"

[keybindings]
"s" = "next_sort"
"S" = "select_sort"
"u" = "unsort"
"#
    ))
    .unwrap();
    App::new(config, None, None)
}

fn shown(app: &App) -> Vec<&str> {
    app.filtered_indices()
        .iter()
        .map(|&index| app.view.items[index].id.as_str())
        .collect()
}

#[tokio::test]
async fn sorts_cycle_between_a_field_and_command_scores() {
    let mut app = sorted_app(r#"default_sort = "used""#);
    finish_list(&mut app).await;
    drain_until(&mut app, |app| !app.view.scores.is_empty()).await;

    assert_eq!(app.view.sort_name(), Some("used"));
    assert_eq!(shown(&app), ["alpha", "beta", "charlie"]);
    assert_eq!(app.list_selected(), 2, "the cursor follows the top row");

    app.handle_key(KeyEvent::from(KeyCode::Char('s')));
    assert_eq!(app.view.sort_name(), Some("name"));
    assert_eq!(shown(&app), ["alpha", "beta", "charlie"]);

    app.handle_key(KeyEvent::from(KeyCode::Char('s')));
    assert_eq!(app.view.sort_name(), Some("used"));
}

fn press_s(app: &mut App) {
    app.handle_key(KeyEvent::from(KeyCode::Char('s')));
}

#[tokio::test]
async fn s_from_unsorted_goes_to_the_first_sort_and_cycles() {
    let mut app = sorted_app("");
    finish_list(&mut app).await;
    assert_eq!(app.view.sort_name(), None);
    assert_eq!(shown(&app), ["beta", "charlie", "alpha"]);

    press_s(&mut app);
    assert_eq!(app.view.sort_name(), Some("name"));
    assert_eq!(shown(&app), ["alpha", "beta", "charlie"]);

    press_s(&mut app);
    assert_eq!(app.view.sort_name(), Some("used"));

    press_s(&mut app);
    assert_eq!(app.view.sort_name(), Some("name"), "cycles around");
}

#[tokio::test]
async fn a_score_command_waits_until_its_sort_is_chosen() {
    let mut app = sorted_app("");
    finish_list(&mut app).await;
    assert_eq!(app.view.scoring_name(), None);
    assert!(app.view.scores.is_empty());

    press_s(&mut app);
    assert_eq!(app.view.sort_name(), Some("name"));
    assert_eq!(app.view.scoring_name(), None);

    press_s(&mut app);
    assert_eq!(app.view.scoring_name(), Some("used"));
    drain_until(&mut app, |app| app.view.scoring.is_none()).await;
    assert_eq!(shown(&app), ["alpha", "beta", "charlie"]);

    press_s(&mut app);
    press_s(&mut app);
    assert_eq!(app.view.scoring_name(), None, "the scores are current");
}

#[tokio::test]
async fn leaving_a_sort_cancels_its_command() {
    let mut app = sorted_app("");
    finish_list(&mut app).await;

    press_s(&mut app);
    assert_eq!(app.view.sort_name(), Some("name"));
    assert_eq!(app.view.scoring_name(), None);
    press_s(&mut app);
    assert_eq!(app.view.scoring_name(), Some("used"));
    press_s(&mut app);

    assert_eq!(app.view.sort_name(), Some("name"));
    assert_eq!(app.view.scoring_name(), None);
}

#[tokio::test]
async fn a_reload_expires_scores_without_running_unused_commands() {
    let mut app = sorted_app(r#"default_sort = "used""#);
    finish_list(&mut app).await;
    drain_until(&mut app, |app| app.view.scoring.is_none()).await;

    app.load_view();
    assert_eq!(app.view.scoring_name(), Some("used"));
    finish_list(&mut app).await;
    drain_until(&mut app, |app| app.view.scoring.is_none()).await;

    press_s(&mut app);
    app.load_view();
    finish_list(&mut app).await;
    assert_eq!(app.view.scoring_name(), None);

    press_s(&mut app);
    assert_eq!(app.view.scoring_name(), Some("used"));
}

#[tokio::test]
async fn leaving_with_queued_actions_takes_a_second_press() {
    let toml = r#"
[views.v]
default_action = "open"

[views.v.list]
command = "seq 1 8"

[views.v.actions]
slow = { run = "sleep 30", mode = "background", run_on = "matching" }
open = { run = "true", mode = "handoff" }

[views.v.keybindings]
"F" = "slow"

[keybindings]
"q" = "quit"
"<Enter>" = "default_action"
"#;

    let temp = tempfile::tempdir().unwrap();
    for leave in [KeyCode::Char('q'), KeyCode::Enter] {
        let mut app = App::new(
            Config::from_str(toml).unwrap(),
            Some(temp.path().join("handoff")),
            None,
        );
        finish_list(&mut app).await;
        app.handle_key(KeyEvent::from(KeyCode::Char('F')));

        app.handle_key(KeyEvent::from(leave));
        assert!(app.running);
        let footer = app.footer_text().unwrap();
        assert!(footer.starts_with("8 queued actions"), "got: {footer}");

        app.handle_key(KeyEvent::from(leave));
        assert!(!app.running);
    }
}

#[test]
fn long_error_with_multibyte_characters_truncates_without_panicking() {
    let config = Config::from_str("[views.v.list]\ncommand = \"true\"\n").unwrap();
    let mut app = App::new(config, None, None);
    app.push_error("v".into(), format!("{}é{}", "a".repeat(38), "b".repeat(10)));

    let footer = app.footer_text().unwrap();

    assert!(footer.contains('…'), "got: {footer}");
    assert!(footer.contains(&"a".repeat(38)), "got: {footer}");
    assert!(!footer.contains('b'), "got: {footer}");
}

#[tokio::test]
async fn a_view_without_a_default_sort_starts_unsorted() {
    let mut app = sorted_app("");
    finish_list(&mut app).await;

    assert_eq!(app.view.sort_name(), None);
    assert_eq!(shown(&app), ["beta", "charlie", "alpha"]);
    assert_eq!(ui::bar::sort_title(&app), None);
    assert_eq!(app.view.scoring_name(), None);
    assert!(app.view.scores.is_empty());
}

#[tokio::test]
async fn a_view_with_a_default_sort_starts_on_it() {
    let mut app = sorted_app(r#"default_sort = "used""#);
    finish_list(&mut app).await;

    assert_eq!(app.view.sort_name(), Some("used"));
    assert_eq!(ui::bar::sort_title(&app).as_deref(), Some("sort: Popular"));
}

#[tokio::test]
async fn the_sort_picker_lists_labels_marks_the_current_sort_and_filters_by_label_and_name() {
    let mut app = sorted_app(r#"default_sort = "used""#);
    finish_list(&mut app).await;
    drain_until(&mut app, |app| app.view.scoring.is_none()).await;

    press(&mut app, KeyCode::Char('S'));
    let menu = app.menu.as_ref().expect("the sort picker opened");
    assert_eq!(menu.heading, "Sorts");
    assert_eq!(
        offered(&app),
        [
            ("A to Z".to_string(), String::new()),
            ("Popular".to_string(), "(current)".to_string()),
        ]
    );
    assert_eq!(menu.selected, 1, "it starts on the sort in effect");

    press(&mut app, KeyCode::Char('z'));
    assert_eq!(menu_labels(&app), ["A to Z"], "filters by label");
    press(&mut app, KeyCode::Backspace);
    for c in "used".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    assert_eq!(menu_labels(&app), ["Popular"], "filters by sort name");
    press(&mut app, KeyCode::Enter);
    assert!(app.menu.is_none());
    assert_eq!(app.view.sort_name(), Some("used"));

    press(&mut app, KeyCode::Char('S'));
    for c in "name".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    assert_eq!(menu_labels(&app), ["A to Z"], "filters by stable sort name");
    press(&mut app, KeyCode::Enter);
    assert!(app.menu.is_none());
    assert_eq!(app.view.sort_name(), Some("name"));
    assert_eq!(shown(&app), ["alpha", "beta", "charlie"]);
}

fn menu_labels(app: &App) -> Vec<String> {
    app.menu
        .as_ref()
        .expect("the menu is open")
        .visible()
        .into_iter()
        .map(|entry| entry.label.clone())
        .collect()
}

#[tokio::test]
async fn the_sort_picker_has_no_current_marker_when_unsorted_and_applies_the_choice() {
    let mut app = sorted_app("");
    finish_list(&mut app).await;

    press(&mut app, KeyCode::Char('S'));
    let menu = app.menu.as_ref().expect("the sort picker opened");
    assert_eq!(menu.heading, "Sorts");
    assert_eq!(
        offered(&app),
        [
            ("A to Z".to_string(), String::new()),
            ("Popular".to_string(), String::new()),
        ]
    );
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert!(app.menu.is_none());
    assert_eq!(app.view.sort_name(), Some("used"));
}

#[tokio::test]
async fn choosing_the_sort_in_effect_does_not_rerun_its_score_command() {
    let temp = tempfile::tempdir().unwrap();
    let runs = temp.path().join("runs");
    let config = Config::from_str(&format!(
        r#"
[views.v]
default_sort = "used"

[views.v.list]
command = "printf 'beta\\nalpha\\n'"

[views.v.sorts.name]
field = "name"

[views.v.sorts.used]
score = "echo run >> {}; printf '1 beta\\n9 alpha\\n'"
order = "desc"

[keybindings]
"S" = "select_sort"
"#,
        shell_quote(&runs.display().to_string())
    ))
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    drain_until(&mut app, |app| {
        app.view.scoring.is_none() && !app.view.scores.is_empty()
    })
    .await;
    assert_eq!(std::fs::read_to_string(&runs).unwrap().lines().count(), 1);

    press(&mut app, KeyCode::Char('S'));
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.selected, 1, "the current sort is selected");
    press(&mut app, KeyCode::Enter);
    assert!(app.menu.is_none());
    assert_eq!(app.view.sort_name(), Some("used"));
    tokio::time::sleep(Duration::from_millis(100)).await;
    app.drain_status();
    assert_eq!(
        std::fs::read_to_string(&runs).unwrap().lines().count(),
        1,
        "selecting the current sort didn't run its score command again"
    );
}

#[tokio::test]
async fn unsort_clears_the_sort_cancels_scores_and_restores_the_listed_order() {
    let config = Config::from_str(
        r#"
[views.v]
default_sort = "name"

[views.v.list]
command = """printf 'beta\\ncharlie\\nalpha\\n'"""

[views.v.sorts.name]
field = "name"

[views.v.sorts.used]
score = "sleep 30; printf '1 beta\\n9 alpha\\n'"
order = "desc"

[keybindings]
"s" = "next_sort"
"S" = "select_sort"
"u" = "unsort"
"j" = "navigate_down"
"#,
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    assert_eq!(app.view.sort_name(), Some("name"));
    assert_eq!(shown(&app), ["alpha", "beta", "charlie"]);

    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('j'));
    assert_eq!(current(&app), "charlie");
    assert_eq!(app.list_selected(), 1, "the cursor is on a non-top row");

    press(&mut app, KeyCode::Char('u'));
    assert_eq!(app.view.sort_name(), None);
    assert_eq!(ui::bar::sort_title(&app), None);
    assert_eq!(shown(&app), ["beta", "charlie", "alpha"]);
    assert_eq!(current(&app), "charlie", "the current item stays current");
    assert_eq!(app.list_selected(), 1);
    assert_eq!(app.view.scoring_name(), None);
    assert!(!app.footer_text().unwrap_or_default().contains("Sorting"));

    press_s(&mut app);
    assert_eq!(app.view.sort_name(), Some("name"));
    press_s(&mut app);
    assert_eq!(app.view.scoring_name(), Some("used"));
    press(&mut app, KeyCode::Char('u'));
    assert_eq!(app.view.sort_name(), None);
    assert_eq!(app.view.scoring_name(), None, "the score command stops");
    assert_eq!(ui::bar::sort_title(&app), None);
    assert_eq!(shown(&app), ["beta", "charlie", "alpha"]);
    app.drain_status();
    assert!(app.errors.is_empty());

    press_s(&mut app);
    assert_eq!(app.view.sort_name(), Some("name"), "the view stays usable");
}

#[tokio::test]
async fn blank_sort_labels_fall_back_to_the_stable_name() {
    let config = Config::from_str(
        r#"
[views.v]
default_sort = "spaces"

[views.v.list]
command = """printf 'alpha\\n'"""

[views.v.sorts.empty]
field = "name"
label = ""

[views.v.sorts.spaces]
field = "name"
label = "   "

[views.v.sorts.named]
field = "name"
label = "A to Z"

[keybindings]
"S" = "select_sort"
"#,
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    assert_eq!(ui::bar::sort_title(&app).as_deref(), Some("sort: spaces"));

    press(&mut app, KeyCode::Char('S'));
    assert_eq!(
        offered(&app),
        [
            ("empty".to_string(), String::new()),
            ("spaces".to_string(), "(current)".to_string()),
            ("A to Z".to_string(), String::new()),
        ]
    );
}

#[tokio::test]
async fn the_sort_picker_chooses_by_stable_name_when_labels_are_the_same() {
    let config = Config::from_str(
        r#"
[views.v]
default_sort = "first"

[views.v.list]
command = """printf 'beta\\nalpha\\n'"""

[views.v.sorts.first]
label = "Same"
field = "name"
order = "asc"

[views.v.sorts.second]
label = "Same"
field = "name"
order = "desc"

[keybindings]
"S" = "select_sort"
"#,
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    assert_eq!(shown(&app), ["alpha", "beta"]);

    press(&mut app, KeyCode::Char('S'));
    assert_eq!(menu_labels(&app), ["Same", "Same"]);
    for c in "second".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    assert_eq!(menu_labels(&app), ["Same"]);
    press(&mut app, KeyCode::Enter);
    assert!(app.menu.is_none());
    assert_eq!(app.view.sort_name(), Some("second"));
    assert_eq!(shown(&app), ["beta", "alpha"]);
}

#[tokio::test]
async fn s_and_capital_s_with_no_sorts_say_so_and_do_nothing() {
    let config = Config::from_str(
        r#"
[views.v.list]
command = """printf 'beta\\ncharlie\\nalpha\\n'"""

[keybindings]
"s" = "next_sort"
"S" = "select_sort"
"#,
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    let before: Vec<String> = shown(&app).into_iter().map(str::to_string).collect();
    let selected = app.list_selected();

    for key in ['s', 'S'] {
        app.notice = None;
        press(&mut app, KeyCode::Char(key));
        assert_eq!(app.view.sort_name(), None);
        assert!(app.menu.is_none());
        let after: Vec<String> = shown(&app).into_iter().map(str::to_string).collect();
        assert_eq!(after, before);
        assert_eq!(app.list_selected(), selected);
        assert!(app.errors.is_empty(), "it's a notice, not an error");
        assert_eq!(app.footer_text().as_deref(), Some("This view has no sorts"));
    }
}

#[tokio::test]
async fn a_failing_score_command_is_reported_and_keeps_the_listed_order() {
    let config = Config::from_str(
        r#"
[views.v]
default_sort = "used"

[views.v.list]
command = """printf 'beta\\nalpha\\n'"""

[views.v.sorts.used]
score = "echo broken >&2; exit 3"
"#,
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    drain_until(&mut app, |app| !app.errors.is_empty()).await;

    assert_eq!(shown(&app), ["beta", "alpha"]);
    assert!(app.errors[0].1.starts_with("sort `used`:"));
    assert!(app.errors[0].1.ends_with("broken"));
}

/// A view listing the lines of a file, so a test can change what's there.
fn file_app(lines: &str) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let list = temp.path().join("list");
    std::fs::write(&list, lines).unwrap();
    let config = Config::from_str(&format!(
        r#"
[views.v.list]
command = """cat '{}'"""

[views.v.details]
command = """printf '{{"seen":"%s"}}' {{{{id}}}}"""

[views.v.actions]
fail = {{ run = "sleep 0.2; echo broke >&2; exit 1", mode = "background" }}

[views.v.keybindings]
"x" = "fail"
"#,
        list.display()
    ))
    .unwrap();
    (App::new(config, None, None), temp)
}

async fn reload_with(app: &mut App, temp: &tempfile::TempDir, lines: &str) {
    std::fs::write(temp.path().join("list"), lines).unwrap();
    finish_list(app).await;
}

fn current(app: &App) -> &str {
    &app.view.items[app.list_selected()].id
}

#[tokio::test]
async fn a_reload_keeps_the_rows_and_cursor_until_the_new_list_is_in() {
    let (mut app, temp) = file_app("b\nc\nd\n");
    finish_list(&mut app).await;
    app.schedule_details();
    finish_operations(&mut app).await;
    app.move_selection(1);

    std::fs::write(temp.path().join("list"), "a\nc\n").unwrap();
    app.load_view();

    assert_eq!(shown(&app), ["b", "c", "d"]);
    assert_eq!(current(&app), "c");

    drain_until(&mut app, |app| !app.view.listing).await;

    assert_eq!(shown(&app), ["a", "c"]);
    assert_eq!(current(&app), "c");
    let kept = app.view.items[app.list_selected()].text("seen");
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

#[tokio::test]
async fn a_running_action_reports_after_a_reload() {
    let (mut app, temp) = file_app("a\nb\n");
    finish_list(&mut app).await;
    app.move_selection(1);
    app.handle_key(KeyEvent::from(KeyCode::Char('x')));

    reload_with(&mut app, &temp, "a\n").await;
    assert!(app.view.is_busy(), "the action carries on");

    drain_until(&mut app, |app| !app.view.is_busy()).await;
    assert_eq!(app.errors[0], ("b".to_string(), "broke".to_string()));
}

#[tokio::test]
async fn the_menu_does_nothing_if_its_item_is_gone() {
    let (mut app, temp) = file_app("a\nb\n");
    finish_list(&mut app).await;
    app.move_selection(1);
    app.open_action_menu();

    reload_with(&mut app, &temp, "a\n").await;
    app.handle_key(KeyEvent::from(KeyCode::Enter));

    assert!(app.menu.is_none());
    assert!(!app.view.is_busy(), "nothing ran against another item");
}

/// A view of the lines in a file whose details command logs each item it
/// runs for.
fn logging_app(load: &str, lines: &str) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("list"), lines).unwrap();
    let dir = temp.path().display();
    let config = Config::from_str(&format!(
        r#"
[views.v.list]
command = """cat '{dir}/list'"""

[views.v.details]
command = """echo {{{{id}}}} >> '{dir}/log'; echo '{{"seen":"yes"}}'"""
{load}

[keybindings]
"r" = "refresh_current"
"R" = "refresh"
"G" = "jump_bottom"
"#
    ))
    .unwrap();
    (App::new(config, None, None), temp)
}

/// List the view, show `rows` rows of it, and run whatever that asks for.
async fn show(app: &mut App, rows: usize) {
    finish_list(app).await;
    app.rows_on_screen.set(rows);
    finish_operations(app).await;
}

/// The items fetched since the last call, in name order.
fn fetched(temp: &tempfile::TempDir) -> Vec<String> {
    let log = temp.path().join("log");
    let mut ids: Vec<String> = std::fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    let _ = std::fs::remove_file(log);
    ids.sort();
    ids
}

#[tokio::test]
async fn only_rows_on_screen_are_fetched_by_default() {
    let (mut app, temp) = logging_app("", "a\nb\nc\nd\ne\n");

    show(&mut app, 2).await;
    assert_eq!(fetched(&temp), ["a", "b"]);

    app.handle_key(KeyEvent::from(KeyCode::Char('G')));
    finish_operations(&mut app).await;
    assert_eq!(fetched(&temp), ["d", "e"]);

    // Already fetched, so going back runs nothing.
    app.jump_top();
    finish_operations(&mut app).await;
    assert!(fetched(&temp).is_empty());
}

#[tokio::test]
async fn loading_all_fetches_rows_that_are_not_shown() {
    let (mut app, temp) = logging_app("load = \"all\"", "a\nb\nc\n");

    show(&mut app, 1).await;

    assert_eq!(fetched(&temp), ["a", "b", "c"]);
}

#[tokio::test]
async fn loading_current_waits_for_the_cursor_to_rest() {
    let (mut app, temp) = logging_app("load = \"current\"", "a\nb\n");
    finish_list(&mut app).await;

    app.schedule_details();
    assert!(!app.view.is_busy(), "the cursor has only just arrived");

    tokio::time::sleep(CURSOR_REST).await;
    finish_operations(&mut app).await;
    assert_eq!(fetched(&temp), ["a"]);
    assert_eq!(app.view.items[1].field("seen"), None);

    // Refreshing asks now, so it doesn't wait.
    app.move_selection(1);
    app.schedule_details();
    app.handle_key(KeyEvent::from(KeyCode::Char('r')));
    app.schedule_details();
    assert!(app.view.is_busy());
    finish_operations(&mut app).await;
    assert_eq!(fetched(&temp), ["b"]);
}

#[tokio::test]
async fn a_reload_in_a_current_view_leaves_other_rows_marked_old() {
    let (mut app, temp) = logging_app("load = \"current\"", "a\nb\n");
    finish_list(&mut app).await;
    for _ in 0..2 {
        tokio::time::sleep(CURSOR_REST).await;
        app.schedule_details();
        tokio::time::sleep(CURSOR_REST).await;
        finish_operations(&mut app).await;
        app.move_selection(1);
    }
    assert_eq!(fetched(&temp), ["a", "b"]);

    app.dispatch_action(Action::Reload);
    drain_until(&mut app, |app| !app.view.listing).await;
    tokio::time::sleep(CURSOR_REST).await;
    finish_operations(&mut app).await;

    assert_eq!(fetched(&temp), ["b"], "only the row under the cursor");
    assert!(app.view.shows_old_details("a"));
    assert!(!app.view.shows_old_details("b"));
    assert_eq!(app.view.items[0].text("seen"), Some("yes"));
}

#[tokio::test]
async fn refresh_without_a_filter_refreshes_all_details_without_listing_again() {
    let (mut app, temp) = logging_app("", "apple\nbanana\n");
    show(&mut app, 10).await;
    fetched(&temp);
    std::fs::write(temp.path().join("list"), "apple\nbanana\napricot\n").unwrap();

    app.handle_key(KeyEvent::from(KeyCode::Char('R')));
    finish_operations(&mut app).await;

    assert!(!app.view.listing, "the list command did not run again");
    assert_eq!(fetched(&temp), ["apple", "banana"]);
    assert_eq!(app.view.items.len(), 2, "not listed again");
    assert!(app.notice.is_none(), "no reload notice");
    assert!(app.errors.is_empty());
}

#[tokio::test]
async fn refresh_with_a_filter_refreshes_only_matching_details_without_listing_again() {
    let (mut app, temp) = logging_app("", "apple\nbanana\n");
    show(&mut app, 10).await;
    fetched(&temp);
    std::fs::write(temp.path().join("list"), "apple\nbanana\napricot\n").unwrap();

    app.set_filter("ap");
    app.apply_filter();
    app.handle_key(KeyEvent::from(KeyCode::Char('R')));
    finish_operations(&mut app).await;

    assert!(!app.view.listing, "the list command did not run again");
    assert_eq!(fetched(&temp), ["apple"]);
    assert_eq!(app.view.items.len(), 2, "not listed again");
    assert_eq!(
        app.footer_text().unwrap().split(" │ ").next(),
        Some("Refreshing 1 matching, list not reloaded")
    );
    assert!(app.errors.is_empty());
}

#[tokio::test]
async fn refresh_without_a_filter_still_follows_the_load_policy() {
    let (mut app, temp) = logging_app("load = \"current\"", "a\nb\n");
    finish_list(&mut app).await;
    app.schedule_details();
    tokio::time::sleep(CURSOR_REST).await;
    finish_operations(&mut app).await;
    assert_eq!(fetched(&temp), ["a"]);

    app.handle_key(KeyEvent::from(KeyCode::Char('R')));
    finish_operations(&mut app).await;

    assert_eq!(fetched(&temp), ["a"], "only the current row loads");
    assert!(
        app.view.stale.contains("b"),
        "the other row waits for the cursor"
    );
}

#[tokio::test]
async fn refresh_without_a_filter_on_a_visible_view_fetches_only_on_screen_rows() {
    let (mut app, temp) = logging_app("load = \"visible\"", "a\nb\nc\n");
    show(&mut app, 1).await;
    assert_eq!(fetched(&temp), ["a"]);

    app.handle_key(KeyEvent::from(KeyCode::Char('R')));
    finish_operations(&mut app).await;

    assert_eq!(fetched(&temp), ["a"], "only the on-screen row is fetched");
    assert!(app.view.stale.contains("b"));
    assert!(app.view.stale.contains("c"));
    assert_eq!(app.view.items[1].field("seen"), None);
    assert_eq!(app.view.items[2].field("seen"), None);
}

#[tokio::test]
async fn details_run_only_a_few_at_a_time() {
    let lines: String = (0..20).map(|n| format!("{n}\n")).collect();
    let (mut app, temp) = logging_app("", &lines);
    finish_list(&mut app).await;

    app.schedule_details();
    assert_eq!(app.view.details_running.len(), workers::DETAILS_CONCURRENCY);

    finish_operations(&mut app).await;
    assert_eq!(fetched(&temp).len(), 20);
}

#[test]
fn refresh_keys_stay_refresh_without_details() {
    let config = Config::from_str(
        r#"
[views.v.list]
command = "true"

[views.v.keybindings]
"x" = "refresh_current"
"y" = "refresh"

[keybindings]
"r" = "refresh_current"
"R" = "refresh"
"#,
    )
    .unwrap();
    let app = App::new(config, None, None);
    let key = |c| app.keymap.get(&Key::from(KeyCode::Char(c)));

    assert_eq!(key('r'), Some(&Action::RefreshCurrent));
    assert_eq!(key('R'), Some(&Action::Refresh));
    assert_eq!(key('x'), Some(&Action::RefreshCurrent));
    assert_eq!(key('y'), Some(&Action::Refresh));
    assert!(
        !app.keymap
            .values()
            .any(|action| matches!(action, Action::Reload)),
        "nothing was rewritten to Reload"
    );
}

#[tokio::test]
async fn refresh_keys_do_nothing_on_a_view_without_details() {
    let temp = tempfile::tempdir().unwrap();
    let list = temp.path().join("list");
    std::fs::write(&list, "one\n").unwrap();
    let config = Config::from_str(&format!(
        r#"
[views.v.list]
command = "cat '{}'"

[keybindings]
"r" = "refresh_current"
"R" = "refresh"
"G" = "jump_bottom"
"#,
        list.display()
    ))
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    assert_eq!(shown(&app), ["one"]);

    std::fs::write(&list, "two\n").unwrap();
    for key in ['r', 'R'] {
        app.handle_key(KeyEvent::from(KeyCode::Char(key)));
        assert!(
            !app.view.listing,
            "{key}: the list command did not run again"
        );
        assert_eq!(shown(&app), ["one"], "{key}");
        assert!(app.view.stale.is_empty(), "{key}");
        assert!(app.errors.is_empty(), "{key}");
    }
    app.drain_status();
    assert_eq!(shown(&app), ["one"], "neither key reloaded the list");
}

#[test]
fn selection_stays_on_top_while_items_stream_in_until_moved() {
    let mut app = app_with_repos(&[]);
    // The built-in view starts on frecency; score them in reverse path order.
    app.view.scores.insert(
        1,
        HashMap::from([("/c".into(), 1.0), ("/b".into(), 2.0), ("/a".into(), 0.5)]),
    );
    let (tx, rx) = updates::channel(&app.view.wake);
    app.view.list_rx = Some(rx);
    let arrive = |app: &mut App, path: &str| {
        let mut item = Item::new(path);
        item.set_value("path", serde_json::Value::String(path.into()));
        tx.send(StatusUpdate::ListItem { item }).unwrap();
        app.drain_status();
    };
    let selected = |app: &App| app.view.items[app.list_selected()].id.clone();

    arrive(&mut app, "/c");
    arrive(&mut app, "/b");
    assert_eq!(selected(&app), "/b");

    app.move_selection(1);
    arrive(&mut app, "/a");
    assert_eq!(selected(&app), "/c");
}

fn details_app(list: &str, details: &str, filter: Option<&str>) -> (App, tempfile::TempDir) {
    details_app_with(list, details, filter, "")
}

fn details_app_with(
    list: &str,
    details: &str,
    filter: Option<&str>,
    extra: &str,
) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let config = Config::from_str(&format!(
        r#"
[views.listed]
default_action = "enter"

[views.listed.list]
command = '''{list}'''

[views.listed.details]
command = '''{details}'''

[views.listed.table]
show_header = false

[[views.listed.table.columns]]
elements = [{{ selector = "name" }}, {{ selector = "branch" }}]
width = "fill"

[views.listed.actions]
enter = {{ run = 'z "$ITEM"', mode = "handoff" }}

[keybindings]
"<Enter>" = "default_action"
{extra}
"#
    ))
    .unwrap();
    let handoff = temp.path().join("handoff");
    let app = App::new(config, Some(handoff), filter.map(str::to_string));
    (app, temp)
}

async fn finish_list(app: &mut App) {
    // Tests don't draw, so say the screen is tall enough for every row.
    app.rows_on_screen.set(100);
    app.load_view();
    while app.view.listing {
        tokio::time::sleep(Duration::from_millis(5)).await;
        app.drain_status();
    }
}

async fn finish_operations(app: &mut App) {
    loop {
        app.drain_status();
        app.schedule_details();
        if !app.view.is_busy() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn details_fill_in_each_listed_item() {
    let (mut app, _temp) = details_app(
        "printf 'alpha\\nbeta\\n'",
        "printf '{\"branch\":\"on-%s\"}' {{id}}",
        None,
    );
    finish_list(&mut app).await;

    app.schedule_details();
    assert_eq!(app.view.items[0].field("branch"), None);
    finish_operations(&mut app).await;

    let branches: Vec<_> = app.view.items.iter().map(|i| i.text("branch")).collect();
    assert_eq!(branches, [Some("on-alpha"), Some("on-beta")]);
}

#[tokio::test]
async fn failed_details_report_the_item_and_leave_its_fields_alone() {
    let (mut app, _temp) = details_app("echo alpha", "echo broken >&2; exit 3", None);
    finish_list(&mut app).await;

    app.schedule_details();
    finish_operations(&mut app).await;

    assert_eq!(app.view.items[0].field("branch"), None);
    let (name, message) = app.errors.back().unwrap();
    assert_eq!(name, "alpha");
    assert!(message.contains("broken"), "got: {message}");
}

#[tokio::test]
async fn details_output_over_the_limit_is_reported_without_parsing() {
    let details = format!("yes x | head -c {}", crate::process::DETAILS_LIMIT + 1);
    let (mut app, _temp) = details_app("echo alpha", &details, None);
    finish_list(&mut app).await;

    app.schedule_details();
    finish_operations(&mut app).await;

    assert_eq!(app.view.items[0].field("branch"), None);
    let (_, message) = app.errors.back().unwrap();
    assert!(message.contains("details output exceeds"), "got: {message}");
}

/// Drain updates until `done`, giving up after a few seconds.
async fn drain_until(app: &mut App, done: impl Fn(&App) -> bool) {
    for _ in 0..600 {
        app.drain_status();
        app.schedule_details();
        if done(app) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("timed out waiting for updates");
}

fn says_done(app: &App) -> bool {
    app.activity().as_deref() == Some("✓ Done")
}

#[tokio::test]
async fn done_is_said_only_when_every_command_of_a_run_succeeded() {
    // Whichever finishes last.
    for slow in ["alpha", "beta"] {
        let marks = tempfile::tempdir().unwrap();
        let fixed = marks.path().join("fixed");
        let run = format!(
            "[ {{{{id}}}} != {slow} ] || sleep 0.2; [ {{{{id}}}} != beta ] || [ -e {} ]",
            fixed.display()
        );
        let (mut app, _temp) = details_app_with(
            "printf 'alpha\\nbeta\\ngamma\\n'",
            "echo '{}'",
            None,
            &format!(
                "[views.listed.keybindings]\n\"m\" = \"mark\"\n\n[views.listed.actions.mark]\nrun = '{run}'\nmode = \"background\"\nrun_on = \"matching\"\nrefresh = false"
            ),
        );
        finish_list(&mut app).await;
        finish_operations(&mut app).await;
        assert!(says_done(&app), "the details all loaded");

        app.handle_key(KeyEvent::from(KeyCode::Char('m')));
        finish_operations(&mut app).await;
        assert_eq!(app.errors.len(), 1);
        assert!(!says_done(&app), "{slow} finished last");

        // The next run says it, with the old error still in the log.
        std::fs::write(&fixed, "").unwrap();
        app.handle_key(KeyEvent::from(KeyCode::Char('m')));
        finish_operations(&mut app).await;
        assert_eq!(app.errors.len(), 1);
        assert!(says_done(&app));
    }
}

#[tokio::test]
async fn a_failed_details_command_leaves_done_unsaid() {
    // One that fails as it runs, and one that can't be built.
    for details in ["[ {{id}} != beta ] && echo '{}'", "echo {{branch}}"] {
        let (mut app, _temp) = details_app("printf 'alpha\\nbeta\\n'", details, None);
        finish_list(&mut app).await;
        app.view.items[0].set_value("branch", "{}".into());
        app.schedule_details();
        finish_operations(&mut app).await;
        app.schedule_details();

        assert_eq!(app.errors.len(), 1, "{details}: {:?}", app.errors);
        assert!(!says_done(&app), "{details}");
    }
}

#[tokio::test]
async fn a_failure_still_counts_once_its_action_has_reloaded_the_list() {
    let (mut app, _temp) = details_app_with(
        "echo alpha",
        "echo '{}'",
        None,
        "[views.listed.keybindings]\n\"m\" = \"mark\"\n\n[views.listed.actions.mark]\nrun = 'false'\nmode = \"background\"\nrefresh = \"list\"",
    );
    finish_list(&mut app).await;
    finish_operations(&mut app).await;

    app.handle_key(KeyEvent::from(KeyCode::Char('m')));
    drain_until(&mut app, |app| {
        !app.errors.is_empty() && !app.view.listing && !app.view.is_busy()
    })
    .await;
    app.schedule_details();
    assert!(!says_done(&app));
}

#[tokio::test]
async fn background_action_on_all_items_refreshes_their_details() {
    let marks = tempfile::tempdir().unwrap();
    let dir = marks.path().display();
    let (mut app, _temp) = details_app_with(
        "printf 'alpha\\nbeta\\n'",
        &format!(
            "if [ -e {dir}/{{{{id}}}} ]; then echo '{{\"branch\":\"marked\"}}'; else echo '{{\"branch\":\"new\"}}'; fi"
        ),
        None,
        &format!(
            "[views.listed.keybindings]\n\"m\" = \"mark\"\n\n[views.listed.actions.mark]\nrun = 'touch {dir}/{{{{id}}}}'\nmode = \"background\"\nrun_on = \"matching\"\nrefresh = \"details\""
        ),
    );
    finish_list(&mut app).await;
    app.schedule_details();
    finish_operations(&mut app).await;
    assert_eq!(app.view.items[1].text("branch"), Some("new"));

    app.handle_key(KeyEvent::from(KeyCode::Char('m')));

    drain_until(&mut app, |app| {
        app.view
            .items
            .iter()
            .all(|item| item.text("branch") == Some("marked"))
    })
    .await;
    assert!(app.errors.is_empty());
}

#[tokio::test]
async fn failed_background_action_reports_the_item() {
    let (mut app, _temp) = details_app_with(
        "echo alpha",
        "true",
        None,
        "[views.listed.keybindings]\n\"m\" = \"fail\"\n\n[views.listed.actions.fail]\nrun = 'echo nope >&2; exit 1'\nmode = \"background\"",
    );
    finish_list(&mut app).await;

    app.handle_key(KeyEvent::from(KeyCode::Char('m')));

    drain_until(&mut app, |app| !app.errors.is_empty()).await;
    assert_eq!(app.errors[0], ("alpha".to_string(), "nope".to_string()));
}

#[tokio::test]
async fn a_failed_background_action_says_how_to_see_the_log() {
    let (mut app, _temp) = details_app_with(
        "echo alpha",
        "true",
        None,
        "\"e\" = \"show_errors\"\n\n[views.listed.keybindings]\n\"m\" = \"fail\"\n\n[views.listed.actions.fail]\nrun = 'echo nope >&2; exit 1'\nmode = \"background\"",
    );
    finish_list(&mut app).await;

    app.handle_key(KeyEvent::from(KeyCode::Char('m')));
    drain_until(&mut app, |app| !app.errors.is_empty()).await;

    // The log stays closed, so the status bar has to say how to open it.
    assert!(app.error_log.is_none());
    let footer = app.footer_text().unwrap();
    assert!(footer.ends_with("(1 total) · e to show"), "got: {footer}");
}

#[test]
fn c_clears_the_error_log_and_closes_the_popup() {
    let config =
        Config::from_str("[views.v.list]\ncommand = \"true\"\n[keybindings]\n\"c\" = \"quit\"\n")
            .unwrap();
    let mut app = App::new(config, None, None);
    app.push_error("v".into(), "first".into());
    app.push_error("v".into(), "second".into());
    app.open_errors();

    app.handle_key(KeyEvent::from(KeyCode::Char('c')));

    assert!(app.error_log.is_none());
    assert!(app.errors.is_empty());
    assert!(app.running, "the popup's c replaced its normal binding");
    assert!(
        !app.footer_text().unwrap_or_default().contains('⚠'),
        "the status bar still reports errors"
    );
}

#[tokio::test]
async fn asking_for_an_empty_error_log_says_there_are_none() {
    let mut app = help_app().await;
    app.keymap
        .insert(keymap::parse_key("e").unwrap(), Action::ShowErrors);
    let cursor = app.selected;
    for from_help in [false, true] {
        for close in [KeyCode::Char('q'), KeyCode::Char('e'), KeyCode::Esc] {
            if from_help {
                press(&mut app, KeyCode::Char('?'));
            }
            press(&mut app, KeyCode::Char('e'));
            assert!(app.error_log.is_some() && app.help.is_none());
            let mut terminal = Terminal::new(TestBackend::new(40, 10)).unwrap();
            terminal.draw(|frame| app.draw(frame)).unwrap();
            let buffer = terminal.backend().buffer();
            let screen: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
            assert!(screen.contains("┌ Errors ───┐"), "{screen}");
            assert!(screen.contains("│ No errors │"), "{screen}");

            // Keys that would move or open something from the list.
            press(&mut app, KeyCode::Char('j'));
            press(&mut app, KeyCode::Char('a'));
            assert!(app.error_log.is_some());

            press(&mut app, close);
            assert!(app.error_log.is_none());
            assert!(app.running);
            assert!(app.menu.is_none());
            assert_eq!(app.selected, cursor);
        }
    }
}

#[test]
fn c_outside_the_error_popup_keeps_its_binding_and_errors() {
    let config =
        Config::from_str("[views.v.list]\ncommand = \"true\"\n[keybindings]\n\"c\" = \"quit\"\n")
            .unwrap();
    let mut app = App::new(config, None, None);
    app.push_error("v".into(), "broke".into());

    app.handle_key(KeyEvent::from(KeyCode::Char('c')));

    assert!(!app.running, "c still ran its global binding");
    assert_eq!(app.errors.len(), 1);
}

#[test]
fn a_long_error_shows_its_first_line_and_keeps_the_hint() {
    let config = Config::from_str("[views.v.list]\ncommand = \"true\"\n").unwrap();
    let mut app = App::new(config, None, None);
    app.keymap
        .insert(keymap::parse_key("e").unwrap(), Action::ShowErrors);
    app.push_error("v".into(), "\nfirst\nsecond\nthird".into());

    let footer = app.footer_text().unwrap();

    assert_eq!(footer, "⚠ v: first (1 total) · e to show");
}

#[test]
fn the_error_hint_follows_the_key_for_the_log() {
    let config = Config::from_str("[views.v.list]\ncommand = \"true\"\n").unwrap();
    let mut app = App::new(config, None, None);
    app.push_error("v".into(), "broke".into());

    app.keymap.retain(|_, action| *action != Action::ShowErrors);
    app.keymap
        .insert(keymap::parse_key("<C-e>").unwrap(), Action::ShowErrors);
    let footer = app.footer_text().unwrap();
    assert!(
        footer.ends_with("(1 total) · <C-e> to show"),
        "got: {footer}"
    );

    app.keymap.retain(|_, action| *action != Action::ShowErrors);
    let footer = app.footer_text().unwrap();
    assert!(footer.ends_with("(1 total)"), "got: {footer}");
}

#[tokio::test]
async fn background_action_ignores_large_stdout() {
    let (mut app, _temp) = details_app_with(
        "echo alpha",
        "true",
        None,
        "[views.listed.keybindings]\n\"m\" = \"big\"\n\n[views.listed.actions.big]\nrun = 'dd if=/dev/zero bs=1024 count=200 2>/dev/null'\nmode = \"background\"",
    );
    finish_list(&mut app).await;

    app.handle_key(KeyEvent::from(KeyCode::Char('m')));

    drain_until(&mut app, |app| !app.view.is_busy()).await;
    assert!(app.errors.is_empty(), "got: {:?}", app.errors);
}

#[tokio::test]
async fn view_vars_reach_the_list_details_and_actions() {
    let config = Config::from_str(
        r#"
[views.listed.vars]
greeting = "hello"

[views.listed.list]
command = 'echo "$greeting"'

[views.listed.details]
command = 'printf "{\"branch\":\"%s\"}" "$greeting"'

[views.listed.actions]
say = { run = 'echo "$greeting" >&2; exit 1', mode = "background" }

[views.listed.keybindings]
"s" = "say"
"#,
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    app.schedule_details();
    finish_operations(&mut app).await;

    app.handle_key(KeyEvent::from(KeyCode::Char('s')));
    drain_until(&mut app, |app| !app.errors.is_empty()).await;

    assert_eq!(app.view.items[0].text("name"), Some("hello"));
    assert_eq!(app.view.items[0].text("branch"), Some("hello"));
    assert_eq!(app.errors[0].1, "hello");
}

/// A view of one package with three actions.
fn menu_app(default: &str) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let config = Config::from_str(&format!(
        r#"
[views.pkgs]
{default}

[views.pkgs.list]
command = "printf 'alpha\\n'"

[views.pkgs.actions]
upgrade = {{ run = 'echo up {{{{id}}}}', mode = "handoff", help = "Upgrade" }}
remove = {{ run = 'echo rm {{{{id}}}}', mode = "handoff" }}
remove_all = {{ run = 'echo rm {{{{id}}}}', mode = "background", run_on = "matching" }}

[views.pkgs.keybindings]
"u" = "upgrade"
"U" = "remove_all"

[keybindings]
"<Enter>" = "default_action"
"a" = "action_menu"
"<S-Enter>" = "action_menu"
"#
    ))
    .unwrap();
    let app = App::new(config, Some(temp.path().join("handoff")), None);
    (app, temp)
}

async fn listed_menu_app(default: &str) -> (App, tempfile::TempDir) {
    let (mut app, temp) = menu_app(default);
    finish_list(&mut app).await;
    (app, temp)
}

fn press(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::from(code));
}

fn offered(app: &App) -> Vec<(String, String)> {
    let menu = app.menu.as_ref().expect("the menu is open");
    menu.visible()
        .into_iter()
        .map(|entry| (entry.label.clone(), entry.keys.clone()))
        .collect()
}

/// Press Tab until the open picker's active tab has this label.
fn cycle_to_tab(app: &mut App, label: &str) {
    for _ in 0..4 {
        let menu = app.menu.as_ref().expect("a picker is open");
        if menu.tabs[menu.active_tab].label == label {
            return;
        }
        press(app, KeyCode::Tab);
    }
    panic!("no tab named {label}");
}

fn handed_off(temp: &tempfile::TempDir) -> String {
    std::fs::read_to_string(temp.path().join("handoff")).unwrap()
}

// ── the short help ──────────────────────────────────────────────

/// The default keys and two rows, the second current, with a default
/// action that is on `z` too.
async fn help_app() -> App {
    let defaults = include_str!("../../config/defaults.toml");
    let config = Config::from_str(&format!(
        r#"{defaults}
[views.v]
default_action = "open"

[views.v.list]
command = "printf 'alpha\\nbeta\\n'"

[views.v.actions]
open = {{ run = "echo {{{{id}}}}" }}

[views.v.keybindings]
"z" = "open"
"#
    ))
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    press(&mut app, KeyCode::Char('j'));
    app
}

/// Bind `action` to `key` alone.
fn rebind(app: &mut App, action: Action, key: &str) {
    app.keymap.retain(|_, bound| *bound != action);
    app.keymap.insert(keymap::parse_key(key).unwrap(), action);
}

/// The short help's rows as drawn, inside its border and padding, and
/// with the border, which shows that it is whole.
fn help_popup(app: &App, width: u16, height: u16) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let rows: Vec<Vec<&str>> = (0..height)
        .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
        .collect();
    let title = concat!("Portal ", env!("CARGO_PKG_VERSION"));
    let top = rows
        .iter()
        .position(|row| row.concat().contains(title))
        .expect("the popup's title");
    let left = rows[top].iter().position(|cell| *cell == "┌").unwrap();
    let right = rows[top].iter().rposition(|cell| *cell == "┐").unwrap();
    let bottom = (top..rows.len())
        .find(|&y| rows[y][left] == "└")
        .expect("the popup's bottom border");
    assert_eq!(rows[bottom][right], "┘");
    rows[top + 1..bottom]
        .iter()
        .map(|row| {
            assert_eq!((row[left], row[right]), ("│", "│"));
            row[left + 2..right - 1].concat().trim_end().to_string()
        })
        .collect()
}

const HELP_AS_SHIPPED: [&str; 10] = [
    "k        up          g        top",
    "j        down        G        bottom",
    "/        search      =        filter",
    "",
    "<Enter>  act on this row",
    "a        all actions, and their keys",
    "v        other things to look at",
    "e        what went wrong",
    "",
    "<Esc>    close       q        quit",
];

#[tokio::test]
async fn the_short_help_fits_at_40_and_80_columns() {
    let mut app = help_app().await;
    press(&mut app, KeyCode::Char('?'));
    assert_eq!(help_popup(&app, 80, 24), HELP_AS_SHIPPED);
    assert_eq!(help_popup(&app, 40, 24), HELP_AS_SHIPPED);

    // Too short for the blank lines.
    let tight: Vec<&str> = HELP_AS_SHIPPED
        .into_iter()
        .filter(|line| !line.is_empty())
        .collect();
    assert_eq!(help_popup(&app, 40, 11), tight);
}

#[tokio::test]
async fn longer_keys_stay_whole_at_40_columns() {
    let mut app = help_app().await;
    rebind(&mut app, Action::NavigateUp, "<Up>");
    rebind(&mut app, Action::NavigateDown, "<Down>");
    rebind(&mut app, Action::Search, "<C-x>");
    press(&mut app, KeyCode::Char('?'));
    assert_eq!(
        help_popup(&app, 40, 24),
        [
            "<Up>     up          g        top",
            "<Down>   down        G        bottom",
            "<C-x>    search      =        filter",
            "",
            "<Enter>  act on this row",
            "a        all actions, and their keys",
            "v        other things to look at",
            "e        what went wrong",
            "",
            "<Esc>    close       q        quit",
        ]
    );

    // Too wide for two columns, so one, and words that wrap under
    // themselves.
    rebind(&mut app, Action::JumpBottom, "<C-A-S-Backspace>");
    let lines = help_popup(&app, 40, 24);
    assert_eq!(
        lines[..7],
        [
            "<Up>               up",
            "<Down>             down",
            "<C-x>              search",
            "g                  top",
            "<C-A-S-Backspace>  bottom",
            "=                  filter",
            "",
        ]
    );
    assert_eq!(
        lines[7..10],
        [
            "<Enter>            act on this row",
            "a                  all actions, and",
            "                   their keys",
        ]
    );
}

#[tokio::test]
async fn the_short_help_shows_the_keys_bound_now_and_leaves_out_the_rest() {
    let mut app = help_app().await;
    rebind(&mut app, Action::Filter, "F");
    for unbound in [Action::NavigateUp, Action::SelectView, Action::Quit] {
        app.keymap.retain(|_, bound| *bound != unbound);
    }
    press(&mut app, KeyCode::Char('?'));
    assert_eq!(
        help_popup(&app, 80, 24),
        [
            "g        top",
            "j        down        G        bottom",
            "/        search      F        filter",
            "",
            "<Enter>  act on this row",
            "a        all actions, and their keys",
            "e        what went wrong",
            "",
            "<Esc>    close",
        ]
    );
}

#[tokio::test]
async fn only_the_keys_it_shows_do_anything_from_the_short_help() {
    let mut app = help_app().await;
    press(&mut app, KeyCode::Char('?'));
    let cursor = app.selected;
    for code in [
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::Char('j'),
        KeyCode::Char('k'),
        KeyCode::Char('g'),
        KeyCode::Char('G'),
        // The default action's own key, and others bound but not shown.
        KeyCode::Char('z'),
        KeyCode::Char(' '),
        KeyCode::Char('t'),
        KeyCode::Char('x'),
    ] {
        press(&mut app, code);
        assert!(app.help.is_some(), "{code:?} closed help");
        assert_eq!(app.selected, cursor, "{code:?} moved");
    }
    assert!(app.pending_spawn.is_none());
    assert!(app.view.marked.is_empty());
    assert!(app.menu.is_none());

    press(&mut app, KeyCode::Char('a'));
    assert!(app.help.is_none());
    assert!(app.menu.is_some());
    press(&mut app, KeyCode::Esc);

    press(&mut app, KeyCode::Char('?'));
    press(&mut app, KeyCode::Char('/'));
    assert!(app.help.is_none());
    assert!(app.searching);
    press(&mut app, KeyCode::Esc);

    press(&mut app, KeyCode::Char('?'));
    press(&mut app, KeyCode::Char('q'));
    assert!(app.help.is_none());
    assert!(!app.running);
}

#[tokio::test]
async fn enter_runs_the_default_action_from_the_short_help() {
    let mut app = help_app().await;
    press(&mut app, KeyCode::Char('?'));
    press(&mut app, KeyCode::Enter);
    assert!(app.help.is_none());
    let spawn = app.pending_spawn.expect("the default action runs");
    let ran: Vec<&str> = spawn
        .rows
        .iter()
        .map(|(target, _)| target.item_id.as_str())
        .collect();
    assert_eq!(ran, ["beta"]);
}

#[tokio::test]
async fn a_second_key_for_an_action_works_from_the_short_help() {
    let mut app = help_app().await;
    app.keymap
        .insert(keymap::parse_key("<C-f>").unwrap(), Action::Search);
    press(&mut app, KeyCode::Char('?'));
    ctrl(&mut app, 'f');
    assert!(app.help.is_none());
    assert!(app.searching);
}

#[tokio::test]
async fn closing_the_short_help_clears_nothing() {
    let mut app = help_app().await;
    press(&mut app, KeyCode::Char(' '));
    app.set_filter("bet");
    app.recompute_cache();
    for close in ["<Esc>", "?", "<C-c>"] {
        press(&mut app, KeyCode::Char('?'));
        assert!(app.help.is_some());
        let key = keymap::parse_key(close).unwrap();
        app.handle_key(KeyEvent::new(key.code, {
            if key.ctrl {
                KeyModifiers::CONTROL
            } else {
                KeyModifiers::NONE
            }
        }));
        assert!(app.help.is_none(), "{close}");
        assert_eq!(app.applied_filter, "bet", "{close}");
        assert_eq!(app.view.marked.len(), 1, "{close}");
    }
}

// ── popups ──────────────────────────────────────────────────────

/// The screen at this size, row by row.
fn screen_rows(app: &App, width: u16, height: u16) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
        .collect()
}

/// What a popup's bottom border says about where it is, if anything.
fn said_place(rows: &[String]) -> Option<String> {
    let bottom = rows.iter().find(|row| row.contains('└'))?;
    let upto = bottom.split('┘').next()?;
    let said = upto.rsplit(['─', '└']).next()?.trim();
    (!said.is_empty()).then(|| said.to_string())
}

/// The place as drawn at this size, as the two numbers.
fn place_at(app: &App, width: u16, height: u16) -> Option<(usize, usize)> {
    let place = said_place(&screen_rows(app, width, height))?;
    let (at, of) = place.split_once(" of ").expect("a place");
    Some((at.parse().unwrap(), of.parse().unwrap()))
}

/// An error of this many short lines, with the log open on it.
async fn long_log(lines: usize) -> App {
    let mut app = help_app().await;
    let message: Vec<String> = (1..=lines).map(|i| format!("line {i}.")).collect();
    app.push_error("v".into(), message.join("\n"));
    press(&mut app, KeyCode::Char('e'));
    app
}

#[tokio::test]
async fn a_long_error_can_be_read_to_its_last_line() {
    for (width, height) in [(40, 12), (80, 24)] {
        let mut app = long_log(60).await;
        let mut read = screen_rows(&app, width, height).join("\n");
        assert!(read.contains("Errors (c clears, Esc closes)"), "{read}");
        let (mut at, all) = place_at(&app, width, height).expect("more than fits");
        assert_eq!(all, 60);
        while at < all {
            press(&mut app, KeyCode::PageDown);
            read += &screen_rows(&app, width, height).join("\n");
            let next = place_at(&app, width, height).unwrap().0;
            assert!(next > at, "{width}x{height} stuck at {at}");
            at = next;
        }
        for line in 1..=60 {
            assert!(read.contains(&format!("line {line}.")), "no line {line}");
        }
    }
}

#[tokio::test]
async fn moving_keys_scroll_the_error_log_and_dont_close_it() {
    let mut app = long_log(60).await;
    let cursor = app.selected;
    let (first, _) = place_at(&app, 40, 12).unwrap();
    // A page is what shows, less one line, and as many show as the first
    // place says.
    let page = first - 1;
    for (code, at) in [
        (KeyCode::Char('j'), first + 1),
        (KeyCode::Down, first + 2),
        (KeyCode::Char('k'), first + 1),
        (KeyCode::Up, first),
        (KeyCode::Up, first),
        (KeyCode::PageDown, first + page),
        (KeyCode::PageUp, first),
        (KeyCode::Char('G'), 60),
        (KeyCode::Char('g'), first),
        (KeyCode::End, 60),
        (KeyCode::Home, first),
    ] {
        press(&mut app, code);
        assert_eq!(place_at(&app, 40, 12), Some((at, 60)), "{code:?}");
    }
    assert_eq!(app.selected, cursor, "the list under it stayed");
}

#[tokio::test]
async fn only_the_closing_keys_close_the_error_log_and_none_quits() {
    let mut app = long_log(60).await;
    let cursor = app.selected;
    screen_rows(&app, 40, 12);
    press(&mut app, KeyCode::PageDown);
    let place = place_at(&app, 40, 12);
    for key in ['a', 'x', 'C', ' ', '?', '/', '=', 'v', 't', 's', 'r', 'z'] {
        press(&mut app, KeyCode::Char(key));
        assert!(app.error_log.is_some(), "{key:?} closed it");
    }
    press(&mut app, KeyCode::Enter);
    ctrl(&mut app, 'j');
    assert_eq!(place_at(&app, 40, 12), place);
    assert!(app.menu.is_none() && app.help.is_none() && app.pending_spawn.is_none());
    assert!(!app.filtering && !app.searching);
    assert!(app.view.marked.is_empty());
    assert_eq!(app.selected, cursor);

    for close in [
        KeyEvent::from(KeyCode::Esc),
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        KeyEvent::from(KeyCode::Char('q')),
        KeyEvent::from(KeyCode::Char('e')),
    ] {
        app.open_errors();
        app.handle_key(close);
        assert!(app.error_log.is_none(), "{close:?}");
        assert!(app.running, "{close:?}");
        assert_eq!(app.errors.len(), 1, "{close:?}");
    }
    assert!(app.footer_text().unwrap().contains("⚠ v: line 1."));
    // It opens at the top again.
    press(&mut app, KeyCode::Char('e'));
    assert!(screen_rows(&app, 40, 12).join("\n").contains("line 1."));
}

#[tokio::test]
async fn the_error_log_closes_on_the_keys_in_effect() {
    let mut app = long_log(3).await;
    rebind(&mut app, Action::Quit, "Q");
    rebind(&mut app, Action::ShowErrors, "E");
    for key in ['q', 'e'] {
        press(&mut app, KeyCode::Char(key));
        assert!(app.error_log.is_some(), "{key}");
    }
    for key in ['Q', 'E'] {
        app.open_errors();
        press(&mut app, KeyCode::Char(key));
        assert!(app.error_log.is_none() && app.running, "{key}");
    }
}

#[tokio::test]
async fn the_offset_never_goes_past_the_end() {
    let mut app = help_app().await;
    // Lines that wrap in a narrow popup and not in a wide one.
    let message = vec!["alpha bravo charlie delta echo"; 30].join("\n");
    app.push_error("v".into(), message);
    app.open_errors();
    let (_, narrow) = place_at(&app, 40, 12).unwrap();
    press(&mut app, KeyCode::End);
    assert_eq!(place_at(&app, 40, 12), Some((narrow, narrow)));
    press(&mut app, KeyCode::PageDown);
    press(&mut app, KeyCode::Down);

    // Wider and taller, so there's less below.
    let (at, wide) = place_at(&app, 80, 24).unwrap();
    assert!(wide < narrow);
    assert_eq!(at, wide);
    // The first step up counts, with nothing to make up.
    press(&mut app, KeyCode::Up);
    assert_eq!(place_at(&app, 80, 24), Some((wide - 1, wide)));
    // And back to where it all fits.
    assert_eq!(place_at(&app, 80, 80), None);
    assert!(screen_rows(&app, 80, 80).join("\n").contains("1. v: alpha"));
}

#[tokio::test]
async fn a_new_error_takes_the_open_log_back_to_the_top() {
    let mut app = long_log(60).await;
    screen_rows(&app, 40, 12);
    press(&mut app, KeyCode::End);
    assert_eq!(place_at(&app, 40, 12), Some((60, 60)));

    app.push_error("v".into(), "newest".into());

    let shown = screen_rows(&app, 40, 12).join("\n");
    assert!(shown.contains("2. v: newest"), "{shown}");
    assert!(app.error_log.is_some());
}

#[tokio::test]
async fn the_place_shows_only_when_not_everything_fits() {
    let app = long_log(3).await;
    assert_eq!(place_at(&app, 40, 12), None);
    // Six lines fit at 40x12, and a seventh doesn't.
    assert_eq!(place_at(&long_log(6).await, 40, 12), None);
    assert_eq!(place_at(&long_log(7).await, 40, 12), Some((6, 7)));
}

#[tokio::test]
async fn a_picker_says_the_highlighted_place_when_not_all_entries_fit() {
    let mut app = help_app().await;
    press(&mut app, KeyCode::Char('a'));
    let all = app.menu.as_ref().unwrap().visible().len();
    assert_eq!(place_at(&app, 80, 80), None, "they all fit");
    assert_eq!(place_at(&app, 40, 12), Some((1, all)));
    press(&mut app, KeyCode::Down);
    assert_eq!(place_at(&app, 40, 12), Some((2, all)));

    // It is of the entries narrowed to, and gone once those fit.
    press(&mut app, KeyCode::Char('o'));
    let narrowed = app.menu.as_ref().unwrap().visible().len();
    assert!(narrowed < all);
    assert_eq!(place_at(&app, 40, 12), Some((1, narrowed)));
    press(&mut app, KeyCode::Backspace);
    for c in "theme".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    assert!(app.menu.as_ref().unwrap().visible().len() <= 4);
    assert_eq!(place_at(&app, 40, 12), None);
}

#[tokio::test]
async fn page_keys_move_through_a_picker() {
    let mut app = help_app().await;
    press(&mut app, KeyCode::Char('a'));
    let all = app.menu.as_ref().unwrap().visible().len();
    screen_rows(&app, 40, 12);
    let shown = app.menu.as_ref().unwrap().shown.get();
    assert!(shown > 2 && shown < all);
    for (code, at) in [
        (KeyCode::PageDown, shown),
        (KeyCode::PageDown, 2 * shown - 1),
        (KeyCode::PageUp, shown),
        (KeyCode::End, all),
        (KeyCode::PageDown, all),
        (KeyCode::Home, 1),
        (KeyCode::PageUp, 1),
    ] {
        press(&mut app, code);
        assert_eq!(place_at(&app, 40, 12), Some((at, all)), "{code:?}");
    }
    // The keys that scroll elsewhere are text here.
    press(&mut app, KeyCode::Char('G'));
    assert_eq!(app.menu.as_ref().unwrap().query, "G");
}

/// An app asking a question of many lines, with the default keys.
fn long_question() -> App {
    let defaults = include_str!("../../config/defaults.toml");
    let config = Config::from_str(&format!("{defaults}{ASKING}")).unwrap();
    let mut app = App::new(config, None, None);
    let words: Vec<String> = (1..=200).map(|i| format!("w{i}.")).collect();
    let mut item = Item::new("alpha");
    item.set_value("name", serde_json::Value::String(words.join(" ")));
    app.view.upsert_item(item);
    app.recompute_cache();
    press(&mut app, KeyCode::Char('d'));
    app
}

#[test]
fn a_long_question_scrolls_above_its_answers() {
    for (width, height) in [(40, 12), (80, 24), (40, 5)] {
        let mut app = long_question();
        let mut read = String::new();
        let (mut at, all) = place_at(&app, width, height).expect("more than fits");
        loop {
            let shown = screen_rows(&app, width, height).join("\n");
            assert!(shown.contains("Enter or y: yes"), "{shown}");
            assert!(shown.contains("any other key: no"), "{shown}");
            read += &shown;
            if at == all {
                break;
            }
            press(&mut app, KeyCode::PageDown);
            let next = place_at(&app, width, height).unwrap().0;
            assert!(next > at, "{width}x{height} stuck at {at}");
            at = next;
        }
        for word in 1..=200 {
            assert!(read.contains(&format!("w{word}.")), "no word {word}");
        }
    }
}

#[test]
fn moving_through_a_question_never_answers_it() {
    let mut app = long_question();
    let (first, all) = place_at(&app, 40, 12).unwrap();
    for code in [
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::PageUp,
        KeyCode::PageDown,
        KeyCode::Home,
        KeyCode::End,
        KeyCode::Char('j'),
        KeyCode::Char('k'),
        KeyCode::Char('g'),
        KeyCode::Char('G'),
    ] {
        press(&mut app, code);
        assert!(app.confirming.is_some(), "{code:?} answered");
        screen_rows(&app, 40, 12);
    }
    assert_eq!(place_at(&app, 40, 12), Some((all, all)));
    assert!(first < all);
    assert!(app.pending_spawn.is_none());

    // The answers are as before, wherever it has been read to.
    for yes in [KeyCode::Enter, KeyCode::Char('y')] {
        let mut app = long_question();
        screen_rows(&app, 40, 12);
        press(&mut app, KeyCode::PageDown);
        press(&mut app, yes);
        assert!(app.confirming.is_none() && app.pending_spawn.is_some());
    }
    for no in [KeyCode::Char('n'), KeyCode::Char('q'), KeyCode::Esc] {
        let mut app = long_question();
        screen_rows(&app, 40, 12);
        press(&mut app, no);
        assert!(app.confirming.is_none() && app.pending_spawn.is_none());
        assert!(app.running);
    }
}

#[test]
fn a_short_question_ignores_moving_keys() {
    let mut app = asking_app(&["alpha"]);
    press(&mut app, KeyCode::Char('d'));
    let before = screen_rows(&app, 40, 12);
    assert_eq!(said_place(&before), None);

    press_all(&mut app, &[KeyCode::Down, KeyCode::PageDown, KeyCode::End]);

    assert_eq!(screen_rows(&app, 40, 12), before);
    assert!(app.confirming.is_some());
}

#[tokio::test]
async fn the_short_help_scrolls_where_it_doesnt_fit() {
    let mut app = help_app().await;
    press(&mut app, KeyCode::Char('?'));
    assert_eq!(place_at(&app, 80, 24), None);
    assert_eq!(place_at(&app, 40, 8), Some((6, 8)));
    press(&mut app, KeyCode::Char('j'));
    assert_eq!(place_at(&app, 40, 8), Some((7, 8)));
    press(&mut app, KeyCode::End);
    let shown = screen_rows(&app, 40, 8);
    assert_eq!(said_place(&shown).as_deref(), Some("8 of 8"));
    assert!(shown.join("\n").contains("quit"));
    press(&mut app, KeyCode::Esc);
    assert!(app.help.is_none());

    press(&mut app, KeyCode::Char('?'));
    assert_eq!(place_at(&app, 40, 8), Some((6, 8)), "from the top again");
}

#[tokio::test]
async fn keys_go_to_the_error_log_where_it_covers_the_help() {
    let mut app = help_app().await;
    press(&mut app, KeyCode::Char('?'));
    app.push_error("v".into(), "broke".into());
    // As a list that fails does.
    app.show_list_failure();

    press(&mut app, KeyCode::Char('q'));

    assert!(app.running);
    assert!(app.error_log.is_none());
    assert!(app.help.is_some());
}

#[tokio::test]
async fn popups_draw_on_terminals_too_small_for_them() {
    let sizes = [(1, 1), (3, 3), (10, 4), (20, 2), (40, 3), (40, 4)];
    let draw = |app: &App| {
        for (width, height) in sizes {
            screen_rows(app, width, height);
        }
    };
    let mut app = long_log(20).await;
    draw(&app);
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('?'));
    draw(&app);
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('a'));
    draw(&app);
    draw(&long_question());
}

// ── copy actions ────────────────────────────────────────────────

struct RecordingClipboard {
    copied: Arc<std::sync::Mutex<Vec<String>>>,
    error: Option<String>,
}

impl Clipboard for RecordingClipboard {
    fn copy(&mut self, text: &str) -> Result<(), String> {
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        self.copied.lock().unwrap().push(text.to_string());
        Ok(())
    }
}

fn recording_clipboard() -> (Box<dyn Clipboard>, Arc<std::sync::Mutex<Vec<String>>>) {
    let copied = Arc::new(std::sync::Mutex::new(Vec::new()));
    (
        Box::new(RecordingClipboard {
            copied: copied.clone(),
            error: None,
        }),
        copied,
    )
}

fn copy_app() -> (App, Arc<std::sync::Mutex<Vec<String>>>) {
    let config = Config::from_str(
        r#"
[views.copying]
default_action = "copy_branch"

[views.copying.vars]
prefix = "refs/heads/"

[views.copying.list]
command = "printf 'alpha\\n'"

[views.copying.actions]
copy_branch = { copy = '{vars.prefix + item.branch}', help = "Copy branch" }
copy_literal = { copy = "main" }
copy_number = { copy = '{item.count + 1}' }
copy_missing = { copy = '{item.nothing}' }
copy_list = { copy = '{item.tags}' }

[views.copying.keybindings]
"y" = "copy_branch"
"l" = "copy_literal"
"n" = "copy_number"
"m" = "copy_missing"
"t" = "copy_list"

[keybindings]
"<Enter>" = "default_action"
"a" = "action_menu"
"?" = "help"
"#,
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    let (clipboard, copied) = recording_clipboard();
    app.clipboard = clipboard;
    (app, copied)
}

async fn started_copy_app() -> (App, Arc<std::sync::Mutex<Vec<String>>>) {
    let (mut app, copied) = copy_app();
    finish_list(&mut app).await;
    let item = &mut app.view.items[0];
    item.set_value("branch", serde_json::Value::String("feature/x".into()));
    item.set_value("count", serde_json::Value::from(41));
    item.set_value("tags", serde_json::Value::from(vec!["a"]));
    app.recompute_cache();
    (app, copied)
}

#[tokio::test]
async fn copy_action_evaluates_item_vars_and_args_and_shows_notice() {
    let (mut app, copied) = started_copy_app().await;

    press(&mut app, KeyCode::Char('y'));
    assert_eq!(*copied.lock().unwrap(), ["refs/heads/feature/x"]);
    assert_eq!(
        app.notice.as_ref().map(|(message, _)| message.as_str()),
        Some("Copied")
    );
    assert!(app.errors.is_empty());

    // What the view was opened with stands in for the var's default.
    app.view.args = vec![("prefix".into(), "origin/".into())];
    press(&mut app, KeyCode::Char('y'));
    assert_eq!(copied.lock().unwrap()[1], "origin/feature/x");

    press(&mut app, KeyCode::Char('l'));
    assert_eq!(copied.lock().unwrap()[2], "main");
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(copied.lock().unwrap()[3], "42");
}

#[tokio::test]
async fn a_copy_that_evaluates_to_null_or_a_list_is_reported() {
    let (mut app, copied) = started_copy_app().await;

    press(&mut app, KeyCode::Char('m'));
    assert!(copied.lock().unwrap().is_empty());
    assert!(app.notice.is_none());
    assert_eq!(app.errors.len(), 1);
    let (name, message) = &app.errors[0];
    assert_eq!(name, "alpha");
    assert!(message.starts_with("copy: "), "{message}");
    assert!(message.contains("no value"), "{message}");

    // Dismiss the error log before trying again, as the next key would.
    app.error_log = None;
    press(&mut app, KeyCode::Char('t'));
    assert_eq!(app.errors.len(), 2);
    let (name, message) = &app.errors[1];
    assert_eq!(name, "alpha");
    assert!(message.starts_with("copy: "), "{message}");
    assert!(message.contains("text or a number"), "{message}");
    assert!(copied.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_clipboard_failure_is_reported_without_panicking() {
    let (mut app, _copied) = started_copy_app().await;
    let copied = Arc::new(std::sync::Mutex::new(Vec::new()));
    app.clipboard = Box::new(RecordingClipboard {
        copied: copied.clone(),
        error: Some("no display".into()),
    });

    press(&mut app, KeyCode::Char('y'));

    assert!(copied.lock().unwrap().is_empty());
    assert!(app.notice.is_none());
    assert_eq!(app.errors.len(), 1);
    assert_eq!(app.errors[0].0, "alpha");
    assert!(
        app.errors[0].1.contains("copy: no display"),
        "got: {:?}",
        app.errors[0]
    );
}

#[tokio::test]
async fn copy_without_a_current_item_does_nothing() {
    let (mut app, copied) = copy_app();

    press(&mut app, KeyCode::Char('y'));
    press(&mut app, KeyCode::Char('l'));

    assert!(copied.lock().unwrap().is_empty());
    assert!(app.errors.is_empty());
    assert!(app.notice.is_none());
}

#[tokio::test]
async fn a_copy_action_can_be_the_default_action() {
    let (mut app, copied) = started_copy_app().await;

    press(&mut app, KeyCode::Enter);

    assert_eq!(*copied.lock().unwrap(), ["refs/heads/feature/x"]);
    assert_eq!(
        app.notice.as_ref().map(|(message, _)| message.as_str()),
        Some("Copied")
    );
}

#[tokio::test]
async fn a_copy_action_is_in_the_item_picker_with_its_help_and_keys() {
    let (mut app, copied) = started_copy_app().await;

    press(&mut app, KeyCode::Char('a'));

    let menu = app.menu.as_ref().expect("the action picker opened");
    assert_eq!(menu.active_tab, 3, "All opens");
    assert_eq!(
        offered(&app)[0],
        ("Copy branch".into(), "y / <Enter>".into())
    );
    assert!(
        offered(&app)
            .iter()
            .any(|(label, keys)| label == "copy_literal" && keys == "l")
    );

    press(&mut app, KeyCode::Enter);
    assert_eq!(*copied.lock().unwrap(), ["refs/heads/feature/x"]);
}

#[tokio::test]
async fn a_copy_default_action_does_not_run_from_the_startup_filter() {
    let config = Config::from_str(
        r#"
[views.v]
default_action = "copy_branch"

[views.v.list]
command = """printf 'alpha\\n'"""

[views.v.actions]
copy_branch = { copy = '{item.id}' }
"#,
    )
    .unwrap();
    let mut app = App::new(config, None, Some("alpha".into()));
    let (clipboard, copied) = recording_clipboard();
    app.clipboard = clipboard;
    finish_list(&mut app).await;

    assert!(!app.jump_to_only_match());
    assert!(copied.lock().unwrap().is_empty());
    assert!(app.pending_spawn.is_none());
    assert!(app.running);
}

#[tokio::test]
async fn enter_runs_the_default_action() {
    let (mut app, temp) = listed_menu_app(r#"default_action = "remove""#).await;

    press(&mut app, KeyCode::Enter);

    assert!(handed_off(&temp).ends_with("echo rm 'alpha'\n"));
}

#[tokio::test]
async fn enter_without_a_default_action_opens_the_menu() {
    let (mut app, temp) = listed_menu_app("").await;

    press(&mut app, KeyCode::Enter);

    assert!(app.running);
    assert_eq!(
        offered(&app)[..3],
        [
            ("Upgrade".into(), "u".into()),
            ("remove".into(), String::new()),
            ("remove_all".into(), "U".into()),
        ]
    );
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.active_tab, 3, "All opens");
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert!(handed_off(&temp).ends_with("echo rm 'alpha'\n"));
}

#[tokio::test]
async fn a_view_without_actions_opens_the_action_picker_on_all_with_reload_in_view() {
    let config = Config::from_str(
        r#"
[views.v.list]
command = "echo alpha"
[keybindings]
"<Enter>" = "default_action"
"a" = "action_menu"
"#,
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;

    press(&mut app, KeyCode::Enter);
    assert!(
        app.menu.is_none(),
        "Enter still does nothing without actions"
    );

    press(&mut app, KeyCode::Char('a'));
    let menu = app.menu.as_ref().expect("the action picker opened");
    assert_eq!(menu.active_tab, 3, "All opens");
    assert_eq!(
        menu.tabs.iter().map(|tab| tab.label).collect::<Vec<_>>(),
        ["Item", "View", "Global", "All"]
    );
    assert_eq!(
        offered(&app)[0],
        ("Reload everything".into(), String::new())
    );
    assert!(
        offered(&app)
            .iter()
            .any(|(label, _)| label == "Reload everything"),
        "Reload moved from Item to View, so All still offers it"
    );
    assert!(
        offered(&app)
            .iter()
            .all(|(label, _)| !label.contains("Refresh")),
        "All also hides refresh entries without details"
    );

    cycle_to_tab(&mut app, "View");
    assert_eq!(
        offered(&app),
        [
            ("Reload everything".into(), String::new()),
            ("Next sort".into(), String::new()),
            ("Choose sort".into(), String::new()),
            ("Clear the sort".into(), String::new()),
            ("Toggle selection".into(), String::new()),
            ("Select a range".into(), String::new()),
            ("Search forward".into(), String::new()),
            ("Search backward".into(), String::new()),
            ("Next match".into(), String::new()),
            ("Previous match".into(), String::new()),
            ("Clear the search".into(), String::new()),
            ("Filter items".into(), String::new()),
            ("Clear the filter".into(), String::new()),
            ("Clear filter, search, selection".into(), String::new()),
            ("Navigate down".into(), String::new()),
            ("Navigate up".into(), String::new()),
            ("Jump to top".into(), String::new()),
            ("Jump to bottom".into(), String::new()),
        ]
    );
    assert!(
        offered(&app)
            .iter()
            .all(|(label, _)| !label.contains("Refresh")),
        "refresh entries are hidden without details"
    );
    let menu = app.menu.as_ref().unwrap();
    let reload = menu
        .visible()
        .into_iter()
        .find(|entry| entry.label == "Reload everything")
        .unwrap();
    assert!(matches!(reload.target, MenuTarget::Builtin(Action::Reload)));
}

#[tokio::test]
async fn the_action_picker_tabs_split_item_view_global_and_all_in_order() {
    let (mut app, _temp) = listed_menu_app(r#"default_action = "remove""#).await;
    let expected = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(label, keys)| (label.to_string(), keys.to_string()))
            .collect()
    };

    press(&mut app, KeyCode::Char('a'));
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(
        menu.tabs.iter().map(|tab| tab.label).collect::<Vec<_>>(),
        ["Item", "View", "Global", "All"]
    );
    assert_eq!(menu.active_tab, 3, "All opens, with an item too");
    assert_eq!(offered(&app)[0], ("remove".into(), "<Enter>".into()));

    cycle_to_tab(&mut app, "Item");
    let item = expected(&[("remove", "<Enter>"), ("Upgrade", "u"), ("remove_all", "U")]);
    assert_eq!(offered(&app), item);

    cycle_to_tab(&mut app, "View");
    let view = expected(&[
        ("Reload everything", ""),
        ("Next sort", ""),
        ("Choose sort", ""),
        ("Clear the sort", ""),
        ("Toggle selection", ""),
        ("Select a range", ""),
        ("Search forward", ""),
        ("Search backward", ""),
        ("Next match", ""),
        ("Previous match", ""),
        ("Clear the search", ""),
        ("Filter items", ""),
        ("Clear the filter", ""),
        ("Clear filter, search, selection", ""),
        ("Navigate down", ""),
        ("Navigate up", ""),
        ("Jump to top", ""),
        ("Jump to bottom", ""),
    ]);
    assert_eq!(offered(&app), view);

    cycle_to_tab(&mut app, "Global");
    let global = expected(&[
        ("Choose view", ""),
        ("Back to the last view", ""),
        ("Forward again", ""),
        ("Choose theme", ""),
        ("Toggle filtering on Enter", ""),
        ("Toggle help", ""),
        ("Show error log", ""),
        ("Quit", ""),
    ]);
    assert_eq!(offered(&app), global);

    cycle_to_tab(&mut app, "All");
    let all: Vec<_> = item.into_iter().chain(view).chain(global).collect();
    assert_eq!(offered(&app), all, "All lists Item, then View, then Global");
}

#[test]
fn the_action_picker_keeps_the_refresh_key_hint_at_40_columns() {
    let config = Config::from_str(
        r#"
[views.v.list]
command = "true"

[views.v.details]
command = "true"

[keybindings]
"a" = "action_menu"
"R" = "refresh"
"#,
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "View");
    assert!(
        offered(&app)
            .iter()
            .any(|(label, keys)| label == "Refresh details" && keys == "R"),
        "the live keymap binds Refresh to R"
    );

    let screen = |width: u16| {
        use ratatui::Terminal;
        let mut terminal = Terminal::new(TestBackend::new(width, 20)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..20)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    let at_40 = screen(40);
    let line = at_40
        .lines()
        .find(|line| line.contains("Refresh details"))
        .unwrap_or_else(|| panic!("the View tab entry is shown:\n{at_40}"));
    assert!(
        line.contains("Refresh details  R"),
        "the label and R key hint fit at 40 columns:\n{at_40}"
    );

    let wide = screen(70);
    assert!(
        wide.contains("Refresh details  R"),
        "wide terminals show the whole entry:\n{wide}"
    );

    let narrow = screen(20);
    assert!(
        narrow.contains('…') && narrow.contains("…  R"),
        "narrower popups ellipsize the label but keep the key hint:\n{narrow}"
    );
}

#[tokio::test]
async fn the_view_tab_hides_refresh_entries_without_details_and_shows_them_with_details() {
    for (details, expect_refresh) in [
        ("", false),
        ("[views.v.details]\ncommand = \"true\"\n", true),
    ] {
        let config = Config::from_str(&format!(
            r#"
[views.v.list]
command = "echo alpha"
{details}
[keybindings]
"a" = "action_menu"
"r" = "refresh_current"
"R" = "refresh"
"#
        ))
        .unwrap();
        let mut app = App::new(config, None, None);
        finish_list(&mut app).await;
        press(&mut app, KeyCode::Char('a'));
        cycle_to_tab(&mut app, "View");
        let labels: Vec<String> = offered(&app).into_iter().map(|(label, _)| label).collect();
        assert!(labels.contains(&"Reload everything".to_string()));
        assert_eq!(
            labels.contains(&"Refresh details".to_string()),
            expect_refresh
        );
        assert_eq!(
            labels.contains(&"Refresh this item".to_string()),
            expect_refresh
        );
    }
}

#[tokio::test]
async fn a_then_enter_runs_the_default_item_action() {
    let (mut app, temp) = listed_menu_app(r#"default_action = "remove""#).await;
    press(&mut app, KeyCode::Char('a'));
    assert_eq!(app.menu.as_ref().unwrap().active_tab, 3);
    assert_eq!(offered(&app)[0], ("remove".into(), "<Enter>".into()));

    press(&mut app, KeyCode::Enter);
    assert!(app.menu.is_none());
    assert!(handed_off(&temp).ends_with("echo rm 'alpha'\n"));
}

#[tokio::test]
async fn an_empty_list_opens_the_action_picker_on_all_without_item_actions() {
    let config = Config::from_str(
        r#"
[views.empty]
label = "Empty View"

[views.empty.list]
command = "true"

[views.empty.actions]
open = { run = "true", help = "Open" }

[keybindings]
"a" = "action_menu"
"l" = { shell = "lazygit" }
"#,
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    assert!(app.view.items.is_empty());

    press(&mut app, KeyCode::Char('a'));
    let menu = app.menu.as_ref().expect("the action picker opened");
    assert_eq!(menu.heading, "Empty View");
    assert_eq!(menu.active_tab, 3, "All opens");
    let labels: Vec<String> = menu
        .visible()
        .into_iter()
        .map(|entry| entry.label.clone())
        .collect();
    assert_eq!(labels[0], "Reload everything");
    assert!(!labels.contains(&"Open".to_string()));
    assert!(
        !labels.contains(&"lazygit".to_string()),
        "its key does nothing without an item"
    );

    cycle_to_tab(&mut app, "Item");
    assert!(app.menu.as_ref().unwrap().visible().is_empty());
}

#[tokio::test]
async fn cycling_action_picker_tabs_keeps_the_query_and_resets_selection() {
    let (mut app, _temp) = listed_menu_app(r#"default_action = "remove""#).await;
    press(&mut app, KeyCode::Char('a'));
    type_keys(&mut app, "o");
    let menu = app.menu.as_ref().unwrap();
    assert_eq!((menu.active_tab, menu.query.as_str()), (3, "o"));
    assert_eq!(menu.selected, 0);
    assert!(menu.visible().len() > 1);

    press(&mut app, KeyCode::Down);
    assert_eq!(app.menu.as_ref().unwrap().selected, 1);

    press(&mut app, KeyCode::Tab);
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.active_tab, 0, "forward from All wraps to Item");
    assert_eq!(menu.query, "o", "the typed query stays");
    assert_eq!(menu.selected, 0, "the selection goes back to the top");
    assert!(menu.visible().len() > 1);

    press(&mut app, KeyCode::Down);
    assert_eq!(app.menu.as_ref().unwrap().selected, 1);
    press(&mut app, KeyCode::BackTab);
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.active_tab, 3, "backward from Item wraps to All");
    assert_eq!(menu.query, "o");
    assert_eq!(menu.selected, 0);

    app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::SHIFT));
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.active_tab, 2, "Shift+Tab goes backward");
    assert_eq!(menu.query, "o");
    assert_eq!(menu.selected, 0);
}

#[tokio::test]
async fn unsort_is_offered_in_view_with_no_key_and_runs_from_the_picker() {
    let config = Config::from_str(
        r#"
[views.v]
default_sort = "name"

[views.v.list]
command = "printf 'beta\\nalpha\\n'"

[views.v.sorts.name]
field = "name"

[keybindings]
"a" = "action_menu"
"s" = "next_sort"
"S" = "select_sort"
"#,
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    assert_eq!(app.view.sort_name(), Some("name"));
    assert_eq!(shown(&app), ["alpha", "beta"]);

    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "View");
    let menu = app.menu.as_ref().unwrap();
    let entry = |label: &str| {
        menu.visible()
            .into_iter()
            .find(|entry| entry.label == label)
            .unwrap_or_else(|| panic!("{label} is offered"))
    };
    assert_eq!(entry("Next sort").keys, "s");
    assert_eq!(entry("Choose sort").keys, "S");
    let unsort = entry("Clear the sort");
    assert_eq!(unsort.keys, "", "unbound actions have no key hint");
    assert!(matches!(unsort.target, MenuTarget::Builtin(Action::Unsort)));

    type_keys(&mut app, "clear the sort");
    assert_eq!(offered(&app), [("Clear the sort".into(), String::new())]);
    press(&mut app, KeyCode::Enter);
    assert!(app.menu.is_none());
    assert_eq!(app.view.sort_name(), None);
    assert_eq!(shown(&app), ["beta", "alpha"]);
}

#[test]
fn built_in_action_picker_entries_show_keys_from_the_live_keymap() {
    let config = Config::from_str(
        r#"
[views.v.list]
command = "true"

[views.v.details]
command = "true"

[keybindings]
"a" = "action_menu"
"v" = "select_view"
"t" = "select_theme"
"?" = "help"
"q" = "quit"
"s" = "next_sort"
"S" = "select_sort"
"r" = "refresh_current"
"R" = "refresh"
"#,
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    app.keymap
        .insert(keymap::parse_key("<C-e>").unwrap(), Action::ShowErrors);

    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "View");
    assert_eq!(
        offered(&app),
        [
            ("Reload everything".into(), String::new()),
            ("Refresh details".into(), "R".into()),
            ("Refresh this item".into(), "r".into()),
            ("Next sort".into(), "s".into()),
            ("Choose sort".into(), "S".into()),
            ("Clear the sort".into(), String::new()),
            ("Toggle selection".into(), String::new()),
            ("Select a range".into(), String::new()),
            ("Search forward".into(), String::new()),
            ("Search backward".into(), String::new()),
            ("Next match".into(), String::new()),
            ("Previous match".into(), String::new()),
            ("Clear the search".into(), String::new()),
            ("Filter items".into(), String::new()),
            ("Clear the filter".into(), String::new()),
            ("Clear filter, search, selection".into(), String::new()),
            ("Navigate down".into(), String::new()),
            ("Navigate up".into(), String::new()),
            ("Jump to top".into(), String::new()),
            ("Jump to bottom".into(), String::new()),
        ]
    );

    cycle_to_tab(&mut app, "Global");
    assert_eq!(
        offered(&app),
        [
            ("Choose view".into(), "v".into()),
            ("Back to the last view".into(), String::new()),
            ("Forward again".into(), String::new()),
            ("Choose theme".into(), "t".into()),
            ("Toggle filtering on Enter".into(), String::new()),
            ("Toggle help".into(), "?".into()),
            ("Show error log".into(), "<C-e>".into()),
            ("Quit".into(), "q".into()),
        ]
    );
}

#[tokio::test]
async fn reload_in_the_view_tab_runs_from_the_picker() {
    let temp = tempfile::tempdir().unwrap();
    let list = temp.path().join("list");
    std::fs::write(&list, "one\n").unwrap();
    let config = Config::from_str(&format!(
        r#"
[views.v.list]
command = "cat '{}'"

[keybindings]
"a" = "action_menu"
"#,
        list.display()
    ))
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    assert_eq!(shown(&app), ["one"]);

    std::fs::write(&list, "two\n").unwrap();
    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "View");
    type_keys(&mut app, "everything");
    assert_eq!(offered(&app), [("Reload everything".into(), String::new())]);
    press(&mut app, KeyCode::Enter);
    assert!(app.menu.is_none());
    finish_list(&mut app).await;
    assert_eq!(shown(&app), ["two"]);
}

#[tokio::test]
async fn a_global_action_runs_from_the_action_picker() {
    let (mut app, _temp) = listed_menu_app("").await;
    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "Global");
    type_keys(&mut app, "toggle help");
    assert_eq!(offered(&app), [("Toggle help".into(), String::new())]);
    press(&mut app, KeyCode::Enter);
    assert!(app.menu.is_none());
    assert!(app.help.is_some());

    press(&mut app, KeyCode::Esc);
    assert!(app.help.is_none());
}

#[tokio::test]
async fn another_picker_opened_from_the_action_picker_replaces_it_cleanly() {
    let config = Config::from_str(
        r#"
[views.v.list]
command = "printf 'beta\\nalpha\\n'"

[views.v.sorts.name]
label = "A to Z"
field = "name"

[keybindings]
"a" = "action_menu"
"v" = "select_view"
"t" = "select_theme"
"S" = "select_sort"
"#,
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;

    // Choose view from the action picker: the view picker replaces it.
    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "Global");
    type_keys(&mut app, "choose view");
    assert_eq!(offered(&app), [("Choose view".into(), "v".into())]);
    press(&mut app, KeyCode::Enter);
    let menu = app.menu.as_ref().expect("the view picker opened");
    assert_eq!(menu.heading, "Views");
    assert_eq!(menu.active_tab, 2);
    assert!(menu.query.is_empty());
    assert_eq!(
        menu.tabs.iter().map(|tab| tab.label).collect::<Vec<_>>(),
        ["Yours", "Built-in", "All"]
    );
    press(&mut app, KeyCode::Esc);
    assert!(app.menu.is_none());

    // Choose theme: the theme picker opens and previews, then Esc returns.
    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "Global");
    type_keys(&mut app, "choose theme");
    press(&mut app, KeyCode::Enter);
    let menu = app.menu.as_ref().expect("the theme picker opened");
    assert_eq!(menu.heading, "Themes");
    assert_eq!(menu.active_tab, 0);
    assert!(menu.query.is_empty());
    assert_eq!(app.theme_before_picker.as_deref(), Some("default"));
    press(&mut app, KeyCode::Down);
    assert_eq!(app.theme_name, "catppuccin-frappe");
    press(&mut app, KeyCode::Esc);
    assert!(app.menu.is_none());
    assert_eq!(app.theme_name, "default");

    // Choose sort: the sort picker opens and applies the choice.
    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "View");
    type_keys(&mut app, "choose sort");
    press(&mut app, KeyCode::Enter);
    let menu = app.menu.as_ref().expect("the sort picker opened");
    assert_eq!(menu.heading, "Sorts");
    assert_eq!(menu.active_tab, 0);
    assert!(menu.query.is_empty());
    assert_eq!(offered(&app), [("A to Z".into(), String::new())]);
    press(&mut app, KeyCode::Enter);
    assert!(app.menu.is_none());
    assert_eq!(app.view.sort_name(), Some("name"));
}

#[tokio::test]
async fn the_menu_lists_the_default_first_and_narrows_as_you_type() {
    let (mut app, temp) = listed_menu_app(r#"default_action = "remove""#).await;

    app.handle_key(KeyEvent::new(
        KeyCode::Enter,
        crossterm::event::KeyModifiers::SHIFT,
    ));
    assert_eq!(offered(&app)[0], ("remove".into(), "<Enter>".into()));

    // Letters filter, even ones bound to commands such as quit.
    for c in "upg".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    assert_eq!(offered(&app), [("Upgrade".into(), "u".into())]);

    press(&mut app, KeyCode::Enter);
    assert!(app.menu.is_none());
    assert!(handed_off(&temp).ends_with("echo up 'alpha'\n"));
}

#[tokio::test]
async fn escape_closes_the_menu_without_running_anything() {
    let (mut app, temp) = listed_menu_app("").await;

    press(&mut app, KeyCode::Char('a'));
    press(&mut app, KeyCode::Esc);

    assert!(app.menu.is_none());
    assert!(app.running);
    assert!(!temp.path().join("handoff").exists());
}

#[tokio::test]
async fn every_built_in_is_listed_except_the_two_the_picker_covers() {
    let config = Config::from_str(
        r#"
[views.v.list]
command = "echo alpha"
[views.v.details]
command = "true"
"#,
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    app.open_action_menu();

    let menu = app.menu.as_ref().unwrap();
    for (name, action, group) in keymap::BUILTINS {
        let listed = menu
            .visible()
            .into_iter()
            .filter(|entry| matches!(&entry.target, MenuTarget::Builtin(other) if other == action))
            .count();
        assert_eq!(listed, usize::from(group.is_some()), "{name}");
    }
    let left_out: Vec<&str> = keymap::BUILTINS
        .iter()
        .filter(|(.., group)| group.is_none())
        .map(|(name, ..)| *name)
        .collect();
    assert_eq!(left_out, ["default_action", "action_menu"]);
}

/// The default keys, with commands bound straight to more of them, and a
/// view whose own keys add to and override those.
fn every_kind_of_key(default: &str) -> App {
    let defaults = include_str!("../../config/defaults.toml");
    let config = Config::from_str(&format!(
        r#"{defaults}
"x" = "open"
"l" = {{ shell = "lazygit" }}
"O" = {{ shell = "open .", mode = "background" }}
"<C-o>" = {{ shell = "open .", mode = "background" }}
"m" = {{ shell = "echo one\necho two" }}

[views.v]
{default}

[views.v.list]
command = "echo alpha"

[views.v.details]
command = "true"

[views.v.actions]
up = {{ view = "w", help = "Go up" }}
open = {{ run = "true", mode = "handoff" }}

[views.v.keybindings]
"h" = "up"
"o" = "open"
"q" = "open"
"L" = "reload"
"s" = {{ shell = "echo view" }}

[views.w.list]
command = "true"
"#
    ))
    .unwrap();
    App::new(config, None, None)
}

/// The keys bound for the view on screen that the action picker doesn't
/// list.
fn keys_not_in_picker(app: &mut App) -> std::collections::BTreeSet<String> {
    let mut missing: std::collections::BTreeSet<String> =
        app.keymap.keys().map(keymap::key_display).collect();
    app.open_action_menu();
    for (_, keys) in offered(app) {
        for key in keys.split(" / ") {
            missing.remove(key);
        }
    }
    missing
}

#[tokio::test]
async fn every_bound_key_is_in_the_picker_and_each_thing_is_listed_once() {
    let mut app = every_kind_of_key(r#"default_action = "open""#);
    finish_list(&mut app).await;

    // Only the keys that open the picker.
    assert_eq!(
        keys_not_in_picker(&mut app),
        ["<S-Enter>", "a"].map(String::from).into()
    );
    cycle_to_tab(&mut app, "Item");
    let item = [
        ("open", "o / q / x / <Enter>"),
        ("Go up", "h"),
        ("echo one echo two", "m"),
        ("echo view", "s"),
        ("lazygit", "l"),
        ("open . (bg)", "O / <C-o>"),
    ];
    assert_eq!(
        offered(&app),
        item.map(|(label, keys)| (label.to_string(), keys.to_string()))
    );
}

#[tokio::test]
async fn without_a_default_action_its_key_opens_the_picker_and_is_left_out() {
    let mut app = every_kind_of_key("");
    finish_list(&mut app).await;

    assert_eq!(
        keys_not_in_picker(&mut app),
        ["<Enter>", "<S-Enter>", "a"].map(String::from).into()
    );
}

#[tokio::test]
async fn a_bound_command_runs_on_the_item_the_picker_was_opened_for() {
    let temp = tempfile::tempdir().unwrap();
    let list = temp.path().join("list");
    std::fs::write(&list, "one\n").unwrap();
    let config = Config::from_str(&format!(
        r#"
[views.v.list]
command = "cat '{}'"

[keybindings]
"h" = {{ shell = "echo {{{{id}}}}", mode = "handoff" }}
"#,
        list.display()
    ))
    .unwrap();
    let mut app = App::new(config, Some(temp.path().join("handoff")), None);
    finish_list(&mut app).await;
    app.open_action_menu();

    // The cursor was never moved, so it stays at the top, on another row.
    reload_with(&mut app, &temp, "zero\none\n").await;
    assert_eq!(current(&app), "zero");
    press(&mut app, KeyCode::Enter);

    assert!(handed_off(&temp).ends_with("echo 'one'\n"));
}

#[tokio::test]
async fn moving_searching_and_filtering_run_from_the_picker() {
    let (mut app, _temp) = file_app("alpha\nbeta\ngamma\n");
    finish_list(&mut app).await;
    let choose = |app: &mut App, label: &str| {
        app.open_action_menu();
        type_keys(app, label);
        press(app, KeyCode::Enter);
        assert!(app.menu.is_none(), "{label}");
    };

    choose(&mut app, "jump to bottom");
    assert_eq!(current(&app), "gamma");
    choose(&mut app, "navigate up");
    assert_eq!(current(&app), "beta");

    choose(&mut app, "search forward");
    assert!(app.searching);
    type_keys(&mut app, "gam");
    press(&mut app, KeyCode::Enter);
    assert_eq!(current(&app), "gamma");

    choose(&mut app, "filter items");
    assert!(app.filtering);
    type_keys(&mut app, "bet");
    press(&mut app, KeyCode::Enter);
    assert_eq!(shown(&app), ["beta"]);
}

/// A view of the lines in a file, going to another by actions that do and
/// don't read the current item.
fn going_app() -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("list"), "").unwrap();
    let config = Config::from_str(&format!(
        r#"
[views.v]
default_action = "up"

[views.v.vars]
at = "here"

[views.v.list]
command = """cat '{}'"""

[views.v.actions]
open = {{ run = "true" }}
name = {{ copy = "text" }}
into = {{ view = "w", with = {{ of = "{{item.id}}" }} }}
find = {{ view = "w", select = "{{item.id}}" }}
up = {{ view = "w", with = {{ of = "{{vars.at}}" }}, select = "x", help = "Go up" }}

[views.v.keybindings]
"h" = "up"

[views.w.vars]
of = ""

[views.w.list]
command = "true"

[keybindings]
"<Enter>" = "default_action"
"#,
        temp.path().join("list").display()
    ))
    .unwrap();
    (App::new(config, None, None), temp)
}

#[tokio::test]
async fn an_empty_list_offers_and_runs_the_view_actions_that_need_no_item() {
    let (mut app, temp) = going_app();
    finish_list(&mut app).await;

    app.open_action_menu();
    cycle_to_tab(&mut app, "Item");
    assert_eq!(offered(&app), [("Go up".into(), "h / <Enter>".into())]);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.view.name, "w");

    // Rows that have arrived since make no difference to it.
    app.go_back();
    app.open_action_menu();
    reload_with(&mut app, &temp, "a\n").await;
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.view.name, "w");
}

#[tokio::test]
async fn a_view_action_chosen_for_a_dropped_item_goes_nowhere() {
    let (mut app, temp) = going_app();
    std::fs::write(temp.path().join("list"), "a\nb\n").unwrap();
    finish_list(&mut app).await;
    app.move_selection(1);
    app.open_action_menu();
    assert_eq!(offered(&app)[0].0, "Go up");

    reload_with(&mut app, &temp, "a\n").await;
    press(&mut app, KeyCode::Enter);

    assert!(app.menu.is_none());
    assert_eq!(app.view.name, "v");
}

#[tokio::test]
async fn only_a_handoff_default_action_runs_from_the_startup_filter() {
    let config = Config::from_str(
        r#"
[views.v]
default_action = "change"

[views.v.list]
command = """printf 'alpha\\n'"""

[views.v.actions]
change = { run = "exit 0" }
"#,
    )
    .unwrap();
    let mut app = App::new(config, None, Some("alpha".into()));
    finish_list(&mut app).await;

    assert!(!app.jump_to_only_match());
    assert!(app.pending_spawn.is_none());
}

#[tokio::test]
async fn single_match_query_jumps_without_running_details() {
    let marker = tempfile::tempdir().unwrap();
    let ran = marker.path().join("ran");
    let (mut app, temp) = details_app(
        "sleep 0.1; printf 'alpha\\nbeta\\n'",
        &format!("touch '{}'", ran.display()),
        Some("beta"),
    );

    app.run().await.unwrap();

    let script = std::fs::read_to_string(temp.path().join("handoff")).unwrap();
    assert!(script.contains("ITEM='beta'"), "got: {script}");
    assert!(!ran.exists());
}

#[tokio::test]
async fn single_match_query_without_handoff_opens_the_tui_with_a_warning() {
    let (mut app, _temp) = details_app("printf 'alpha\\nbeta\\n'", "true", Some("beta"));
    app.handoff_file = None;
    finish_list(&mut app).await;

    assert!(!app.jump_to_only_match());
    assert!(app.running);
    assert!(app.error_log.is_some());
    assert_eq!(app.filter_text(), "beta");
    let (_, message) = app.errors.back().unwrap();
    assert!(
        message.contains(r#"eval "$(portal --init zsh)""#),
        "got: {message}"
    );
}

#[tokio::test]
async fn single_match_query_with_unwritable_handoff_opens_the_tui_with_a_warning() {
    let (mut app, temp) = details_app("printf 'alpha\\nbeta\\n'", "true", Some("beta"));
    let handoff_file = temp.path().join("missing").join("handoff");
    app.handoff_file = Some(handoff_file.clone());
    finish_list(&mut app).await;

    assert!(!app.jump_to_only_match());
    assert!(app.running);
    assert!(app.error_log.is_some());
    assert_eq!(app.filter_text(), "beta");
    let (_, message) = app.errors.back().unwrap();
    assert!(
        message.contains(&handoff_file.display().to_string()),
        "got: {message}"
    );
}

#[tokio::test]
async fn second_match_stops_waiting_for_the_list() {
    let (mut app, _temp) = details_app("printf 'aa\\nab\\n'; sleep 2", "true", Some("a"));
    app.load_view();

    app.await_direct_jump().await;

    assert!(app.view.listing);
    assert_eq!(app.filtered_indices().len(), 2);
}

/// A one-view app whose actions are handoff `enter`, handoff `other`,
/// confirmed handoff `asked`, and foreground `stay`. `top` is written
/// before the view table, and `view` is written inside `[views.v]`.
fn startup_app(
    list: &str,
    filter: Option<&str>,
    top: &str,
    view: &str,
) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let config = Config::from_str(&format!(
        r#"
{top}

[views.v]
{view}

[views.v.list]
command = '''{list}'''

[views.v.actions]
enter = {{ run = 'echo enter {{{{id}}}}', mode = "handoff" }}
other = {{ run = 'echo other {{{{id}}}}', mode = "handoff" }}
asked = {{ run = 'echo asked {{{{id}}}}', mode = "handoff", confirm = "really?" }}
stay = {{ run = 'echo stay {{{{id}}}}' }}

[keybindings]
"<Enter>" = "default_action"
"=" = "filter"
"#
    ))
    .unwrap();
    let handoff = temp.path().join("handoff");
    (
        App::new(config, Some(handoff), filter.map(str::to_string)),
        temp,
    )
}

#[tokio::test]
async fn run_runs_a_per_view_startup_action_that_names_a_view_action() {
    let temp = tempfile::tempdir().unwrap();
    let config = Config::from_str(
        r#"
[views.v]
default_action = "enter"
startup_single_match_action = "open"

[views.v.list]
command = "printf 'alpha\\nbeta\\n'"

[views.v.actions]
enter = { run = 'echo enter {{id}}', mode = "handoff" }
open = { run = 'echo open {{id}}', mode = "handoff" }
"#,
    )
    .unwrap();
    let handoff = temp.path().join("handoff");
    let mut app = App::new(config, Some(handoff.clone()), Some("beta".into()));

    app.run().await.unwrap();

    assert!(!app.running);
    let script = std::fs::read_to_string(handoff).unwrap();
    assert!(script.contains("ITEM='beta'"), "got: {script}");
    assert!(script.contains("echo open 'beta'"), "got: {script}");
    assert!(!script.contains("echo enter"), "got: {script}");
}

#[tokio::test]
async fn a_confirmed_disabled_or_non_handoff_action_does_not_hold_the_startup_filter() {
    for view in [
        "default_action = \"asked\"",
        "default_action = \"enter\"\nstartup_single_match_action = false",
        "default_action = \"enter\"\nstartup_single_match_action = \"stay\"",
    ] {
        let (mut app, _temp) = startup_app("printf 'alpha\\n'; sleep 2", Some("alpha"), "", view);
        app.load_view();

        tokio::time::timeout(Duration::from_secs(1), app.await_direct_jump())
            .await
            .expect("await_direct_jump should not wait for the list command");

        assert!(app.view.listing);
    }
}

#[tokio::test]
async fn a_view_can_name_its_own_startup_single_match_action() {
    for view in [
        "default_action = \"enter\"\nstartup_single_match_action = \"other\"",
        "startup_single_match_action = \"other\"",
    ] {
        let (mut app, temp) = startup_app("printf 'alpha\\nbeta\\n'", Some("beta"), "", view);
        finish_list(&mut app).await;

        assert!(app.jump_to_only_match());
        assert!(!app.running);
        let script = std::fs::read_to_string(temp.path().join("handoff")).unwrap();
        assert!(script.contains("ITEM='beta'"), "got: {script}");
        assert!(script.contains("echo other 'beta'"), "got: {script}");
        assert!(!script.contains("echo enter"), "got: {script}");
    }
}

#[tokio::test]
async fn a_view_can_disable_the_startup_shortcut_even_when_the_default_is_on() {
    for top in ["", "startup_single_match_action = true\n"] {
        let (mut app, temp) = startup_app(
            "printf 'alpha\\nbeta\\n'",
            Some("beta"),
            top,
            "default_action = \"enter\"\nstartup_single_match_action = false",
        );
        finish_list(&mut app).await;

        assert!(!app.jump_to_only_match());
        assert!(app.running);
        assert!(!temp.path().join("handoff").exists());
        assert_eq!(app.filter_text(), "beta");
        assert!(!app.filtering);
        assert_eq!(app.selected, app.view.index_of("beta").unwrap());
    }
}

#[tokio::test]
async fn the_global_default_is_off_for_unset_views_unless_one_opts_in() {
    let (mut app, temp) = startup_app(
        "printf 'alpha\\nbeta\\n'",
        Some("beta"),
        "startup_single_match_action = false\n",
        "default_action = \"enter\"",
    );
    finish_list(&mut app).await;
    assert!(!app.jump_to_only_match());
    assert!(app.running);
    assert!(!temp.path().join("handoff").exists());
    assert_eq!(app.filter_text(), "beta");

    let (mut app, temp) = startup_app(
        "printf 'alpha\\nbeta\\n'",
        Some("beta"),
        "startup_single_match_action = false\n",
        "default_action = \"enter\"\nstartup_single_match_action = \"other\"",
    );
    finish_list(&mut app).await;
    assert!(app.jump_to_only_match());
    let script = std::fs::read_to_string(temp.path().join("handoff")).unwrap();
    assert!(script.contains("echo other 'beta'"), "got: {script}");

    // An explicit `true` keeps the absent-key behavior, running
    // `default_action`.
    let (mut app, temp) = startup_app(
        "printf 'alpha\\nbeta\\n'",
        Some("beta"),
        "startup_single_match_action = true\n",
        "default_action = \"enter\"",
    );
    finish_list(&mut app).await;
    assert!(app.jump_to_only_match());
    let script = std::fs::read_to_string(temp.path().join("handoff")).unwrap();
    assert!(script.contains("echo enter 'beta'"), "got: {script}");
}

#[tokio::test]
async fn the_global_veto_ignores_every_views_startup_action() {
    for view in [
        "default_action = \"enter\"",
        "default_action = \"enter\"\nstartup_single_match_action = \"other\"",
    ] {
        let (mut app, temp) = startup_app(
            "printf 'alpha\\nbeta\\n'",
            Some("beta"),
            "startup_single_match_action = true\ndisable_startup_single_match_action = true\n",
            view,
        );
        finish_list(&mut app).await;

        assert!(!app.jump_to_only_match());
        assert!(app.running);
        assert!(!temp.path().join("handoff").exists());
        assert_eq!(app.filter_text(), "beta");
        assert!(!app.filtering);
        assert_eq!(app.selected, app.view.index_of("beta").unwrap());
    }
}

#[tokio::test]
async fn the_cli_flag_disables_startup_actions_but_keeps_the_filter() {
    let (app, temp) = startup_app(
        "printf 'alpha\\nbeta\\n'",
        Some("beta"),
        "",
        "default_action = \"enter\"\nstartup_single_match_action = \"other\"",
    );
    let mut app = app.without_startup_actions();
    finish_list(&mut app).await;

    assert!(!app.jump_to_only_match());
    assert!(app.running);
    assert!(!temp.path().join("handoff").exists());
    assert_eq!(app.filter_text(), "beta");
    assert!(!app.filtering);
    assert_eq!(app.selected, app.view.index_of("beta").unwrap());
}

#[tokio::test]
async fn a_confirmed_startup_action_does_not_run_or_open_the_question() {
    for view in [
        "default_action = \"asked\"",
        "default_action = \"enter\"\nstartup_single_match_action = \"asked\"",
    ] {
        let (mut app, temp) = startup_app("printf 'alpha\\nbeta\\n'", Some("beta"), "", view);
        finish_list(&mut app).await;

        assert!(!app.jump_to_only_match());
        assert!(app.running);
        assert!(app.confirming.is_none());
        assert!(!temp.path().join("handoff").exists());
        assert_eq!(app.filter_text(), "beta");
        assert!(!app.filtering);
        assert_eq!(app.selected, app.view.index_of("beta").unwrap());
    }
}

#[tokio::test]
async fn a_non_handoff_startup_action_opens_the_tui() {
    let (mut app, temp) = startup_app(
        "printf 'alpha\\nbeta\\n'",
        Some("beta"),
        "",
        "default_action = \"enter\"\nstartup_single_match_action = \"stay\"",
    );
    finish_list(&mut app).await;

    assert!(!app.jump_to_only_match());
    assert!(app.running);
    assert!(app.pending_spawn.is_none());
    assert!(!temp.path().join("handoff").exists());
    assert_eq!(app.filter_text(), "beta");
    assert!(!app.filtering);
    assert_eq!(app.selected, app.view.index_of("beta").unwrap());
}

#[tokio::test]
async fn a_failing_list_command_does_not_run_the_startup_action() {
    let (mut app, temp) = startup_app(
        "printf 'beta\\n'; exit 1",
        Some("beta"),
        "",
        "default_action = \"enter\"",
    );
    finish_list(&mut app).await;

    assert!(app.error_log.is_some());
    assert!(!app.jump_to_only_match());
    assert!(app.running);
    assert!(!temp.path().join("handoff").exists());
    assert_eq!(app.filter_text(), "beta");
    assert_eq!(app.selected, app.view.index_of("beta").unwrap());
}

#[tokio::test]
async fn zero_or_several_startup_matches_open_the_tui_with_the_filter_applied() {
    let (mut app, temp) = startup_app(
        "printf 'beta\\nalpha\\n'",
        Some("a"),
        "",
        "default_action = \"enter\"",
    );
    finish_list(&mut app).await;

    assert!(!app.jump_to_only_match());
    assert!(app.running);
    assert_eq!(app.filtered_indices().len(), 2);
    assert_eq!(app.filter_text(), "a");
    assert!(!app.filtering);
    assert!(!app.searching);
    assert_eq!(app.selected, app.filtered_indices()[0]);
    assert!(!temp.path().join("handoff").exists());

    let (mut app, temp) = startup_app(
        "printf 'alpha\\nbeta\\n'",
        Some("zzz"),
        "",
        "default_action = \"enter\"",
    );
    finish_list(&mut app).await;

    assert!(!app.jump_to_only_match());
    assert!(app.running);
    assert!(app.filtered_indices().is_empty());
    assert_eq!(app.filter_text(), "zzz");
    assert!(!app.filtering);
    assert!(!app.searching);
    assert!(!temp.path().join("handoff").exists());
}

#[tokio::test]
async fn filtering_later_never_runs_an_action() {
    let (mut app, temp) = startup_app(
        "printf 'alpha\\nbeta\\n'",
        None,
        "",
        "default_action = \"enter\"",
    );
    finish_list(&mut app).await;

    app.handle_key(KeyEvent::from(KeyCode::Char('=')));
    assert!(app.filtering);
    for c in "beta".chars() {
        app.handle_key(KeyEvent::from(KeyCode::Char(c)));
    }
    assert_eq!(app.filter_text(), "beta");
    assert_eq!(app.filtered_indices().len(), 1);
    assert!(app.running);
    assert!(!temp.path().join("handoff").exists());

    app.handle_key(KeyEvent::from(KeyCode::Enter));
    assert!(!app.filtering);
    assert!(app.running);
    assert!(!temp.path().join("handoff").exists());
}

#[test]
fn handoff_quotes_listed_item_ids_as_shell_strings() {
    let temp = tempfile::tempdir().unwrap();
    let handoff_file = temp.path().join("handoff");
    let config = Config::from_str("[views.v.list]\ncommand = \"true\"\n").unwrap();
    let mut app = App::new(config, Some(handoff_file.clone()), None);

    app.handoff("repo's path", "repo's name", "z \"$ITEM\"");

    let script = std::fs::read_to_string(handoff_file).unwrap();
    assert!(script.contains("ITEM='repo'\\''s path'"));
    assert!(script.contains("ITEM_NAME='repo'\\''s name'"));
    assert!(script.ends_with("z \"$ITEM\"\n"));
}

#[test]
fn handoff_without_shell_integration_warns_and_stays_open() {
    let config = Config::from_str("[views.v.list]\ncommand = \"true\"\n").unwrap();
    let mut app = App::new(config, None, None);

    app.handoff("item", "Item", "echo hi");

    assert!(app.running);
    assert!(app.error_log.is_some());
    let (name, message) = app.errors.back().unwrap();
    assert_eq!(name, "Item");
    assert!(
        message.contains(r#"eval "$(portal --init zsh)""#),
        "got: {message}"
    );
}

#[test]
fn handoff_write_failure_warns_with_path_and_stays_open() {
    let temp = tempfile::tempdir().unwrap();
    let handoff_file = temp.path().join("missing").join("handoff");
    let config = Config::from_str("[views.v.list]\ncommand = \"true\"\n").unwrap();
    let mut app = App::new(config, Some(handoff_file.clone()), None);

    app.handoff("item", "Item", "echo hi");

    assert!(app.running);
    assert!(app.error_log.is_some());
    let (_, message) = app.errors.back().unwrap();
    assert!(
        message.contains(&handoff_file.display().to_string()),
        "got: {message}"
    );
    assert!(message.contains("writing handoff file"), "got: {message}");
}

#[test]
fn action_field_placeholders_are_shell_quoted() {
    let mut item = Item::new("pkg-1");
    item.set_value("name", serde_json::Value::String("package's name".into()));
    item.set_value("version", serde_json::Value::from(7));

    let command = interpolate_command("npm install {{name}}@{{version}}", &item).unwrap();

    assert_eq!(command, "npm install 'package'\\''s name'@'7'");
}

#[test]
fn action_field_placeholders_report_unknown_fields() {
    let item = Item::new("pkg-1");

    assert!(
        interpolate_command("upgrade {{unknown}}", &item)
            .unwrap_err()
            .to_string()
            .contains("no field")
    );
}

#[test]
fn view_actions_interpolate_current_item_fields() {
    let config = Config::from_str(
        r#"
[views.packages]
[views.packages.list]
command = "printf item"

[views.packages.actions]
install = { run = "npm install {{name}}@{{latest}}", mode = "foreground", refresh = "list" }

[views.packages.keybindings]
"i" = "install"
"#,
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    let mut item = Item::new("my-package");
    item.set_value("name", serde_json::Value::String("my-package".into()));
    item.set_value("latest", serde_json::Value::String("1.2.3".into()));
    app.view.items.push(item);
    app.recompute_cache();

    app.handle_key(KeyEvent::new(
        KeyCode::Char('i'),
        crossterm::event::KeyModifiers::NONE,
    ));

    let spawn = app.pending_spawn.expect("view action should be bound");
    let [(target, _)] = &spawn.rows[..] else {
        panic!("one row");
    };
    assert_eq!(target.command, "npm install 'my-package'@'1.2.3'");
    assert_eq!(target.item_id, "my-package");
    assert_eq!(target.item_name, "my-package");
    assert_eq!(spawn.refresh, Refresh::List);
}

#[tokio::test]
async fn view_keys_override_global_keys_only_while_their_view_is_active() {
    let config = Config::from_str(
        r#"
[views.alpha]
[views.alpha.list]
command = "true"
[views.alpha.actions]
act = { run = "x" }
to_beta = { view = "beta" }
[views.alpha.keybindings]
"q" = "act"
"b" = "to_beta"

[views.beta]
[views.beta.list]
command = "true"

[keybindings]
"q" = "quit"
"#,
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    let q = Key::from(KeyCode::Char('q'));
    assert!(matches!(app.keymap.get(&q), Some(Action::Shell { .. })));

    app.handle_key(KeyEvent::from(KeyCode::Char('b')));
    assert_eq!(app.view.name, "beta");

    assert_eq!(app.keymap.get(&q), Some(&Action::Quit));
}

#[test]
fn global_keys_bind_built_ins_and_the_active_views_actions() {
    let config = Config::from_str(
        r#"
[views.v.list]
command = "true"
[views.v.actions]
act = { run = "x" }
[views.v.keybindings]
"x" = "act"
[keybindings]
"g" = "act"
"h" = "help"
"#,
    )
    .unwrap();
    let app = App::new(config, None, None);
    assert!(matches!(
        app.keymap.get(&Key::from(KeyCode::Char('g'))),
        Some(Action::Shell { command, .. }) if command == "x"
    ));
    assert_eq!(
        app.keymap.get(&Key::from(KeyCode::Char('h'))),
        Some(&Action::Help)
    );
    assert!(matches!(
        app.keymap.get(&Key::from(KeyCode::Char('x'))),
        Some(Action::Shell { .. })
    ));
}

#[test]
fn global_inline_shell_bindings_resolve_through_keymaps_for_view() {
    let config = Config::from_str(
        r#"
[views.v.list]
command = "true"
[keybindings]
"s" = { shell = "echo hi", mode = "background" }
"#,
    )
    .unwrap();
    let app = App::new(config, None, None);
    let (global, own) = keymaps_for_view(&app.config, &app.view);
    assert!(matches!(
        global.get(&Key::from(KeyCode::Char('s'))),
        Some(Action::Shell { command, mode: ShellMode::Background, .. })
            if command == "echo hi"
    ));
    assert!(own.is_empty());
}

/// A config folder with these view files, loaded.
fn app_with(config: &str, files: &[(&str, &str)]) -> (tempfile::TempDir, App) {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join("views")).unwrap();
    for (name, views) in files {
        let toml: String = views
            .split_whitespace()
            .map(|view| format!("[views.{view}.list]\ncommand = \"printf {view}\"\n"))
            .collect();
        std::fs::write(temp.path().join(format!("views/{name}.toml")), toml).unwrap();
    }
    let path = temp.path().join("config.toml");
    std::fs::write(&path, config).unwrap();
    let app = App::new(Config::load(Some(path)).unwrap(), None, None);
    (temp, app)
}

fn press_all(app: &mut App, keys: &[KeyCode]) {
    for key in keys {
        app.handle_key(KeyEvent::from(*key));
    }
}

#[tokio::test]
async fn the_picker_opens_another_file_at_its_first_view() {
    let (_temp, mut app) = app_with(
        "default_view = \"git\"\n",
        &[("git", "branches worktrees"), ("other", "other")],
    );
    assert_eq!(app.view.name, "branches");

    press_all(&mut app, &[KeyCode::Char('v')]);
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.visible()[menu.selected].label, "git");
    press_all(
        &mut app,
        &[KeyCode::Char('o'), KeyCode::Char('t'), KeyCode::Enter],
    );
    assert!(app.menu.is_none());
    assert_eq!(app.view.name, "other");

    press_all(&mut app, &[KeyCode::Char('v')]);
    press_all(
        &mut app,
        &[KeyCode::Char('g'), KeyCode::Char('i'), KeyCode::Enter],
    );
    assert_eq!(app.view.name, "branches");

    press_all(&mut app, &[KeyCode::Char('v'), KeyCode::Down, KeyCode::Esc]);
    assert_eq!(app.view.name, "branches", "Esc cancels");
}

#[tokio::test]
async fn the_view_picker_shows_file_labels_and_opens_by_file_name() {
    let temp = tempfile::tempdir().unwrap();
    let views = temp.path().join("views");
    std::fs::create_dir(&views).unwrap();
    let write = |name: &str, contents: &str| {
        std::fs::write(views.join(format!("{name}.toml")), contents).unwrap();
    };
    write(
        "alpha",
        "label = \"Alpha File\"\n\
             [views.alpha]\nlabel = \"First View\"\n\
             [views.alpha.list]\ncommand = \"true\"\n",
    );
    write(
        "beta",
        "[views.beta]\nlabel = \"Beta View\"\n\
             [views.beta.list]\ncommand = \"true\"\n",
    );
    write("plain", "[views.plain.list]\ncommand = \"true\"\n");
    write(
        "blank",
        "label = \"   \"\n[views.blank.list]\ncommand = \"true\"\n",
    );
    write("broken", "not toml [");
    let config_path = temp.path().join("config.toml");
    std::fs::write(&config_path, "default_view = \"alpha\"\n").unwrap();
    let mut app = App::new(Config::load(Some(config_path)).unwrap(), None, None);

    press(&mut app, KeyCode::Char('v'));
    let menu = app.menu.as_ref().unwrap();
    let labels: Vec<&str> = menu
        .visible()
        .into_iter()
        .map(|entry| entry.label.as_str())
        .collect();
    assert_eq!(
        labels,
        [
            "Alpha File",
            "Beta View",
            "blank",
            "Outdated Homebrew packages",
            "broken",
            "Directories",
            "Outdated global npm packages",
            "plain",
            "Repositories"
        ]
    );
    assert_eq!(menu.selected, 0, "the current file is selected by name");

    // Filtering matches the label or the file name; choosing opens by name.
    type_keys(&mut app, "Beta");
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.visible().len(), 1);
    assert_eq!(menu.visible()[0].label, "Beta View");
    press(&mut app, KeyCode::Enter);
    assert!(app.menu.is_none());
    assert_eq!(app.view.name, "beta");
    assert_eq!(app.view.file, "beta");

    // A broken file falls back to its name in the picker.
    press(&mut app, KeyCode::Char('v'));
    type_keys(&mut app, "broken");
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.visible().len(), 1);
    assert_eq!(menu.visible()[0].label, "broken");
}

#[tokio::test]
async fn the_view_picker_filters_by_label_or_file_name() {
    let temp = tempfile::tempdir().unwrap();
    let views = temp.path().join("views");
    std::fs::create_dir(&views).unwrap();
    std::fs::write(
        views.join("git.toml"),
        "label = \"Branches\"\n[views.git.list]\ncommand = \"true\"\n",
    )
    .unwrap();
    let config_path = temp.path().join("config.toml");
    std::fs::write(&config_path, "default_view = \"git\"\n").unwrap();
    let mut app = App::new(Config::load(Some(config_path)).unwrap(), None, None);

    press(&mut app, KeyCode::Char('v'));
    type_keys(&mut app, "git");
    let menu = app.menu.as_ref().unwrap();
    let visible = menu.visible();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].label, "Branches");
    assert!(matches!(&visible[0].target, MenuTarget::View(name) if name == "git"));

    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('v'));
    type_keys(&mut app, "Branches");
    let menu = app.menu.as_ref().unwrap();
    let visible = menu.visible();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].label, "Branches");
    assert!(matches!(&visible[0].target, MenuTarget::View(name) if name == "git"));
}

#[tokio::test]
async fn the_view_picker_shows_the_label_of_a_file_opened_by_path() {
    let temp = tempfile::tempdir().unwrap();
    let elsewhere = temp.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    let config_path = temp.path().join("config.toml");
    std::fs::write(&config_path, "").unwrap();
    let view_path = elsewhere.join("custom.toml");
    std::fs::write(
        &view_path,
        "label = \"Path File\"\n[views.custom.list]\ncommand = \"true\"\n",
    )
    .unwrap();
    let config = Config::load_view(Some(config_path), Some(view_path.to_str().unwrap())).unwrap();
    let mut app = App::new(config, None, None);

    press(&mut app, KeyCode::Char('v'));
    let menu = app.menu.as_ref().unwrap();
    let current = &menu.visible()[menu.selected];
    assert_eq!(current.label, "Path File");
    assert!(matches!(&current.target, MenuTarget::View(name) if name == "custom"));
    assert_eq!(current.view_origin(), Some(ViewOrigin::Yours));

    press(&mut app, KeyCode::Tab);
    assert_eq!(app.menu.as_ref().unwrap().active_tab, 0);
    let yours = picker_entries(&app);
    assert_eq!(picker_names(&yours), ["custom"]);
    assert_eq!(yours[0].1, "Path File");
    assert_eq!(yours[0].2, ViewOrigin::Yours);
}

/// An app started on `start` with these raw view files in its config folder.
fn picker_app(files: &[(&str, &str)], start: &str) -> (tempfile::TempDir, App) {
    let temp = tempfile::tempdir().unwrap();
    let views = temp.path().join("views");
    std::fs::create_dir(&views).unwrap();
    for (name, contents) in files {
        std::fs::write(views.join(format!("{name}.toml")), contents).unwrap();
    }
    let config_path = temp.path().join("config.toml");
    std::fs::write(&config_path, format!("default_view = \"{start}\"\n")).unwrap();
    let app = App::new(Config::load(Some(config_path)).unwrap(), None, None);
    (temp, app)
}

fn picker_entries(app: &App) -> Vec<(String, String, ViewOrigin)> {
    app.menu
        .as_ref()
        .unwrap()
        .visible()
        .into_iter()
        .map(|entry| {
            let MenuTarget::View(name) = &entry.target else {
                panic!("the view picker lists view targets");
            };
            (
                name.clone(),
                entry.label.clone(),
                entry.view_origin().expect("a view entry has an origin"),
            )
        })
        .collect()
}

fn picker_names(entries: &[(String, String, ViewOrigin)]) -> Vec<&str> {
    entries.iter().map(|(name, _, _)| name.as_str()).collect()
}

#[test]
fn the_view_picker_tabs_split_yours_built_in_and_all_with_shadowing() {
    let (_temp, mut app) = picker_app(
        &[
            (
                "git",
                "label = \"Branches\"\n[views.git.list]\ncommand = \"true\"\n",
            ),
            ("plain", "[views.plain.list]\ncommand = \"true\"\n"),
            (
                "dirs",
                "label = \"My Directories\"\n[views.dirs.list]\ncommand = \"true\"\n",
            ),
        ],
        "git",
    );

    press(&mut app, KeyCode::Char('v'));
    let menu = app.menu.as_ref().unwrap();
    let labels: Vec<&str> = menu.tabs.iter().map(|tab| tab.label).collect();
    assert_eq!(labels, ["Yours", "Built-in", "All"]);
    assert_eq!(menu.active_tab, 2, "All shows by default");

    let all = picker_entries(&app);
    assert_eq!(
        picker_names(&all),
        ["brew", "dirs", "git", "npm-global", "plain", "repos"]
    );
    let entry = |name: &str| {
        all.iter()
            .find(|(entry, _, _)| entry == name)
            .expect("the view is listed")
    };
    assert_eq!(entry("git").1, "Branches");
    assert_eq!(entry("git").2, ViewOrigin::Yours);
    assert_eq!(entry("dirs").1, "My Directories");
    assert_eq!(
        entry("dirs").2,
        ViewOrigin::Yours,
        "your file replaces the built-in"
    );
    assert_eq!(entry("repos").2, ViewOrigin::Builtin);

    press(&mut app, KeyCode::Tab);
    assert_eq!(
        app.menu.as_ref().unwrap().active_tab,
        0,
        "Tab wraps from All to Yours"
    );
    let yours = picker_entries(&app);
    assert_eq!(picker_names(&yours), ["dirs", "git", "plain"]);
    assert!(
        yours
            .iter()
            .all(|(_, _, origin)| *origin == ViewOrigin::Yours)
    );

    press(&mut app, KeyCode::Tab);
    assert_eq!(app.menu.as_ref().unwrap().active_tab, 1);
    let builtin = picker_entries(&app);
    assert_eq!(
        picker_names(&builtin),
        ["brew", "npm-global", "repos"],
        "the shadowed built-in is not listed"
    );
    assert!(
        builtin
            .iter()
            .all(|(_, _, origin)| *origin == ViewOrigin::Builtin)
    );

    press(&mut app, KeyCode::Tab);
    assert_eq!(app.menu.as_ref().unwrap().active_tab, 2);
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.menu.as_ref().unwrap().active_tab, 0);
    press(&mut app, KeyCode::BackTab);
    assert_eq!(
        app.menu.as_ref().unwrap().active_tab,
        2,
        "BackTab wraps backwards from Yours to All"
    );
    press(&mut app, KeyCode::BackTab);
    assert_eq!(app.menu.as_ref().unwrap().active_tab, 1);
    app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::SHIFT));
    assert_eq!(
        app.menu.as_ref().unwrap().active_tab,
        0,
        "Tab with Shift goes backwards too"
    );
}

#[test]
fn switching_view_picker_tabs_keeps_the_query_and_resets_selection() {
    let (_temp, mut app) = picker_app(
        &[(
            "reports",
            "label = \"Reports\"\n[views.reports.list]\ncommand = \"true\"\n",
        )],
        "reports",
    );

    press(&mut app, KeyCode::Char('v'));
    type_keys(&mut app, "repo");
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.query, "repo");
    assert_eq!(menu.selected, 0);
    let entries = picker_entries(&app);
    let names = picker_names(&entries);
    assert_eq!(names.len(), 2, "both Reports and Repositories match");
    assert!(names.contains(&"reports"));
    assert!(names.contains(&"repos"));

    press(&mut app, KeyCode::Down);
    assert_eq!(app.menu.as_ref().unwrap().selected, 1);

    press(&mut app, KeyCode::Tab);
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.active_tab, 0);
    assert_eq!(menu.query, "repo", "the typed query stays");
    assert_eq!(menu.selected, 0, "the selection goes back to the top");
    assert_eq!(picker_names(&picker_entries(&app)), ["reports"]);

    press(&mut app, KeyCode::BackTab);
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.active_tab, 2);
    assert_eq!(menu.query, "repo");
    assert_eq!(menu.selected, 0);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.menu.as_ref().unwrap().selected, 1);

    press(&mut app, KeyCode::BackTab);
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.active_tab, 1);
    assert_eq!(menu.query, "repo");
    assert_eq!(menu.selected, 0);
    assert_eq!(picker_names(&picker_entries(&app)), ["repos"]);
}

#[test]
fn the_view_picker_shows_its_source_and_stable_name_when_they_differ() {
    let (_temp, mut app) = picker_app(
        &[
            (
                "git",
                "label = \"Branches\"\n[views.git.list]\ncommand = \"true\"\n",
            ),
            ("plain", "[views.plain.list]\ncommand = \"true\"\n"),
        ],
        "dirs",
    );
    press(&mut app, KeyCode::Char('v'));
    let menu = app.menu.as_ref().unwrap();
    let notes = |name: &str| {
        menu.visible()
            .into_iter()
            .find(|entry| matches!(&entry.target, MenuTarget::View(view) if view == name))
            .unwrap()
            .notes()
    };
    assert_eq!(notes("git"), ["yours", "git"]);
    assert_eq!(
        notes("plain"),
        ["yours"],
        "the stable name isn't repeated when it is the label"
    );
    assert_eq!(notes("repos"), ["built-in", "repos"]);
    assert_eq!(notes("dirs"), ["built-in", "dirs", "(current)"]);

    use ratatui::Terminal;
    let screen = |width: u16| {
        let mut terminal = Terminal::new(TestBackend::new(width, 20)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..20)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let wide = screen(70);
    assert!(wide.contains("Yours"), "{wide}");
    assert!(wide.contains("Built-in"), "{wide}");
    assert!(wide.contains("[All]"), "the active tab is marked: {wide}");
    assert!(wide.contains("yours · git"), "{wide}");
    assert!(wide.contains("built-in · repos"), "{wide}");
    assert!(
        wide.contains("Outdated Homebrew packages  built-in · brew"),
        "a long label and its notes fit: {wide}"
    );

    let narrow = screen(24);
    assert!(
        narrow.contains("[All]"),
        "the active tab marker stays visible on a narrow terminal: {narrow}"
    );
    assert!(
        narrow.contains('…'),
        "a long entry is visibly truncated when it cannot fit: {narrow}"
    );
}

#[tokio::test]
async fn the_view_picker_opens_by_stable_name_from_a_tab() {
    let (_temp, mut app) = picker_app(
        &[
            (
                "git",
                "label = \"Branches\"\n[views.git.list]\ncommand = \"true\"\n",
            ),
            (
                "notes",
                "label = \"Notes\"\n[views.notes.list]\ncommand = \"true\"\n",
            ),
        ],
        "notes",
    );

    press(&mut app, KeyCode::Char('v'));
    press(&mut app, KeyCode::Tab);
    type_keys(&mut app, "git");
    let menu = app.menu.as_ref().unwrap();
    let visible = menu.visible();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].label, "Branches");
    assert!(matches!(&visible[0].target, MenuTarget::View(name) if name == "git"));

    press(&mut app, KeyCode::Enter);
    assert!(app.menu.is_none());
    assert_eq!(app.view.file, "git");
}

#[tokio::test]
async fn only_the_view_and_action_pickers_have_tabs() {
    let (mut app, _temp) = listed_menu_app("").await;
    press(&mut app, KeyCode::Char('a'));
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(
        menu.tabs.iter().map(|tab| tab.label).collect::<Vec<_>>(),
        ["Item", "View", "Global", "All"]
    );
    assert_eq!(menu.active_tab, 3);
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.menu.as_ref().unwrap().active_tab, 0);

    press(&mut app, KeyCode::Esc);
    let mut app = themed_app();
    press(&mut app, KeyCode::Char('t'));
    let menu = app.menu.as_ref().unwrap();
    assert!(menu.tabs.is_empty(), "the theme picker stays single-list");
    press(&mut app, KeyCode::Tab);
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.active_tab, 0);
    assert_eq!(menu.query, "");
}

fn ctrl(app: &mut App, c: char) {
    app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
}

/// Settings for the tests of keys that act on the filter and views.
const BOUND: &str = r#"
default_view = "git"
[keybindings]
"j" = "navigate_down"
"q" = "quit"
"=" = "filter"
"<Esc>" = "clear_filter"
"<C-c>" = "clear_filter"
"[" = "back"
"]" = "forward"
"#;

#[tokio::test]
async fn a_ctrl_key_is_not_its_letter() {
    let (_temp, mut app) = app_with(BOUND, &[("git", "branches")]);

    ctrl(&mut app, 'q');
    assert!(app.running);
    press(&mut app, KeyCode::Char('q'));
    assert!(!app.running);
}

#[tokio::test]
async fn the_filter_is_cleared_by_its_binding_and_quit_only_quits() {
    let (_temp, mut app) = app_with(BOUND, &[("git", "branches")]);
    let keys = [KeyCode::Char('='), KeyCode::Char('q'), KeyCode::Char('x')];

    press_all(&mut app, &keys);
    assert_eq!(app.filter_text(), "qx", "typed characters are text");
    ctrl(&mut app, 'c');
    assert_eq!((app.filter_text(), app.filtering), ("", false));

    press_all(&mut app, &keys);
    press_all(&mut app, &[KeyCode::Enter, KeyCode::Esc]);
    assert_eq!(app.filter_text(), "");

    press_all(&mut app, &keys);
    press_all(&mut app, &[KeyCode::Enter, KeyCode::Char('q')]);
    assert!(!app.running);
}

#[tokio::test]
async fn back_and_forward_restore_each_view_as_it_was_left() {
    let (_temp, mut app) = app_with(BOUND, &[("git", "branches"), ("other", "other")]);
    for id in ["one", "two", "three"] {
        app.view.upsert_item(Item::new(id));
    }
    // Stands in for a load, so that returning doesn't start one.
    app.view.status_tx = Some(updates::channel(&app.view.wake).0);
    app.recompute_cache();
    press(&mut app, KeyCode::Char('j'));
    assert_eq!(app.view.items[app.selected].id, "two");
    press_all(
        &mut app,
        &[
            KeyCode::Char('='),
            KeyCode::Char('t'),
            KeyCode::Enter,
            KeyCode::Char('j'),
        ],
    );
    assert_eq!(app.view.items[app.selected].id, "three");

    press_all(&mut app, &[KeyCode::Char('['), KeyCode::Char(']')]);
    assert_eq!(app.view.name, "branches", "there is nowhere to go yet");
    app.open_view("other");
    assert_eq!((app.view.name.as_str(), app.filter_text()), ("other", ""));

    press(&mut app, KeyCode::Char('['));
    assert_eq!(
        (app.view.name.as_str(), app.filter_text()),
        ("branches", "t")
    );
    assert_eq!(app.view.items[app.selected].id, "three");
    press(&mut app, KeyCode::Char(']'));
    assert_eq!(app.view.name, "other");
}

/// A file whose first view lists repositories and can go to views about one.
const REPOS: &str = r#"
[views.repos.list]
command = "true"
[views.repos.actions]
branches = { view = "branches", with = { repo = '{item.path}' }, help = "Its branches" }
bare = { view = "tags" }
[views.repos.keybindings]
"b" = "branches"
"t" = "bare"

[views.branches.list]
command = "true"
[views.branches.vars]
repo = "."
untouched = "x"
[views.branches.actions]
commits = { view = "commits" }
other = { view = "elsewhere" }
up = { view = "branches", with = { repo = '{vars.repo + "/.."}' } }
pin = { view = "commits", with = { repo = "/pinned" } }
[views.branches.keybindings]
"c" = "commits"
"o" = "other"
"u" = "up"
"p" = "pin"

[views.commits.list]
command = "true"
[views.commits.vars]
repo = "."

[views.elsewhere.list]
command = "true"

[views.tags.list]
command = "true"

[keybindings]
"j" = "navigate_down"
"[" = "back"
"]" = "forward"
"a" = "action_menu"
"#;

/// An app on `REPOS`, listing these repositories by path.
fn app_on_repos(paths: &[&str]) -> App {
    let mut app = App::new(Config::from_str(REPOS).unwrap(), None, None);
    for path in paths {
        let mut item = Item::new(*path);
        item.set_value("path", serde_json::Value::String((*path).into()));
        app.view.upsert_item(item);
    }
    app.recompute_cache();
    app
}

fn args(app: &App) -> Vec<(&str, &str)> {
    app.view
        .args
        .iter()
        .map(|(var, value)| (var.as_str(), value.as_str()))
        .collect()
}

#[tokio::test]
async fn going_to_a_view_hands_it_values_from_the_current_item() {
    let mut app = app_on_repos(&["/code/one", "/code/two"]);
    press_all(&mut app, &[KeyCode::Char('j'), KeyCode::Char('b')]);

    assert_eq!(app.view.name, "branches");
    assert_eq!(args(&app), [("repo", "/code/two")]);
    let env = |name: &str| {
        app.view
            .env()
            .into_iter()
            .find(|(var, _)| var == name)
            .map(|(_, value)| value)
    };
    let repo = env("repo");
    assert_eq!(
        repo.as_deref(),
        Some("/code/two"),
        "stands in for the default"
    );
    assert_eq!(
        env("untouched").as_deref(),
        Some("x"),
        "the rest keep theirs"
    );
    assert!(app.keymap.contains_key(&Key::from(KeyCode::Char('c'))));
}

#[tokio::test]
async fn the_title_bar_says_what_a_view_was_opened_with() {
    let mut app = app_on_repos(&["/code/one"]);
    assert_eq!(ui::bar::view_title(&app, 1), "repos · 1");

    press(&mut app, KeyCode::Char('b'));

    assert_eq!(ui::bar::view_title(&app, 0), "branches: /code/one · 0+");
}

#[tokio::test]
async fn a_long_title_gives_up_the_start_of_what_the_view_was_opened_with() {
    let mut app = app_on_repos(&["/home/someone/code/portal/src/ui"]);
    press(&mut app, KeyCode::Char('b'));
    app.view.whole = true;
    let width = |text: &str| ratatui::text::Line::from(text).width();

    let room = |cells| ui::bar::view_title_within(&app, 7, cells);
    assert_eq!(
        room(80),
        "branches: /home/someone/code/portal/src/ui · 0",
        "when it fits it is whole"
    );
    let short = room(30);
    assert_eq!(
        short, "branches: …e/portal/src/ui · 0",
        "cut to fit, whole cells"
    );
    assert!(width(&short) <= 30, "{short}");
    assert!(short.ends_with("/src/ui · 0"), "the count stays: {short}");
    // With no room to say anything of it, the label goes next, and then
    // the counts stand alone.
    assert_eq!(room(8), "bra… · 0");
    assert_eq!(room(4), "0");
}

#[tokio::test]
async fn a_goto_with_nothing_to_hand_over_needs_no_item() {
    let mut app = app_on_repos(&[]);
    press(&mut app, KeyCode::Char('t'));

    assert_eq!(app.view.name, "tags");
    assert!(app.view.args.is_empty());
}

#[tokio::test]
async fn a_goto_without_the_field_it_names_stays_put_and_says_so() {
    let mut app = app_on_repos(&[]);
    let mut item = Item::new("no path");
    item.set_value("name", serde_json::Value::String("no path".into()));
    app.view.upsert_item(item);
    app.recompute_cache();

    press(&mut app, KeyCode::Char('b'));

    assert_eq!(app.view.name, "repos");
    assert!(app.error_log.is_some());
    let (name, message) = app.errors.back().unwrap();
    assert_eq!(name, "branches");
    assert!(message.starts_with("with.repo: gave no value"), "{message}");
}

#[tokio::test]
async fn a_goto_that_reads_the_item_needs_one() {
    let mut app = app_on_repos(&[]);

    press(&mut app, KeyCode::Char('b'));

    assert_eq!(app.view.name, "repos");
    assert!(
        app.errors.is_empty(),
        "there is no current item, so nothing is said"
    );
}

#[tokio::test]
async fn a_goto_can_work_out_a_value_from_the_vars_of_the_view_it_leaves() {
    let mut app = app_on_repos(&["/code/one"]);

    // Going up needs no item: it reads what `branches` was opened with.
    press(&mut app, KeyCode::Char('b'));
    press(&mut app, KeyCode::Char('u'));
    assert_eq!(app.view.name, "branches");
    assert_eq!(args(&app), [("repo", "/code/one/..")]);

    // Each time it reads what it was opened with, not the default.
    press(&mut app, KeyCode::Char('u'));
    assert_eq!(args(&app), [("repo", "/code/one/../..")]);
}

#[tokio::test]
async fn a_goto_can_hand_over_text_as_it_is() {
    let mut app = app_on_repos(&["/code/one"]);
    press_all(&mut app, &[KeyCode::Char('b'), KeyCode::Char('p')]);

    assert_eq!(app.view.name, "commits");
    assert_eq!(args(&app), [("repo", "/pinned")]);
}

#[tokio::test]
async fn values_carry_to_the_views_that_declare_them_and_no_others() {
    let mut app = app_on_repos(&["/code/one"]);
    press_all(&mut app, &[KeyCode::Char('b'), KeyCode::Char('c')]);
    assert_eq!(app.view.name, "commits");
    assert_eq!(args(&app), [("repo", "/code/one")]);

    press_all(&mut app, &[KeyCode::Char('['), KeyCode::Char('o')]);
    assert_eq!(app.view.name, "elsewhere");
    assert!(app.view.args.is_empty(), "it declares no `repo` to fill");
}

#[tokio::test]
async fn back_and_forward_return_to_a_view_with_what_it_was_opened_with() {
    let mut app = app_on_repos(&["/code/one"]);
    press(&mut app, KeyCode::Char('b'));
    // Stands in for what the view listed.
    app.view.upsert_item(Item::new("a branch"));

    press(&mut app, KeyCode::Char('['));
    assert_eq!((app.view.name.as_str(), app.view.args.len()), ("repos", 0));
    press(&mut app, KeyCode::Char(']'));
    assert_eq!(app.view.name, "branches");
    assert_eq!(args(&app), [("repo", "/code/one")]);
    assert_eq!(app.view.items.len(), 1, "as it was left, not listed again");
}

#[tokio::test]
async fn going_to_a_view_lists_it_afresh() {
    let mut app = app_on_repos(&["/code/one"]);
    press(&mut app, KeyCode::Char('b'));
    app.view.upsert_item(Item::new("a branch"));
    press(&mut app, KeyCode::Char('['));

    press(&mut app, KeyCode::Char('b'));

    assert_eq!(app.view.name, "branches");
    assert!(app.view.items.is_empty(), "the old one was let go");
    let places = |app: &App, view: &str| {
        app.other_views
            .iter()
            .filter(|other| other.name == view)
            .count()
    };
    assert_eq!(places(&app, "branches"), 0, "and not kept beside it");
}

#[tokio::test]
async fn views_opened_with_values_are_let_go_once_history_forgets_them() {
    let mut app = app_on_repos(&["/code/one", "/code/two"]);
    press(&mut app, KeyCode::Char('b'));
    press(&mut app, KeyCode::Char('['));
    let kept = |app: &App| {
        app.other_views
            .iter()
            .filter(|view| !view.args.is_empty())
            .count()
    };
    assert_eq!(kept(&app), 1, "forward still leads to it");

    press_all(&mut app, &[KeyCode::Char('j'), KeyCode::Char('b')]);

    assert_eq!(args(&app), [("repo", "/code/two")]);
    assert_eq!(
        kept(&app),
        0,
        "going somewhere new dropped what was forward"
    );
    assert!(app.forward.is_empty());
    press(&mut app, KeyCode::Char('['));
    assert_eq!(app.view.name, "repos");
    assert_eq!(kept(&app), 1, "the one just left is still a way forward");
}

/// A file whose first view can go to a list of letters, with the cursor on one.
const LETTERS: &str = r#"
[views.repos.list]
command = "true"
[views.repos.actions]
at_c = { view = "letters", select = "c" }
at_item = { view = "letters", select = '{item.path}' }
at_none = { view = "letters", select = '{item.nothing}' }
at_nowhere = { view = "letters", select = "zzz" }
at_root = { view = "letters", select = '{absolute(vars.where)}' }
[views.repos.vars]
where = "/a/b/../c"
[views.repos.keybindings]
"c" = "at_c"
"i" = "at_item"
"n" = "at_none"
"z" = "at_nowhere"
"r" = "at_root"

[views.letters.list]
command = "printf 'a\\nb\\nc\\nd\\n/a/c\\n'"
"#;

/// An app on `LETTERS`, with one repository to select from.
fn app_on_letters() -> App {
    let mut app = App::new(Config::from_str(LETTERS).unwrap(), None, None);
    let mut item = Item::new("/code/one");
    item.set_value("path", serde_json::Value::String("d".into()));
    app.view.upsert_item(item);
    app.recompute_cache();
    app
}

fn selected_id(app: &App) -> Option<&str> {
    app.current_item().map(|item| item.id.as_str())
}

#[tokio::test]
async fn a_goto_puts_the_cursor_on_the_item_it_selects_once_the_list_has_it() {
    let mut app = app_on_letters();

    press(&mut app, KeyCode::Char('c'));
    assert_eq!(app.view.name, "letters");
    assert!(app.view.items.is_empty(), "nothing is listed yet");
    wait_for_lists(&mut app).await;

    assert_eq!(selected_id(&app), Some("c"));
    assert!(app.selection_moved);
    assert!(app.view.sought.is_none(), "it was asked for once");
}

#[tokio::test]
async fn what_a_goto_selects_can_come_from_the_item_or_the_vars() {
    let mut app = app_on_letters();
    press(&mut app, KeyCode::Char('i'));
    wait_for_lists(&mut app).await;
    assert_eq!(selected_id(&app), Some("d"));

    // `absolute` works out `..`, and where Portal is for a relative path.
    let mut app = app_on_letters();
    press(&mut app, KeyCode::Char('r'));
    wait_for_lists(&mut app).await;
    assert_eq!(selected_id(&app), Some("/a/c"));
}

#[tokio::test]
async fn a_selection_nothing_matches_leaves_the_cursor_at_the_top() {
    for key in ['z', 'n'] {
        let mut app = app_on_letters();

        press(&mut app, KeyCode::Char(key));
        wait_for_lists(&mut app).await;

        assert_eq!(app.view.name, "letters", "{key}: it still went there");
        assert_eq!(selected_id(&app), Some("a"), "{key}");
        assert!(!app.selection_moved, "{key}");
        assert!(app.view.sought.is_none(), "{key}: and let it go");
        assert!(app.errors.is_empty(), "{key}: nothing was wrong");
    }
}

#[tokio::test]
async fn a_cursor_the_user_moved_is_left_where_it_is() {
    let mut app = app_on_letters();
    press(&mut app, KeyCode::Char('c'));
    app.selection_moved = true;
    app.selected = 0;
    app.view.upsert_item(Item::new("a"));

    app.want_rows();
    app.apply_select();

    assert_eq!(app.selected, 0);
    assert!(app.view.sought.is_none());
}

#[tokio::test]
async fn going_to_the_view_already_on_screen_does_nothing() {
    let mut app = app_on_repos(&["/code/one"]);
    press(&mut app, KeyCode::Char('b'));
    let depth = app.back.len();

    app.goto(
        "branches",
        &BTreeMap::from([("repo".into(), "{item.path}".into())]),
        None,
    );

    assert_eq!(app.back.len(), depth);
}

#[tokio::test]
async fn history_keeps_only_the_most_recent_places() {
    let mut app = app_on_repos(&["/code/one"]);
    for _ in 0..MAX_HISTORY + 10 {
        let view = if app.view.name == "tags" {
            "repos"
        } else {
            "tags"
        };
        app.goto(view, &BTreeMap::new(), None);
    }
    assert_eq!(app.back.len(), MAX_HISTORY);
}

#[tokio::test]
async fn the_action_menu_lists_a_goto_with_its_help_and_key() {
    let mut app = app_on_repos(&["/code/one"]);
    press(&mut app, KeyCode::Char('a'));

    let menu = app.menu.as_ref().unwrap();
    let entry = menu
        .visible()
        .into_iter()
        .find(|entry| entry.label == "Its branches")
        .expect("the goto is offered");
    assert_eq!(entry.keys, "b");

    // Choosing it from the menu goes there, as its key does.
    press_all(
        &mut app,
        &[KeyCode::Char('I'), KeyCode::Char('t'), KeyCode::Enter],
    );
    assert_eq!(app.view.name, "branches");
}

#[tokio::test]
async fn a_view_that_cannot_open_is_reported() {
    let (temp, mut app) = app_with("default_view = \"git\"\n", &[("git", "branches")]);
    std::fs::write(temp.path().join("views/broken.toml"), "not toml [").unwrap();

    press_all(
        &mut app,
        &[KeyCode::Char('v'), KeyCode::Char('b'), KeyCode::Char('r')],
    );
    press_all(&mut app, &[KeyCode::Char('o'), KeyCode::Enter]);

    assert_eq!(app.view.name, "branches");
    assert!(app.error_log.is_some());
    assert_eq!(app.errors.len(), 1);
}

#[tokio::test]
async fn reload_lists_a_command_view_items_again() {
    let temp = tempfile::tempdir().unwrap();
    let version_file = temp.path().join("version");
    std::fs::write(&version_file, "v1\n").unwrap();
    let config = Config::from_str(&format!(
        "[views.version.list]\ncommand = \"cat {}\"\n\
             [keybindings]\n\"L\" = \"reload\"\n",
        version_file.display()
    ))
    .unwrap();
    let mut app = App::new(config, None, None);

    app.load_view();
    wait_for_lists(&mut app).await;
    assert_eq!(app.view.items[0].text("name"), Some("v1"));

    std::fs::write(&version_file, "v2\n").unwrap();
    app.handle_key(KeyEvent::from(KeyCode::Char('L')));
    wait_for_lists(&mut app).await;

    assert_eq!(app.view.items.len(), 1);
    assert_eq!(app.view.items[0].text("name"), Some("v2"));
}

#[test]
fn command_view_handoff_uses_item_id_when_path_field_is_absent() {
    let config = Config::from_str(
        r#"
[views.directories]
default_action = "enter"
[views.directories.list]
command = "printf item"
[views.directories.actions]
enter = { run = 'z "$ITEM"', mode = "handoff" }

[keybindings]
"<Enter>" = "default_action"
"#,
    )
    .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let handoff_file = temp.path().join("handoff");
    let mut app = App::new(config, Some(handoff_file.clone()), None);
    let mut item = Item::new("/tmp/repo's directory");
    item.set_value("name", serde_json::Value::String("repo's directory".into()));
    app.view.items.push(item);
    app.recompute_cache();

    app.handle_key(KeyEvent::new(
        KeyCode::Enter,
        crossterm::event::KeyModifiers::NONE,
    ));

    let script = std::fs::read_to_string(handoff_file).unwrap();
    assert!(script.contains("ITEM='/tmp/repo'\\''s directory'"));
    assert!(script.contains("ITEM_NAME='repo'\\''s directory'"));
}

#[tokio::test]
async fn a_view_loads_when_first_shown_and_keeps_its_results() {
    let temp = tempfile::tempdir().unwrap();
    let runs = temp.path().join("runs");
    let list = |name: &str| format!("echo {name} >> '{}'; echo {name}", runs.display());
    let config = Config::from_str(&format!(
        r#"
[views.alpha.list]
command = """{}"""
[views.alpha.actions]
to_beta = {{ view = "beta" }}
[views.alpha.keybindings]
"b" = "to_beta"

[views.beta.list]
command = """{}"""

[keybindings]
"[" = "back"
"]" = "forward"
"#,
        list("alpha"),
        list("beta"),
    ))
    .unwrap();
    let ran = || std::fs::read_to_string(&runs).unwrap();
    let mut app = App::new(config, None, None);

    app.load_view();
    wait_for_lists(&mut app).await;
    assert_eq!(ran(), "alpha\n");
    assert!(app.other_views.is_empty(), "beta waits until it's shown");

    press(&mut app, KeyCode::Char('b'));
    wait_for_lists(&mut app).await;
    assert_eq!(app.view.items[0].text("name"), Some("beta"));

    press_all(&mut app, &[KeyCode::Char('['), KeyCode::Char(']')]);
    wait_for_lists(&mut app).await;
    assert_eq!(app.view.items[0].text("name"), Some("beta"));
    assert_eq!(
        ran(),
        "alpha\nbeta\n",
        "going back and forward lists nothing"
    );
}

#[test]
fn worker_updates_are_scoped_to_their_view() {
    let config = Config::from_str(
        r#"
[views.alpha]
[views.alpha.list]
command = "true"

[views.beta]
[views.beta.list]
command = "true"
"#,
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    let beta = Location {
        file: app.view.file.clone(),
        view: "beta".into(),
        args: Vec::new(),
    };
    let beta = app.instantiate(&beta).unwrap();
    app.other_views.push(beta);
    app.view.upsert_item(Item::new("same-id"));
    app.other_views[0].upsert_item(Item::new("same-id"));

    let patch = |branch: &str| {
        let mut item = Item::new("same-id");
        item.set_value("branch", serde_json::Value::String(branch.into()));
        StatusUpdate::ListItem { item }
    };
    let (active_tx, active_rx) = tokio::sync::mpsc::unbounded_channel();
    let (other_tx, other_rx) = tokio::sync::mpsc::unbounded_channel();
    app.view.list_rx = Some(active_rx);
    app.other_views[0].list_rx = Some(other_rx);
    active_tx.send(patch("main")).unwrap();
    other_tx.send(patch("work")).unwrap();
    app.drain_status();

    assert_eq!(app.view.items[0].text("branch"), Some("main"));
    assert_eq!(app.other_views[0].items[0].text("branch"), Some("work"));
}

// ── filtered_indices ─────────────────────────────────────────────

#[test]
fn filter_empty_returns_all() {
    let app = app_with_repos(&[
        ("alpha", "/home/user/code/alpha"),
        ("beta", "/home/user/code/beta"),
        ("gamma", "/home/user/code/gamma"),
    ]);
    assert_eq!(app.filtered_indices(), [0usize, 1, 2]);
}

#[test]
fn filter_exact_display_name() {
    let mut app = app_with_repos(&[
        ("alpha", "/home/user/code/alpha"),
        ("beta", "/home/user/code/beta"),
    ]);
    app.set_filter("beta");
    app.recompute_cache();
    assert_eq!(app.filtered_indices(), [1usize]);
}

#[test]
fn filter_single_character() {
    let mut app = app_with_repos(&[
        ("alpha", "/home/user/code/alpha"),
        ("beta", "/home/user/code/beta"),
    ]);
    app.set_filter("b");
    app.recompute_cache();
    assert_eq!(app.filtered_indices(), [1usize]);
}

#[test]
fn filter_two_characters() {
    let mut app = app_with_repos(&[
        ("alpha", "/home/user/code/alpha"),
        ("beta", "/home/user/code/beta"),
        ("bash", "/home/user/code/bash"),
    ]);
    app.set_filter("be");
    app.recompute_cache();
    // "beta" matches b-e, "bash" does not (no 'e' after 'b')
    assert_eq!(app.filtered_indices(), [1usize]);
}

#[test]
fn filter_case_insensitive_display_name() {
    let mut app = app_with_repos(&[
        ("Alpha", "/home/user/code/alpha"),
        ("BETA", "/home/user/code/beta"),
    ]);
    app.set_filter("beta");
    app.recompute_cache();
    assert_eq!(app.filtered_indices(), [1usize]);
}

#[test]
fn filter_substring_display_name() {
    let mut app = app_with_repos(&[
        ("portal", "/home/user/code/portal"),
        ("portal-api", "/home/user/code/portal-api"),
        ("other-thing", "/home/user/code/other-thing"),
    ]);
    app.set_filter("portal");
    app.recompute_cache();
    // Fuzzy matching: both "portal" and "portal-api" match.
    assert_eq!(app.filtered_indices(), [0usize, 1]);
}

#[test]
fn filter_ignores_path() {
    let mut app = app_with_repos(&[
        ("foo", "/home/user/work/foo"),
        ("bar", "/home/user/personal/bar"),
    ]);
    // "personal" is in the path but not the display name.
    app.set_filter("personal");
    app.recompute_cache();
    assert!(app.filtered_indices().is_empty());
}

#[test]
fn filter_searches_all_view_configured_fields() {
    let config = Config::from_str(
        r#"
[views.packages]
search_fields = ["name", "publisher"]
[views.packages.list]
command = "printf package"
"#,
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    let mut item = Item::new("pkg-1");
    item.set_value("name", serde_json::Value::String("widget".into()));
    item.set_value("publisher", serde_json::Value::String("Acme Labs".into()));
    app.view.items.push(item);
    app.set_filter("acme");

    app.recompute_cache();

    assert_eq!(app.filtered_indices(), [0usize]);
}

#[test]
fn filter_no_matches() {
    let mut app = app_with_repos(&[
        ("alpha", "/home/user/code/alpha"),
        ("beta", "/home/user/code/beta"),
    ]);
    app.set_filter("zzz");
    app.recompute_cache();
    assert!(app.filtered_indices().is_empty());
}

// ── fuzzy matching ──────────────────────────────────────────────

#[test]
fn fuzzy_characters_in_order() {
    let mut app = app_with_repos(&[("portal", "/code/portal"), ("other", "/code/other")]);
    app.set_filter("prtl");
    app.recompute_cache();
    assert_eq!(app.filtered_indices(), [0usize]);
}

#[test]
fn fuzzy_characters_out_of_order_no_match() {
    let mut app = app_with_repos(&[("portal", "/code/portal"), ("other", "/code/other")]);
    app.set_filter("latrop");
    app.recompute_cache();
    assert!(app.filtered_indices().is_empty());
}

#[test]
fn fuzzy_case_insensitive() {
    let mut app = app_with_repos(&[("Portal", "/code/Portal"), ("other", "/code/other")]);
    app.set_filter("prtl");
    app.recompute_cache();
    assert_eq!(app.filtered_indices(), [0usize]);
}

#[test]
fn fuzzy_scores_higher_for_better_match() {
    let mut app = app_with_repos(&[
        ("portal", "/code/portal"),
        ("p_o_r_t_a_l", "/code/p_o_r_t_a_l"),
    ]);
    app.set_filter("portal");
    app.recompute_cache();
    // Consecutive match "portal" scores higher than gapped "p_o_r_t_a_l".
    assert_eq!(app.filtered_indices(), [0usize, 1]);
}

#[test]
fn fuzzy_only_matches_display_name() {
    // Portal matches against display_name only, not the hidden full path.
    let mut app = app_with_repos(&[
        ("portal", "/Users/jd/code/portal"),
        ("beatgen", "/Users/jd/code/beatgen"),
    ]);
    // 'e' is in "Users" (path) but not in "portal" (display).
    app.set_filter("e");
    app.recompute_cache();
    // Only "beatgen" has 'e' in its display name.
    assert_eq!(app.filtered_indices(), [1usize]);
}

#[test]
fn fuzzy_excalidraw() {
    let mut app = app_with_repos(&[
        ("excalidraw-diagram-skill", "/code/excalidraw-diagram-skill"),
        ("portal", "/code/portal"),
        ("beatgen", "/code/beatgen"),
    ]);
    // 'e' matches excalidraw and beatgen, but not portal.
    app.set_filter("e");
    app.recompute_cache();
    assert_eq!(app.filtered_indices(), [0usize, 2]);

    // 'ed' only matches excalidraw (e then d in order).
    app.set_filter("ed");
    app.recompute_cache();
    assert_eq!(app.filtered_indices(), [0usize]);

    // 'eds' still matches excalidraw.
    app.set_filter("eds");
    app.recompute_cache();
    assert_eq!(app.filtered_indices(), [0usize]);
}

/// An app using the embedded defaults over a simple list of named items.
fn searchable_app(names: &[&str]) -> App {
    // `?` searches backward only where it's bound to, which it isn't by default.
    let config = Config::from_str(&format!(
        "{}\n[views.v.list]\ncommand = \"true\"\n",
        include_str!("../../config/defaults.toml")
            .replace("\"?\" = \"help\"", "\"?\" = \"search_backward\"")
    ))
    .unwrap();
    let mut app = App::new(config, None, None);
    for name in names {
        let mut item = Item::new(*name);
        item.set_value("name", serde_json::Value::String((*name).into()));
        app.view.upsert_item(item);
    }
    app.recompute_cache();
    app
}

#[test]
fn a_tab_in_a_cell_shows_as_a_space() {
    let mut app = searchable_app(&["ab\tcd"]);
    app.search_query = "b c".into();
    let mut terminal = Terminal::new(TestBackend::new(20, 4)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let row: String = (0..20).map(|x| buffer[(x, 1)].symbol()).collect();
    assert_eq!(row.trim_end(), "ab cd");
    // The highlight is on the characters it matched, the space among them.
    let styles: Vec<_> = (0..5).map(|x| buffer[(x, 1)].modifier).collect();
    let highlighted: Vec<bool> = (0..5)
        .map(|x| buffer[(x, 1)].bg != buffer[(0, 1)].bg || styles[x as usize] != styles[0])
        .collect();
    assert_eq!(highlighted, [false, true, true, true, false]);
    // The data is as it was.
    assert_eq!(app.view.items[0].text("name"), Some("ab\tcd"));
}

fn type_keys(app: &mut App, text: &str) {
    for ch in text.chars() {
        press(app, KeyCode::Char(ch));
    }
}

// ── a list command that filters ──────────────────────────────────

/// A list command that does the filtering: it logs the filter it was given,
/// then lists the words holding it. Files beside the log change how it goes:
/// `hold` keeps it waiting, `fail` fails it, `partial` prints a row before
/// waiting, `spawn` has it start a child and wait, once, and `all` has it
/// list every word.
const FILTERING_LIST: &str = r#"
printf '[%s]\n' "$q" >> "$dir/runs"
if [ -e "$dir/spawn" ]; then rm "$dir/spawn"; sleep 30 & echo $! > "$dir/child"; wait; fi
if [ -e "$dir/partial" ]; then echo ant; fi
while [ -e "$dir/hold" ]; do sleep 0.01; done
if [ -e "$dir/fail" ]; then echo broke >&2; exit 1; fi
for word in ant bee cat; do
  if [ -e "$dir/all" ]; then echo "$word"; else case $word in *"$q"*) echo "$word";; esac; fi
done
"#;

/// An app on view `v`, whose list command filters by `q`, and view `w`.
/// `default` is the default of `q`, and `global` goes in `config.toml`.
fn filtering_app(global: &str, default: &str, initial: Option<&str>) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().display();
    let config = Config::from_str(&format!(
        r#"
{global}

[views.v]
default_action = "open"

[views.v.vars]
q = "{default}"
dir = "{dir}"

[views.v.list]
filter_var = "q"
command = '''{FILTERING_LIST}'''

[views.v.actions]
open = {{ run = 'echo {{{{name}}}}', mode = "handoff" }}
each = {{ run = 'echo {{{{name}}}} >> "$dir/ran"', mode = "background", run_on = "matching" }}
one = {{ run = 'echo {{{{name}}}} >> "$dir/ran"', mode = "background" }}
marked = {{ run = 'echo {{{{name}}}} >> "$dir/ran"', mode = "background", run_on = "selected" }}
ask = {{ run = 'true', confirm = '{{"q is " + vars.q}}' }}
away = {{ view = "w" }}
narrow = {{ view = "v", with = {{ q = "b" }} }}

[views.w.vars]
q = "w"

[views.w.list]
command = 'echo "$q"'

[views.w.actions]
narrow = {{ view = "v", with = {{ q = "b" }} }}

[keybindings]
"=" = "filter"
"/" = "search"
"<Esc>" = "clear"
"#
    ))
    .unwrap();
    let handoff = temp.path().join("handoff");
    let app = App::new(config, Some(handoff), initial.map(str::to_string));
    (app, temp)
}

/// Wait for the list command to end, however it does.
async fn listed(app: &mut App) {
    drain_until(app, |app| !app.view.listing).await;
}

async fn open(app: &mut App) {
    app.rows_on_screen.set(100);
    app.load_view();
    listed(app).await;
}

/// Apply a filter, as `Enter` at the prompt does.
fn filter_by(app: &mut App, text: &str) {
    app.filter_textarea = filter_input(&app.theme, text.into());
    app.apply_filter();
}

fn flag(temp: &tempfile::TempDir, name: &str) {
    std::fs::write(temp.path().join(name), "").unwrap();
}

fn unflag(temp: &tempfile::TempDir, name: &str) {
    std::fs::remove_file(temp.path().join(name)).unwrap();
}

/// The filter each run of the list command was given, in brackets.
fn filters(temp: &tempfile::TempDir) -> Vec<String> {
    std::fs::read_to_string(temp.path().join("runs"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// Wait for the listing to send this many updates, without reading them.
async fn queued(app: &App, count: usize) {
    for _ in 0..600 {
        if app.view.list_rx.as_ref().unwrap().len() >= count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the list command didn't send its rows");
}

fn run_named(app: &mut App, name: &str) {
    let action = app.view.actions[name].clone();
    app.run_action(&action);
}

/// What the actions have run on since last asked, sorted.
async fn ran(app: &mut App, temp: &tempfile::TempDir) -> Vec<String> {
    finish_operations(app).await;
    let path = temp.path().join("ran");
    let mut names: Vec<String> = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    let _ = std::fs::remove_file(path);
    names.sort();
    names
}

#[tokio::test]
async fn the_filter_goes_to_the_list_command_exactly_as_typed() {
    let (mut app, temp) = filtering_app("filter_on = \"enter\"", "", None);
    open(&mut app).await;
    let text = r#" a b'"$(touch "$dir/oops")`;* "#;
    press(&mut app, KeyCode::Char('='));
    type_keys(&mut app, text);
    assert_eq!(filters(&temp), ["[]"], "nothing runs before Enter");
    press(&mut app, KeyCode::Enter);
    listed(&mut app).await;

    assert_eq!(filters(&temp), ["[]".to_string(), format!("[{text}]")]);
    assert!(!temp.path().join("oops").exists());
    assert!(shown(&app).is_empty());
}

#[tokio::test]
async fn every_row_a_filtering_list_command_lists_matches() {
    let (mut app, temp) = filtering_app("", "", None);
    flag(&temp, "all");
    open(&mut app).await;
    filter_by(&mut app, "zzz");
    listed(&mut app).await;

    assert_eq!(filters(&temp), ["[]", "[zzz]"]);
    assert_eq!(shown(&app), ["ant", "bee", "cat"]);
    assert_eq!(app.targets(RunOn::Matching).len(), 3);
    assert_eq!(ui::bar::view_title(&app, 3), "v · 3");
    run_named(&mut app, "each");
    assert_eq!(ran(&mut app, &temp).await, ["ant", "bee", "cat"]);

    // Search still finds its way among the rows listed.
    press(&mut app, KeyCode::Char('/'));
    type_keys(&mut app, "be");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.current_item().unwrap().id, "bee");
}

#[tokio::test]
async fn the_var_is_the_filter_and_a_startup_filter_wins() {
    for (default, initial, filter, rows) in [
        ("e", None, "e", vec!["bee"]),
        ("e", Some("a"), "a", vec!["ant", "cat"]),
        ("e", Some(""), "", vec!["ant", "bee", "cat"]),
        ("", None, "", vec!["ant", "bee", "cat"]),
    ] {
        let (mut app, temp) = filtering_app("", default, initial);
        assert_eq!(app.filter_text(), filter);
        assert_eq!(app.typed_filter(), filter);
        open(&mut app).await;
        assert_eq!(filters(&temp), [format!("[{filter}]")], "it runs once");
        assert_eq!(shown(&app), rows);

        // `Esc` empties the var, whatever it started as.
        press(&mut app, KeyCode::Esc);
        listed(&mut app).await;
        assert_eq!(app.view.filter_value(), Some(""));
        assert_eq!(shown(&app), ["ant", "bee", "cat"]);
        assert_eq!(filters(&temp).len(), if filter.is_empty() { 1 } else { 2 });
    }
}

#[tokio::test]
async fn only_a_startup_filter_runs_a_single_matchs_action() {
    let (mut app, temp) = filtering_app("", "", Some("be"));
    app.load_view();
    app.await_direct_jump().await;
    assert!(app.jump_to_only_match());
    assert_eq!(filters(&temp), ["[be]"]);

    let (mut app, _temp) = filtering_app("", "be", None);
    open(&mut app).await;
    assert_eq!(shown(&app), ["bee"]);
    assert!(!app.jump_to_only_match());
}

#[tokio::test]
async fn the_same_text_lists_nothing_again_but_a_reload_does() {
    let (mut app, temp) = filtering_app("filter_on = \"enter\"", "a", None);
    open(&mut app).await;

    press(&mut app, KeyCode::Char('='));
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('='));
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Backspace);
    press(&mut app, KeyCode::Enter);
    assert!(!app.view.listing, "nothing was started");

    // A reload uses the applied text, not what's being typed.
    press(&mut app, KeyCode::Char('='));
    press(&mut app, KeyCode::Char('x'));
    app.dispatch_action(Action::Reload);
    listed(&mut app).await;
    assert_eq!(filters(&temp), ["[a]", "[a]"]);
    assert_eq!((app.typed_filter(), app.filter_text()), ("ax", "a"));

    press(&mut app, KeyCode::Esc);
    listed(&mut app).await;
    press(&mut app, KeyCode::Char('='));
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Esc);
    assert!(!app.view.listing);
    assert_eq!(filters(&temp), ["[a]", "[a]", "[]"]);
}

#[tokio::test(start_paused = true)]
async fn a_filtering_list_command_waits_250_ms_unless_something_says_otherwise() {
    let (mut app, _temp) = filtering_app("", "", None);
    type_keys(&mut app, "=b");
    assert_eq!(app.next_wake(), Some(Duration::from_millis(250)));
    pass(&mut app, 249).await;
    assert_eq!(app.view.filter_value(), Some(""));
    pass(&mut app, 1).await;
    assert_eq!(app.view.filter_value(), Some("b"));
    assert!(app.view.listing);

    let (mut app, _temp) = filtering_app("filter_debounce = 0", "", None);
    type_keys(&mut app, "=b");
    assert_eq!(app.view.filter_value(), Some("b"), "at once");

    let (mut app, _temp) = filtering_app("filter_debounce = 40", "", None);
    assert_eq!(app.filter_debounce(), Duration::from_millis(40));
    app.goto("w", &BTreeMap::new(), None);
    assert_eq!(app.view.name, "w");
    app.config.filter_debounce = None;
    assert_eq!(app.filter_debounce(), Duration::ZERO, "a local filter");
}

#[tokio::test]
async fn what_a_cancelled_listing_had_sent_never_reaches_the_view() {
    for failing in [false, true] {
        let (mut app, temp) = filtering_app("", "", None);
        if failing {
            flag(&temp, "partial");
            flag(&temp, "fail");
        }
        app.load_view();
        // Its rows and its end are all waiting to be read.
        queued(&app, if failing { 2 } else { 4 }).await;
        if failing {
            unflag(&temp, "partial");
            unflag(&temp, "fail");
        }
        flag(&temp, "hold");

        filter_by(&mut app, "b");
        app.drain_status();
        assert!(app.view.items.is_empty());
        assert!(app.view.listing, "the old end isn't the new one's");
        assert!(app.errors.is_empty() && app.error_log.is_none());

        unflag(&temp, "hold");
        listed(&mut app).await;
        assert_eq!(shown(&app), ["bee"]);
        assert!(app.errors.is_empty());
    }
}

fn alive(process: i32) -> bool {
    // Signal 0 only asks whether the process exists.
    rustix::process::Pid::from_raw(process)
        .is_some_and(|process| rustix::process::test_kill_process(process).is_ok())
}

#[tokio::test]
async fn a_new_filter_kills_the_listing_and_what_it_started() {
    let (mut app, temp) = filtering_app("", "", None);
    flag(&temp, "spawn");
    app.load_view();
    let child = || std::fs::read_to_string(temp.path().join("child")).unwrap_or_default();
    drain_until(&mut app, |_| child().ends_with('\n')).await;
    let child: i32 = child().trim().parse().unwrap();
    assert!(alive(child));

    filter_by(&mut app, "b");
    drain_until(&mut app, |_| !alive(child)).await;
    listed(&mut app).await;
    assert_eq!(shown(&app), ["bee"]);
    assert!(app.errors.is_empty());
}

#[tokio::test]
async fn an_action_on_matching_rows_waits_for_the_filters_own() {
    let (mut app, temp) = filtering_app("", "", None);
    open(&mut app).await;
    app.move_selection(1);
    app.toggle_select();
    flag(&temp, "hold");
    filter_by(&mut app, "a");

    // The old rows are still there, and can be used one by one.
    assert_eq!(shown(&app), ["ant", "bee", "cat"]);
    assert_eq!(ui::bar::view_title(&app, 3), "v · 3 outdated · 1 selected");
    run_named(&mut app, "each");
    assert_eq!(app.notice.as_ref().unwrap().0, ROWS_OUTDATED);
    assert!(app.view.actions_running.is_empty());
    run_named(&mut app, "one");
    assert_eq!(ran(&mut app, &temp).await, ["bee"]);
    run_named(&mut app, "marked");
    assert_eq!(ran(&mut app, &temp).await, ["bee"]);

    assert!(app.footer_text().unwrap().starts_with(ROWS_OUTDATED));
    unflag(&temp, "hold");
    listed(&mut app).await;
    let footer = app.footer_text().unwrap_or_default();
    assert!(!footer.contains(ROWS_OUTDATED), "{footer}");
    assert_eq!(ui::bar::view_title(&app, 2), "v · 2");
    run_named(&mut app, "each");
    assert_eq!(ran(&mut app, &temp).await, ["ant", "cat"]);
}

#[tokio::test]
async fn a_failed_listing_doesnt_make_old_rows_match() {
    let (mut app, temp) = filtering_app("", "", None);
    open(&mut app).await;
    flag(&temp, "fail");
    filter_by(&mut app, "a");
    listed(&mut app).await;

    assert_eq!(shown(&app), ["ant", "bee", "cat"]);
    assert!(app.error_log.is_some());
    assert!(app.errors[0].1.contains("broke"));
    assert!(app.rows_unsure().is_some());
    run_named(&mut app, "each");
    assert!(app.view.actions_running.is_empty());
    // The same text isn't tried again by itself.
    filter_by(&mut app, "a");
    assert!(!app.view.listing);

    // The old rows are the empty filter's, even before it has listed again.
    flag(&temp, "hold");
    filter_by(&mut app, "");
    assert!(app.rows_unsure().is_none());
    unflag(&temp, "hold");
    listed(&mut app).await;
}

#[tokio::test]
async fn part_of_a_cut_off_list_isnt_every_match() {
    let (mut app, temp) = filtering_app("", "", None);
    flag(&temp, "partial");
    flag(&temp, "hold");
    app.load_view();
    drain_until(&mut app, |app| !app.view.items.is_empty()).await;
    assert_eq!(app.rows_unsure(), Some(ROWS_PARTIAL));

    filter_by(&mut app, "b");
    assert_eq!(app.rows_unsure(), Some(ROWS_OUTDATED));
    filter_by(&mut app, "");
    assert_eq!(app.rows_unsure(), Some(ROWS_PARTIAL), "only some rows");

    unflag(&temp, "partial");
    unflag(&temp, "hold");
    listed(&mut app).await;
    assert!(app.rows_unsure().is_none());
}

#[tokio::test]
async fn going_back_restores_the_filter_its_var_and_its_rows() {
    let (mut app, temp) = filtering_app("", "", None);
    open(&mut app).await;
    filter_by(&mut app, "a");
    listed(&mut app).await;
    run_named(&mut app, "away");
    assert_eq!((app.view.name.as_str(), app.filter_text()), ("w", ""));

    app.go_back();
    assert_eq!((app.filter_text(), app.typed_filter()), ("a", "a"));
    assert_eq!(app.view.filter_value(), Some("a"));
    assert_eq!(shown(&app), ["ant", "cat"]);
    assert!(!app.view.listing && app.rows_unsure().is_none());
    assert_eq!(filters(&temp), ["[]", "[a]"]);

    // A listing left running finishes while away.
    flag(&temp, "hold");
    filter_by(&mut app, "b");
    app.go_forward();
    unflag(&temp, "hold");
    drain_until(&mut app, |app| {
        app.other_views.iter().all(|view| !view.listing)
    })
    .await;
    app.go_back();
    assert_eq!((app.filter_text(), shown(&app)), ("b", vec!["bee"]));
    assert!(app.rows_unsure().is_none());
}

#[tokio::test]
async fn a_view_opened_with_a_filter_follows_what_the_var_holds_now() {
    let (mut app, temp) = filtering_app("", "", None);
    open(&mut app).await;
    run_named(&mut app, "narrow");
    listed(&mut app).await;
    assert_eq!((app.filter_text(), shown(&app)), ("b", vec!["bee"]));
    assert_eq!(
        ui::bar::view_title(&app, 1),
        "v · 1",
        "the filter isn't named twice"
    );

    filter_by(&mut app, "c");
    listed(&mut app).await;
    run_named(&mut app, "ask");
    assert_eq!(app.confirming.take().unwrap().question, "q is c");

    // Asking for the same again brings its filter back.
    run_named(&mut app, "narrow");
    listed(&mut app).await;
    assert_eq!((app.filter_text(), shown(&app)), ("b", vec!["bee"]));
    assert_eq!(filters(&temp), ["[]", "[b]", "[c]", "[b]"]);

    // What it was opened with carries on as it is now.
    filter_by(&mut app, "c");
    run_named(&mut app, "away");
    assert_eq!(app.view.args, [("q".to_string(), "c".to_string())]);
}

// ── a list command that sorts ────────────────────────────────────

/// A list command that does the sorting: it logs the vars it was given,
/// then lists in that order the words holding `q`. Files beside the log
/// change how it goes: `hold` keeps it waiting, `fail` fails it, `partial`
/// prints a row before waiting, `spawn` has it start a child and wait,
/// once, and `short` has it leave out `bee`.
const SORTING_LIST: &str = r#"
printf '%s[%s]\n' "$order" "$q" >> "$dir/runs"
if [ -e "$dir/spawn" ]; then rm "$dir/spawn"; sleep 30 & echo $! > "$dir/child"; wait; fi
if [ -e "$dir/partial" ]; then echo ant; fi
while [ -e "$dir/hold" ]; do sleep 0.01; done
if [ -e "$dir/fail" ]; then echo broke >&2; exit 1; fi
words="bee ant cat"
if [ "$order" = up ]; then words="ant bee cat"; fi
if [ "$order" = down ]; then words="cat bee ant"; fi
for word in $words; do
  if [ -e "$dir/short" ] && [ $word = bee ]; then continue; fi
  case $word in *"$q"*) echo "$word";; esac
done
"#;

/// An app on view `v`, whose list command sorts by `order` and filters by
/// `q`. `view` goes in the view's table, and `list` in its list command's.
fn sorting_app(view: &str, list: &str) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().display();
    let config = Config::from_str(&format!(
        r#"
[views.v]
{view}

[views.v.vars]
order = ""
q = ""
tag = "plain"
dir = "{dir}"

[views.v.list]
{list}
command = '''{SORTING_LIST}'''

[views.v.sorts.up]
vars = {{ order = "up", tag = "upward" }}

[views.v.sorts.down]
vars = {{ order = "down" }}
label = "Z to A"

[views.v.sorts.name]
field = "name"

[views.v.sorts.reversed]
field = "name"
order = "desc"

[views.v.sorts.used]
score = 'echo "$order $tag" >> "$dir/scores"; printf "3 cat\n2 ant\n1 bee\n"'

[views.v.sorts."also down"]
vars = {{ order = "down" }}

[views.v.actions]
each = {{ run = 'echo {{{{name}}}} >> "$dir/ran"', mode = "background", run_on = "matching" }}
one = {{ run = 'echo "$order" >> "$dir/ran"', mode = "background" }}
ask = {{ run = 'true', confirm = '{{vars.order + "/" + vars.tag}}' }}
again = {{ view = "v" }}
there = {{ view = "v", with = {{ order = "down" }} }}
away = {{ view = "w" }}
hand = {{ view = "w", with = {{ got = '{{vars.order}}' }} }}
opened = {{ view = "v", with = {{ order = "down", tag = "given" }} }}

[views.w.vars]
order = "w"
got = ""

[views.w.list]
command = 'echo "$order:$got"'

[keybindings]
"s" = "next_sort"
"S" = "select_sort"
"u" = "unsort"
"=" = "filter"
"<Esc>" = "clear"
"#
    ))
    .unwrap();
    let app = App::new(config, None, None);
    (app, temp)
}

/// The `order` and filter each run of the list command was given.
fn listings(temp: &tempfile::TempDir) -> Vec<String> {
    filters(temp)
}

fn sort_by(app: &mut App, name: &str) {
    let sort = app.view.sorts.iter().position(|(sort, _)| sort == name);
    app.apply_sort(Some(sort.expect("there is such a sort")));
}

fn var(app: &App, name: &str) -> String {
    let env = app.view.env();
    let (_, value) = env.into_iter().find(|(var, _)| var == name).unwrap();
    value
}

fn title_of(app: &App) -> String {
    ui::bar::view_title(app, app.filtered_indices().len())
}

fn asked(app: &mut App) -> String {
    run_named(app, "ask");
    app.confirming.take().unwrap().question
}

#[tokio::test]
async fn a_vars_sort_lists_again_and_keeps_the_order_printed() {
    let (mut app, temp) = sorting_app("", "");
    open(&mut app).await;
    assert_eq!(shown(&app), ["bee", "ant", "cat"]);

    sort_by(&mut app, "down");
    listed(&mut app).await;
    assert_eq!(shown(&app), ["cat", "bee", "ant"]);
    assert_eq!(ui::bar::sort_title(&app).as_deref(), Some("sort: Z to A"));

    // `s` cycles through them with the others.
    press(&mut app, KeyCode::Char('s'));
    assert_eq!(app.view.sort_name(), Some("name"));
    listed(&mut app).await;
    assert_eq!(shown(&app), ["ant", "bee", "cat"]);
    press(&mut app, KeyCode::Char('S'));
    assert_eq!(
        app.menu.as_ref().unwrap().highlighted().unwrap().label,
        "name"
    );
    assert_eq!(listings(&temp), ["[]", "down[]", "[]"]);
}

#[tokio::test]
async fn leaving_a_sort_puts_back_what_it_alone_set() {
    let (mut app, _temp) = sorting_app("", "");
    open(&mut app).await;
    let both = |app: &App| (var(app, "order"), var(app, "tag"));
    let expected = |order: &str, tag: &str| (order.to_string(), tag.to_string());

    sort_by(&mut app, "up");
    assert_eq!(both(&app), expected("up", "upward"));
    sort_by(&mut app, "down");
    assert_eq!(both(&app), expected("down", "plain"));
    sort_by(&mut app, "up");
    press(&mut app, KeyCode::Char('u'));
    assert_eq!(both(&app), expected("", "plain"));

    // What `with` gave is what comes back.
    run_named(&mut app, "opened");
    listed(&mut app).await;
    assert_eq!(both(&app), expected("down", "given"));
    sort_by(&mut app, "up");
    assert_eq!(both(&app), expected("up", "upward"));
    sort_by(&mut app, "name");
    assert_eq!(both(&app), expected("down", "given"));
    listed(&mut app).await;
}

#[tokio::test]
async fn only_a_change_of_values_lists_again() {
    let (mut app, temp) = sorting_app("", "");
    open(&mut app).await;

    for sort in ["name", "reversed", "name"] {
        sort_by(&mut app, sort);
        assert!(!app.view.listing, "{sort}");
    }
    sort_by(&mut app, "up");
    listed(&mut app).await;
    sort_by(&mut app, "up");
    assert!(!app.view.listing, "the sort in effect already");
    sort_by(&mut app, "reversed");
    listed(&mut app).await;
    assert_eq!(listings(&temp), ["[]", "up[]", "[]"]);

    // Nor does a sort that sets what the vars hold already: what the view
    // was opened with, or what another sort set.
    run_named(&mut app, "opened");
    listed(&mut app).await;
    sort_by(&mut app, "down");
    assert!(!app.view.listing);
    sort_by(&mut app, "also down");
    assert!(!app.view.listing);
    assert_eq!(listings(&temp).len(), 4);
}

#[tokio::test]
async fn a_default_sort_with_vars_applies_to_the_first_listing() {
    let (mut app, temp) = sorting_app(r#"default_sort = "down""#, "");
    open(&mut app).await;
    assert_eq!(shown(&app), ["cat", "bee", "ant"]);
    assert_eq!(title_of(&app), "v · 3");
    assert_eq!(listings(&temp), ["down[]"]);
}

#[tokio::test]
async fn expressions_read_what_the_sort_set_and_other_views_dont_get_it() {
    let (mut app, temp) = sorting_app("", "");
    open(&mut app).await;
    sort_by(&mut app, "up");
    listed(&mut app).await;
    assert_eq!(asked(&mut app), "up/upward");
    run_named(&mut app, "one");
    assert_eq!(ran(&mut app, &temp).await, ["up"], "commands see it too");

    // Going to the same view, with nothing new, is going nowhere.
    run_named(&mut app, "again");
    assert!(app.back.is_empty());
    assert_eq!(app.view.sort_name(), Some("up"));

    // A var of the same name isn't handed what the sort set,
    run_named(&mut app, "away");
    listed(&mut app).await;
    assert!(app.view.args.is_empty());
    assert_eq!(shown(&app), ["w:"]);

    // though an expression can ask for it.
    app.go_back();
    run_named(&mut app, "hand");
    listed(&mut app).await;
    assert_eq!(shown(&app), ["w:up"]);

    // Coming back shows the sort as it was left, running nothing.
    app.go_back();
    assert_eq!(app.view.sort_name(), Some("up"));
    assert_eq!(
        (var(&app, "order"), title_of(&app)),
        ("up".into(), "v · 3".into())
    );
    assert_eq!(shown(&app), ["ant", "bee", "cat"]);
    assert!(!app.view.listing);
    assert_eq!(listings(&temp), ["[]", "up[]"]);
}

#[tokio::test]
async fn what_a_view_was_opened_with_goes_on_whatever_the_sort_sets() {
    let (mut app, _temp) = sorting_app("", "");
    open(&mut app).await;
    run_named(&mut app, "opened");
    listed(&mut app).await;
    sort_by(&mut app, "up");
    listed(&mut app).await;
    assert_eq!(title_of(&app), "v: down, given · 3");

    run_named(&mut app, "away");
    assert_eq!(app.view.args, [("order".to_string(), "down".to_string())]);
    listed(&mut app).await;

    // The sort is no part of which view it is.
    app.go_back();
    run_named(&mut app, "again");
    assert_eq!(app.view.sort_name(), Some("up"));
    assert_eq!(app.back.len(), 1, "it went nowhere");
}

#[tokio::test]
async fn rows_listed_for_other_vars_are_outdated_until_replaced() {
    let (mut app, temp) = sorting_app("", "");
    open(&mut app).await;
    flag(&temp, "hold");
    sort_by(&mut app, "down");

    assert_eq!(shown(&app), ["bee", "ant", "cat"]);
    assert_eq!(title_of(&app), "v · 3 outdated");
    run_named(&mut app, "each");
    assert_eq!(app.notice.as_ref().unwrap().0, ROWS_OUTDATED);
    assert!(app.view.actions_running.is_empty());

    // Back to the vars they were listed with, they're current again.
    sort_by(&mut app, "name");
    assert_eq!(title_of(&app), "v · 3");
    run_named(&mut app, "each");
    assert_eq!(ran(&mut app, &temp).await, ["ant", "bee", "cat"]);

    sort_by(&mut app, "down");
    unflag(&temp, "hold");
    listed(&mut app).await;
    assert_eq!(title_of(&app), "v · 3");
    assert_eq!(shown(&app), ["cat", "bee", "ant"]);

    // A field sort orders the old rows, but they're still old ones.
    flag(&temp, "hold");
    sort_by(&mut app, "name");
    assert_eq!(shown(&app), ["ant", "bee", "cat"]);
    assert_eq!(title_of(&app), "v · 3 outdated");
    unflag(&temp, "hold");
    listed(&mut app).await;
    assert_eq!(title_of(&app), "v · 3");
}

#[tokio::test]
async fn a_failed_listing_leaves_a_vars_sort_outdated() {
    let (mut app, temp) = sorting_app("", "");
    open(&mut app).await;
    flag(&temp, "fail");
    sort_by(&mut app, "down");
    listed(&mut app).await;

    assert_eq!(shown(&app), ["bee", "ant", "cat"]);
    assert_eq!(title_of(&app), "v · 3 outdated");
    assert!(app.errors[0].1.contains("broke"));
    run_named(&mut app, "each");
    assert!(app.view.actions_running.is_empty());

    // Choosing it again tries nothing, and leaving it lists again.
    sort_by(&mut app, "down");
    assert!(!app.view.listing);
    unflag(&temp, "fail");
    sort_by(&mut app, "name");
    assert_eq!(title_of(&app), "v · 3");
    listed(&mut app).await;
    assert_eq!(listings(&temp), ["[]", "down[]", "[]"]);
}

#[tokio::test]
async fn part_of_a_list_a_sort_cut_off_isnt_current() {
    let (mut app, temp) = sorting_app("", "");
    flag(&temp, "partial");
    flag(&temp, "hold");
    app.load_view();
    drain_until(&mut app, |app| !app.view.items.is_empty()).await;
    assert_eq!(app.rows_unsure(), Some(ROWS_PARTIAL));

    sort_by(&mut app, "down");
    assert_eq!(app.rows_unsure(), Some(ROWS_OUTDATED));
    sort_by(&mut app, "name");
    assert_eq!(app.rows_unsure(), Some(ROWS_PARTIAL), "only some rows");

    unflag(&temp, "partial");
    unflag(&temp, "hold");
    listed(&mut app).await;
    assert!(app.rows_unsure().is_none());
}

#[tokio::test]
async fn rows_are_only_part_of_a_list_until_one_ends_without_failing() {
    let temp = tempfile::tempdir().unwrap();
    let config = Config::from_str(&format!(
            r#"
[views.v.vars]
dir = "{}"

[views.v.list]
command = 'echo ant; while [ -e "$dir/hold" ]; do sleep 0.01; done; [ ! -e "$dir/fail" ] || exit 1; echo bee'

[views.v.actions]
each = {{ run = 'true', mode = "background", run_on = "matching" }}
"#,
            temp.path().display()
        ))
        .unwrap();
    let mut app = App::new(config, None, None);
    flag(&temp, "hold");
    app.load_view();
    drain_until(&mut app, |app| !app.view.items.is_empty()).await;
    let refused = |app: &mut App| {
        assert_eq!(title_of(app), "v · 1+");
        app.notice = None;
        run_named(app, "each");
        assert_eq!(app.live_notice(), Some(ROWS_PARTIAL));
        assert!(app.view.actions_running.is_empty());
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
    assert_eq!(app.view.actions_running.len(), 2);

    // A reload over the whole list leaves it one, even if it fails.
    flag(&temp, "hold");
    flag(&temp, "fail");
    app.dispatch_action(Action::Reload);
    assert_eq!(app.rows_unsure(), None);
    unflag(&temp, "hold");
    listed(&mut app).await;
    assert_eq!(app.rows_unsure(), None);

    // With no rows to keep, the first one to fail leaves only part.
    let mut app = App::new(app.config, None, None);
    app.load_view();
    listed(&mut app).await;
    refused(&mut app);
}

#[tokio::test]
async fn the_details_command_is_given_what_the_sort_set() {
    let details = r#"details = { command = 'printf "{\"by\":\"%s\"}" "$order"' }"#;
    let (mut app, _temp) = sorting_app(details, "");
    open(&mut app).await;
    sort_by(&mut app, "up");
    drain_until(&mut app, |app| {
        let by = |item: &crate::item::Item| item.text("by") == Some("up");
        !app.view.listing && app.view.items.iter().all(by)
    })
    .await;
}

#[tokio::test]
async fn going_to_the_same_view_with_what_the_sort_set_opens_another() {
    let (mut app, _temp) = sorting_app("", "");
    open(&mut app).await;
    sort_by(&mut app, "down");
    listed(&mut app).await;

    // What's on screen wasn't opened with it, whatever the sort set.
    run_named(&mut app, "there");
    assert_eq!(app.back.len(), 1);
    assert_eq!(app.view.args, [("order".to_string(), "down".to_string())]);
    assert_eq!(app.view.sort_name(), None);
}

#[tokio::test]
async fn switching_sorts_stops_the_listing_in_progress() {
    let (mut app, temp) = sorting_app("", "");
    flag(&temp, "spawn");
    app.load_view();
    let child = || std::fs::read_to_string(temp.path().join("child")).unwrap_or_default();
    drain_until(&mut app, |_| child().ends_with('\n')).await;
    let child: i32 = child().trim().parse().unwrap();

    // Each cancels the one before, leaving nothing of it behind.
    for sort in ["up", "down", "up", "down"] {
        sort_by(&mut app, sort);
    }
    drain_until(&mut app, |_| !alive(child)).await;
    listed(&mut app).await;
    assert_eq!(shown(&app), ["cat", "bee", "ant"]);
    assert!(app.rows_unsure().is_none());
    assert!(app.errors.is_empty());
}

#[tokio::test]
async fn the_cursor_and_selection_follow_a_vars_sort_as_they_do_a_reload() {
    let (mut app, temp) = sorting_app("", "");
    open(&mut app).await;
    sort_by(&mut app, "down");
    assert_eq!(app.current_item().unwrap().id, "bee", "the old top row");
    listed(&mut app).await;
    assert_eq!(app.current_item().unwrap().id, "cat", "the new one");

    // A cursor that was moved stays on its item,
    app.move_selection(1);
    app.toggle_select();
    sort_by(&mut app, "up");
    listed(&mut app).await;
    assert_eq!(app.current_item().unwrap().id, "bee");
    assert!(app.view.marked.contains("bee"));

    // and what isn't listed any more leaves the selection.
    flag(&temp, "short");
    sort_by(&mut app, "down");
    listed(&mut app).await;
    assert!(app.view.marked.is_empty());
    assert_eq!(app.lost_selected(), Some(1));
}

#[tokio::test]
async fn a_vars_sort_and_the_listed_filter_each_keep_the_other() {
    let (mut app, temp) = sorting_app("", r#"filter_var = "q""#);
    open(&mut app).await;
    sort_by(&mut app, "down");
    listed(&mut app).await;
    filter_by(&mut app, "a");
    listed(&mut app).await;
    assert_eq!(shown(&app), ["cat", "ant"]);
    sort_by(&mut app, "up");
    listed(&mut app).await;
    assert_eq!(shown(&app), ["ant", "cat"]);
    press(&mut app, KeyCode::Char('u'));
    listed(&mut app).await;
    assert_eq!(app.filter_text(), "a");
    assert_eq!(listings(&temp), ["[]", "down[]", "down[a]", "up[a]", "[a]"]);

    // Either one makes rows outdated, and both must be theirs again.
    flag(&temp, "hold");
    sort_by(&mut app, "down");
    filter_by(&mut app, "");
    sort_by(&mut app, "name");
    assert!(app.rows_unsure().is_some());
    filter_by(&mut app, "a");
    assert!(app.rows_unsure().is_none());
    unflag(&temp, "hold");
    listed(&mut app).await;
}

#[tokio::test]
async fn a_local_filter_ranks_the_rows_a_vars_sort_listed() {
    let (mut app, temp) = sorting_app(r#"default_sort = "down""#, "");
    open(&mut app).await;
    filter_by(&mut app, "t");
    assert_eq!(shown(&app), ["cat", "ant"], "ties keep the order listed");
    filter_by(&mut app, "a");
    assert_eq!(shown(&app), ["ant", "cat"], "the best match comes first");
    assert_eq!(listings(&temp), ["down[]"]);
}

#[tokio::test]
async fn a_score_command_runs_once_per_switch_with_the_vars_in_effect() {
    let (mut app, temp) = sorting_app("", "");
    open(&mut app).await;
    let scored = || std::fs::read_to_string(temp.path().join("scores")).unwrap_or_default();
    let settled = |app: &App| !app.view.listing && app.view.scoring.is_none();

    for expected in [
        // From a sort that changes no vars,
        " plain\n",
        // and from one that does, which lists again.
        " plain\n plain\n",
    ] {
        sort_by(&mut app, "used");
        drain_until(&mut app, settled).await;
        assert_eq!(scored(), expected);
        assert_eq!(shown(&app), ["bee", "ant", "cat"]);
        sort_by(&mut app, "up");
        drain_until(&mut app, settled).await;
        assert_eq!(scored(), expected);
    }

    // A view opened on other values scores with them.
    run_named(&mut app, "opened");
    drain_until(&mut app, settled).await;
    sort_by(&mut app, "used");
    drain_until(&mut app, settled).await;
    assert_eq!(scored(), " plain\n plain\ndown given\n");
}

// ── a list read only as far as it's needed ───────────────────────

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

/// Ten rows, then nothing until `hold` is gone, and then up to a thousand.
/// They all fit in the pipe, so `printed` appears whether they are read or
/// not.
const HELD: &str = r#"seq 10
while [ -e "$dir/hold" ]; do sleep 0.01; done
seq 11 1000; touch "$dir/printed""#;

/// An app on view `v`, whose list command starts by logging the run. `list`
/// prints the rows, `view` goes in the view's table, and `keys` in the list
/// command's.
fn list_app_with(list: &str, view: &str, keys: &str) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().display();
    let config = Config::from_str(&format!(
            r#"
[views.v]
{view}

[views.v.vars]
dir = "{dir}"
q = ""
order = ""

[views.v.list]
{keys}
command = """
echo "[$q$order]" >> "$dir/runs"
{list}
"""

[views.v.sorts.vars]
vars = {{ order = "down" }}

[views.v.actions]
each = {{ run = 'true', mode = "background", run_on = "matching" }}
remove = {{ run = 'while [ -e "$dir/busy" ]; do sleep 0.01; done; echo {{{{name}}}} >> "$dir/gone"', mode = "background", run_on = "selected", refresh = "list" }}
one = {{ run = 'true', mode = "background" }}
away = {{ view = "w" }}

[views.w.list]
command = "echo w"

[views.w.actions]
back = {{ view = "v", select = "300" }}

[keybindings]
"=" = "filter"
"/" = "search"
"?" = "search_backward"
"n" = "search_next"
"N" = "search_previous"
"j" = "navigate_down"
"G" = "jump_bottom"
"g" = "jump_top"
"<Space>" = "toggle_select"
"<Esc>" = "clear"
"#
        ))
        .unwrap();
    let app = App::new(config, None, None);
    // Ten rows fit, so a lazy view wants forty at first.
    app.rows_on_screen.set(10);
    (app, temp)
}

/// A lazy view, whose list command does the filtering.
fn lazy_app_with(list: &str, view: &str) -> (App, tempfile::TempDir) {
    list_app_with(list, view, "lazy = true\nfilter_var = \"q\"")
}

async fn lazy_app(list: &str) -> (App, tempfile::TempDir) {
    let (mut app, temp) = lazy_app_with(list, "");
    app.load_view();
    read_ahead(&mut app).await;
    (app, temp)
}

/// Wait until the list has been read as far as it's wanted, and see that it
/// can't be read any further.
async fn read_ahead(app: &mut App) {
    drain_until(app, |app| {
        !app.view.is_reading() && !app.view.is_relisting()
    })
    .await;
    assert!(!app.view.listing || app.view.is_held_back());
}

/// Wait until this many rows have come of the listing under way.
async fn loaded(app: &mut App, rows: usize) {
    drain_until(app, |app| app.view.loaded() == rows).await;
}

/// The processes of the last `ENDLESS_WITH_CHILD`: its own, and its child.
fn list_processes(temp: &tempfile::TempDir) -> Vec<i32> {
    let processes = std::fs::read_to_string(temp.path().join("processes")).unwrap();
    processes
        .split_whitespace()
        .map(|process| process.parse().unwrap())
        .collect()
}

async fn ended(app: &mut App, processes: Vec<i32>) {
    drain_until(app, |_| !processes.iter().any(|&process| alive(process))).await;
}

fn cursor(app: &App) -> &str {
    &app.current_item().expect("a row under the cursor").id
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
    app.move_selection(9);
    read_ahead(&mut app).await;
    assert_eq!(title_of(&app), "v · 40+");
    app.move_selection(1);
    read_ahead(&mut app).await;
    assert_eq!((title_of(&app).as_str(), cursor(&app)), ("v · 50+", "11"));

    // As does a taller screen.
    app.rows_on_screen.set(20);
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
    app.move_selection(39);
    read_ahead(&mut app).await;
    assert_eq!((title_of(&app).as_str(), cursor(&app)), ("v · 70+", "39"));
}

#[tokio::test]
async fn a_list_that_waits_leaves_portal_idle() {
    let (mut app, _temp) = lazy_app(ENDLESS).await;
    assert!(app.view.listing);
    assert!(!app.loading());
    assert_eq!((app.activity(), app.next_wake()), (None, None));
    app.take_redraw();
    app.drain_status();
    assert!(!app.take_redraw());

    // Reading ahead isn't waited for, but a first screen is.
    app.move_selection(10);
    app.drain_status();
    assert!(app.view.is_reading() && !app.loading());
    let (mut app, _temp) = lazy_app_with(ENDLESS, "");
    app.load_view();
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
    app.load_view();
    loaded(&mut app, 10).await;
    press(&mut app, KeyCode::Esc);
    assert!(app.view.stopped);
    press(&mut app, KeyCode::Char('G'));
    assert_eq!((app.view.stopped, cursor(&app)), (false, "10"));
    unflag(&temp, "hold");

    let (mut app, _temp) = lazy_app("seq 50; exit 1").await;
    press(&mut app, KeyCode::Char('G'));
    listed(&mut app).await;
    app.error_log = None;
    press(&mut app, KeyCode::Char('G'));
    assert_eq!((cursor(&app), app.view.listing), ("50", false));
}

#[tokio::test]
async fn the_bottom_of_a_list_still_loading_is_the_last_row_so_far() {
    let (mut app, temp) = list_app_with(HELD, "", "");
    flag(&temp, "hold");
    app.load_view();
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
    assert!(!app.view.listing);
    app.move_selection(20);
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
    app.load_view();
    listed(&mut app).await;
    press(&mut app, KeyCode::Char('G'));
    flag(&temp, "hold");
    app.dispatch_action(Action::Reload);
    type_keys(&mut app, "/7");
    press(&mut app, KeyCode::Enter);
    assert!(app.view.listing);
    assert_eq!((cursor(&app), app.live_notice()), ("7", None));
    unflag(&temp, "hold");
}

#[tokio::test]
async fn a_list_that_failed_is_searched_no_further_than_it_got() {
    let (mut app, _temp) = list_app_with("seq 5; exit 1", "", "");
    app.load_view();
    listed(&mut app).await;
    // The error log would take the keys.
    app.error_log = None;
    app.move_selection(2);
    type_keys(&mut app, "/1");
    press(&mut app, KeyCode::Enter);
    assert_eq!(cursor(&app), "3");
    assert_eq!(said(&app), "No match below in 5 loaded rows");

    // Nor does going to the bottom run it again.
    press(&mut app, KeyCode::Char('G'));
    assert_eq!(cursor(&app), "5");
    assert!(!app.view.listing);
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
    assert!(!app.view.listing);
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
    let settled = |app: &App| !app.view.listing && app.view.stale.is_empty() && !app.view.is_busy();
    app.load_view();
    drain_until(&mut app, settled).await;
    assert_eq!(fetched(&temp), ["1", "2"]);

    // One that fails.
    flag(&temp, "fail");
    app.dispatch_action(Action::Reload);
    drain_until(&mut app, settled).await;
    assert_eq!(fetched(&temp), ["1", "2"]);

    // And one that is dropped.
    app.error_log = None;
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
    app.load_view();
    listed(&mut app).await;
    type_keys(&mut app, "/x");
    assert_eq!(cursor(&app), "ox");

    // A nearer match is listed while the prompt is open.
    std::fs::write(&list, "ant\nfox\ncat\nox\n").unwrap();
    app.load_view();
    listed(&mut app).await;
    assert_eq!(cursor(&app), "ox");
    press(&mut app, KeyCode::Enter);
    assert_eq!(cursor(&app), "fox");
}

#[tokio::test]
async fn a_search_of_an_ordinary_list_waits_for_no_rows_either() {
    let (mut app, temp) = list_app_with(HELD, "", "");
    flag(&temp, "hold");
    app.load_view();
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
    drain_until(&mut app, |app| app.view.sought.is_none()).await;
    assert_eq!(cursor(&app), "300");
    read_ahead(&mut app).await;
    assert!(app.view.listing);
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
        assert!(app.loading(), "{key:?}");
        press(&mut app, key);
        app.drain_status();
        assert!(app.view.sought.is_none() && !app.loading(), "{key:?}");
    }
}

#[tokio::test]
async fn escape_stops_a_list_before_its_first_screen_and_does_no_more() {
    let (mut app, temp) = lazy_app_with(
        r#"seq 5; while [ -e "$dir/hold" ]; do sleep 0.01; done; seq 6 1000; touch "$dir/printed""#,
        "",
    );
    flag(&temp, "hold");
    app.load_view();
    loaded(&mut app, 5).await;
    press(&mut app, KeyCode::Char(' '));
    type_keys(&mut app, "/3");
    press(&mut app, KeyCode::Enter);
    assert!(app.loading());

    press(&mut app, KeyCode::Esc);
    app.drain_status();
    assert!(!app.loading() && app.activity().is_none());
    assert_eq!(title_of(&app), "v · 5+ · 1 selected");
    assert_eq!(app.search_text(), "3", "nothing else is cleared");

    // Moving down doesn't take it up again, though one line it was waiting
    // for comes.
    press(&mut app, KeyCode::Char('j'));
    unflag(&temp, "hold");
    drain_until(&mut app, |_| temp.path().join("printed").exists()).await;
    read_ahead(&mut app).await;
    assert!(app.view.loaded() <= 6, "{}", app.view.loaded());
    assert!(app.view.listing);

    // Asking for the bottom does.
    press(&mut app, KeyCode::Char('G'));
    read_ahead(&mut app).await;
    assert_eq!(title_of(&app), "v · 40+ · 1 selected");

    // With nothing loading, it clears as it did.
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.search_text(), "");
    press(&mut app, KeyCode::Esc);
    assert!(app.view.marked.is_empty());
}

#[tokio::test]
async fn escape_stops_an_ordinary_list_until_more_is_asked_for() {
    let (mut app, temp) = list_app_with(HELD, "", "");
    flag(&temp, "hold");
    app.load_view();
    loaded(&mut app, 10).await;
    filter_by(&mut app, "1");
    press(&mut app, KeyCode::Esc);
    app.drain_status();
    assert_eq!((app.filter_text(), app.loading()), ("1", false));
    assert_eq!(title_of(&app), "v · 2 / 10+");

    // Neither a move nor what Portal filters itself asks for more.
    press(&mut app, KeyCode::Char('j'));
    filter_by(&mut app, "");
    unflag(&temp, "hold");
    drain_until(&mut app, |_| temp.path().join("printed").exists()).await;
    read_ahead(&mut app).await;
    assert!(app.view.loaded() <= 11, "{}", app.view.loaded());
    assert!(!app.loading());

    press(&mut app, KeyCode::Char('G'));
    app.drain_status();
    assert!(app.loading());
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
    app.load_view();
    read_ahead(&mut app).await;
    filter_by(&mut app, "7");
    loaded(&mut app, 3).await;
    assert_eq!(title_of(&app), "v · 3+");

    press(&mut app, KeyCode::Esc);
    app.drain_status();
    assert_eq!(app.filter_text(), "7");
    assert_eq!((title_of(&app).as_str(), cursor(&app)), ("v · 3+", "7"));
    assert!(app.view.listing && !app.loading());

    // A new filter is a new list, which loads.
    filter_by(&mut app, "8");
    app.drain_status();
    assert!(app.loading());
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
        app.load_view();
        read_ahead(&mut app).await;
        app.move_selection(3);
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
            assert!(!app.view.listing && app.view.whole && !app.view.list_failed);
            ended(&mut app, list_processes(&temp)).await;
            std::fs::remove_file(temp.path().join("processes")).unwrap();

            unflag(&temp, "hold");
            ask(&mut app);
            assert!(app.view.listing, "{filter}");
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
    app.load_view();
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
            app.load_view();
            read_ahead(&mut app).await;
            flag(&temp, "hold");
            ask(&mut app);
            loaded(&mut app, 1).await;
            assert_eq!((title_of(&app).as_str(), cursor(&app)), ("v · 1+", "7"));
            assert!(app.loading() && !app.view.is_relisting(), "{keys}");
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
    app.load_view();
    read_ahead(&mut app).await;
    filter_by(&mut app, "x");
    listed(&mut app).await;
    assert_eq!(shown(&app), ["7"]);
    assert_eq!(title_of(&app), "v · 1+");
    assert!(app.view.list_failed);
}

/// Lists thirty rows, or when filtered the first of them and the rest once
/// `hold` is gone.
const REST_LATER: &str = r#"if [ -z "$q" ]; then seq 30; else
echo 1; while [ -e "$dir/hold" ]; do sleep 0.01; done; seq 2 30; fi"#;

#[tokio::test]
async fn the_cursor_goes_back_to_its_row_when_a_new_list_reaches_it() {
    let (mut app, temp) = lazy_app_with(REST_LATER, "");
    app.load_view();
    read_ahead(&mut app).await;
    toggle(&mut app, &["9"]);
    press(&mut app, KeyCode::Char('g'));
    app.move_selection(4);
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
        app.load_view();
        read_ahead(&mut app).await;
        app.move_selection(4);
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
    app.load_view();
    read_ahead(&mut app).await;
    app.move_selection(1);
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
        app.load_view();
        read_ahead(&mut app).await;
        app.move_selection(4);
        flag(&temp, "first");
        flag(&temp, "hold");
        filter_by(&mut app, "x");
        if leave_after_first {
            unflag(&temp, "first");
            loaded(&mut app, 1).await;
        }
        run_named(&mut app, "away");
        let left = app.other_views.iter().position(|view| view.name == "v");
        let left = left.unwrap();
        if !leave_after_first {
            unflag(&temp, "first");
            drain_until(&mut app, |app| app.other_views[left].loaded() == 1).await;
        }
        if return_after_rest {
            unflag(&temp, "hold");
            drain_until(&mut app, |app| !app.other_views[left].listing).await;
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
        app.load_view();
        read_ahead(&mut app).await;
        app.move_selection(4);
        flag(&temp, "hold");
        filter_by(&mut app, "x");
        loaded(&mut app, 1).await;
        match act {
            "copy" => app.copy_value("main"),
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
        app.load_view();
        read_ahead(&mut app).await;
        app.move_selection(2);
        type_keys(&mut app, "=x");
        if enter {
            press(&mut app, KeyCode::Enter);
        } else {
            // As the end of the debounce does.
            app.apply_filter();
        }
        read_ahead(&mut app).await;
        assert!(app.view.listing && cursor(&app) == "11", "{enter}");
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
    assert_eq!((app.view.name.as_str(), said(&app)), ("w", ""));
}

#[tokio::test]
async fn acting_on_all_matching_rows_leaves_the_cursor_at_the_top() {
    let list = r#"if [ -e "$dir/again" ]; then seq 3 -1 1; else seq 3; fi"#;
    let (mut app, temp) = list_app_with(list, "", "");
    app.load_view();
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
    app.load_view();
    listed(&mut app).await;
    run_named(&mut app, "away");
    flag(&temp, "hold");
    run_named(&mut app, "back");
    loaded(&mut app, 10).await;
    run_named(&mut app, "away");
    unflag(&temp, "hold");
    let left = app.other_views.iter().position(|view| view.name == "v");
    let left = left.unwrap();
    drain_until(&mut app, |app| !app.other_views[left].listing).await;
    app.go_back();
    app.drain_status();
    assert_eq!((app.view.name.as_str(), cursor(&app)), ("v", "300"));
}

#[tokio::test]
async fn a_row_a_list_ends_without_is_not_gone_back_to() {
    let list = r#"if [ -z "$q" ]; then seq 10; else seq 3; fi"#;
    let (mut app, _temp) = lazy_app_with(list, "");
    app.load_view();
    listed(&mut app).await;
    app.move_selection(4);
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
    app.load_view();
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
    app.move_selection(39);
    read_ahead(&mut app).await;
    app.move_selection(21);
    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Char('g'));
    app.dispatch_action(Action::Reload);
    read_ahead(&mut app).await;
    assert_eq!(title_of(&app), "v · 40+", "not as far as the range's start");
    app.move_selection(39);
    read_ahead(&mut app).await;
    app.move_selection(23);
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
        app.load_view();
        read_ahead(&mut app).await;
        app.move_selection(3);
        let title = title_of(&app);

        flag(&temp, "again");
        app.dispatch_action(Action::Reload);
        loaded(&mut app, 5).await;
        assert_eq!(title_of(&app), title, "the old rows stay meanwhile");
        drain_until(&mut app, |_| temp.path().join("processes").exists()).await;
        press(&mut app, KeyCode::Esc);
        app.drain_status();
        assert!(!app.view.is_relisting() && !app.view.listing);
        assert_eq!((title_of(&app), cursor(&app)), (title, "4"), "{keys}");
        assert!(app.errors.is_empty() && !app.view.list_failed);
        ended(&mut app, list_processes(&temp)).await;
    }
}

#[tokio::test]
async fn escape_takes_what_a_new_sort_has_listed() {
    let list = r#"if [ -z "$order" ]; then seq 30; else
seq 3 -1 1; while [ -e "$dir/hold" ]; do sleep 0.01; done; fi"#;
    let (mut app, temp) = list_app_with(list, "", "");
    flag(&temp, "hold");
    app.load_view();
    listed(&mut app).await;
    app.move_selection(1);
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
    app.load_view();
    loaded(&mut app, 10).await;
    type_keys(&mut app, "/5");
    press(&mut app, KeyCode::Esc);
    assert!(!app.searching && app.loading());
}

#[tokio::test]
async fn rows_for_another_filter_count_from_the_top() {
    // What matches comes at once, and then it looks for more.
    let list = r#"if [ -z "$q" ]; then seq 3000; else seq 20 220; sleep 10; fi"#;
    for (row, stays, title) in [(10, "20", "v · 40+"), (35, "36", "v · 50+")] {
        let (mut app, _temp) = lazy_app_with(list, "");
        app.load_view();
        read_ahead(&mut app).await;
        app.move_selection(row);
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
    assert!(app.view.actions_running.is_empty());

    press(&mut app, KeyCode::Char('G'));
    listed(&mut app).await;
    run_named(&mut app, "each");
    assert_eq!(app.view.actions_running.len(), 50);
}

#[tokio::test]
async fn a_reload_of_a_lazy_list_swaps_in_as_much_as_is_wanted() {
    let (mut app, temp) = lazy_app(ENDLESS_WITH_CHILD).await;
    app.move_selection(25);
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
    app.move_selection(5);
    read_ahead(&mut app).await;
    assert_eq!(title_of(&app), "v · 70+");
}

#[tokio::test]
async fn a_reload_reads_as_far_as_the_selected_rows_were() {
    let (mut app, _temp) = lazy_app(ENDLESS).await;
    app.move_selection(400);
    app.move_selection(400);
    read_ahead(&mut app).await;
    app.move_selection(400);
    toggle(&mut app, &["70"]);
    press(&mut app, KeyCode::Char('g'));
    app.dispatch_action(Action::Reload);
    read_ahead(&mut app).await;
    // Row 70's screen and three more.
    assert!(app.view.loaded() >= 100, "{}", app.view.loaded());
    assert_eq!(app.hidden_selected(), 0);
    assert!(app.lost_selected().is_none());
}

#[tokio::test]
async fn selected_rows_a_reload_hasnt_reached_stay_selected_and_hidden() {
    // From the second run on, the first rows come after a thousand others.
    let list = r#"if [ -e "$dir/again" ]; then seq 1001 2000; fi; seq 1000"#;
    let (mut app, temp) = lazy_app(list).await;
    app.view.marked.insert("no such row".into());
    toggle(&mut app, &["5"]);
    flag(&temp, "again");
    app.dispatch_action(Action::Reload);
    read_ahead(&mut app).await;
    assert!(app.view.loaded() < 100, "{}", app.view.loaded());
    assert!(title_of(&app).ends_with("+ · 2 selected, 2 hidden"));
    assert!(app.lost_selected().is_none());

    // They turn up, or the whole list says they are gone.
    while app.view.listing {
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
    app.load_view();
    read_ahead(&mut app).await;
    toggle(&mut app, &["2", "33"]);
    press(&mut app, KeyCode::Char('g'));
    run_named(&mut app, "remove");
    drain_until(&mut app, |app| app.view.index_of("33").is_none()).await;
    read_ahead(&mut app).await;
    assert!(app.view.index_of("2").is_none());
    assert_eq!(title_of(&app), "v · 70+");
    assert!(app.view.marked.is_empty() && app.lost_selected().is_none());
    assert_eq!(filters(&temp).len(), 2);
}

#[tokio::test]
async fn details_are_fetched_for_the_rows_on_screen_while_a_list_waits() {
    let details = r#"details = { command = 'echo "{\"seen\":true}"' }"#;
    let (mut app, _temp) = lazy_app_with(ENDLESS, details);
    app.load_view();
    let seen = |app: &App| {
        let items = app.view.items.iter();
        let seen = items.filter(|item| item.boolean("seen") == Some(true));
        seen.map(|item| item.id.parse().unwrap())
            .collect::<Vec<usize>>()
    };
    drain_until(&mut app, |app| seen(app).len() == 10 && !app.view.is_busy()).await;
    assert_eq!(seen(&app), (1..=10).collect::<Vec<_>>());

    // As are those that come later.
    app.move_selection(39);
    read_ahead(&mut app).await;
    app.move_selection(5);
    drain_until(&mut app, |app| seen(app).contains(&45)).await;
    assert!(!seen(&app).contains(&46) && app.view.listing);

    // While rows are being waited for, those on screen may yet change.
    press(&mut app, KeyCode::Char('g'));
    app.dispatch_action(Action::Reload);
    app.view.mark_stale([0]);
    app.drain_status();
    app.schedule_details();
    assert!(app.view.stale.contains("1"));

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
    app.move_selection(25);
    read_ahead(&mut app).await;
    run_named(&mut app, "away");
    listed(&mut app).await;
    app.go_back();
    assert_eq!((title_of(&app).as_str(), cursor(&app)), ("v · 60+", "26"));
    app.move_selection(30);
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
    app.load_view();
    app.drain_status();
    run_named(&mut app, "away");
    drain_until(&mut app, |app| !app.other_views[0].listing).await;
    app.go_back();
    assert_eq!(title_of(&app), "v · 10000");

    app.dispatch_action(Action::Reload);
    run_named(&mut app, "away");
    assert!(app.other_views[0].is_relisting());
    drain_until(&mut app, |app| !app.other_views[0].is_relisting()).await;
    app.go_back();
    assert_eq!(title_of(&app), "v · 10000");
}

#[tokio::test]
async fn a_stopped_list_in_the_history_stays_stopped_until_reloaded() {
    let (mut app, temp) = list_app_with(HELD, "", "");
    flag(&temp, "hold");
    app.load_view();
    loaded(&mut app, 10).await;
    press(&mut app, KeyCode::Esc);
    run_named(&mut app, "away");
    unflag(&temp, "hold");
    drain_until(&mut app, |_| temp.path().join("printed").exists()).await;
    listed(&mut app).await;
    app.go_back();
    app.drain_status();
    assert!(!app.loading() && app.view.loaded() <= 11);

    app.dispatch_action(Action::Reload);
    listed(&mut app).await;
    assert_eq!(title_of(&app), "v · 1000");
}

#[tokio::test]
async fn widths_are_kept_until_a_row_moves() {
    let sort = "sorts.field = { field = \"name\", order = \"desc\" }";
    let (mut app, _temp) = list_app_with("seq 3", sort, "");
    app.load_view();
    listed(&mut app).await;
    sort_by(&mut app, "field");
    assert_eq!(app.widest_content(vec![9]), [9]);
    for (name, widest) in [("0", 9), ("4", 1)] {
        let index = app.view.upsert_item(Item::new(name));
        app.place_rows(&[index]);
        assert_eq!(app.widest_content(vec![1]), [widest], "{name}");
    }
}

#[tokio::test]
async fn a_taller_terminal_reads_on_once_it_is_drawn() {
    let (mut app, _temp) = lazy_app(ENDLESS).await;
    // What woke it for those rows is over, and nothing else is to come.
    app.view.wake.clone().woken().await;
    let mut terminal = Terminal::new(TestBackend::new(60, 52)).unwrap();
    let mut events = no_events();
    while app.view.loaded() == 40 {
        let turn = app.turn(&mut terminal, &mut events);
        let turned = tokio::time::timeout(PROMPTLY, turn).await;
        assert!(turned.expect("drawing wakes it").unwrap());
    }
}

/// An app reading a list that never ends, once updates are streaming in,
/// and a terminal for it.
async fn streaming_app() -> (App, tempfile::TempDir, Terminal<TestBackend>) {
    let (mut app, temp) = list_app_with(ENDLESS, "", "");
    app.load_view();
    let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
    let mut events = no_events();
    while app.view.loaded() < 10_000 {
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
    assert!(app.loading());
    app.turn(&mut terminal, &mut events).await.unwrap();
    assert!(!app.loading());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_held_down_keeps_no_rows_waiting() {
    let (mut app, _temp, mut terminal) = streaming_app().await;
    // One that does nothing is always ready.
    let mut events = stream::repeat_with(|| Ok(Event::Key(KeyEvent::from(KeyCode::F(9)))));
    let started = Instant::now();
    while app.view.loaded() < 50_000 {
        assert!(started.elapsed() < 5 * PROMPTLY, "{}", app.view.loaded());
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
    app.error_log = None;
    press(&mut app, KeyCode::Char('g'));
    app.dispatch_action(Action::Reload);
    read_ahead(&mut app).await;
    assert_eq!(title_of(&app), "v · 40+");
    press(&mut app, KeyCode::Char('G'));
    listed(&mut app).await;
    assert_eq!(title_of(&app), "v · 50+");
}

#[tokio::test]
async fn a_startup_filter_acts_on_a_lazy_list_with_one_match() {
    for (list, jumps) in [(r#"echo "$q""#, true), (r#"echo "$q"; echo again"#, false)] {
        let temp = tempfile::tempdir().unwrap();
        let config = Config::from_str(&format!(
            "[views.v]\ndefault_action = \"go\"\n\
                 [views.v.vars]\nq = \"\"\n\
                 [views.v.list]\nlazy = true\nfilter_var = \"q\"\ncommand = '{list}'\n\
                 [views.v.actions]\ngo = {{ run = \"true\", mode = \"handoff\" }}\n"
        ))
        .unwrap();
        let handoff = Some(temp.path().join("handoff"));
        let mut app = App::new(config, handoff, Some("500".into()));
        app.load_view();
        app.await_direct_jump().await;
        assert_eq!(app.jump_to_only_match(), jumps, "{list}");
    }
}

// ── failures and losses that arrive on their own ─────────────────

/// The line along the bottom, as drawn on a terminal 40 columns wide.
fn status_line(app: &mut App) -> String {
    status_line_at(app, 40)
}

fn status_line_at(app: &mut App, width: u16) -> String {
    app.take_redraw();
    let mut terminal = Terminal::new(TestBackend::new(width, 10)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..width).map(|x| buffer[(x, 9)].symbol()).collect()
}

#[tokio::test]
async fn the_position_follows_the_cursor_through_the_rows_shown() {
    let (mut app, temp) = file_app("bee\nant\ncat\n");
    let by_name = toml::from_str("field = \"name\"").unwrap();
    app.view.sorts = vec![("name".into(), by_name)];
    finish_list(&mut app).await;
    assert!(status_line(&mut app).ends_with(" 1 of 3"));
    app.move_selection(1);
    assert!(status_line(&mut app).ends_with(" 2 of 3"));
    app.dispatch_action(Action::JumpBottom);
    assert!(status_line(&mut app).ends_with(" 3 of 3"));

    // It stays on its item as the rows are reordered and replaced.
    sort_by(&mut app, "name");
    assert_eq!(app.current_item().unwrap().id, "cat");
    assert!(status_line(&mut app).ends_with(" 3 of 3"));
    reload_with(&mut app, &temp, "cat\ndog\nemu\nfox\n").await;
    assert!(status_line(&mut app).ends_with(" 1 of 4"));

    filter_by(&mut app, "o");
    assert!(status_line(&mut app).ends_with(" 1 of 2"));
    app.move_selection(1);
    assert!(status_line(&mut app).ends_with(" 2 of 2"));
    filter_by(&mut app, "zzz");
    assert!(!status_line(&mut app).contains(" of "));
}

#[tokio::test]
async fn the_position_has_the_titles_plus_as_rows_stream_in() {
    let (mut app, temp) = filtering_app("", "", None);
    flag(&temp, "partial");
    flag(&temp, "hold");
    app.load_view();
    assert!(!status_line(&mut app).contains(" of "), "no rows yet");
    loaded(&mut app, 1).await;
    assert!(status_line(&mut app).ends_with(" 1 of 1+"));
    assert!(ui::bar::view_title(&app, 1).ends_with(" · 1+"));
    unflag(&temp, "hold");
    listed(&mut app).await;
    assert!(status_line(&mut app).ends_with(" 1 of 3"));

    // What the list command leaves is what's counted.
    unflag(&temp, "partial");
    filter_by(&mut app, "a");
    listed(&mut app).await;
    assert!(status_line(&mut app).ends_with(" 1 of 2"));
}

#[tokio::test]
async fn the_position_shows_at_a_prompt_with_room_for_it() {
    let (mut app, _temp) = file_app("ant\nbee\n");
    finish_list(&mut app).await;
    app.dispatch_action(Action::Search);
    assert!(status_line(&mut app).ends_with("   1 of 2"));
    // The prompt keeps its width, and a position is never cut.
    let line = status_line_at(&mut app, 30);
    assert!(!line.contains("of") && !line.contains('…'), "{line}");
}

#[tokio::test]
async fn a_list_failing_at_the_filter_prompt_leaves_the_typing_alone() {
    let (mut app, temp) = filtering_app("filter_debounce = 0", "", None);
    open(&mut app).await;
    flag(&temp, "fail");
    type_keys(&mut app, "=a");
    listed(&mut app).await;
    assert!(app.error_log.is_none(), "no popup to take the next key");
    assert_eq!(app.errors.len(), 1);
    let line = status_line(&mut app);
    assert_eq!(line, "Filter: a                   ⚠ 1 │ 1 of 3");

    unflag(&temp, "fail");
    type_keys(&mut app, "nt");
    assert_eq!((app.filtering, app.typed_filter()), (true, "ant"));
    listed(&mut app).await;
    assert_eq!(shown(&app), ["ant"]);

    press(&mut app, KeyCode::Enter);
    assert!(app.error_log.is_none());
    let line = status_line(&mut app);
    assert!(line.contains('⚠'), "{line}");
}

#[tokio::test]
async fn a_reload_failing_at_the_search_prompt_leaves_the_typing_alone() {
    let (mut app, temp) = file_app("ant\nbee\n");
    finish_list(&mut app).await;
    app.dispatch_action(Action::Search);
    std::fs::remove_file(temp.path().join("list")).unwrap();
    app.load_view();
    listed(&mut app).await;

    assert!(app.error_log.is_none());
    assert_eq!(app.errors.len(), 1);
    type_keys(&mut app, "be");
    assert_eq!(app.search_textarea.lines()[0], "be");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.current_item().unwrap().id, "bee");
    assert!(status_line(&mut app).contains('⚠'));

    // With no prompt open, the log opens as ever.
    app.load_view();
    listed(&mut app).await;
    assert!(app.error_log.is_some());
}

#[tokio::test]
async fn a_list_that_cant_start_leaves_a_prompt_alone_too() {
    let (mut app, _temp) = filtering_app("", "", None);
    open(&mut app).await;
    app.filtering = true;
    // Nothing can be started with a NUL in its environment.
    let rows = app.view.items.len();
    filter_by(&mut app, "a\0");
    app.drain_status();
    assert!(rows > 0 && app.view.items.len() == rows, "they stay");
    assert_eq!(app.errors.len(), 1);
    assert!(app.error_log.is_none());
    assert!(app.view.list_failed);

    app.filtering = false;
    filter_by(&mut app, "b\0");
    assert!(app.error_log.is_some());
}

#[tokio::test]
async fn the_sign_of_an_error_is_never_cut_off() {
    let (mut app, _temp) = file_app("ant\n");
    finish_list(&mut app).await;
    app.push_error("v".into(), "broke".into());
    let line = status_line(&mut app);
    assert!(line.ends_with("  ⚠ v: broke (1 total) │ 1 of 1"), "{line}");
    assert!(!line.contains('…'), "nothing is cut: {line}");

    filter_by(&mut app, &"a".repeat(50));
    let line = status_line(&mut app);
    assert!(line.starts_with("Filter: aaa"), "{line}");
    assert!(
        line.ends_with("…   ⚠ v: broke"),
        "no key is bound here: {line}"
    );

    let key = Key::from(KeyEvent::from(KeyCode::Char('e')));
    app.keymap.insert(key, Action::ShowErrors);
    let line = status_line(&mut app);
    assert!(line.ends_with("…   ⚠ v · e to show"), "{line}");
}

/// A themed app with `e` showing errors and these keys besides.
fn barred_app(settings: &str) -> App {
    let config = Config::from_str(&format!(
        "{settings}\n[views.v.list]\ncommand = \"true\"\n\
             [keybindings]\n\"e\" = \"show_errors\"\n\"q\" = \"quit\"\n\
             \"/\" = \"search\"\n\"=\" = \"filter\"\n"
    ))
    .unwrap();
    App::new(config, None, None)
}

#[test]
fn the_warning_about_queued_actions_is_whole_at_40_columns() {
    let mut app = barred_app("");
    app.set_filter(&"a long filter ".repeat(9));
    app.set_applied_filter();
    app.search_query = "something searched for".into();
    app.push_error("v".into(), "broke".into());
    app.notice = Some(("Copied".into(), Instant::now()));
    app.view.lost_selected = Some((2, None));
    app.view.listing = true;
    for queued in [1, 12, 999] {
        app.queued_actions.store(queued, Ordering::Relaxed);
        app.leave_warned = Some(Instant::now());
        let line = status_line(&mut app);
        assert_eq!(
            line.trim_end(),
            format!("Press again to leave and drop {queued} queued")
        );
    }
    let line = status_line_at(&mut app, 200);
    assert!(
        line.starts_with("Filter: a long"),
        "where there's room: {line}"
    );
    assert!(
        line.contains("999 queued actions would be dropped. Press again to leave"),
        "{line}"
    );
}

#[test]
fn opening_a_prompt_withdraws_the_warning_about_leaving() {
    for open in ['=', '/'] {
        let mut app = barred_app("");
        app.queued_actions.store(2, Ordering::Relaxed);
        press(&mut app, KeyCode::Char('q'));
        assert!(app.leave_warning().is_some());

        press(&mut app, KeyCode::Char(open));
        assert!(app.leave_warning().is_none());
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Char('q'));
        assert!(app.running, "it asks again");
    }
}

#[test]
fn errors_stay_at_the_right_edge_as_other_things_come_and_go() {
    let mut app = barred_app("");
    app.push_error("v".into(), "broke".into());
    let error = "⚠ v: broke (1 total) · e to show";
    let changes: [fn(&mut App); 5] = [
        |_| {},
        |app| app.view.operations_done_at = Some(SystemTime::now()),
        |app| app.notice = Some(("Copied".into(), Instant::now())),
        |app| {
            app.set_filter("abc");
            app.set_applied_filter();
        },
        |app| app.filtering = true,
    ];
    for change in changes {
        change(&mut app);
        let line = status_line_at(&mut app, 80);
        let shown = if app.filtering { "  ⚠ 1" } else { error };
        assert!(line.ends_with(shown), "{line}");
    }
    app.filtering = false;
    let line = status_line_at(&mut app, 80);
    assert!(
        line.starts_with("Filter: abc │ Copied │ ✓ Done │ "),
        "{line}"
    );
}

#[test]
fn an_open_prompt_keeps_its_width_and_scrolls_as_it_is_typed_in() {
    let mut app = barred_app("");
    app.push_error("v".into(), "a rather long error message".into());
    app.view.operations_done_at = Some(SystemTime::now());
    let draw = |app: &mut App| {
        let mut terminal = Terminal::new(TestBackend::new(60, 10)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        let line: String = (0..60).map(|x| buffer[(x, 9)].symbol()).collect();
        let cursor = (0..60).find(|&x| {
            buffer[(x, 9)]
                .modifier
                .contains(ratatui::style::Modifier::REVERSED)
        });
        (line, cursor)
    };
    press(&mut app, KeyCode::Char('='));
    let (empty, cursor) = draw(&mut app);
    assert_eq!(cursor, Some(8), "after the label: {empty}");
    let beside = |line: &str| line[line.find(" │ ").unwrap()..].to_string();

    type_keys(&mut app, "abc");
    let (short, cursor) = draw(&mut app);
    assert_eq!(cursor, Some(11), "{short}");
    assert_eq!(beside(&short), beside(&empty), "nothing moved");

    type_keys(&mut app, &"0123456789".repeat(4));
    let (long, cursor) = draw(&mut app);
    assert_eq!(beside(&long), beside(&empty), "nothing moved");
    assert!(long.starts_with("Filter: "), "{long}");
    assert!(long.contains("789"), "the end shows: {long}");
    assert!(!long.contains("abc"), "the start has scrolled off: {long}");
    assert!(cursor.is_some_and(|x| x > 11), "{long}");
}

#[test]
fn an_error_at_a_prompt_takes_only_the_room_of_its_count() {
    for open in ['=', '/'] {
        let mut app = barred_app("");
        press(&mut app, KeyCode::Char(open));
        type_keys(&mut app, &"a".repeat(150));
        // The line, and the column of the cursor at the end of the input.
        let draw = |app: &mut App| {
            let mut terminal = Terminal::new(TestBackend::new(120, 10)).unwrap();
            terminal.draw(|frame| app.draw(frame)).unwrap();
            let buffer = terminal.backend().buffer();
            let line: String = (0..120).map(|x| buffer[(x, 9)].symbol()).collect();
            let cursor = (0..120).find(|&x| {
                buffer[(x, 9)]
                    .modifier
                    .contains(ratatui::style::Modifier::REVERSED)
            });
            (line, cursor)
        };
        assert_eq!(draw(&mut app).1, Some(119), "the whole line");

        app.push_error("v".into(), "connection timed out".into());
        let (line, cursor) = draw(&mut app);
        assert_eq!(cursor, Some(113), "{line}");
        assert!(line.ends_with("a    ⚠ 1"), "{line}");

        press(&mut app, KeyCode::Enter);
        let line = status_line_at(&mut app, 120);
        assert!(
            line.ends_with("⚠ v: connection timed out (1 total) · e to show"),
            "{line}"
        );
    }
}

#[test]
fn the_idle_line_at_40_columns_starts_with_help() {
    let config = Config::from_str(&format!(
        "{}\n[views.v.list]\ncommand = \"true\"\n",
        include_str!("../../config/defaults.toml")
    ))
    .unwrap();
    let mut app = App::new(config, None, None);
    assert_eq!(
        status_line(&mut app),
        "? help · / search · = filter · a actions"
    );
    assert_eq!(status_line_at(&mut app, 12).trim_end(), "? help");
}

#[test]
fn an_error_without_room_for_its_message_keeps_its_name() {
    let mut app = barred_app("");
    app.push_error(
        "owner/some-repository-with-a-long-name".into(),
        "could not reach the server".into(),
    );
    assert_eq!(
        status_line(&mut app).trim(),
        "⚠ owner/some-repository-wit… · e to show"
    );
    // With room for some of the message, that is said instead.
    assert_eq!(
        status_line_at(&mut app, 80),
        "⚠ owner/some-repository-with-a-long-name: could not reach… (1 total) · e to show"
    );
}

#[test]
fn hints_use_the_room_left_and_none_of_a_prompt() {
    let mut app = barred_app("");
    app.view.operations_done_at = Some(SystemTime::now());
    let line = status_line_at(&mut app, 80);
    assert!(line.starts_with("✓ Done │ / search · = filter"), "{line}");
    assert_eq!(status_line_at(&mut app, 20).trim_end(), "✓ Done │ / search");
    press(&mut app, KeyCode::Char('='));
    let line = status_line_at(&mut app, 80);
    assert!(!line.contains("search"), "keys are text here: {line}");
}

#[test]
fn notice_duration_says_how_long_notices_and_done_show() {
    let millis = Duration::from_millis;
    for (setting, lasts) in [("", 3000), ("notice_duration = 100", 100)] {
        let mut app = barred_app(setting);
        for (ago, shown) in [(lasts - 50, true), (lasts + 50, false)] {
            app.notice = Some(("Copied".into(), Instant::now() - millis(ago)));
            app.view.lost_selected = Some((1, Some(Instant::now() - millis(ago))));
            app.view.operations_done_at = Some(SystemTime::now() - millis(ago));
            assert_eq!(app.live_notice().is_some(), shown, "{setting}");
            assert_eq!(app.lost_selected().is_some(), shown, "{setting}");
            assert_eq!(app.activity().is_some(), shown, "{setting}");
            let wake = app.next_wake();
            assert_eq!(wake.is_some(), shown, "{setting} {wake:?}");
            assert!(wake.is_none_or(|wait| wait <= millis(50)), "{wake:?}");
        }
    }
}

#[test]
fn a_notice_duration_of_zero_shows_none_and_wakes_for_none() {
    let mut app = barred_app("notice_duration = 0");
    app.take_redraw();
    app.notice = Some(("Copied".into(), Instant::now()));
    app.view.lost_selected = Some((1, None));
    app.view.operations_done_at = Some(SystemTime::now());
    app.take_redraw();
    std::thread::sleep(Duration::from_millis(2));
    assert_eq!(app.footer_text(), None);
    assert_eq!(app.next_wake(), None);
    // Leaving has its own time.
    app.queued_actions.store(1, Ordering::Relaxed);
    press(&mut app, KeyCode::Char('q'));
    assert!(app.leave_warning().is_some());
}

#[test]
fn a_notice_duration_that_isnt_milliseconds_is_refused() {
    for value in ["-1", "\"3s\""] {
        let error = Config::from_str(&format!("notice_duration = {value}")).unwrap_err();
        assert!(
            format!("{error:#}").contains("notice_duration"),
            "{error:#}"
        );
    }
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.toml");
    std::fs::write(&path, "notice_duration = 5\n").unwrap();
    let config = Config::load_view(Some(path), None).unwrap();
    assert_eq!(config.notice_duration, Some(5));
}

/// Select these rows, which the view must list.
fn select(app: &mut App, ids: &[&str]) {
    app.view.marked = ids.iter().map(|id| id.to_string()).collect();
}

#[tokio::test]
async fn a_new_list_says_how_many_selected_rows_it_dropped() {
    let (mut app, temp) = file_app("ant\nbee\ncat\ndog\n");
    finish_list(&mut app).await;
    select(&mut app, &["ant", "bee", "cat"]);
    reload_with(&mut app, &temp, "cat\ndog\n").await;
    assert_eq!(
        app.footer_text().unwrap(),
        "2 selected rows no longer listed"
    );
    // Ahead of a filter long enough to push it off the line.
    filter_by(&mut app, &"c".repeat(30));
    let line = status_line(&mut app);
    assert!(
        line.starts_with("2 selected rows no longer listed"),
        "{line}"
    );

    filter_by(&mut app, "");
    reload_with(&mut app, &temp, "dog\n").await;
    assert_eq!(
        app.footer_text().unwrap(),
        "1 selected row no longer listed"
    );

    // Losing none says nothing.
    app.view.lost_selected = None;
    reload_with(&mut app, &temp, "elk\n").await;
    assert_eq!(app.footer_text(), None);
}

#[tokio::test]
async fn a_loss_at_a_prompt_or_in_another_view_is_told_when_it_can_be_seen() {
    let (mut app, temp) = filtering_app("filter_debounce = 0", "", None);
    open(&mut app).await;
    select(&mut app, &["bee"]);
    type_keys(&mut app, "=a");
    listed(&mut app).await;
    let line = status_line(&mut app);
    assert!(
        line.contains("1 selected gone"),
        "beside the prompt: {line}"
    );
    assert!(
        matches!(app.view.lost_selected, Some((1, Some(_)))),
        "it can be seen, so its time has started"
    );
    press(&mut app, KeyCode::Enter);
    let line = status_line(&mut app);
    assert!(line.contains("1 selected row no longer listed"), "{line}");

    app.view.lost_selected = None;
    select(&mut app, &["ant"]);
    flag(&temp, "hold");
    filter_by(&mut app, "b");
    run_named(&mut app, "away");
    unflag(&temp, "hold");
    drain_until(&mut app, |app| {
        app.other_views.iter().all(|view| !view.listing)
    })
    .await;
    assert!(!status_line(&mut app).contains("selected"), "another view");
    app.go_back();
    let line = status_line(&mut app);
    assert!(
        line.starts_with("1 selected row no longer listed"),
        "{line}"
    );
}

#[tokio::test]
async fn rows_an_action_removed_are_not_said_to_be_lost() {
    let temp = tempfile::tempdir().unwrap();
    let list = temp.path().join("list");
    std::fs::write(&list, "ant\nbee\ncat\ndog\n").unwrap();
    let dir = temp.path().display();
    let config = Config::from_str(&format!(
        r#"
[views.v.list]
command = "cat '{dir}/list'"

[views.v.actions.remove]
run = """cd '{dir}' && grep -vx "$ITEM" list > "$ITEM" && mv "$ITEM" list"""
mode = "background"
run_on = "selected"
refresh = "list"
"#
    ))
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    // One row at a time, so they don't write over each other.
    for id in ["ant", "bee"] {
        select(&mut app, &[id]);
        run_named(&mut app, "remove");
        drain_until(&mut app, |app| {
            app.view.index_of(id).is_none() && !app.view.listing
        })
        .await;
    }
    assert!(app.view.lost_selected.is_none());

    // A row that goes some other way still counts.
    select(&mut app, &["cat"]);
    reload_with(&mut app, &temp, "dog\n").await;
    assert_eq!(app.lost_selected(), Some(1));

    // Nor does one a foreground action removed.
    app.view.lost_selected = None;
    select(&mut app, &["dog"]);
    std::fs::write(&list, "elk\n").unwrap();
    app.after_foreground(Ran {
        refresh: Refresh::List,
        ids: vec!["dog".into()],
        invalidation: None,
        interrupted: None,
        pause: false,
    });
    listed(&mut app).await;
    assert!(app.view.index_of("elk").is_some());
    assert!(app.view.lost_selected.is_none());
}

// ── searching while the list changes ─────────────────────────────

/// A view filtered by `from` with the cursor on `on`, then filtered by `to`,
/// with a search prompt opened before that list is in.
async fn searching_as_the_list_changes(from: &str, on: &str, to: &str) -> (App, tempfile::TempDir) {
    let (mut app, temp) = filtering_app("", from, None);
    open(&mut app).await;
    app.selected = app.view.index_of(on).unwrap();
    app.selection_moved = true;
    flag(&temp, "hold");
    filter_by(&mut app, to);
    press(&mut app, KeyCode::Char('/'));
    unflag(&temp, "hold");
    listed(&mut app).await;
    (app, temp)
}

#[tokio::test]
async fn cancelling_a_search_returns_to_its_row_wherever_the_list_put_it() {
    for (from, on, to) in [("a", "cat", ""), ("", "cat", "a")] {
        let (mut app, _temp) = searching_as_the_list_changes(from, on, to).await;
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.current_item().unwrap().id, on, "{from:?} to {to:?}");
    }
}

#[tokio::test]
async fn a_search_that_matches_nothing_returns_to_its_row() {
    let (mut app, _temp) = searching_as_the_list_changes("a", "cat", "").await;
    type_keys(&mut app, "zzz");
    assert_eq!(app.current_item().unwrap().id, "cat");
    // As does one erased again.
    for _ in 0..3 {
        press(&mut app, KeyCode::Backspace);
    }
    assert_eq!(app.current_item().unwrap().id, "cat");
}

#[tokio::test]
async fn a_search_whose_row_has_gone_leaves_the_cursor_where_it_is() {
    let (mut app, _temp) = searching_as_the_list_changes("", "bee", "a").await;
    type_keys(&mut app, "an");
    assert_eq!(app.current_item().unwrap().id, "ant");
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.current_item().unwrap().id, "ant");
}

#[tokio::test]
async fn a_search_opened_before_any_row_returns_to_the_top() {
    for undo in [KeyCode::Char('z'), KeyCode::Backspace, KeyCode::Esc] {
        let temp = tempfile::tempdir().unwrap();
        let go = temp.path().join("go");
        let config = Config::from_str(&format!(
                "[views.v.list]\ncommand = \"while [ ! -e '{}' ]; do sleep 0.01; done; printf 'ant\\\\nbat\\\\nbee\\\\n'\"\n",
                go.display()
            ))
            .unwrap();
        let mut app = App::new(config, None, None);
        app.load_view();
        app.dispatch_action(Action::Search);
        std::fs::write(&go, "").unwrap();
        listed(&mut app).await;

        type_keys(&mut app, "be");
        assert_eq!(app.current_item().unwrap().id, "bee");
        press(&mut app, undo);
        if undo == KeyCode::Backspace {
            press(&mut app, undo);
        }
        assert_eq!(app.current_item().unwrap().id, "ant", "{undo:?}");
        assert!(!app.selection_moved, "{undo:?}");
    }
}

#[tokio::test]
async fn a_search_returns_to_the_row_selected_after_it_opened() {
    // What the list prints before the search opens, and after.
    for (before, after) in [("", "ant bat bee"), ("ant", "bat bee")] {
        for undo in [&[KeyCode::Char('z'), KeyCode::Esc][..], &[KeyCode::Esc]] {
            let temp = tempfile::tempdir().unwrap();
            let go = temp.path().join("go");
            let config = Config::from_str(&format!(
                "[views.v.list]\ncommand = \"for i in {before}; do echo $i; done; \
                     while [ ! -e '{}' ]; do sleep 0.01; done; \
                     for i in {after}; do echo $i; done\"\n",
                go.display()
            ))
            .unwrap();
            let mut app = App::new(config, None, None);
            app.view.sought = Some(Sought {
                id: "bat".into(),
                read: true,
            });
            app.load_view();
            let listed_first = before.split_whitespace().count();
            drain_until(&mut app, |app| app.view.items.len() == listed_first).await;
            app.dispatch_action(Action::Search);
            std::fs::write(&go, "").unwrap();
            listed(&mut app).await;
            assert_eq!(app.current_item().unwrap().id, "bat");

            for &key in undo {
                press(&mut app, key);
                assert_eq!(app.current_item().unwrap().id, "bat", "{before:?} {key:?}");
            }
            assert!(app.selection_moved);
        }
    }
}

// ── what a narrow terminal is told ───────────────────────────────

/// What a terminal 40 columns wide shows.
fn screen(app: &mut App) -> String {
    app.take_redraw();
    let mut terminal = Terminal::new(TestBackend::new(40, 10)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let row = |y| (0..40).map(|x| buffer[(x, y)].symbol()).collect::<String>();
    (0..10).map(row).collect::<Vec<_>>().join("\n")
}

#[tokio::test]
async fn an_empty_view_whose_listing_failed_doesnt_say_it_found_nothing() {
    let (mut app, temp) = filtering_app("filter_debounce = 0", "", None);
    app.filtering = true;
    flag(&temp, "fail");
    open(&mut app).await;
    let failed = screen(&mut app);
    assert!(failed.contains("Listing 'v' failed"), "{failed}");
    assert!(!failed.contains("No items"), "{failed}");

    // Until another listing starts, and then for as long as none fails.
    unflag(&temp, "fail");
    flag(&temp, "hold");
    filter_by(&mut app, "zzz");
    let loading = screen(&mut app);
    assert!(loading.contains("Loading v..."), "{loading}");
    unflag(&temp, "hold");
    listed(&mut app).await;
    let nothing = screen(&mut app);
    assert!(nothing.contains("Nothing matches \"zzz\""), "{nothing}");
    filter_by(&mut app, "");
    listed(&mut app).await;
    flag(&temp, "all");
    app.view.items.clear();
    app.recompute_cache();
    let empty = screen(&mut app);
    assert!(empty.contains("No items found"), "{empty}");

    // A long name carries on to the next line.
    app.view.name = "a-view-with-quite-a-long-name".into();
    app.view.list_failed = true;
    let wrapped = screen(&mut app);
    assert!(
        wrapped.contains("a-view-with-quite-a-long-name"),
        "{wrapped}"
    );
    assert!(wrapped.contains("failed"), "{wrapped}");
}

#[tokio::test]
async fn a_view_says_what_empty_means_only_of_a_whole_unfiltered_list() {
    const MEANS: &str = "All is well";
    let empty = format!("empty = \"{MEANS}\"");
    // The list command does the filtering here.
    let (mut app, temp) = filtering_app("filter_debounce = 0", "", None);
    app.view.empty = Some(MEANS.into());
    app.filtering = true;
    flag(&temp, "hold");
    app.load_view();
    assert!(screen(&mut app).contains("Loading v..."));
    assert!(!screen(&mut app).contains(MEANS));
    unflag(&temp, "hold");
    flag(&temp, "fail");
    listed(&mut app).await;
    assert!(screen(&mut app).contains("Listing 'v' failed"));
    assert!(!screen(&mut app).contains(MEANS));
    unflag(&temp, "fail");
    app.error_log = None;
    filter_by(&mut app, "zzz");
    listed(&mut app).await;
    assert!(screen(&mut app).contains("Nothing matches \"zzz\""));
    assert!(!screen(&mut app).contains(MEANS));

    // Portal does the filtering here.
    let (mut app, temp) = list_app_with(HELD, &empty, "");
    flag(&temp, "hold");
    app.load_view();
    loaded(&mut app, 10).await;
    filter_by(&mut app, "zzz");
    assert!(!screen(&mut app).contains(MEANS));
    press(&mut app, KeyCode::Esc);
    app.drain_status();
    assert!(screen(&mut app).contains("Stopped loading v"));
    assert!(!screen(&mut app).contains(MEANS));
    unflag(&temp, "hold");

    let (mut app, _temp) = list_app_with("seq 5", &empty, "");
    app.load_view();
    listed(&mut app).await;
    filter_by(&mut app, "zzz");
    assert!(screen(&mut app).contains("Nothing matches \"zzz\""));
    assert!(!screen(&mut app).contains(MEANS));

    let (mut app, _temp) = list_app_with("true", &empty, "");
    app.load_view();
    listed(&mut app).await;
    let shown = screen(&mut app);
    assert!(shown.contains(MEANS), "{shown}");
    assert!(!shown.contains("No items found"), "{shown}");

    // A long one carries on to the next line.
    app.view.empty = Some("Everything here is up to date, so go outside".into());
    let shown = screen(&mut app);
    assert!(
        shown.contains("Everything here is up to date, so go"),
        "{shown}"
    );
    assert!(shown.contains("outside"), "{shown}");
}

#[tokio::test]
async fn a_list_that_is_only_part_isnt_said_to_have_no_match() {
    // Portal does the filtering here.
    let (mut app, temp) = list_app_with(HELD, "", "");
    flag(&temp, "hold");
    app.load_view();
    loaded(&mut app, 10).await;
    filter_by(&mut app, "zzz");
    let loading = screen(&mut app);
    assert!(loading.contains("Loading v..."), "{loading}");
    press(&mut app, KeyCode::Esc);
    app.drain_status();
    let stopped = screen(&mut app);
    assert!(stopped.contains("Stopped loading v"), "{stopped}");
    assert!(!stopped.contains("Nothing matches"), "{stopped}");
    unflag(&temp, "hold");

    let (mut app, _temp) = list_app_with("seq 5; exit 1", "", "");
    app.load_view();
    listed(&mut app).await;
    app.error_log = None;
    filter_by(&mut app, "zzz");
    let failed = screen(&mut app);
    assert!(failed.contains("Listing 'v' failed"), "{failed}");
}

#[tokio::test]
async fn a_long_filter_gives_way_to_a_notice() {
    let (mut app, temp) = filtering_app("", "", None);
    open(&mut app).await;
    flag(&temp, "hold");
    filter_by(&mut app, &"a".repeat(30));
    app.view.lost_selected = Some((2, None));
    run_named(&mut app, "each");

    let line = status_line(&mut app);
    assert!(line.starts_with(ROWS_OUTDATED), "{line}");
    let footer = app.footer_text().unwrap();
    assert!(
        footer.starts_with("Rows outdated, nothing ran │ 2 selected rows"),
        "{footer}"
    );

    // Any notice does.
    app.notice = Some(("Copied".into(), Instant::now()));
    app.view.lost_selected = None;
    let line = status_line(&mut app);
    assert!(line.contains("… │ Copied"), "{line}");
    unflag(&temp, "hold");
    listed(&mut app).await;
}

// ── rows an action was run on ────────────────────────────────────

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

#[tokio::test]
async fn going_to_what_is_already_on_screen_goes_nowhere() {
    let (mut app, temp) = filtering_app("", "", None);
    open(&mut app).await;
    run_named(&mut app, "narrow");
    listed(&mut app).await;
    filter_by(&mut app, "c");
    listed(&mut app).await;
    let history = app.back.len();

    app.goto("v", &BTreeMap::new(), None);
    let with = BTreeMap::from([("q".to_string(), "c".to_string())]);
    app.goto("v", &with, None);
    assert_eq!(app.back.len(), history);
    assert!(!app.view.listing, "not listed again");
    assert_eq!(filters(&temp), ["[]", "[b]", "[c]"]);
}

#[tokio::test]
async fn a_field_a_new_list_leaves_out_stays_until_it_is_null() {
    let config = Config::from_str(
        r#"
[views.v.vars]
q = ""

[views.v.list]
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
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    open(&mut app).await;
    for (filter, hit) in [("out", Some("first")), ("null", None)] {
        filter_by(&mut app, filter);
        listed(&mut app).await;
        assert_eq!(app.view.items[0].text("hit"), hit, "{filter}");
    }
}

// ── filter timing ────────────────────────────────────────────────

/// An app on a view of `ant`, `bee`, and `cat`, with these lines of
/// `config.toml` and of the view.
fn timed_app(global: &str, view: &str) -> App {
    let config = Config::from_str(&format!(
        "{global}\n{}\n[views.v]\n{view}\n[views.v.list]\ncommand = \"true\"\n",
        include_str!("../../config/defaults.toml").replace("filter_on = \"change\"\n", ""),
    ))
    .unwrap();
    let mut app = App::new(config, None, None);
    for name in ["ant", "bee", "cat"] {
        let mut item = Item::new(name);
        item.set_value("name", serde_json::Value::String(name.into()));
        app.view.upsert_item(item);
    }
    app.recompute_cache();
    app
}

/// Let this much time pass on the paused clock, handling what wakes.
async fn pass(app: &mut App, milliseconds: u64) {
    let until = tokio::time::Instant::now() + Duration::from_millis(milliseconds);
    while tokio::time::timeout_at(until, app.wait_for_something(&mut no_events()))
        .await
        .is_ok()
    {}
}

#[test]
fn a_filter_applies_as_it_is_typed_unless_something_says_otherwise() {
    let mut app = timed_app("", "");
    type_keys(&mut app, "=be");
    assert_eq!(shown(&app), ["bee"]);
    assert!(!app.filter_unapplied());
    assert_eq!(app.next_wake(), None, "nothing waits");

    // The shipped defaults say the same.
    let shipped = Config::from_str(include_str!("../../config/defaults.toml")).unwrap();
    assert_eq!(shipped.filter_on, Some(FilterOn::Change));
    assert_eq!(shipped.filter_debounce, None);
}

#[test]
fn on_enter_nothing_follows_the_typed_text_until_enter() {
    let mut app = timed_app("filter_on = \"enter\"", "");
    press(&mut app, KeyCode::Char(' '));
    type_keys(&mut app, "=be");
    assert!(app.filter_unapplied());
    assert_eq!(app.filter_text(), "");
    assert_eq!(shown(&app), ["ant", "bee", "cat"]);
    assert_eq!(app.targets(RunOn::Matching).len(), 3);
    assert_eq!(app.hidden_selected(), 0);
    assert_eq!(app.next_wake(), None);

    press(&mut app, KeyCode::Enter);
    assert!(!app.filtering && !app.filter_unapplied());
    assert_eq!(shown(&app), ["bee"]);
    assert_eq!(app.targets(RunOn::Matching).len(), 1);
    assert_eq!(app.hidden_selected(), 1);

    // Emptying the prompt shows the rest only on Enter.
    press(&mut app, KeyCode::Char('='));
    press_all(&mut app, &[KeyCode::Backspace, KeyCode::Backspace]);
    assert!(app.filter_unapplied());
    assert_eq!(shown(&app), ["bee"]);
    press(&mut app, KeyCode::Enter);
    assert_eq!(shown(&app), ["ant", "bee", "cat"]);
}

#[test]
fn each_level_of_settings_overrides_the_ones_below() {
    let timing = |global: &str, file: &str, overlay: &str| {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("views")).unwrap();
        std::fs::write(
            dir.path().join("views/v.toml"),
            format!("[views.v]\n{file}\n[views.v.list]\ncommand = \"true\"\n"),
        )
        .unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, format!("{global}\n[views.v]\n{overlay}\n")).unwrap();
        let config = Config::load_view(Some(path), Some("v")).unwrap();
        let app = App::new(config, None, None);
        (app.filter_on(), app.filter_debounce().as_millis())
    };
    use FilterOn::{Change, Enter};
    let enter = "filter_on = \"enter\"";
    let change = "filter_on = \"change\"";
    assert_eq!(timing("", "", ""), (Change, 0));
    assert_eq!(timing(enter, "", ""), (Enter, 0));
    assert_eq!(timing(enter, change, ""), (Change, 0));
    assert_eq!(timing(enter, change, enter), (Enter, 0));
    assert_eq!(timing("", enter, change), (Change, 0));
    assert_eq!(timing("filter_debounce = 10", "", ""), (Change, 10));
    assert_eq!(
        timing("filter_debounce = 10", "filter_debounce = 20", ""),
        (Change, 20)
    );
    assert_eq!(
        timing(
            "filter_debounce = 10",
            "filter_debounce = 20",
            "filter_debounce = 0"
        ),
        (Change, 0)
    );
    // Each setting is resolved on its own.
    assert_eq!(timing("filter_debounce = 10", enter, ""), (Enter, 10));
}

#[test]
fn bad_filter_settings_are_refused_and_name_the_setting() {
    for (global, view, name) in [
        ("filter_on = \"later\"", "", "filter_on"),
        ("filter_debounce = -1", "", "filter_debounce"),
        ("", "filter_on = true", "filter_on"),
        ("", "filter_debounce = \"1s\"", "filter_debounce"),
    ] {
        let error = Config::from_str(&format!(
            "{global}\n[views.v]\n{view}\n[views.v.list]\ncommand = \"true\"\n"
        ))
        .unwrap_err();
        assert!(format!("{error:#}").contains(name), "{error:#}");
    }
}

#[test]
fn the_session_toggle_wins_over_every_view() {
    let mut app = timed_app("", "filter_on = \"change\"");
    app.dispatch_action(Action::ToggleFilterOn);
    assert_eq!(app.filter_on(), FilterOn::Enter);
    assert_eq!(app.notice.as_ref().unwrap().0, "Filtering on Enter");
    type_keys(&mut app, "=be");
    assert_eq!(shown(&app).len(), 3);
    press(&mut app, KeyCode::Enter);

    app.view.filter_on = Some(FilterOn::Change);
    assert_eq!(app.filter_on(), FilterOn::Enter);
    app.dispatch_action(Action::ToggleFilterOn);
    app.view.filter_on = Some(FilterOn::Enter);
    assert_eq!(app.filter_on(), FilterOn::Change);
}

#[tokio::test(start_paused = true)]
async fn a_debounce_waits_for_typing_to_pause() {
    let mut app = timed_app("filter_debounce = 500", "");
    type_keys(&mut app, "=b");
    assert_eq!(app.next_wake(), Some(Duration::from_millis(500)));
    pass(&mut app, 400).await;
    type_keys(&mut app, "e");
    pass(&mut app, 400).await;
    assert!(app.filter_unapplied(), "typing restarted the wait");
    assert_eq!(shown(&app).len(), 3);
    // Moving in the text doesn't.
    press(&mut app, KeyCode::Left);
    app.take_redraw();
    pass(&mut app, 100).await;
    assert_eq!(shown(&app), ["bee"]);
    assert!(app.filtering && !app.filter_unapplied());
    assert!(app.take_redraw());
    assert_eq!(app.next_wake(), None);
}

#[test]
fn text_changed_by_a_paste_of_nothing_is_still_a_change() {
    let mut app = timed_app("", "");
    type_keys(&mut app, "=beet");
    assert!(shown(&app).is_empty());
    // Pasting with nothing yanked only deletes what is selected.
    app.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
    app.handle_key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL));
    assert_eq!((app.typed_filter(), app.filter_text()), ("bee", "bee"));
    assert_eq!(shown(&app), ["bee"]);
}

#[tokio::test]
async fn a_reload_follows_the_applied_filter_and_keeps_the_typed_text() {
    let (mut app, temp) = file_app("ant\nbee\ncat\n");
    finish_list(&mut app).await;
    app.view.filter_on = Some(FilterOn::Enter);
    app.dispatch_action(Action::Filter);
    type_keys(&mut app, "a");
    press(&mut app, KeyCode::Enter);
    app.dispatch_action(Action::Filter);
    type_keys(&mut app, "n");

    std::fs::write(temp.path().join("list"), "ant\nbee\ncow\nyak\n").unwrap();
    app.load_view();
    finish_list(&mut app).await;

    assert_eq!(shown(&app), ["ant", "yak"]);
    assert_eq!((app.typed_filter(), app.filter_text()), ("an", "a"));
    assert!(app.filtering);
}

#[tokio::test(start_paused = true)]
async fn typing_back_to_the_applied_filter_waits_for_nothing() {
    let mut app = timed_app("filter_debounce = 500", "");
    type_keys(&mut app, "=b");
    press(&mut app, KeyCode::Backspace);
    assert!(!app.filter_unapplied());
    assert_eq!(app.next_wake(), None);
}

#[tokio::test(start_paused = true)]
async fn enter_and_escape_end_a_debounce_at_once() {
    let mut app = timed_app("filter_debounce = 500", "");
    type_keys(&mut app, "=be");
    press(&mut app, KeyCode::Enter);
    assert_eq!(shown(&app), ["bee"]);
    assert_eq!(app.next_wake(), None);

    press(&mut app, KeyCode::Char('='));
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Esc);
    assert_eq!((app.filter_text(), app.typed_filter()), ("", ""));
    assert_eq!(shown(&app).len(), 3);
    assert_eq!(app.next_wake(), None);
    pass(&mut app, 1000).await;
    assert_eq!(shown(&app).len(), 3);
}

#[tokio::test(start_paused = true)]
async fn leaving_a_view_drops_the_filter_waiting_to_apply() {
    let (_temp, mut app) = app_with(
        "default_view = \"git\"\nfilter_debounce = 500\n",
        &[("git", "branches worktrees"), ("other", "other")],
    );
    type_keys(&mut app, "=zz");
    app.open_view("other");
    assert_eq!((app.filtering, app.filter_text()), (false, ""));
    assert!(app.filter_typed_at.is_none());
    app.go_back();
    assert_eq!((app.filter_text(), app.typed_filter()), ("", ""));
    assert!(app.filter_typed_at.is_none());
}

#[tokio::test]
async fn a_startup_filter_applies_at_once_in_every_mode() {
    for global in ["filter_on = \"enter\"", "filter_debounce = 60000"] {
        let config = Config::from_str(&format!(
            "{global}\n[views.v]\ndefault_action = \"go\"\n\
                 [views.v.list]\ncommand = \"echo ant; echo bee\"\n\
                 [views.v.actions.go]\nrun = \"true\"\nmode = \"handoff\"\n"
        ))
        .unwrap();
        let mut app = App::new(config, None, Some("be".into()));
        app.load_view();
        wait_for_lists(&mut app).await;
        assert_eq!(shown(&app), ["bee"]);
        assert!(!app.filter_unapplied());

        // Which is what the single match's action goes by.
        let handoff = tempfile::NamedTempFile::new().unwrap();
        app.handoff_file = Some(handoff.path().into());
        assert!(app.jump_to_only_match());
    }
}

#[test]
fn slash_starts_an_empty_incremental_search_without_narrowing_the_list() {
    let mut app = searchable_app(&["one", "two", "three", "four"]);
    press(&mut app, KeyCode::Char('/'));
    assert!(app.searching);
    assert_eq!(app.search_textarea.lines()[0], "");
    assert_eq!(app.selected, 0);

    type_keys(&mut app, "th");

    assert_eq!(app.search_text(), "th");
    assert_eq!(app.selected, 2, "the cursor moves to the first match");
    assert_eq!(shown(&app), ["one", "two", "three", "four"]);

    press(&mut app, KeyCode::Enter);
    assert!(!app.searching);
    assert_eq!(app.search_text(), "th");
    assert_eq!(app.selected, 2);

    press(&mut app, KeyCode::Char('/'));
    assert!(app.searching);
    assert_eq!(app.search_textarea.lines()[0], "");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.search_text(), "");
}

#[test]
fn question_mark_searches_backward_from_the_cursor() {
    let mut app = searchable_app(&["one", "two", "three"]);
    app.selected = 2;
    app.selection_moved = true;

    press(&mut app, KeyCode::Char('?'));
    assert_eq!(app.search_direction, SearchDirection::Backward);
    type_keys(&mut app, "o");

    assert_eq!(app.selected, 1, "found two above three");
}

#[test]
fn next_and_previous_move_between_matches_and_wrap() {
    let mut app = searchable_app(&["one", "two", "three", "stone"]);
    press(&mut app, KeyCode::Char('n'));
    press(&mut app, KeyCode::Char('N'));
    assert_eq!(app.selected, 0, "nothing happens before a search");

    press(&mut app, KeyCode::Char('/'));
    type_keys(&mut app, "o");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.selected, 0);

    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.selected, 1);
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.selected, 3);
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.selected, 0, "n wraps to the first match");
    press(&mut app, KeyCode::Char('N'));
    assert_eq!(app.selected, 3, "N wraps to the last match");
    press(&mut app, KeyCode::Char('N'));
    assert_eq!(app.selected, 1);
}

#[test]
fn n_and_capital_n_follow_the_active_search_direction() {
    let mut app = searchable_app(&["one", "two", "three", "four"]);
    app.selected = 2;
    app.selection_moved = true;

    press(&mut app, KeyCode::Char('?'));
    type_keys(&mut app, "o");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.selected, 1, "backward search lands on two");

    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.selected, 0, "n repeats the backward search");
    press(&mut app, KeyCode::Char('N'));
    assert_eq!(app.selected, 1, "N reverses it");
}

#[test]
fn cancelling_a_search_prompt_restores_the_previous_search_direction() {
    let mut app = searchable_app(&["one", "two", "three", "four"]);
    press(&mut app, KeyCode::Char('/'));
    type_keys(&mut app, "o");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.selected, 1);

    press(&mut app, KeyCode::Char('?'));
    type_keys(&mut app, "th");
    press(&mut app, KeyCode::Esc);

    assert_eq!(app.search_direction, SearchDirection::Forward);
    assert_eq!((app.search_text(), app.selected), ("o", 1));
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.selected, 3, "n still goes forward");
}

#[tokio::test]
async fn switching_views_keeps_the_search_direction() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join("views")).unwrap();
    for name in ["a", "b"] {
        std::fs::write(
            temp.path().join(format!("views/{name}.toml")),
            format!("[views.{name}.list]\ncommand = \"true\"\n"),
        )
        .unwrap();
    }
    let path = temp.path().join("config.toml");
    std::fs::write(
        &path,
        "default_view = \"a\"\n[keybindings]\n\"?\" = \"search_backward\"\n",
    )
    .unwrap();
    let mut app = App::new(Config::load(Some(path)).unwrap(), None, None);
    for id in ["one", "two", "three", "four"] {
        let mut item = Item::new(id);
        item.set_value("name", serde_json::Value::String(id.into()));
        app.view.upsert_item(item);
    }
    app.view.status_tx = Some(updates::channel(&app.view.wake).0);
    app.recompute_cache();

    app.selected = 2;
    app.selection_moved = true;
    press(&mut app, KeyCode::Char('?'));
    type_keys(&mut app, "o");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.selected, 1);

    app.open_view("b");
    app.open_view("a");
    assert_eq!(app.view.name, "a");
    assert_eq!(app.search_direction, SearchDirection::Backward);
    assert_eq!((app.search_text(), app.selected), ("o", 1));
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.selected, 0);
}

#[test]
fn escape_cancels_the_search_prompt_without_changing_the_active_search() {
    let mut app = searchable_app(&["one", "two", "three"]);
    press(&mut app, KeyCode::Char('/'));
    type_keys(&mut app, "t");
    press(&mut app, KeyCode::Enter);
    assert_eq!((app.search_text(), app.selected), ("t", 1));

    press(&mut app, KeyCode::Char('/'));
    type_keys(&mut app, "th");
    assert_eq!((app.search_text(), app.selected), ("th", 2));
    press(&mut app, KeyCode::Esc);

    assert!(!app.searching);
    assert_eq!((app.search_text(), app.selected), ("t", 1));
}

#[test]
fn search_is_a_smart_case_substring_not_a_fuzzy_match() {
    let mut app = searchable_app(&["Alpha", "beta", "ALPINE"]);
    press(&mut app, KeyCode::Char('/'));
    type_keys(&mut app, "alp");
    assert_eq!(app.search_text(), "alp");
    assert_eq!(app.selected, 0);

    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('/'));
    type_keys(&mut app, "ALP");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.selected, 2, "uppercase query is case-sensitive");

    press(&mut app, KeyCode::Char('/'));
    type_keys(&mut app, "ap");
    assert_eq!(app.search_text(), "ap");
    assert_eq!(
        app.selected, 2,
        "substring only: none of these contain ap, so the cursor stays"
    );
}

#[test]
fn clearing_the_filter_keeps_the_current_item() {
    let mut app = searchable_app(&["one", "two", "three"]);
    press(&mut app, KeyCode::Char('='));
    type_keys(&mut app, "three");
    press(&mut app, KeyCode::Enter);
    assert_eq!(shown(&app), ["three"]);
    assert_eq!(app.view.items[app.list_selected()].id, "three");

    press(&mut app, KeyCode::Esc);
    assert_eq!(app.filter_text(), "");
    assert_eq!(shown(&app), ["one", "two", "three"]);
    assert_eq!(
        app.view.items[app.list_selected()].id,
        "three",
        "the cursor stays on the item chosen through the filter"
    );
}

#[test]
fn clearing_without_a_filter_leaves_the_cursor_where_it_is() {
    let mut app = searchable_app(&["one", "two", "three"]);
    press(&mut app, KeyCode::Char('j'));
    assert_eq!(app.view.items[app.list_selected()].id, "two");

    press(&mut app, KeyCode::Esc);
    assert_eq!(app.view.items[app.list_selected()].id, "two");

    app.clear_filter();
    assert_eq!(app.view.items[app.list_selected()].id, "two");
}

#[test]
fn escape_and_ctrl_c_clear_filter_and_search() {
    let mut app = searchable_app(&["one", "two", "three"]);
    let set_both = |app: &mut App| {
        press(app, KeyCode::Char('='));
        type_keys(app, "t");
        press(app, KeyCode::Enter);
        press(app, KeyCode::Char('/'));
        type_keys(app, "o");
        press(app, KeyCode::Enter);
        assert_eq!((app.filter_text(), app.search_text()), ("t", "o"));
    };

    set_both(&mut app);
    press(&mut app, KeyCode::Esc);
    assert_eq!((app.filter_text(), app.search_text()), ("", ""));

    set_both(&mut app);
    ctrl(&mut app, 'c');
    assert_eq!((app.filter_text(), app.search_text()), ("", ""));
}

#[test]
fn clear_filter_and_clear_search_actions_only_clear_their_own_state() {
    let mut app = searchable_app(&["one", "two", "three"]);
    app.keymap
        .insert(Key::from(KeyCode::Char('x')), Action::ClearFilter);
    app.keymap
        .insert(Key::from(KeyCode::Char('y')), Action::ClearSearch);
    let set_both = |app: &mut App| {
        press(app, KeyCode::Char('='));
        type_keys(app, "t");
        press(app, KeyCode::Enter);
        press(app, KeyCode::Char('/'));
        type_keys(app, "o");
        press(app, KeyCode::Enter);
    };

    set_both(&mut app);
    press(&mut app, KeyCode::Char('x'));
    assert_eq!((app.filter_text(), app.search_text()), ("", "o"));

    set_both(&mut app);
    press(&mut app, KeyCode::Char('y'));
    assert_eq!((app.filter_text(), app.search_text()), ("t", ""));
}

#[test]
fn typing_a_filter_keeps_the_cursor_while_the_current_item_matches() {
    let mut app = searchable_app(&["alpha", "beta", "omega"]);
    press_all(&mut app, &[KeyCode::Char('j'), KeyCode::Char('j')]);
    assert_eq!(app.view.items[app.list_selected()].id, "omega");

    press(&mut app, KeyCode::Char('='));
    type_keys(&mut app, "a");

    assert_eq!(app.filter_text(), "a", "all three match");
    assert_eq!(
        app.view.items[app.list_selected()].id,
        "omega",
        "the cursor stays on the matching current item"
    );

    press(&mut app, KeyCode::Backspace);
    type_keys(&mut app, "ph");
    assert_eq!(app.filter_text(), "ph");
    assert_eq!(
        app.view.items[app.list_selected()].id,
        "alpha",
        "only alpha matches, so the cursor moves to it"
    );
}

#[test]
fn opening_the_filter_prompt_keeps_the_cursor_in_place() {
    let mut app = searchable_app(&["one", "two", "three"]);
    press(&mut app, KeyCode::Char('j'));
    assert_eq!(app.view.items[app.list_selected()].id, "two");

    press(&mut app, KeyCode::Char('='));

    assert!(app.filtering);
    assert_eq!(app.view.items[app.list_selected()].id, "two");
}

#[test]
fn filter_preserves_text_on_second_key() {
    let mut app = app_with_repos(&[
        ("alpha", "/code/alpha"),
        ("beta", "/code/beta"),
        ("gamma", "/code/gamma"),
    ]);
    app.set_filter("alpha");
    app.recompute_cache();

    let key = KeyEvent::new(KeyCode::Char('='), crossterm::event::KeyModifiers::NONE);
    app.handle_key(key);

    assert!(app.filtering, "should enter filtering mode");
    assert_eq!(
        app.filter_text(),
        "alpha",
        "filter text should be preserved"
    );
}

// ── themes ───────────────────────────────────────────────────────

fn themed_app() -> App {
    searchable_app(&["alpha"])
}

#[test]
fn the_theme_picker_shows_each_theme_as_the_cursor_reaches_it() {
    let mut app = themed_app();
    assert_eq!(app.theme_name, "default");

    press(&mut app, KeyCode::Char('t'));
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.heading, "Themes");
    // `default` comes first, then the rest by name, all shown by label.
    let labels: Vec<&str> = menu
        .visible()
        .into_iter()
        .map(|entry| entry.label.as_str())
        .collect();
    assert_eq!(
        labels,
        [
            "Default",
            "Catppuccin Frappe",
            "Catppuccin Latte",
            "Catppuccin Macchiato",
            "Catppuccin Mocha"
        ]
    );
    assert_eq!(menu.selected, 0, "it starts on the theme in use");

    for _ in 0..4 {
        press(&mut app, KeyCode::Down);
    }
    assert_eq!(app.theme_name, "catppuccin-mocha");
    let expected = if crate::ui::theme::true_color() {
        ratatui::style::Color::Rgb(0x45, 0x47, 0x5a)
    } else {
        ratatui::style::Color::Indexed(239)
    };
    assert_eq!(app.theme.style("current").bg, Some(expected));

    press(&mut app, KeyCode::Enter);
    assert!(app.menu.is_none());
    assert_eq!(app.theme_name, "catppuccin-mocha");
}

#[test]
fn filtering_the_theme_picker_matches_labels_and_selects_by_name() {
    let mut app = themed_app();

    press_all(
        &mut app,
        &[
            KeyCode::Char('t'),
            KeyCode::Char('m'),
            KeyCode::Char('o'),
            KeyCode::Char('c'),
            KeyCode::Char('h'),
            KeyCode::Char('a'),
        ],
    );
    let menu = app.menu.as_ref().unwrap();
    let visible = menu.visible();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].label, "Catppuccin Mocha");
    assert_eq!(app.theme_name, "catppuccin-mocha");
}

#[test]
fn the_theme_picker_filters_by_theme_name_as_well_as_label() {
    let (_temp, _path, mut app) = app_from_config_file(
        "[themes.mine]\nlabel = \"Solarized\"\n[themes.mine.classes]\nerror = \"red\"\n",
    );

    press(&mut app, KeyCode::Char('t'));
    type_keys(&mut app, "mine");
    let menu = app.menu.as_ref().unwrap();
    let visible = menu.visible();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].label, "Solarized");
    assert!(matches!(&visible[0].target, MenuTarget::Theme(name) if name == "mine"));
    assert_eq!(app.theme_name, "mine");

    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('t'));
    type_keys(&mut app, "Solarized");
    let menu = app.menu.as_ref().unwrap();
    let visible = menu.visible();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].label, "Solarized");
    assert_eq!(app.theme_name, "mine");
}

#[test]
fn a_theme_with_a_blank_label_shows_its_name_in_the_picker() {
    let (_temp, _path, mut app) = app_from_config_file(
        "[themes.blank]\nlabel = \"   \"\n[themes.blank.classes]\nerror = \"red\"\n",
    );

    press(&mut app, KeyCode::Char('t'));
    let menu = app.menu.as_ref().unwrap();
    let entry = menu
        .visible()
        .into_iter()
        .find(|entry| matches!(&entry.target, MenuTarget::Theme(name) if name == "blank"))
        .unwrap();
    assert_eq!(entry.label, "blank");
}

#[test]
fn the_theme_picker_shows_a_config_label_for_a_built_in_theme() {
    let (_temp, _path, mut app) =
        app_from_config_file("[themes.catppuccin-mocha]\nlabel = \"Mocha Dark\"\n");

    press(&mut app, KeyCode::Char('t'));
    let menu = app.menu.as_ref().unwrap();
    let entry = menu
        .visible()
        .into_iter()
        .find(
            |entry| matches!(&entry.target, MenuTarget::Theme(name) if name == "catppuccin-mocha"),
        )
        .unwrap();
    assert_eq!(entry.label, "Mocha Dark");
}

fn app_from_config_file(config: &str) -> (tempfile::TempDir, PathBuf, App) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.toml");
    std::fs::write(&path, config).unwrap();
    let app = App::new(Config::load(Some(path.clone())).unwrap(), None, None);
    (temp, path, app)
}

#[test]
fn choosing_a_theme_saves_it_to_the_config_file() {
    let (_temp, path, mut app) = app_from_config_file("border = \"rounded\" # keep\n");

    press(&mut app, KeyCode::Char('t'));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);

    assert_eq!(app.theme_name, "catppuccin-frappe");
    assert!(!app.theme_from_cli);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "border = \"rounded\" # keep\ntheme = \"catppuccin-frappe\"\n"
    );
    assert_eq!(
        Config::load(Some(path)).unwrap().theme_name(),
        "catppuccin-frappe"
    );
}

#[test]
fn the_theme_picker_says_when_the_theme_came_from_the_command_line() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.toml");
    std::fs::write(&path, "theme = \"catppuccin-latte\"\n").unwrap();
    let mut config = Config::load(Some(path.clone())).unwrap();
    config.use_theme("catppuccin-mocha").unwrap();
    let mut app = App::new(config, None, None);

    press(&mut app, KeyCode::Char('t'));
    let menu = app.menu.as_ref().unwrap();
    let entry = |name: &str| {
        menu.visible()
            .into_iter()
            .find(|entry| matches!(&entry.target, MenuTarget::Theme(theme) if theme == name))
            .unwrap()
    };
    assert_eq!(entry("catppuccin-mocha").label, "Catppuccin Mocha");
    assert_eq!(entry("catppuccin-mocha").keys, "(current, from --theme)");
    assert_eq!(entry("catppuccin-latte").keys, "");

    // Keeping it writes it to the config, so it is no longer just the flag.
    press(&mut app, KeyCode::Enter);
    assert!(!app.theme_from_cli);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "theme = \"catppuccin-mocha\"\n"
    );
}

#[test]
fn the_theme_picker_does_not_call_a_configured_theme_a_command_line_one() {
    let (_temp, _path, mut app) = app_from_config_file("theme = \"catppuccin-mocha\"\n");

    press(&mut app, KeyCode::Char('t'));
    let menu = app.menu.as_ref().unwrap();
    let current = menu
        .visible()
        .into_iter()
        .find(
            |entry| matches!(&entry.target, MenuTarget::Theme(name) if name == "catppuccin-mocha"),
        )
        .unwrap();
    assert_eq!(current.label, "Catppuccin Mocha");
    assert_eq!(current.keys, "(current)");
}

#[test]
fn cancelling_the_theme_picker_leaves_the_config_file_untouched() {
    let config = "theme = \"catppuccin-latte\"\n";
    let (_temp, path, mut app) = app_from_config_file(config);

    press(&mut app, KeyCode::Char('t'));
    press(&mut app, KeyCode::Up);
    assert_eq!(app.theme_name, "catppuccin-frappe");
    press(&mut app, KeyCode::Esc);

    assert!(app.menu.is_none());
    assert_eq!(app.theme_name, "catppuccin-latte");
    assert!(!app.theme_from_cli);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), config);
}

#[test]
fn a_failed_theme_save_reports_an_error_and_leaves_the_session_consistent() {
    let broken = "theme = \"unclosed\n";

    // A different theme chosen in the picker is no longer from `--theme`.
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.toml");
    std::fs::write(&path, "theme = \"catppuccin-latte\"\n").unwrap();
    let mut config = Config::load(Some(path.clone())).unwrap();
    config.use_theme("catppuccin-mocha").unwrap();
    let mut app = App::new(config, None, None);
    std::fs::write(&path, broken).unwrap();

    press(&mut app, KeyCode::Char('t'));
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Enter);

    assert_eq!(app.theme_name, "catppuccin-macchiato");
    assert!(!app.theme_from_cli);
    assert!(app.error_log.is_some());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
    let (name, message) = app.errors.back().unwrap();
    assert_eq!(name, "theme");
    assert!(message.contains("parsing config"), "{message}");

    // Keeping the same CLI theme on failure still shows where it came from.
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.toml");
    std::fs::write(&path, "theme = \"catppuccin-latte\"\n").unwrap();
    let mut config = Config::load(Some(path.clone())).unwrap();
    config.use_theme("catppuccin-mocha").unwrap();
    let mut app = App::new(config, None, None);
    std::fs::write(&path, broken).unwrap();

    press(&mut app, KeyCode::Char('t'));
    press(&mut app, KeyCode::Enter);

    assert_eq!(app.theme_name, "catppuccin-mocha");
    assert!(app.theme_from_cli);
    assert!(app.error_log.is_some());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('t'));
    let menu = app.menu.as_ref().unwrap();
    let current = menu
        .visible()
        .into_iter()
        .find(
            |entry| matches!(&entry.target, MenuTarget::Theme(name) if name == "catppuccin-mocha"),
        )
        .unwrap();
    assert_eq!(current.keys, "(current, from --theme)");
}

#[test]
fn cancelling_the_theme_picker_goes_back_to_the_theme_in_use() {
    let mut app = themed_app();

    press(&mut app, KeyCode::Char('t'));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    assert_ne!(app.theme_name, "default");
    press(&mut app, KeyCode::Esc);

    assert!(app.menu.is_none());
    assert_eq!(app.theme_name, "default");
    assert_eq!(
        app.theme.style("current").bg,
        Some(ratatui::style::Color::Indexed(237))
    );
}

#[test]
fn a_theme_with_a_body_paints_the_whole_screen() {
    use ratatui::Terminal;
    use ratatui::style::Color;

    let mut app = themed_app();
    let screen = |app: &App| {
        let mut terminal = Terminal::new(TestBackend::new(30, 6)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        terminal.backend().buffer().clone()
    };

    // The default theme leaves the terminal's own colors.
    assert_eq!(screen(&app)[(28, 5)].bg, Color::Reset);

    app.use_theme("catppuccin-mocha");
    let buffer = screen(&app);
    let base = if crate::ui::theme::true_color() {
        Color::Rgb(0x1e, 0x1e, 0x2e)
    } else {
        Color::Indexed(235)
    };
    for (x, y) in [(0, 0), (29, 5), (15, 3)] {
        assert_eq!(buffer[(x, y)].bg, base, "at {x},{y}");
    }
}

// ── invalidating other views ───────────────────────────────────────

/// A view of rows with details, and a second one whose actions change
/// something about the rows of the first.
const INVALIDATING: &str = r#"
[views.repos.list]
command = "true"
[views.repos.details]
command = "true"
[views.repos.actions]
go = { view = "tags", with = { repo = '{item.id}' } }
[views.repos.keybindings]
"g" = "go"

[views.tags.list]
command = "true"
[views.tags.vars]
repo = "."
[views.tags.actions]
rows = { run = "true", mode = "background", invalidates = { view = "repos", item = '{vars.repo}' } }
every = { run = "true", mode = "background", run_on = "matching", invalidates = { view = "repos", item = '{item.id}' } }
several = { run = "true", mode = "background", invalidates = { view = "repos", item = '{[vars.repo, "one"]}' } }
whole = { run = "true", mode = "background", invalidates = { view = "repos" } }
slow = { run = "sleep 0.3", mode = "background", invalidates = { view = "repos" } }
looked = { run = "true", mode = "background" }
nothing = { run = "true", mode = "background", invalidates = { view = "repos", item = '{item.nothing}' } }
ask = { run = "true", mode = "foreground", invalidates = { view = "repos", item = '{vars.repo}' } }
[views.tags.keybindings]
"r" = "rows"
"e" = "every"
"s" = "several"
"w" = "whole"
"z" = "slow"
"l" = "looked"
"n" = "nothing"
"a" = "ask"

[keybindings]
"j" = "navigate_down"
"[" = "back"
"#;

/// An app in the second view, opened for the second repository, with two
/// rows of its own.
fn invalidating_app() -> App {
    let mut app = App::new(Config::from_str(INVALIDATING).unwrap(), None, None);
    for id in ["one", "two", "three"] {
        app.view.upsert_item(Item::new(id));
    }
    app.view.status_tx = Some(updates::channel(&app.view.wake).0);
    app.recompute_cache();
    press_all(&mut app, &[KeyCode::Char('j'), KeyCode::Char('g')]);
    assert_eq!(app.view.name, "tags");
    for id in ["x", "y"] {
        app.view.upsert_item(Item::new(id));
    }
    // Stands in for a listing that has ended.
    app.view.whole = true;
    app.recompute_cache();
    app
}

fn repos_of(app: &App) -> &View {
    app.other_views
        .iter()
        .find(|view| view.name == "repos")
        .expect("the first view")
}

async fn finished(app: &mut App) {
    drain_until(app, |app| app.view.actions_running.is_empty()).await;
}

#[tokio::test]
async fn an_action_makes_the_rows_it_names_stale_in_the_view_it_names() {
    let mut app = invalidating_app();
    assert!(repos_of(&app).stale.is_empty());

    press(&mut app, KeyCode::Char('r'));
    finished(&mut app).await;

    let stale = &repos_of(&app).stale;
    assert_eq!(stale.len(), 1);
    assert!(stale.contains("two"), "the repository the view is about");
}

#[tokio::test]
async fn it_does_not_matter_how_the_view_was_reached() {
    // `tags` here was never gone to from a row: it is on screen because it
    // was put there, with the repository it is about, and `repos` is only
    // another view of the same file that happens to be open.
    let mut app = invalidating_app();
    app.back.clear();
    app.view.args = vec![("repo".into(), "one".into())];

    press(&mut app, KeyCode::Char('r'));
    finished(&mut app).await;

    assert_eq!(repos_of(&app).stale.len(), 1);
    assert!(repos_of(&app).stale.contains("one"));
}

#[tokio::test]
async fn an_action_on_many_items_names_the_rows_of_all_of_them() {
    let mut app = invalidating_app();

    press(&mut app, KeyCode::Char('e'));
    finished(&mut app).await;

    // Their IDs are not rows of the first view, so there is nothing to mark.
    assert!(repos_of(&app).stale.is_empty());

    let mut app = invalidating_app();
    for id in ["x", "y"] {
        app.other_views
            .iter_mut()
            .find(|view| view.name == "repos")
            .unwrap()
            .upsert_item(Item::new(id));
    }
    press(&mut app, KeyCode::Char('e'));
    finished(&mut app).await;
    assert_eq!(repos_of(&app).stale.len(), 2);
}

#[tokio::test]
async fn an_expression_can_name_several_rows() {
    let mut app = invalidating_app();

    press(&mut app, KeyCode::Char('s'));
    finished(&mut app).await;

    let mut stale: Vec<_> = repos_of(&app).stale.iter().cloned().collect();
    stale.sort();
    assert_eq!(stale, ["one", "two"]);
}

#[tokio::test]
async fn without_rows_the_whole_view_runs_again_when_it_is_next_shown() {
    let mut app = invalidating_app();
    press(&mut app, KeyCode::Char('w'));
    finished(&mut app).await;
    assert!(repos_of(&app).reload_on_return);
    assert!(repos_of(&app).stale.is_empty(), "not only some rows");
    assert!(!repos_of(&app).listing, "not while it's out of sight");

    press(&mut app, KeyCode::Char('['));

    assert_eq!(app.view.name, "repos");
    assert!(app.view.listing, "its list command runs again");
    assert!(!app.view.reload_on_return, "once");
}

#[tokio::test]
async fn the_view_on_screen_runs_again_at_once() {
    let mut app = invalidating_app();
    press_all(&mut app, &[KeyCode::Char('z'), KeyCode::Char('[')]);
    assert_eq!(app.view.name, "repos");
    assert!(!app.view.listing);

    drain_until(&mut app, |app| app.view.listing).await;

    assert_eq!(app.view.name, "repos");
}

#[tokio::test]
async fn an_action_that_says_nothing_or_names_nothing_leaves_every_view_alone() {
    for key in ['l', 'n'] {
        let mut app = invalidating_app();

        press(&mut app, KeyCode::Char(key));
        finished(&mut app).await;

        assert!(repos_of(&app).stale.is_empty(), "{key}");
        assert!(!repos_of(&app).reload_on_return, "{key}");
    }
}

#[tokio::test]
async fn a_foreground_action_carries_what_it_changes_to_where_it_ends() {
    let mut app = invalidating_app();

    press(&mut app, KeyCode::Char('a'));

    let spawn = app.pending_spawn.as_ref().expect("it is to run");
    assert_eq!(
        spawn.rows[0].1,
        Some(Invalidation {
            view: "repos".into(),
            items: Some(vec!["two".into()]),
        })
    );
}

// ── background actions that reload ────────────────────────────────

/// An app on a directory of files, listed by a command that logs each run.
fn files_app(temp: &tempfile::TempDir, action: &str) -> App {
    let dir = temp.path().join("files");
    std::fs::create_dir(&dir).unwrap();
    for name in ["a", "b", "c"] {
        std::fs::write(dir.join(name), "").unwrap();
    }
    let (dir, log) = (
        dir.display(),
        temp.path().join("runs").display().to_string(),
    );
    let config = Config::from_str(&format!(
        r#"
[views.files.list]
command = "echo run >> '{log}'; ls '{dir}'"
[views.files.actions]
drop = {{ run = "{action}", mode = "background", refresh = "list", run_on = "matching" }}
[views.files.keybindings]
"x" = "drop"
"#
    ))
    .unwrap();
    App::new(config, None, None)
}

fn runs(temp: &tempfile::TempDir) -> usize {
    std::fs::read_to_string(temp.path().join("runs"))
        .map(|log| log.lines().count())
        .unwrap_or(0)
}

#[tokio::test]
async fn a_background_action_that_refreshes_lists_the_view_again_once_all_are_done() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("files").display().to_string();
    let mut app = files_app(&temp, &format!("rm '{dir}/{{{{id}}}}'"));
    app.load_view();
    wait_for_lists(&mut app).await;
    assert_eq!(app.view.items.len(), 3);
    assert_eq!(runs(&temp), 1);

    press(&mut app, KeyCode::Char('x'));
    drain_until(&mut app, |app| {
        app.view.items.is_empty() && !app.view.listing
    })
    .await;

    assert_eq!(runs(&temp), 2, "once, not once for each of the three");
    assert!(app.errors.is_empty(), "{:?}", app.errors);
}

#[tokio::test]
async fn a_failed_action_still_lists_again_and_says_what_went_wrong() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = files_app(&temp, "echo no >&2; exit 1");
    app.load_view();
    wait_for_lists(&mut app).await;

    press(&mut app, KeyCode::Char('x'));
    drain_until(&mut app, |app| runs(&temp) == 2 && app.errors.len() == 3).await;

    assert_eq!(app.view.items.len(), 3, "nothing was removed");
    assert!(app.errors.iter().all(|(_, message)| message == "no"));
}

// ── confirming ───────────────────────────────────────────────────

const ASKING: &str = r#"
[views.pk.list]
command = "true"
[views.pk.actions]
drop = { run = "echo gone {{name}}", mode = "foreground", confirm = '{"Drop " + item.name + "?"}' }
sweep = { run = "echo {{name}}", mode = "background", run_on = "matching", confirm = '{"Sweep " + string(count) + " items?"}' }
plain = { run = "echo {{name}}", mode = "foreground" }
vague = { run = "echo {{name}}", mode = "foreground", confirm = '{item.nothing}' }
[views.pk.keybindings]
"d" = "drop"
"s" = "sweep"
"p" = "plain"
"v" = "vague"
"#;

fn asking_app(names: &[&str]) -> App {
    let mut app = App::new(Config::from_str(ASKING).unwrap(), None, None);
    for name in names {
        let mut item = Item::new(*name);
        item.set_value("name", serde_json::Value::String((*name).into()));
        app.view.upsert_item(item);
    }
    app.recompute_cache();
    app
}

fn question(app: &App) -> Option<&str> {
    app.confirming
        .as_ref()
        .map(|confirm| confirm.question.as_str())
}

#[test]
fn an_action_with_a_question_asks_it_and_runs_nothing_yet() {
    let mut app = asking_app(&["alpha", "beta"]);

    press(&mut app, KeyCode::Char('d'));

    assert_eq!(question(&app), Some("Drop alpha?"));
    assert!(app.pending_spawn.is_none());

    // An action without one runs at once.
    let mut app = asking_app(&["alpha"]);
    press(&mut app, KeyCode::Char('p'));
    assert!(app.confirming.is_none());
    assert!(app.pending_spawn.is_some());
}

#[test]
fn only_enter_and_y_answer_yes() {
    for key in [
        KeyCode::Char('n'),
        KeyCode::Char('Y'),
        KeyCode::Char(' '),
        KeyCode::Esc,
        KeyCode::Char('q'),
    ] {
        let mut app = asking_app(&["alpha"]);
        press_all(&mut app, &[KeyCode::Char('d'), key]);
        assert!(app.confirming.is_none(), "{key:?} closes the question");
        assert!(app.pending_spawn.is_none(), "{key:?} runs nothing");
        assert!(app.running, "{key:?} doesn't quit");
    }

    for key in [KeyCode::Char('y'), KeyCode::Enter] {
        let mut app = asking_app(&["alpha"]);
        press_all(&mut app, &[KeyCode::Char('d'), key]);
        assert!(app.confirming.is_none(), "{key:?}");
        let spawn = app.pending_spawn.as_ref().expect("it ran");
        assert_eq!(spawn.rows[0].0.command, "echo gone 'alpha'", "{key:?}");
    }
}

#[tokio::test]
async fn an_action_on_many_items_asks_once_with_how_many() {
    let mut app = asking_app(&["alpha", "beta", "gamma"]);

    press(&mut app, KeyCode::Char('s'));
    assert_eq!(question(&app), Some("Sweep 3 items?"));
    press(&mut app, KeyCode::Char('n'));
    assert!(app.view.actions_running.is_empty(), "nothing was started");

    press_all(&mut app, &[KeyCode::Char('s'), KeyCode::Char('y')]);
    assert_eq!(app.view.actions_running.len(), 3);
}

#[test]
fn nothing_is_asked_where_there_is_nothing_to_act_on() {
    let mut app = asking_app(&[]);

    press(&mut app, KeyCode::Char('d'));

    assert!(app.confirming.is_none());
    assert!(app.errors.is_empty());
}

#[test]
fn a_question_that_comes_to_nothing_is_reported_and_nothing_runs() {
    let mut app = asking_app(&["alpha"]);

    press(&mut app, KeyCode::Char('v'));

    assert!(app.confirming.is_none());
    assert!(app.pending_spawn.is_none());
    let (name, message) = app.errors.back().unwrap();
    assert_eq!(name, "alpha");
    assert!(message.starts_with("confirm: gave no text"), "{message}");
}

#[test]
fn a_yes_runs_on_the_row_asked_about_wherever_the_cursor_went() {
    let mut app = asking_app(&["alpha", "beta"]);
    press(&mut app, KeyCode::Char('d'));

    app.selected = 1;
    press(&mut app, KeyCode::Char('y'));

    let spawn = app.pending_spawn.as_ref().expect("it ran");
    assert_eq!(spawn.rows[0].0.command, "echo gone 'alpha'");
}

#[test]
fn a_yes_after_the_row_asked_about_was_dropped_runs_nothing() {
    let mut app = asking_app(&["alpha", "beta"]);
    press(&mut app, KeyCode::Char('d'));

    // A reload that no longer lists it, while the question was up.
    list_again(&mut app, &["beta"]);
    press(&mut app, KeyCode::Char('y'));

    assert!(app.pending_spawn.is_none());
    let (_, message) = app.errors.back().unwrap();
    assert!(message.contains("the list changed"), "{message}");
}

/// What a reload that lists these does to the view's rows.
fn list_again(app: &mut App, ids: &[&str]) {
    app.view.begin_listing();
    for id in ids {
        let mut item = Item::new(*id);
        item.set_value("name", serde_json::Value::String((*id).into()));
        app.view.list_item(item);
    }
    app.view.finish_listing(true);
    app.recompute_cache();
    app.clamp_selection();
}

#[test]
fn the_question_is_drawn_over_the_list_with_how_to_answer() {
    use ratatui::Terminal;

    let mut app = asking_app(&["alpha"]);
    press(&mut app, KeyCode::Char('d'));

    let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let screen: String = (0..12)
        .map(|y| {
            (0..60)
                .map(|x| buffer[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");

    assert!(screen.contains("Confirm"), "{screen}");
    assert!(screen.contains("Drop alpha?"), "{screen}");
    assert!(screen.contains("Enter or y: yes"), "{screen}");
}

impl App {
    /// What the status bar says besides the filter, search, and hints.
    fn footer_text(&self) -> Option<String> {
        let messages = ui::bar::messages(self);
        (!messages.is_empty()).then(|| messages.join(" │ "))
    }
}

// ── redrawing ────────────────────────────────────────────────────

#[test]
fn a_new_app_draws_once_and_then_waits() {
    let mut app = themed_app();
    assert!(app.take_redraw());
    assert!(!app.take_redraw());
    assert!(!app.take_redraw());
}

#[test]
fn a_key_press_a_resize_or_an_error_asks_for_a_redraw() {
    let mut app = themed_app();
    app.take_redraw();

    // Even a key that does nothing, which the app can't tell from outside.
    app.handle_key(KeyEvent::from(KeyCode::F(12)));
    assert!(app.take_redraw());
    assert!(!app.take_redraw());

    app.push_error("x".into(), "failed".into());
    assert!(app.take_redraw());
    assert!(!app.take_redraw());
}

#[test]
fn a_message_that_expires_asks_for_a_redraw() {
    let mut app = themed_app();
    app.take_redraw();

    app.notice = Some(("Refreshing".into(), Instant::now()));
    assert!(app.take_redraw(), "the message appeared");
    assert!(!app.take_redraw());

    let long_ago = Instant::now() - notice() - Duration::from_secs(1);
    app.notice = Some(("Refreshing".into(), long_ago));
    assert!(app.take_redraw(), "the message went away");
    assert!(!app.take_redraw());
}

#[test]
fn a_message_beside_a_prompt_asks_for_a_redraw_when_it_goes() {
    let mut app = themed_app();
    app.notice = Some(("Refreshing".into(), Instant::now()));
    app.take_redraw();

    app.filtering = true;
    assert!(app.take_redraw(), "the prompt opened");
    app.notice = None;
    assert!(app.take_redraw(), "the message was beside it");
    assert!(!app.take_redraw());
}

#[tokio::test]
async fn updates_from_a_command_ask_for_a_redraw_and_silence_does_not() {
    let mut app = sorted_app("");
    app.take_redraw();

    finish_list(&mut app).await;
    assert!(app.take_redraw(), "the rows arrived");

    app.drain_status();
    app.schedule_details();
    assert!(!app.take_redraw(), "nothing came in");
}

// ── sleeping ─────────────────────────────────────────────────────

/// How long a notice stays when nothing says.
fn notice() -> Duration {
    Duration::from_millis(NOTICE_DURATION_MS)
}

#[test]
fn an_idle_app_has_nothing_to_wake_for() {
    let app = themed_app();
    assert_eq!(app.next_wake(), None);
}

#[test]
fn a_spinner_wakes_the_app_for_its_next_step() {
    let mut app = themed_app();
    app.view.listing = true;
    let wait = app.next_wake().expect("the spinner turns");
    assert!(wait <= Duration::from_millis(SPINNER_STEP_MS), "{wait:?}");
}

#[test]
fn a_message_wakes_the_app_for_when_it_is_over() {
    let mut app = themed_app();
    app.notice = Some(("Refreshing".into(), Instant::now()));
    let wait = app.next_wake().unwrap();
    assert!(
        wait > notice() - Duration::from_secs(1) && wait <= notice(),
        "{wait:?}"
    );

    app.notice = Some(("Refreshing".into(), Instant::now() - notice() * 2));
    assert_eq!(app.next_wake(), None, "it's over already");
}

#[test]
fn done_wakes_the_app_for_when_it_goes() {
    let mut app = themed_app();
    app.view.operations_done_at = Some(SystemTime::now());
    let wait = app.next_wake().unwrap();
    assert!(wait <= notice(), "{wait:?}");

    app.view.operations_done_at = Some(SystemTime::now() - notice() * 2);
    assert_eq!(app.next_wake(), None);
}

#[test]
fn leaving_is_only_timed_while_actions_are_queued() {
    let mut app = themed_app();
    app.leave_warned = Some(Instant::now());
    assert_eq!(app.next_wake(), None, "nothing would be dropped");

    app.queued_actions.store(2, Ordering::Relaxed);
    let wait = app.next_wake().unwrap();
    assert!(wait <= LEAVE_CONFIRM, "{wait:?}");
}

#[test]
fn a_cursor_that_has_not_rested_wakes_the_app_when_it_has() {
    let mut app = themed_app();
    app.view.details_load = DetailsLoad::Current;
    app.cursor = Some(("alpha".into(), Instant::now()));
    let wait = app.next_wake().unwrap();
    assert!(wait <= CURSOR_REST, "{wait:?}");

    app.cursor = Some(("alpha".into(), Instant::now() - CURSOR_REST * 2));
    assert_eq!(app.next_wake(), None);
}

/// The status bar is where time passing shows, so whenever it shows
/// something that goes away by itself, the app must be waking for it.
#[test]
fn whatever_the_status_shows_that_ends_by_itself_wakes_the_app() {
    let states: [(&str, fn(&mut App)); 5] = [
        ("loading", |app| app.view.listing = true),
        ("busy", |app| {
            app.view.details_running.insert("alpha".into());
        }),
        ("a message", |app| {
            app.notice = Some(("hi".into(), Instant::now()));
        }),
        ("done", |app| {
            app.view.operations_done_at = Some(SystemTime::now());
        }),
        ("leaving", |app| {
            app.queued_actions.store(1, Ordering::Relaxed);
            app.leave_warned = Some(Instant::now());
        }),
    ];
    for (name, set) in states {
        let mut app = themed_app();
        set(&mut app);
        assert!(app.footer_text().is_some(), "{name} shows in the status");
        assert!(app.next_wake().is_some(), "{name} doesn't wake the app");
    }
}

// ── waiting ──────────────────────────────────────────────────────

type NoEvents = stream::Pending<std::io::Result<Event>>;

fn no_events() -> NoEvents {
    stream::pending()
}

/// How long the wait is given, in tests that expect it to end.
const PROMPTLY: Duration = Duration::from_secs(2);

#[tokio::test]
async fn an_idle_app_sleeps_instead_of_ticking() {
    let mut app = themed_app();
    let mut events = no_events();

    // Another test's update can wake this one now and then, but a loop
    // that ticks, even at 100ms, would come back a few times in this.
    let mut returned = 0;
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(600) {
        let left = Duration::from_millis(600).saturating_sub(started.elapsed());
        if tokio::time::timeout(left, app.wait_for_something(&mut events))
            .await
            .is_ok()
        {
            returned += 1;
        }
    }
    assert!(returned <= 3, "woke {returned} times with nothing to do");
}

#[tokio::test]
async fn an_update_from_a_command_wakes_the_app_at_once() {
    let mut app = themed_app();
    let (tx, _rx) = updates::channel(&app.view.wake);
    tx.send(StatusUpdate::ListFinished { error: None }).unwrap();

    let woke = tokio::time::timeout(PROMPTLY, app.wait_for_something(&mut no_events())).await;
    assert!(woke.is_ok());
}

#[tokio::test]
async fn a_spinner_wakes_the_app_for_each_step() {
    let mut app = themed_app();
    app.view.listing = true;

    let started = Instant::now();
    let woke = tokio::time::timeout(PROMPTLY, app.wait_for_something(&mut no_events())).await;
    assert!(woke.is_ok());
    assert!(
        started.elapsed() <= Duration::from_millis(SPINNER_STEP_MS + 100),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn a_message_wakes_the_app_when_it_ends() {
    let mut app = themed_app();
    let almost_over = Instant::now() - notice() + Duration::from_millis(150);
    app.notice = Some(("Refreshing".into(), almost_over));

    let started = Instant::now();
    let woke = tokio::time::timeout(PROMPTLY, app.wait_for_something(&mut no_events())).await;
    assert!(woke.is_ok());
    assert!(started.elapsed() <= Duration::from_millis(500));
    assert!(app.take_redraw(), "the screen changes once it's over");
}

#[tokio::test]
async fn a_key_is_handled_and_the_screen_is_redrawn() {
    let mut app = themed_app();
    app.take_redraw();
    let mut events = stream::iter([Ok(Event::Key(KeyEvent::from(KeyCode::Char('t'))))]);

    assert!(app.wait_for_something(&mut events).await.unwrap());
    assert!(app.menu.is_some(), "the theme picker opened");
    assert!(app.take_redraw());
}

#[tokio::test]
async fn a_resize_redraws_and_other_events_do_not() {
    let mut app = themed_app();
    app.take_redraw();

    let mut events = stream::iter([Ok(Event::FocusGained)]);
    assert!(app.wait_for_something(&mut events).await.unwrap());
    assert!(!app.take_redraw());

    let mut events = stream::iter([Ok(Event::Resize(80, 24))]);
    assert!(app.wait_for_something(&mut events).await.unwrap());
    assert!(app.take_redraw());
}

#[tokio::test]
async fn the_wait_ends_with_the_events() {
    let mut app = themed_app();
    let mut events = stream::iter(Vec::<std::io::Result<Event>>::new());
    assert!(!app.wait_for_something(&mut events).await.unwrap());
}

#[tokio::test]
async fn a_file_opens_on_its_first_visible_view_and_goto_reaches_hidden_ones() {
    let (_temp, mut app) = picker_app(
        &[
            (
                "mixed",
                "label = \"Mixed File\"\n\
                     [views.secret]\nhidden = true\n\
                     [views.secret.list]\ncommand = \"true\"\n\
                     [views.shown]\nlabel = \"Shown\"\n\
                     [views.shown.list]\ncommand = \"true\"\n\
                     [views.shown.actions]\npeek = { view = \"secret\" }\n\
                     [views.shown.keybindings]\n\"p\" = \"peek\"\n",
            ),
            ("other", "[views.other.list]\ncommand = \"true\"\n"),
        ],
        "mixed",
    );

    assert_eq!(app.view.name, "shown", "starts on the first visible view");
    press(&mut app, KeyCode::Char('p'));
    assert_eq!(app.view.name, "secret", "goto reaches a hidden view");

    press(&mut app, KeyCode::Char('['));
    assert_eq!(app.view.name, "shown");
    app.open_view("other");
    assert_eq!(app.view.name, "other");
    app.open_view("mixed");
    assert_eq!(
        app.view.name, "shown",
        "an already-open file also opens on its first visible view"
    );
}

#[test]
fn the_view_picker_toggles_hidden_files_with_ctrl_h_across_tabs() {
    let temp = tempfile::tempdir().unwrap();
    let views = temp.path().join("views");
    std::fs::create_dir(&views).unwrap();
    std::fs::write(
        views.join("visible.toml"),
        "[views.visible.list]\ncommand = \"true\"\n",
    )
    .unwrap();
    std::fs::write(
        views.join("mixed.toml"),
        "label = \"Mixed File\"\n\
             [views.secret]\nhidden = true\n\
             [views.secret.list]\ncommand = \"true\"\n\
             [views.shown]\n[views.shown.list]\ncommand = \"true\"\n",
    )
    .unwrap();
    std::fs::write(
        views.join("secret.toml"),
        "label = \"Secret File\"\n\
             [views.secret]\nhidden = true\n\
             [views.secret.list]\ncommand = \"true\"\n",
    )
    .unwrap();
    let config_path = temp.path().join("config.toml");
    std::fs::write(
        &config_path,
        "default_view = \"visible\"\n[views.npm-global]\nhidden = true\n",
    )
    .unwrap();
    let mut app = App::new(Config::load(Some(config_path)).unwrap(), None, None);

    press(&mut app, KeyCode::Char('v'));
    let menu = app.menu.as_ref().unwrap();
    assert!(menu.hidden_toggle);
    assert!(!menu.show_hidden, "the toggle starts off");
    assert_eq!(menu.active_tab, 2);
    assert_eq!(
        menu.tabs.iter().map(|tab| tab.label).collect::<Vec<_>>(),
        ["Yours", "Built-in", "All"]
    );
    let entries = picker_entries(&app);
    let names = picker_names(&entries);
    assert!(names.contains(&"mixed"), "a partly hidden file is listed");
    assert!(!names.contains(&"secret"));
    assert!(!names.contains(&"npm-global"));

    let screen = |app: &App, width: u16| {
        use ratatui::Terminal;
        let mut terminal = Terminal::new(TestBackend::new(width, 20)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..20)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let off = screen(&app, 80);
    assert!(off.contains("show hidden: off"), "{off}");
    assert!(!off.contains("Secret File"), "{off}");

    type_keys(&mut app, "secret");
    assert!(
        app.menu.as_ref().unwrap().visible().is_empty(),
        "hidden files stay out even when the query matches"
    );

    ctrl(&mut app, 'h');
    let menu = app.menu.as_ref().unwrap();
    assert!(menu.show_hidden);
    assert_eq!(menu.query, "secret", "the typed query stays");
    assert_eq!(menu.selected, 0);
    let visible = menu.visible();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].label, "Secret File");
    assert!(visible[0].hidden);
    assert_eq!(visible[0].notes(), ["yours", "hidden", "secret"]);

    let on = screen(&app, 80);
    assert!(on.contains("show hidden: on"), "{on}");
    assert!(on.contains("Secret File"), "{on}");
    assert!(on.contains("yours · hidden · secret"), "{on}");

    press(&mut app, KeyCode::Tab);
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.active_tab, 0, "All wraps to Yours");
    assert_eq!(menu.query, "secret");
    assert_eq!(menu.selected, 0);
    assert_eq!(picker_names(&picker_entries(&app)), ["secret"]);

    press(&mut app, KeyCode::BackTab);
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.active_tab, 2);
    assert_eq!(menu.query, "secret");
    assert_eq!(picker_names(&picker_entries(&app)), ["secret"]);

    press(&mut app, KeyCode::BackTab);
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.active_tab, 1, "Built-in");
    assert_eq!(menu.query, "secret");
    assert!(picker_entries(&app).is_empty());

    for _ in 0.."secret".len() {
        press(&mut app, KeyCode::Backspace);
    }
    let builtin = picker_entries(&app);
    let names = picker_names(&builtin);
    assert!(names.contains(&"npm-global"));
    assert!(!names.contains(&"secret"), "secret is yours, not built-in");
    let npm = builtin
        .iter()
        .find(|(name, ..)| name == "npm-global")
        .unwrap();
    assert_eq!(npm.1, "Outdated global npm packages");
    assert_eq!(npm.2, ViewOrigin::Builtin);
    let menu = app.menu.as_ref().unwrap();
    let notes = menu
        .visible()
        .into_iter()
        .find(|entry| matches!(&entry.target, MenuTarget::View(name) if name == "npm-global"))
        .unwrap()
        .notes();
    assert_eq!(notes, ["built-in", "hidden", "npm-global"]);
    let builtin_screen = screen(&app, 80);
    assert!(
        builtin_screen.contains("built-in · hidden · npm-global"),
        "{builtin_screen}"
    );

    ctrl(&mut app, 'h');
    assert!(!app.menu.as_ref().unwrap().show_hidden);
    assert!(!picker_names(&picker_entries(&app)).contains(&"npm-global"));
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.menu.as_ref().unwrap().active_tab, 2);
    let all_entries = picker_entries(&app);
    let all = picker_names(&all_entries);
    assert!(!all.contains(&"secret"));
    assert!(!all.contains(&"npm-global"));
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.menu.as_ref().unwrap().active_tab, 0);
    assert!(!picker_names(&picker_entries(&app)).contains(&"secret"));

    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('v'));
    let menu = app.menu.as_ref().unwrap();
    assert!(
        !menu.show_hidden,
        "each picker open starts with the toggle off"
    );
    assert_eq!(menu.active_tab, 2);
    assert!(!picker_names(&picker_entries(&app)).contains(&"secret"));

    ctrl(&mut app, 'h');
    let narrow = screen(&app, 24);
    assert!(narrow.contains("[All]"), "{narrow}");
    assert!(narrow.contains("show hidden: on"), "{narrow}");
    assert!(narrow.contains('…'), "{narrow}");

    type_keys(&mut app, "secret");
    press(&mut app, KeyCode::Enter);
    assert!(app.menu.is_none());
    assert_eq!(app.view.name, "visible");
    assert!(app.error_log.is_some());
    let (_, message) = app.errors.back().unwrap();
    assert!(message.contains("every view"), "{message}");
    assert!(message.contains("hidden"), "{message}");
}

// ── multi-select ─────────────────────────────────────────────────

/// A view whose commands add the row they ran on to `$log`, sorted by name,
/// with `rank` to sort the other way.
fn selecting_app(names: &[&str]) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let log = temp.path().join("log").display().to_string();
    let listed = temp.path().join("listed").display().to_string();
    let config = Config::from_str(&format!(
            r#"{defaults}
[views.v]
default_sort = "name"

[views.v.list]
command = "echo listed >> '{listed}'; printf 'alpha\\nbravo\\ncharlie\\ndelta\\n'"

[views.v.sorts.name]
field = "name"
[views.v.sorts.back]
field = "name"
order = "desc"

[views.v.actions]
up = {{ run = "echo {{{{name}}}} >> '{log}'", mode = "foreground", run_on = "selected", refresh = "list" }}
bg = {{ run = "echo {{{{name}}}} >> '{log}'", mode = "background", run_on = "selected" }}
one = {{ run = "echo {{{{name}}}} >> '{log}'", mode = "foreground" }}
every = {{ run = "echo {{{{name}}}} >> '{log}'", mode = "foreground", run_on = "matching" }}
ask = {{ run = "echo {{{{name}}}} >> '{log}'", mode = "foreground", run_on = "selected", confirm = '{{"Do " + string(count) + " from " + item.name + "?"}}' }}
fails = {{ run = "echo {{{{name}}}} >> '{log}'; [ {{{{name}}}} != bravo ]", mode = "foreground", run_on = "selected", refresh = "list" }}
dies = {{ run = "echo {{{{name}}}} >> '{log}'; [ {{{{name}}}} != bravo ] || kill -INT $$", mode = "foreground", run_on = "selected", refresh = "list" }}
signals = {{ run = "trap '' INT; echo {{{{name}}}} >> '{log}'; [ {{{{name}}}} != bravo ] || kill -INT $PPID", mode = "foreground", run_on = "selected" }}
waits = {{ run = "[ {{{{name}}}} != bravo ]", run_on = "selected", pause = true }}
quits = {{ run = "[ {{{{name}}}} != bravo ] || kill -INT $$", run_on = "selected", pause = true }}

[views.v.keybindings]
"u" = "up"
"b" = "bg"
"o" = "one"
"m" = "every"
"d" = "ask"
"f" = "fails"
"i" = "dies"
"p" = "signals"
"w" = "waits"
"z" = "quits"
"#,
            defaults = include_str!("../../config/defaults.toml"),
        ))
        .unwrap();
    let mut app = App::new(config, None, None);
    for name in names {
        let mut item = Item::new(*name);
        item.set_value("name", serde_json::Value::String((*name).into()));
        app.view.upsert_item(item);
    }

    app.recompute_cache();
    app.jump_top();
    (app, temp)
}

const FOUR: [&str; 4] = ["alpha", "bravo", "charlie", "delta"];

/// The selected rows, by name.
fn marked(app: &App) -> Vec<String> {
    let mut ids: Vec<String> = app.view.marked.iter().cloned().collect();
    ids.sort();
    ids
}

/// Put the cursor on a row by its ID.
fn cursor_on(app: &mut App, id: &str) {
    app.selected = app.view.index_of(id).unwrap();
    app.selection_moved = true;
}

fn toggle(app: &mut App, ids: &[&str]) {
    for id in ids {
        cursor_on(app, id);
        press(app, KeyCode::Char(' '));
    }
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

/// Run the waiting foreground action as the event loop does, without a
/// terminal to leave. One at a time, since `SIGINT` is for all of them.
fn run_waiting(app: &mut App) -> bool {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _held = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let spawn = app.pending_spawn.take().expect("an action is waiting");
    let foreground = Foreground::begin().unwrap();
    let ran = app.run_rows(spawn, &foreground);
    drop(foreground);
    let pause = ran.pause;
    app.after_foreground(ran);
    pause
}

fn lines(temp: &tempfile::TempDir, file: &str) -> Vec<String> {
    std::fs::read_to_string(temp.path().join(file))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

#[tokio::test]
async fn a_pausing_action_asks_once_after_its_rows_unless_interrupted() {
    // What `run_rows` says, for all of the rows together.
    let asks = |rows: &[&str], key: char| {
        let (mut app, _temp) = selecting_app(&FOUR);
        toggle(&mut app, rows);
        press(&mut app, KeyCode::Char(key));
        run_waiting(&mut app)
    };

    assert!(asks(&["alpha", "charlie"], 'w'));
    assert!(asks(&["alpha", "bravo", "charlie"], 'w'), "one failed");
    assert!(!asks(&["alpha", "bravo", "charlie"], 'z'), "stopped");
    assert!(!asks(&["bravo"], 'z'), "stopped on the last row");
    assert!(!asks(&["alpha"], 'u'), "not asked for");
}

#[test]
fn enter_or_ctrl_c_or_the_end_of_input_ends_the_wait() {
    let left = |keys: &[u8]| {
        let mut input = keys;
        read_until_answered(&mut input);
        input.len()
    };
    assert_eq!(left(b"q y\rmore"), 4);
    assert_eq!(left(b"\nmore"), 4);
    assert_eq!(left(b"\x03more"), 4);
    assert_eq!(left(b"q"), 0);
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
        assert!(app.confirming.is_none(), "{key}");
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
        defaults = include_str!("../../config/defaults.toml"),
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
        defaults = include_str!("../../config/defaults.toml"),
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
            defaults = include_str!("../../config/defaults.toml"),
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
    assert!(app.menu.is_none(), "{name} was chosen");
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
