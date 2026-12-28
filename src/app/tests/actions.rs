use super::*;
use crate::open_lists::keymaps_for_view;

#[tokio::test]
async fn leaving_with_unfinished_actions_takes_a_second_press() {
    let global = r#"
[keybindings]
"q" = "quit"
"<Enter>" = "default_action"
"#;
    let view = r#"
default_action = "open"

[list]
command = "seq 1 8"

[actions]
slow = { run = "sleep 30", mode = "background", run_on = "matching" }
open = { run = "true", mode = "handoff" }

[keybindings]
"F" = "slow"
"#;

    let temp = tempfile::tempdir().unwrap();
    for leave in [KeyCode::Char('q'), KeyCode::Enter] {
        let mut app = App::new(
            Config::with_views(global, &[("v", view)]).unwrap(),
            Some(temp.path().join("handoff")),
            None,
        );
        finish_list(&mut app).await;
        app.handle_key(KeyEvent::from(KeyCode::Char('F')));

        app.handle_key(KeyEvent::from(leave));
        assert!(app.running);
        let footer = app.footer_text().unwrap();
        assert!(footer.starts_with("8 unfinished actions"), "got: {footer}");

        app.handle_key(KeyEvent::from(leave));
        assert!(!app.running);
    }
}

#[tokio::test]
async fn leaving_would_stop_an_action_running_in_a_view_left_behind() {
    let (mut app, temp) = gated_app();
    finish_list(&mut app).await;
    press(&mut app, KeyCode::Char('2'));
    drain_until(&mut app, |_| logged(&temp, "two").len() == 2).await;
    press(&mut app, KeyCode::Char('g'));
    assert!(
        !app.lists.shown().view().is_busy(),
        "it runs in the other view"
    );

    assert!(!app.may_leave());
    assert_eq!(app.leave_warning(), Some(3), "two running and one queued");
    assert!(app.may_leave());

    app.leave_warned = None;
    let_go(&mut app, &temp).await;
    assert!(app.may_leave(), "with all of it done");
}

#[tokio::test]
async fn a_running_action_reports_after_a_reload() {
    let (mut app, temp) = file_app("a\nb\n");
    finish_list(&mut app).await;
    app.lists.shown_mut().step(1);
    app.handle_key(KeyEvent::from(KeyCode::Char('x')));

    reload_with(&mut app, &temp, "a\n").await;
    assert!(app.lists.shown().view().is_busy(), "the action carries on");

    drain_until(&mut app, |app| !app.lists.shown().view().is_busy()).await;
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

    drain_until(&mut app, |app| !app.lists.shown().view().is_busy()).await;
    assert!(app.errors.is_empty(), "got: {:?}", app.errors);
}

#[test]
fn handoff_quotes_listed_item_ids_as_shell_strings() {
    let temp = tempfile::tempdir().unwrap();
    let handoff_file = temp.path().join("handoff");
    let config = Config::with_views("", &[("v", "[list]\ncommand = \"true\"\n")]).unwrap();
    let mut app = App::new(config, Some(handoff_file.clone()), None);

    app.handoff("repo's path", "repo's name", "z \"$ITEM\"");

    let script = std::fs::read_to_string(handoff_file).unwrap();
    assert!(script.contains("ITEM='repo'\\''s path'"));
    assert!(script.contains("ITEM_NAME='repo'\\''s name'"));
    assert!(script.ends_with("z \"$ITEM\"\n"));
}

