use super::*;

/// A config folder with this `config.toml` and these view files, loaded.
fn folder(config: &str, views: &[(&str, &str)]) -> (tempfile::TempDir, App) {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join("views")).unwrap();
    for (name, contents) in views {
        std::fs::write(temp.path().join(format!("views/{name}.toml")), contents).unwrap();
    }
    let path = temp.path().join("config.toml");
    std::fs::write(&path, config).unwrap();
    let app = App::new(Config::load(Some(path)).unwrap(), None, None);
    (temp, app)
}

const LIST: &str = "[list]\ncommand = \"true\"\n";

fn only_error(app: &App) -> &str {
    assert_eq!(app.errors.len(), 1, "{:?}", app.errors);
    &app.errors[0].1
}

#[tokio::test]
async fn a_view_file_is_read_only_when_the_view_is_gone_to() {
    let (temp, mut app) = folder(
        "default_view = \"first\"\n",
        &[("first", LIST), ("second", "not toml [")],
    );
    assert!(app.errors.is_empty(), "{:?}", app.errors);

    go_to(&mut app, "second", &[]);
    assert_eq!(app.lists.shown().view().config.name, "first");
    assert!(only_error(&app).contains("second.toml"), "{:?}", app.errors);

    // Nothing was kept from the failure, so the file as it is now is read.
    std::fs::write(temp.path().join("views/second.toml"), LIST).unwrap();
    go_to(&mut app, "second", &[]);
    assert_eq!(app.lists.shown().view().config.name, "second");

    // What has been read is kept for the run.
    app.go_back();
    std::fs::write(temp.path().join("views/second.toml"), "not toml [").unwrap();
    app.errors.clear();
    go_to(&mut app, "second", &[]);
    assert_eq!(app.lists.shown().view().config.name, "second");
    assert!(app.errors.is_empty(), "{:?}", app.errors);
}

#[tokio::test]
async fn picking_a_view_whose_file_is_broken_changes_nothing_but_the_error_log() {
    let (_temp, mut app) = folder(
        "default_view = \"first\"\n",
        &[("first", LIST), ("second", LIST), ("broken", "not toml [")],
    );
    go_to(&mut app, "second", &[]);
    app.go_back();
    let history = (app.lists.back().to_vec(), app.lists.forward().to_vec());

    app.open_view("broken");

    assert_eq!(app.lists.shown().view().config.name, "first");
    assert_eq!(
        (app.lists.back().to_vec(), app.lists.forward().to_vec()),
        history
    );
    assert!(only_error(&app).contains("broken.toml"), "{:?}", app.errors);
}

#[tokio::test]
async fn going_to_a_view_that_does_not_exist_stays_put() {
    let (_temp, mut app) = folder("default_view = \"first\"\n", &[("first", LIST)]);

    go_to(&mut app, "nowhere", &[]);

    assert_eq!(app.lists.shown().view().config.name, "first");
    assert!(app.lists.back().is_empty());
    let error = only_error(&app);
    assert!(error.contains("there is no view `nowhere`"), "{error}");
}

#[tokio::test]
async fn going_to_a_view_with_a_var_it_does_not_declare_stays_put() {
    let (_temp, mut app) = folder(
        "default_view = \"first\"\n",
        &[
            ("first", LIST),
            (
                "second",
                "[vars]\nrepo = \".\"\n[list]\ncommand = \"true\"\n",
            ),
        ],
    );

    go_to(&mut app, "second", &[("path", "x")]);

    assert_eq!(app.lists.shown().view().config.name, "first");
    assert!(app.lists.back().is_empty());
    let error = only_error(&app);
    assert!(
        error.contains("with.path: view `second` has no var `path`; its vars are repo"),
        "{error}"
    );
}

#[tokio::test]
async fn invalidating_a_view_that_is_not_open_does_not_read_it() {
    let first = "[list]\ncommand = \"true\"\n\
        [actions]\ntouch = { run = \"true\", mode = \"background\", invalidates = { view = \"second\" } }\n";
    let (_temp, mut app) = folder(
        "default_view = \"first\"\n",
        &[("first", first), ("second", "not toml [")],
    );

    run_named(&mut app, "touch");
    finish_operations(&mut app).await;

    assert!(app.errors.is_empty(), "{:?}", app.errors);
}

#[tokio::test]
async fn a_key_in_the_config_can_go_to_a_view() {
    let (_temp, mut app) = folder(
        "default_view = \"first\"\n[keybindings]\ng = { view = \"second\" }\n",
        &[("first", LIST), ("second", LIST)],
    );

    press(&mut app, KeyCode::Char('g'));

    assert_eq!(
        app.lists.shown().view().config.name,
        "second",
        "{:?}",
        app.errors
    );
}

