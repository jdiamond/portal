use super::*;

fn copy_app() -> (App, Arc<std::sync::Mutex<Vec<String>>>) {
    let config = Config::with_views(
        r#"
[keybindings]
"<Enter>" = "default_action"
"a" = "action_picker"
"?" = "help"
"#,
        &[(
            "copying",
            r#"
default_action = "copy_branch"

[vars]
prefix = "refs/heads/"

[list]
command = "printf 'alpha\\n'"

[actions]
copy_branch = { copy = '{vars.prefix + item.branch}', help = "Copy branch" }
copy_literal = { copy = "main" }
copy_number = { copy = '{item.count + 1}' }
copy_missing = { copy = '{item.nothing}' }
copy_list = { copy = '{item.tags}' }

[keybindings]
"y" = "copy_branch"
"l" = "copy_literal"
"n" = "copy_number"
"m" = "copy_missing"
"t" = "copy_list"
"#,
        )],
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
    let item = &mut app.lists.shown_mut().view_mut().items[0];
    item.set_value("branch", serde_json::Value::String("feature/x".into()));
    item.set_value("count", serde_json::Value::from(41));
    item.set_value("tags", serde_json::Value::from(vec!["a"]));
    app.lists.shown_mut().recompute_cache();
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
    app.lists.shown_mut().view_mut().args = vec![("prefix".into(), "origin/".into())];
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
    app.dismiss_errors();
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

    let menu = app.menu().expect("the action picker opened");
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
    let config = Config::with_views(
        "",
        &[(
            "v",
            r#"
default_action = "copy_branch"

[list]
command = """printf 'alpha\\n'"""

[actions]
copy_branch = { copy = '{item.id}' }
"#,
        )],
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