#[test]
fn handoff_without_shell_integration_warns_and_stays_open() {
    let config = Config::with_views("", &[("v", "[list]\ncommand = \"true\"\n")]).unwrap();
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
    let config = Config::with_views("", &[("v", "[list]\ncommand = \"true\"\n")]).unwrap();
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
fn view_actions_interpolate_current_item_fields() {
    let config = Config::with_views(
        "",
        &[(
            "packages",
            r#"
[list]
command = "printf item"

[actions]
install = { run = "npm install {{name}}@{{latest}}", mode = "foreground", refresh = "list" }

[keybindings]
"i" = "install"
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    let mut item = Item::new("my-package");
    item.set_value("name", serde_json::Value::String("my-package".into()));
    item.set_value("latest", serde_json::Value::String("1.2.3".into()));
    app.lists.shown_mut().view_mut().items.push(item);
    app.lists.shown_mut().recompute_cache();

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
    let config = Config::with_views(
        r#"
[keybindings]
"q" = "quit"
"#,
        &[
            (
                "alpha",
                r#"
[list]
command = "true"
[actions]
act = { run = "x" }
to_beta = { view = "beta" }
[keybindings]
"q" = "act"
"b" = "to_beta"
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
    let q = Key::from(KeyCode::Char('q'));
    assert!(matches!(
        app.lists.shown().keymap().get(&q),
        Some(Action::Custom(_))
    ));

    app.handle_key(KeyEvent::from(KeyCode::Char('b')));
    assert_eq!(app.lists.shown().view().config.name, "beta");

    assert_eq!(app.lists.shown().keymap().get(&q), Some(&Action::Quit));
}

#[test]
fn global_keys_bind_built_ins_and_the_active_views_actions() {
    let config = Config::with_views(
        r#"
[keybindings]
"g" = "act"
"h" = "help"
"#,
        &[(
            "v",
            r#"
[list]
command = "true"
[actions]
act = { run = "x" }
[keybindings]
"x" = "act"
"#,
        )],
    )
    .unwrap();
    let app = App::new(config, None, None);
    assert!(matches!(
        app.lists.shown().keymap().get(&Key::from(KeyCode::Char('g'))),
        Some(Action::Custom(action)) if action.desc() == "x"
    ));
    assert_eq!(
        app.lists
            .shown()
            .keymap()
            .get(&Key::from(KeyCode::Char('h'))),
        Some(&Action::Help)
    );
    assert!(matches!(
        app.lists
            .shown()
            .keymap()
            .get(&Key::from(KeyCode::Char('x'))),
        Some(Action::Custom(_))
    ));
}

#[test]
fn global_inline_shell_bindings_resolve_through_keymaps_for_view() {
    let config = Config::with_views(
        r#"
[keybindings]
"s" = { run = "echo hi", mode = "background" }
"#,
        &[(
            "v",
            r#"
[list]
command = "true"
"#,
        )],
    )
    .unwrap();
    let app = App::new(config, None, None);
    let (global, own) = keymaps_for_view(&app.config, app.lists.shown().view());
    assert!(matches!(
        global.get(&Key::from(KeyCode::Char('s'))),
        Some(Action::Custom(action)) if action.desc() == "echo hi (bg)"
    ));
    assert!(own.is_empty());
}

#[tokio::test]
async fn a_ctrl_key_is_not_its_letter() {
    let (_temp, mut app) = app_with(BOUND, &["branches"]);

    ctrl(&mut app, 'q');
    assert!(app.running);
    press(&mut app, KeyCode::Char('q'));
    assert!(!app.running);
}

#[test]
fn command_view_handoff_uses_item_id_when_path_field_is_absent() {
    let config = Config::with_views(
        r#"
[keybindings]
"<Enter>" = "default_action"
"#,
        &[(
            "directories",
            r#"
default_action = "enter"
[list]
command = "printf item"
[actions]
enter = { run = 'z "$ITEM"', mode = "handoff" }
"#,
        )],
    )
    .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let handoff_file = temp.path().join("handoff");
    let mut app = App::new(config, Some(handoff_file.clone()), None);
    let mut item = Item::new("/tmp/repo's directory");
    item.set_value("name", serde_json::Value::String("repo's directory".into()));
    app.lists.shown_mut().view_mut().items.push(item);
    app.lists.shown_mut().recompute_cache();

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

/// A view of rows c, a, and b whose actions log each row they start on, then
/// wait to be let go, so that a test can count what is running.
fn gated_app() -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().display();
    // Ends too if the test fails and takes its directory with it.
    let wait = format!("while [ -d {dir} ] && [ ! -e {dir}/gate ]; do sleep 0.01; done");
    let config = Config::with_views("", &[("v", &format!(r#"
[vars]
x = "one"

[list]
command = "printf 'c\\na\\nb\\n'"

[actions]
one = {{ run = "echo {{{{id}}}} >> {dir}/one; {wait}", mode = "background", run_on = "matching" }}
two = {{ run = "echo {{{{id}}}} >> {dir}/two; {wait}", mode = "background", run_on = "matching", background_limit = 2, foreground_pause = true }}
again = {{ view = "v", with = {{ x = "two" }} }}

[keybindings]
"1" = "one"
"2" = "two"
"g" = "again"
"i" = {{ run = "echo {{{{id}}}} >> {dir}/inline; {wait}", mode = "background", run_on = "matching", background_limit = 1 }}
"#))])
    .unwrap();
    (App::new(config, None, None), temp)
}

fn logged(temp: &tempfile::TempDir, name: &str) -> Vec<String> {
    std::fs::read_to_string(temp.path().join(name))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// Wait for this many rows to have started, then say how many are waiting.
async fn waiting_once_started(
    app: &mut App,
    temp: &tempfile::TempDir,
    name: &str,
    started: usize,
) -> usize {
    drain_until(app, |_| logged(temp, name).len() >= started).await;
    assert_eq!(logged(temp, name).len(), started);
    let started: usize = ["one", "two", "inline"]
        .map(|name| logged(temp, name).len())
        .iter()
        .sum();
    app.unfinished_actions() - started
}

/// Let every command finish, in this view and any left behind.
async fn let_go(app: &mut App, temp: &tempfile::TempDir) {
    flag(temp, "gate");
    drain_until(app, |app| {
        app.lists.all().all(|list| !list.view().is_busy())
    })
    .await;
    assert_eq!(app.unfinished_actions(), 0);
    assert!(app.errors.is_empty(), "got: {:?}", app.errors);
}

#[tokio::test]
async fn an_action_runs_only_as_many_at_once_as_its_background_limit_says() {
    let (mut app, temp) = gated_app();
    finish_list(&mut app).await;

    press(&mut app, KeyCode::Char('2'));

    // Its `foreground_pause` doesn't send it to the terminal to wait there.
    assert!(app.pending_spawn.is_none());
    assert_eq!(waiting_once_started(&mut app, &temp, "two", 2).await, 1);
    let_go(&mut app, &temp).await;
    assert_eq!(logged(&temp, "two").len(), 3);
}

#[tokio::test]
async fn one_at_a_time_set_or_not_goes_in_the_order_listed() {
    for (key, name) in [('1', "one"), ('i', "inline")] {
        let (mut app, temp) = gated_app();
        finish_list(&mut app).await;

        press(&mut app, KeyCode::Char(key));
        let_go(&mut app, &temp).await;

        assert_eq!(logged(&temp, name), ["c", "a", "b"]);
    }
}

#[tokio::test]
async fn a_second_run_waits_for_the_same_turns() {
    for (key, name) in [('1', "one"), ('i', "inline")] {
        let (mut app, temp) = gated_app();
        finish_list(&mut app).await;

        press(&mut app, KeyCode::Char(key));
        press(&mut app, KeyCode::Char(key));

        assert_eq!(waiting_once_started(&mut app, &temp, name, 1).await, 5);
        let_go(&mut app, &temp).await;
        assert_eq!(logged(&temp, name).len(), 6);
    }
}

#[tokio::test]
async fn an_actions_limit_holds_across_listing_again_and_other_views() {
    for (key, name) in [('1', "one"), ('i', "inline")] {
        let (mut app, temp) = gated_app();
        finish_list(&mut app).await;
        press(&mut app, KeyCode::Char(key));
        assert_eq!(waiting_once_started(&mut app, &temp, name, 1).await, 2);

        // The same view with other vars is a view of its own.
        press(&mut app, KeyCode::Char('g'));
        finish_list(&mut app).await;
        assert!(!app.lists.shown().view().is_busy());
        press(&mut app, KeyCode::Char(key));

        assert_eq!(waiting_once_started(&mut app, &temp, name, 1).await, 5);
        let_go(&mut app, &temp).await;
    }
}

#[tokio::test]
async fn each_action_has_a_limit_of_its_own() {
    let (mut app, temp) = gated_app();
    finish_list(&mut app).await;

    press(&mut app, KeyCode::Char('1'));
    press(&mut app, KeyCode::Char('i'));

    drain_until(&mut app, |_| logged(&temp, "one").len() == 1).await;
    assert_eq!(waiting_once_started(&mut app, &temp, "inline", 1).await, 4);
    let_go(&mut app, &temp).await;
}

#[tokio::test]
async fn a_selected_row_that_fails_does_not_stop_the_others() {
    let temp = tempfile::tempdir().unwrap();
    let log = temp.path().join("log");
    let config = Config::with_views("", &[("v", &format!(r#"
[list]
command = "printf 'c\\na\\nb\\n'"

[actions]
delete = {{ run = "echo {{{{id}}}} >> {}; [ {{{{id}}}} != c ] || {{ echo refused >&2; exit 1; }}", mode = "background", run_on = "selected", confirm = '{{string(count) + " rows?"}}' }}

[keybindings]
"d" = "delete"
"s" = "toggle_select"
"n" = "navigate_down"
"#, log.display()))])
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    for _ in 0..3 {
        press(&mut app, KeyCode::Char('s'));
        press(&mut app, KeyCode::Char('n'));
    }

    press(&mut app, KeyCode::Char('d'));
    assert_eq!(app.take_question(), "3 rows?\nc\na\nb");
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Char('y'));

    drain_until(&mut app, |app| !app.lists.shown().view().is_busy()).await;
    assert_eq!(logged(&temp, "log"), ["c", "a", "b"]);
    assert_eq!(app.errors, [("c".to_string(), "refused".to_string())]);
}

#[test]
fn a_view_turns_off_a_global_key_for_itself_alone() {
    let config = Config::with_views(
        r#"
[keybindings]
"j" = "navigate_down"
"q" = "quit"
"?" = "help"
"a" = "action_picker"
"r" = "reload"
"<Enter>" = "default_action"
"<S-Enter>" = "action_picker"
"#,
        &[(
            "v",
            r#"
[keybindings]
"j" = false
"q" = false
"?" = false
"<S-Enter>" = false

[list]
command = "true"
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    for name in ["one", "two"] {
        app.lists.shown_mut().view_mut().items.push(Item::new(name));
    }
    app.lists.shown_mut().recompute_cache();

    press(&mut app, KeyCode::Char('j'));
    assert_eq!(app.lists.shown().list_selected(), 0);
    press(&mut app, KeyCode::Char('q'));
    assert!(app.running);
    // Nor does a shifted key that's off act as the unshifted one.
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT));
    assert!(app.menu().is_none());

    // No list of keys shows one.
    assert_eq!(
        keymap::hints(app.lists.shown().keymap()),
        [("a".to_string(), "actions")]
    );
    press(&mut app, KeyCode::Char('a'));
    let keys: Vec<String> = offered(&app).into_iter().map(|(_, keys)| keys).collect();
    assert!(
        keys.iter()
            .all(|keys| !["j", "q", "?", "<S-Enter>"].contains(&keys.as_str())),
        "{keys:?}"
    );
    // The rest are still shown.
    assert!(keys.contains(&"r".to_string()), "{keys:?}");
}

#[test]
fn a_key_of_a_removed_action_is_left_to_the_global_binding() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join("views")).unwrap();
    std::fs::write(
        temp.path().join("views/v.toml"),
        "[list]\ncommand = 'true'\n[actions]\nlazygit = { run = 'x' }\n\
         [keybindings]\nl = 'lazygit'\n",
    )
    .unwrap();
    let path = temp.path().join("config.toml");
    std::fs::write(
        &path,
        "default_view = 'v'\n[keybindings]\nl = 'help'\n[views.v.actions]\nlazygit = false\n",
    )
    .unwrap();
    let app = App::new(Config::load(Some(path)).unwrap(), None, None);
    assert_eq!(
        app.lists
            .shown()
            .keymap()
            .get(&Key::from(KeyCode::Char('l'))),
        Some(&Action::Help)
    );
}

#[tokio::test]
async fn a_view_off_screen_is_done_without_waiting_for_the_one_on_screen_to_load() {
    let temp = tempfile::tempdir().unwrap();
    let hold = temp.path().join("hold");
    let slow = format!(
        "[list]\ncommand = \"while [ -e '{}' ]; do sleep 0.01; done\"\n",
        hold.display()
    );
    let acting = r#"
[list]
command = "echo a"
[actions]
one = { run = "true", mode = "background" }
away = { view = "slow" }
"#;
    let config = Config::with_views("", &[("acting", acting), ("slow", &slow)]).unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    flag(&temp, "hold");
    run_named(&mut app, "one");
    run_named(&mut app, "away");

    drain_until(&mut app, |app| {
        app.lists.others()[0].view().operations_done_at.is_some()
    })
    .await;
    assert!(app.lists.shown().loading(), "the other is still loading");
    unflag(&temp, "hold");
}
