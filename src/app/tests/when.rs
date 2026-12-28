//! `when`, which says which rows an action applies to, and keys and
//! `default_action` that list several actions.

use super::*;

const GLOBAL: &str = r#"
[keybindings]
"<Enter>" = "default_action"
"a" = "action_picker"
"<Space>" = "toggle_select"
"x" = ["not_here", "name"]
"y" = ["not_here", "nor_this"]
"#;

const VIEW: &str = r#"
[vars]
on = false

[list]
command = "true"

[actions]
into = { view = "other", with = { root = "{item.id}" }, when = '{item.kind == "directory"}', help = "Go in" }
edit = { run = "echo {{id}}", run_on = "selected", when = '{item.kind == "file"}' }
ask = { run = "echo {{id}}", run_on = "selected", when = '{item.kind == "file"}', confirm = '{string(count) + " " + item.id}' }
every = { run = "echo {{id}}", run_on = "matching", when = '{item.kind == "file"}' }
one = { run = "echo {{id}}", when = '{item.kind == "file"}' }
name = { copy = "{item.id}", when = '{item.kind == "file"}' }
flip = { set = { on = "{!vars.on}" }, when = '{item.kind == "file"}' }
free = { set = { on = "true" }, when = '{!vars.on}' }
text = { copy = "x", when = '{item.kind}' }
null = { copy = "x", when = '{item.nothing}' }
big = { run = "echo {{id}}", run_on = "selected", when = '{item.size > 1}' }

[keybindings]
"i" = "into"
"e" = "edit"
"k" = "ask"
"m" = "every"
"n" = "name"
"s" = "flip"
"r" = "free"
"t" = "text"
"u" = "null"
"b" = "big"
"o" = ["into", "name"]
"f" = ["into", "jump_bottom"]
"g" = ["text", "jump_bottom"]
"#;

const OTHER: &str = "[vars]\nroot = \"\"\n[list]\ncommand = \"true\"\n";

/// A directory `src` with no size, and files `a` and `b`, with the cursor on
/// `src`.
fn app_with_view(view: &str) -> (App, Arc<std::sync::Mutex<Vec<String>>>) {
    let config = Config::with_views(GLOBAL, &[("v", view), ("other", OTHER)]).unwrap();
    let mut app = App::new(config, None, None);
    let (clipboard, copied) = recording_clipboard();
    app.clipboard = clipboard;
    for (name, kind, size) in [
        ("src", "directory", None),
        ("a", "file", Some(5)),
        ("b", "file", Some(0)),
    ] {
        let mut item = Item::new(name);
        item.set_value("name", serde_json::Value::String(name.into()));
        item.set_value("kind", serde_json::Value::String(kind.into()));
        if let Some(size) = size {
            item.set_value("size", serde_json::Value::from(size));
        }
        app.lists.shown_mut().view_mut().upsert_item(item);
    }
    app.lists.shown_mut().recompute_cache();
    app.lists.shown_mut().rows_mut().go_to_top();
    (app, copied)
}

fn app() -> (App, Arc<std::sync::Mutex<Vec<String>>>) {
    app_with_view(VIEW)
}

fn key(app: &mut App, c: char) {
    press(app, KeyCode::Char(c));
}

/// The rows the waiting foreground command is to run on, which is then
/// forgotten.
fn running(app: &mut App) -> Vec<String> {
    let spawn = app.pending_spawn.take();
    let rows = spawn.into_iter().flat_map(|spawn| spawn.rows);
    rows.map(|(target, _)| target.id).collect()
}

fn on(app: &App) -> bool {
    let args = app.lists.shown().view().current_args();
    args.iter()
        .any(|(var, value)| var == "on" && value == "true")
}

fn quiet(app: &App) {
    assert!(app.errors.is_empty(), "{:?}", app.errors);
    assert_eq!(app.notice, None);
    assert!(app.confirming().is_none() && app.menu().is_none());
}

fn last_error(app: &App) -> (&str, &str) {
    let (name, message) = app.errors.back().expect("an error");
    (name, message)
}