#[tokio::test]
async fn your_view_replaces_the_built_in_one_of_its_name_where_another_goes_to_it() {
    let mine = "label = \"Mine\"\n[vars]\nrepo = \".\"\nrepos_view = \"\"\n\
                [list]\ncommand = \"true\"\n";
    let (_temp, mut app) = folder("default_view = \"git-repos\"\n", &[("git-branches", mine)]);
    let mut item = Item::new("a");
    item.set_value("path", serde_json::Value::String("/code/a".into()));
    app.lists.shown_mut().view_mut().upsert_item(item);
    app.lists.shown_mut().recompute_cache();

    run_named(&mut app, "branches");

    assert_eq!(
        app.lists.shown().view().config.name,
        "git-branches",
        "{:?}",
        app.errors
    );
    assert_eq!(
        app.lists.shown().view().config.label.as_deref(),
        Some("Mine")
    );
}

/// Views that work out where to go and what to hand over, the first of them
/// with one item.
fn working_out() -> (tempfile::TempDir, App) {
    let first = r#"
[vars]
next = "second"
from = ""
[list]
command = "true"
[actions]
named = { view = '{view.name}', with = { from = '{view.name}' } }
by_var = { view = '{vars.next}', with = { from = '{view.name}' } }
by_item = { view = '{item.viewer}' }
failing = { view = '{item.viewer + 1}' }
missing = { view = '{item.nothing}' }
blank = { view = '{item.blank}' }
unknown = { view = '{"nowhere"}' }
other_field = { view = '{view.label}' }
set = { set = { from = '{view.name}' } }
copy = { copy = '{view.name}' }
ask = { run = "true", confirm = '{view.name}' }
touch = { run = "true", invalidates = { view = "second", item = '{view.name}' } }
"#;
    let second = "[vars]\nfrom = \"\"\n[list]\ncommand = \"true\"\n";
    let (temp, mut app) = folder(
        "default_view = \"first\"\n",
        &[("first", first), ("second", second)],
    );
    let mut item = Item::new("a");
    item.set_value("viewer", serde_json::Value::String("second".into()));
    item.set_value("blank", serde_json::Value::String(String::new()));
    app.lists.shown_mut().view_mut().upsert_item(item);
    app.lists.shown_mut().recompute_cache();
    (temp, app)
}

#[tokio::test]
async fn a_goto_can_work_out_which_view_to_go_to() {
    for (action, view, from) in [
        ("named", "first", Some("first")),
        ("by_var", "second", Some("first")),
        ("by_item", "second", None),
    ] {
        let (_temp, mut app) = working_out();

        run_named(&mut app, action);

        assert!(app.errors.is_empty(), "{action}: {:?}", app.errors);
        let shown = app.lists.shown().view();
        assert_eq!(shown.config.name, view, "{action}");
        let args: Vec<_> = from
            .map(|from| ("from".to_string(), from.to_string()))
            .into_iter()
            .collect();
        assert_eq!(shown.args, args, "{action}");
    }
}

#[tokio::test]
async fn a_goto_whose_view_cant_be_had_stays_put_and_says_so() {
    for (action, says) in [
        ("failing", "view: "),
        ("other_field", "view: "),
        ("missing", "view: gave no value (`null`)"),
        ("blank", "view: gave no name"),
        ("unknown", "there is no view `nowhere`"),
    ] {
        let (_temp, mut app) = working_out();

        run_named(&mut app, action);

        assert_eq!(app.lists.shown().view().config.name, "first", "{action}");
        assert!(app.lists.back().is_empty(), "{action}");
        let error = only_error(&app);
        assert!(error.contains(says), "{action}: {error}");
    }
}

#[tokio::test]
async fn what_an_action_works_out_can_read_the_name_of_its_view() {
    let (_temp, mut app) = working_out();
    let (clipboard, copied) = recording_clipboard();
    app.clipboard = clipboard;

    run_named(&mut app, "copy");
    assert_eq!(*copied.lock().unwrap(), ["first"]);

    run_named(&mut app, "ask");
    assert_eq!(question(&app), Some("first"));
    press(&mut app, KeyCode::Esc);

    let view = app.lists.shown().view();
    let ActionKind::Run(touch) = &view.config.actions["touch"].kind else {
        panic!("`touch` runs a command");
    };
    let commands = crate::commands::row_commands(view, touch, &view.items);
    let invalidation = commands.rows[0].1.as_ref().unwrap();
    assert_eq!(invalidation.items, Some(vec!["first".to_string()]));

    run_named(&mut app, "set");
    assert_eq!(
        app.lists.shown().view().current_args(),
        [("from".to_string(), "first".to_string())]
    );
    assert!(app.errors.is_empty(), "{:?}", app.errors);
}

