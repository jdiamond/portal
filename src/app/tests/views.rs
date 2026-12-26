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
    let mine = "label = \"Mine\"\n[vars]\nrepo = \".\"\n[list]\ncommand = \"true\"\n";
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