#[tokio::test]
async fn each_kind_of_action_does_nothing_where_it_does_not_apply() {
    let (mut app, copied) = app();
    for c in ['e', 'k'] {
        key(&mut app, c);
        assert_eq!(
            app.notice.as_ref().map(|(notice, _)| notice.as_str()),
            Some("Nothing selected")
        );
        app.notice = None;
    }
    for c in ['n', 's'] {
        key(&mut app, c);
    }
    assert!(running(&mut app).is_empty());
    assert!(copied.lock().unwrap().is_empty());
    assert!(!on(&app));
    quiet(&app);

    cursor_on(&mut app, "a");
    key(&mut app, 'i');
    assert_eq!(app.lists.shown().view().config.name, "v");
    quiet(&app);

    toggle(&mut app, &["a"]);
    key(&mut app, 'e');
    assert_eq!(running(&mut app), ["a"]);
    key(&mut app, 'n');
    assert_eq!(*copied.lock().unwrap(), ["a"]);
    app.notice = None;
    key(&mut app, 's');
    assert!(on(&app));
    cursor_on(&mut app, "src");
    key(&mut app, 'i');
    assert_eq!(app.lists.shown().view().config.name, "other");
}

#[tokio::test]
async fn selected_rows_are_those_it_applies_to() {
    let (mut app, _) = app();
    toggle(&mut app, &["src", "a", "b"]);

    // The cursor's row is one of them, so the question is about it.
    cursor_on(&mut app, "b");
    key(&mut app, 'k');
    assert_eq!(app.take_question(), "2 b\na\nb");

    // It isn't, so the question is about the first.
    cursor_on(&mut app, "src");
    key(&mut app, 'k');
    assert_eq!(question(&app), Some("2 a\na\nb"));
    press(&mut app, KeyCode::Enter);
    assert_eq!(running(&mut app), ["a", "b"]);

    key(&mut app, 'e');
    assert_eq!(running(&mut app), ["a", "b"]);

    // With only the directory selected it applies to none, even with the
    // cursor on a file.
    toggle(&mut app, &["a", "b"]);
    cursor_on(&mut app, "a");
    key(&mut app, 'e');
    key(&mut app, 'k');
    assert!(running(&mut app).is_empty());
    quiet(&app);
}

#[tokio::test]
async fn hidden_selected_rows_still_apply() {
    let (mut app, _) = app();
    toggle(&mut app, &["a"]);
    app.lists.shown_mut().apply_filter("src");
    key(&mut app, 'e');
    assert_eq!(running(&mut app), ["a"]);
    quiet(&app);
}

#[tokio::test]
async fn matching_runs_on_those_of_all_the_rows() {
    let (mut app, _) = app();
    key(&mut app, 'm');
    assert_eq!(running(&mut app), ["a", "b"]);
    quiet(&app);
}

#[tokio::test]
async fn a_loading_matching_list_is_said_before_when_is_tried() {
    let (mut app, _) = app_with_view(&VIEW.replace("item.kind == \"file\"", "item.nothing"));
    app.lists.shown_mut().view_mut().whole = false;
    key(&mut app, 'm');
    assert!(app.notice.is_some());
    assert!(app.errors.is_empty());
    assert!(running(&mut app).is_empty());
}

#[tokio::test]
async fn without_a_current_item_only_a_when_that_reads_none_is_tried() {
    let config = Config::with_views(GLOBAL, &[("v", VIEW), ("other", OTHER)]).unwrap();
    let mut app = App::new(config, None, None);

    // Reading `item`, they don't apply. `selected` with none selected says so.
    for c in ['i', 'n', 's', 't', 'u', 'm'] {
        key(&mut app, c);
    }
    key(&mut app, 'e');
    assert_eq!(
        app.notice.as_ref().map(|(notice, _)| notice.as_str()),
        Some("Nothing selected")
    );
    app.notice = None;
    quiet(&app);
    assert!(running(&mut app).is_empty());

    key(&mut app, 'r');
    assert!(on(&app));
    // Now false, so its key does nothing, and the picker leaves it out.
    key(&mut app, 'r');
    key(&mut app, 'a');
    assert!(!offered(&app).iter().any(|(label, _)| label == "free"));
    assert!(app.errors.is_empty());
}

