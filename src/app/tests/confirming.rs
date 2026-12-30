use super::*;

#[test]
fn an_action_with_a_question_asks_it_and_runs_nothing_yet() {
    let mut app = asking_app(&["alpha", "beta"]);

    press(&mut app, KeyCode::Char('d'));

    assert_eq!(question(&app), Some("Drop alpha?"));
    assert!(app.pending_spawn.is_none());

    // An action without one runs at once.
    let mut app = asking_app(&["alpha"]);
    press(&mut app, KeyCode::Char('p'));
    assert!(app.confirming().is_none());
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
        assert!(app.confirming().is_none(), "{key:?} closes the question");
        assert!(app.pending_spawn.is_none(), "{key:?} runs nothing");
        assert!(app.running, "{key:?} doesn't quit");
    }

    for key in [KeyCode::Char('y'), KeyCode::Enter] {
        let mut app = asking_app(&["alpha"]);
        press_all(&mut app, &[KeyCode::Char('d'), key]);
        assert!(app.confirming().is_none(), "{key:?}");
        let spawn = app.pending_spawn.as_ref().expect("it ran");
        assert_eq!(spawn.rows[0].0.command, "echo gone 'alpha'", "{key:?}");
    }
}

#[tokio::test]
async fn an_action_on_many_items_asks_once_with_how_many() {
    let mut app = asking_app(&["alpha", "beta", "gamma"]);

    press(&mut app, KeyCode::Char('s'));
    assert_eq!(question(&app), Some("Sweep 3 items?\nalpha\nbeta\ngamma"));
    press(&mut app, KeyCode::Char('n'));
    assert!(
        app.lists.shown().view().actions_running.is_empty(),
        "nothing was started"
    );

    press_all(&mut app, &[KeyCode::Char('s'), KeyCode::Char('y')]);
    assert_eq!(app.lists.shown().view().actions_running.len(), 3);
}

#[test]
fn nothing_is_asked_where_there_is_nothing_to_act_on() {
    let mut app = asking_app(&[]);

    press(&mut app, KeyCode::Char('d'));

    assert!(app.confirming().is_none());
    assert!(app.errors.is_empty());
}

#[test]
fn a_question_that_comes_to_nothing_is_reported_and_nothing_runs() {
    let mut app = asking_app(&["alpha"]);

    press(&mut app, KeyCode::Char('v'));

    assert!(app.confirming().is_none());
    assert!(app.pending_spawn.is_none());
    let (name, message) = app.errors.back().unwrap();
    assert_eq!(name, "alpha");
    assert!(message.starts_with("confirm: gave no text"), "{message}");
}

#[test]
fn a_yes_runs_on_the_row_asked_about_wherever_the_cursor_went() {
    let mut app = asking_app(&["alpha", "beta"]);
    press(&mut app, KeyCode::Char('d'));

    app.lists.shown_mut().rows_mut().put(1);
    press(&mut app, KeyCode::Char('y'));

    let spawn = app.pending_spawn.as_ref().expect("it ran");
    assert_eq!(spawn.rows[0].0.command, "echo gone 'alpha'");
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

fn naming_app() -> App {
    let config = Config::with_views(
        "",
        &[(
            "v",
            r#"
[list]
command = "true"

[actions]
only = { run = "true", run_on = "selected", confirm = "One?" }
many = { run = "true", run_on = "selected", confirm = "Many?" }
pick = { run = "true", run_on = "selected_or_current", confirm = "Pick?" }
every = { run = "true", run_on = "matching", confirm = "Every?" }
files = { run = "true", run_on = "selected", when = '{item.kind == "file"}', confirm = "Files?" }
risky = { run = "true", run_on = "selected", confirm = '{items.exists(i, i.kind == "directory") ? "Has directory" : "No directory"}' }
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    for (id, name, kind) in [
        ("id-only", None, "file"),
        ("named", Some("Alpha"), "file"),
        ("bee", Some("Bee"), "directory"),
    ] {
        let mut item = Item::new(id);
        if let Some(name) = name {
            item.set_value("name", serde_json::Value::String(name.into()));
        }
        item.set_value("kind", serde_json::Value::String(kind.into()));
        app.lists.shown_mut().view_mut().upsert_item(item);
    }
    app.lists.shown_mut().recompute_cache();
    app.lists.shown_mut().rows_mut().go_to_top();
    app
}

fn ask(app: &mut App, action: &str) -> String {
    run_named(app, action);
    let question = question(app).expect("a question").to_string();
    press(app, KeyCode::Esc);
    question
}

#[test]
fn a_confirm_names_the_targets_when_there_is_more_than_one() {
    let mut app = naming_app();
    select(&mut app, &["named"]);
    assert_eq!(ask(&mut app, "only"), "One?");
    assert_eq!(ask(&mut app, "many"), "Many?");

    app.lists.shown_mut().clear_selection();
    select(&mut app, &["id-only", "named"]);
    assert_eq!(ask(&mut app, "many"), "Many?\nid-only\nAlpha");

    // Only the targets that pass `when` are named.
    select(&mut app, &["bee"]);
    assert_eq!(ask(&mut app, "files"), "Files?\nid-only\nAlpha");

    app.lists.shown_mut().clear_selection();
    assert_eq!(ask(&mut app, "every"), "Every?\nid-only\nAlpha\nBee");

    // `selected_or_current` names them only when it resolves to several.
    cursor_on(&mut app, "id-only");
    assert_eq!(ask(&mut app, "pick"), "Pick?");
    select(&mut app, &["id-only", "named"]);
    cursor_on(&mut app, "bee");
    assert_eq!(ask(&mut app, "pick"), "Pick?\nid-only\nAlpha");

    // A question's `items` are every target, not just the one it names.
    app.lists.shown_mut().clear_selection();
    select(&mut app, &["named", "bee"]);
    assert_eq!(ask(&mut app, "risky"), "Has directory\nAlpha\nBee");
    app.lists.shown_mut().clear_selection();
    select(&mut app, &["id-only", "named"]);
    assert_eq!(ask(&mut app, "risky"), "No directory\nid-only\nAlpha");
}

#[test]
fn a_confirm_lists_every_target_name_however_many() {
    let config = Config::with_views(
        "",
        &[(
            "v",
            r#"
[list]
command = "true"

[actions]
every = { run = "true", run_on = "matching", confirm = "All?" }
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    for i in 0..30 {
        let mut item = Item::new(format!("id-{i}"));
        item.set_value("name", serde_json::Value::String(format!("name-{i}")));
        app.lists.shown_mut().view_mut().upsert_item(item);
    }
    app.lists.shown_mut().recompute_cache();
    run_named(&mut app, "every");
    let question = question(&app).unwrap();
    let lines: Vec<&str> = question.lines().collect();
    assert_eq!(lines.len(), 31);
    assert_eq!(lines[0], "All?");
    assert_eq!(lines[1], "name-0");
    assert_eq!(lines[30], "name-29");
}
