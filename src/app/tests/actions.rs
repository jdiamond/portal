use super::*;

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
    assert!(app.error_log().is_some());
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
    assert!(app.error_log().is_some());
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

#[tokio::test]
async fn a_ctrl_key_is_not_its_letter() {
    let (_temp, mut app) = app_with(BOUND, &[("git", "branches")]);

    ctrl(&mut app, 'q');
    assert!(app.running);
    press(&mut app, KeyCode::Char('q'));
    assert!(!app.running);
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