#[tokio::test]
async fn a_when_that_is_not_true_or_false_is_reported_and_nothing_runs() {
    let (mut app, copied) = app();
    cursor_on(&mut app, "a");
    for c in ['t', 'u'] {
        key(&mut app, c);
        assert_eq!(last_error(&app), ("a", "when: must give true or false"));
        app.dismiss_errors();
    }
    // It stops a list: what comes after isn't tried.
    key(&mut app, 'g');
    assert_eq!(app.errors.len(), 3);
    assert_eq!(current(&app), "a");
    assert!(copied.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_failure_on_any_row_reports_and_runs_on_none() {
    let (mut app, _) = app();
    // `src` has no size, so comparing it fails, after `a` passed.
    toggle(&mut app, &["a", "src", "b"]);
    app.lists.shown_mut().rows_mut().go_to_top();
    key(&mut app, 'b');
    assert_eq!(app.errors.len(), 1);
    let (name, message) = last_error(&app);
    assert_eq!(name, "src");
    assert!(message.starts_with("when: "), "{message}");
    assert!(running(&mut app).is_empty());
}

#[tokio::test]
async fn a_key_with_a_list_runs_the_first_that_applies() {
    let (mut app, copied) = app();
    cursor_on(&mut app, "a");
    key(&mut app, 'o');
    assert_eq!(*copied.lock().unwrap(), ["a"]);
    assert_eq!(app.lists.shown().view().config.name, "v");

    // A built-in always applies.
    key(&mut app, 'f');
    assert_eq!(current(&app), "b");

    cursor_on(&mut app, "src");
    key(&mut app, 'o');
    assert_eq!(app.lists.shown().view().config.name, "other");
}

#[tokio::test]
async fn a_list_of_which_none_applies_does_nothing() {
    let (mut app, copied) = app_with_view(&VIEW.replace("\"directory\"", "\"link\""));
    key(&mut app, 'o');
    assert!(copied.lock().unwrap().is_empty());
    assert_eq!(app.lists.shown().view().config.name, "v");
    quiet(&app);
}

#[tokio::test]
async fn a_global_list_skips_names_the_view_lacks() {
    let (mut app, copied) = app();
    cursor_on(&mut app, "a");
    key(&mut app, 'y');
    quiet(&app);
    key(&mut app, 'x');
    assert_eq!(*copied.lock().unwrap(), ["a"]);
}

#[tokio::test]
async fn default_action_runs_the_first_of_its_list_that_applies() {
    let view = format!("default_action = [\"into\", \"one\"]\n{VIEW}");
    let (mut app, _) = app_with_view(&view);
    cursor_on(&mut app, "a");
    press(&mut app, KeyCode::Enter);
    assert_eq!(running(&mut app), ["a"]);
    cursor_on(&mut app, "src");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.lists.shown().view().config.name, "other");
}

#[tokio::test]
async fn a_default_action_that_does_not_apply_opens_no_picker() {
    let view = format!("default_action = \"one\"\n{VIEW}");
    let (mut app, _) = app_with_view(&view);
    press(&mut app, KeyCode::Enter);
    assert!(running(&mut app).is_empty());
    quiet(&app);
}

#[tokio::test]
async fn the_picker_leaves_out_what_does_not_apply() {
    let view = format!("default_action = [\"into\", \"one\"]\n{VIEW}");
    let (mut app, _) = app_with_view(&view);
    cursor_on(&mut app, "a");
    key(&mut app, 'a');
    cycle_to_tab(&mut app, "Item");
    let labels: Vec<(String, String)> = offered(&app);
    let labels: Vec<(&str, &str)> = labels
        .iter()
        .map(|(label, keys)| (label.as_str(), keys.as_str()))
        .collect();
    // The one `Enter` would run is first. Those whose `when` fails are listed,
    // and a key with a list is beside what it would run now.
    // `selected` actions have nothing selected to apply to.
    assert_eq!(
        labels,
        [
            ("one", "<Enter>"),
            ("every", "m"),
            ("name", "n / o / x"),
            ("flip", "s"),
            ("free", "r"),
            ("text", "g / t"),
            ("null", "u"),
        ]
    );
    press(&mut app, KeyCode::Esc);

    // With a file selected, they are listed.
    toggle(&mut app, &["a"]);
    cursor_on(&mut app, "src");
    key(&mut app, 'a');
    cycle_to_tab(&mut app, "Item");
    let labels = offered(&app);
    for shown in ["edit", "ask", "big"] {
        assert!(labels.iter().any(|(label, _)| label == shown), "{shown}");
    }
    press(&mut app, KeyCode::Esc);
    app.lists.shown_mut().clear_selection();

    cursor_on(&mut app, "src");
    key(&mut app, 'a');
    cycle_to_tab(&mut app, "Item");
    let labels = offered(&app);
    assert_eq!(labels[0], ("Go in".into(), "f / i / o / <Enter>".into()));
    for gone in ["one", "edit", "name", "flip"] {
        assert!(!labels.iter().any(|(label, _)| label == gone), "{gone}");
    }
    // It reads no item of all that match, so it is listed as ever.
    assert!(labels.iter().any(|(label, _)| label == "every"));
}

#[tokio::test]
async fn a_built_in_shows_the_key_of_a_list_that_would_run_it() {
    let (mut app, _) = app();
    cursor_on(&mut app, "a");
    key(&mut app, 'a');
    cycle_to_tab(&mut app, "View");
    let bottom = |app: &App| {
        let entries = offered(app).into_iter();
        let mut keys = entries.filter(|(label, _)| label == "Jump to bottom");
        keys.next().expect("it is listed").1
    };
    assert_eq!(bottom(&app), "f");
}

#[tokio::test]
async fn choosing_one_whose_when_fails_says_why() {
    let (mut app, _) = app();
    key(&mut app, 'a');
    type_keys(&mut app, "null");
    press(&mut app, KeyCode::Enter);
    assert_eq!(last_error(&app), ("src", "when: must give true or false"));
}

/// Start on the one row the list command gives, and say what was handed off.
async fn started(settings: &str) -> (App, Option<String>) {
    let temp = tempfile::tempdir().unwrap();
    let view = format!(
        r#"
{settings}

[list]
command = "printf 'alpha\\n'"

[actions]
no = {{ run = "echo no", mode = "handoff", when = '{{item.id == "beta"}}' }}
yes = {{ run = "echo yes", mode = "handoff", when = '{{item.id == "alpha"}}' }}
stay = {{ run = "echo stay" }}
fails = {{ run = "echo fails", mode = "handoff", when = '{{item.id}}' }}
"#
    );
    let config = Config::with_views("", &[("v", &view)]).unwrap();
    let handoff = temp.path().join("handoff");
    let mut app = App::new(config, Some(handoff.clone()), Some("alpha".into()));
    finish_list(&mut app).await;
    app.jump_to_only_match();
    let script = std::fs::read_to_string(handoff).ok();
    (app, script)
}

#[tokio::test]
async fn startup_runs_the_first_default_that_applies() {
    let (app, script) = started("default_action = [\"no\", \"yes\"]").await;
    assert!(script.expect("a handoff").contains("echo yes"));
    assert!(!app.running);
}

#[tokio::test]
async fn startup_opens_the_tui_where_no_handoff_applies() {
    for settings in [
        "default_action = \"no\"",
        "default_action = [\"no\", \"stay\", \"yes\"]",
        "default_action = \"yes\"\nstartup_single_match_action = \"no\"",
    ] {
        let (app, script) = started(settings).await;
        assert_eq!(script, None, "{settings}");
        assert!(app.running && app.errors.is_empty(), "{settings}");
        assert!(app.menu().is_none() && app.pending_spawn.is_none());
    }
}

#[tokio::test]
async fn startup_reports_a_when_that_fails_and_runs_nothing() {
    let (app, script) = started("default_action = [\"fails\", \"yes\"]").await;
    assert_eq!(script, None);
    assert!(app.running);
    assert_eq!(last_error(&app), ("alpha", "when: must give true or false"));
    assert_eq!(app.errors.len(), 1);
}
