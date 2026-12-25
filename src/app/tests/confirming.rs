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