/// An app on `view`, a copy of a built-in view under another name, with these
/// values for its vars and one item whose `path` is `dir`.
fn on_a_copy(
    view: &str,
    contents: &str,
    vars: &str,
    dir: &std::path::Path,
) -> (tempfile::TempDir, App) {
    let config = format!("default_view = \"{view}\"\n[views.{view}.vars]\n{vars}\n");
    let (temp, mut app) = folder(&config, &[(view, contents)]);
    put_item(&mut app, dir);
    (temp, app)
}

/// Stand in for a listing with one item for this directory.
fn put_item(app: &mut App, dir: &std::path::Path) {
    // A sort by a field shows no rows until a listing has ended.
    app.unsort();
    let dir = dir.display().to_string();
    let mut item = Item::new(dir.clone());
    item.set_value("name", serde_json::Value::String(dir.clone()));
    item.set_value("path", serde_json::Value::String(dir));
    item.set_value("kind", serde_json::Value::String("directory".into()));
    app.lists.shown_mut().view_mut().upsert_item(item);
    app.lists.shown_mut().recompute_cache();
}

#[tokio::test]
async fn a_copy_of_the_repositories_view_is_where_the_views_it_opens_go_up_to() {
    let dir = tempfile::tempdir().unwrap();
    let repos = include_str!("../../../config/views/git-repos.toml");
    let roots = format!("roots = [{:?}]", dir.path());
    // Each way through the views about one repository, ending on each of them.
    for way in [
        &["worktrees"][..],
        &["branches"],
        &["commits"],
        &["worktrees", "branches", "commits"],
        &["worktrees", "commits"],
        &["branches", "worktrees", "branches"],
    ] {
        let (_temp, mut app) = on_a_copy("work-repos", repos, &roots, dir.path());
        for action in way {
            run_named(&mut app, action);
            assert!(app.errors.is_empty(), "{way:?}: {:?}", app.errors);
            let shown = &app.lists.shown().view().config.name;
            assert_eq!(*shown, format!("git-{action}"), "{way:?}");
            put_item(&mut app, dir.path());
        }

        run_named(&mut app, "up");

        assert_eq!(
            app.lists.shown().view().config.name,
            "work-repos",
            "{way:?}"
        );
    }
}

#[tokio::test]
async fn a_copy_of_the_directories_view_stays_in_itself() {
    let dir = tempfile::tempdir().unwrap();
    let below = dir.path().join("below");
    std::fs::create_dir(&below).unwrap();
    let dirs = include_str!("../../../config/views/dirs.toml");
    let root = format!("root = {:?}", dir.path());
    let (_temp, mut app) = on_a_copy("my-dirs", dirs, &root, &below);

    for (moves, action) in [(1, "into"), (2, "up")] {
        run_named(&mut app, action);
        assert_eq!(app.lists.back().len(), moves, "{action} goes somewhere");
        assert!(app.errors.is_empty(), "{action}: {:?}", app.errors);
        assert_eq!(app.lists.shown().view().config.name, "my-dirs", "{action}");
    }
}

#[tokio::test]
async fn a_view_extending_the_repositories_is_where_their_views_go_up_to() {
    let dir = tempfile::tempdir().unwrap();
    let mine = format!(
        "extends = \"git-repos\"\n[vars]\nroots = [{:?}]\n",
        dir.path()
    );
    let (_temp, mut app) = folder("default_view = \"work\"\n", &[("work", &mine)]);
    put_item(&mut app, dir.path());

    run_named(&mut app, "worktrees");
    assert_eq!(app.lists.shown().view().config.name, "git-worktrees");
    put_item(&mut app, dir.path());
    run_named(&mut app, "up");

    assert!(app.errors.is_empty(), "{:?}", app.errors);
    assert_eq!(app.lists.shown().view().config.name, "work");
}

#[tokio::test]
async fn a_view_extending_the_directories_stays_in_itself() {
    let dir = tempfile::tempdir().unwrap();
    let below = dir.path().join("below");
    std::fs::create_dir(&below).unwrap();
    let mine = format!("extends = \"dirs\"\n[vars]\nroot = {:?}\n", dir.path());
    let (_temp, mut app) = folder("default_view = \"mine\"\n", &[("mine", &mine)]);
    put_item(&mut app, &below);

    for (moves, action) in [(1, "into"), (2, "up")] {
        run_named(&mut app, action);
        assert_eq!(app.lists.back().len(), moves, "{action} goes somewhere");
        assert!(app.errors.is_empty(), "{action}: {:?}", app.errors);
        assert_eq!(app.lists.shown().view().config.name, "mine", "{action}");
    }
}
