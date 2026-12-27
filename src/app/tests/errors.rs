use super::*;

#[test]
fn long_error_with_multibyte_characters_truncates_without_panicking() {
    let config = Config::with_views("", &[("v", "[list]\ncommand = \"true\"\n")]).unwrap();
    let mut app = App::new(config, None, None);
    app.push_error("v".into(), format!("{}é{}", "a".repeat(38), "b".repeat(10)));

    let footer = app.footer_text().unwrap();

    assert!(footer.contains('…'), "got: {footer}");
    assert!(footer.contains(&"a".repeat(38)), "got: {footer}");
    assert!(!footer.contains('b'), "got: {footer}");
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
    assert!(app.error_log().is_none());
    let footer = app.footer_text().unwrap();
    assert!(footer.ends_with("(1 total) · e to show"), "got: {footer}");
}

#[test]
fn c_clears_the_error_log_and_closes_the_popup() {
    let config = Config::with_views(
        "[keybindings]\n\"c\" = \"quit\"\n",
        &[("v", "[list]\ncommand = \"true\"\n")],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    app.push_error("v".into(), "first".into());
    app.push_error("v".into(), "second".into());
    app.open_errors();

    app.handle_key(KeyEvent::from(KeyCode::Char('c')));

    assert!(app.error_log().is_none());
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
    app.lists
        .shown_mut()
        .keymap_mut()
        .insert(keymap::parse_key("e").unwrap(), Action::ShowErrors);
    let cursor = app.lists.shown().list_selected();
    for from_help in [false, true] {
        for close in [KeyCode::Char('q'), KeyCode::Char('e'), KeyCode::Esc] {
            if from_help {
                press(&mut app, KeyCode::Char('?'));
            }
            press(&mut app, KeyCode::Char('e'));
            assert!(app.error_log().is_some() && app.help().is_none());
            let mut terminal = Terminal::new(TestBackend::new(40, 10)).unwrap();
            terminal.draw(|frame| app.draw(frame)).unwrap();
            let buffer = terminal.backend().buffer();
            let screen: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
            assert!(screen.contains("┌ Errors ───┐"), "{screen}");
            assert!(screen.contains("│ No errors │"), "{screen}");

            // Keys that would move or open something from the list.
            press(&mut app, KeyCode::Char('j'));
            press(&mut app, KeyCode::Char('a'));
            assert!(app.error_log().is_some());

            press(&mut app, close);
            assert!(app.error_log().is_none());
            assert!(app.running);
            assert!(app.menu().is_none());
            assert_eq!(app.lists.shown().list_selected(), cursor);
        }
    }
}

#[test]
fn c_outside_the_error_popup_keeps_its_binding_and_errors() {
    let config = Config::with_views(
        "[keybindings]\n\"c\" = \"quit\"\n",
        &[("v", "[list]\ncommand = \"true\"\n")],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    app.push_error("v".into(), "broke".into());

    app.handle_key(KeyEvent::from(KeyCode::Char('c')));

    assert!(!app.running, "c still ran its global binding");
    assert_eq!(app.errors.len(), 1);
}

#[test]
fn a_long_error_shows_its_first_line_and_keeps_the_hint() {
    let config = Config::with_views("", &[("v", "[list]\ncommand = \"true\"\n")]).unwrap();
    let mut app = App::new(config, None, None);
    app.lists
        .shown_mut()
        .keymap_mut()
        .insert(keymap::parse_key("e").unwrap(), Action::ShowErrors);
    app.push_error("v".into(), "\nfirst\nsecond\nthird".into());

    let footer = app.footer_text().unwrap();

    assert_eq!(footer, "⚠ v: first (1 total) · e to show");
}

#[test]
fn the_error_hint_follows_the_key_for_the_log() {
    let config = Config::with_views("", &[("v", "[list]\ncommand = \"true\"\n")]).unwrap();
    let mut app = App::new(config, None, None);
    app.push_error("v".into(), "broke".into());

    app.lists
        .shown_mut()
        .keymap_mut()
        .retain(|_, action| *action != Action::ShowErrors);
    app.lists
        .shown_mut()
        .keymap_mut()
        .insert(keymap::parse_key("<C-e>").unwrap(), Action::ShowErrors);
    let footer = app.footer_text().unwrap();
    assert!(
        footer.ends_with("(1 total) · <C-e> to show"),
        "got: {footer}"
    );

    app.lists
        .shown_mut()
        .keymap_mut()
        .retain(|_, action| *action != Action::ShowErrors);
    let footer = app.footer_text().unwrap();
    assert!(footer.ends_with("(1 total)"), "got: {footer}");
}

/// An action that failed and wants the list run again.
fn failed_and_reloading(reload: bool) -> StatusUpdate {
    StatusUpdate::ActionFinished {
        id: "a".into(),
        name: "action".into(),
        error: Some("no".into()),
        refresh_details: false,
        reload,
        invalidates: None,
    }
}

/// A view whose list command can't be started, its filter holding what no
/// environment can.
fn unstartable(app: &App, name: &str) -> View {
    let view = "[vars]\nq = \"\"\n[list]\nfilter_var = \"q\"\ncommand = \"true\"\n";
    let config = Config::with_views("", &[(name, view)]).unwrap();
    let mut view = View::opened(config.active_view(), app.wake_signal.clone(), Vec::new());
    view.set_filter("\0");
    view
}

fn names(app: &App) -> Vec<(&str, &str)> {
    app.errors
        .iter()
        .map(|(name, message)| (name.as_str(), message.as_str()))
        .collect()
}

#[tokio::test]
async fn a_reload_that_cant_start_is_told_after_the_action_that_asked_for_it() {
    let config = Config::with_views("", &[("v", "[list]\ncommand = \"true\"\n")]).unwrap();
    let mut app = App::new(config, None, None);
    *app.lists.shown_mut().view_mut() = unstartable(&app, "v");
    app.lists
        .shown()
        .view()
        .action_tx
        .send(failed_and_reloading(true))
        .unwrap();

    // The second takes in what the reload it asked for had to say.
    app.drain_status();
    app.drain_status();

    let start = "starting the view list command: nul byte found in provided data";
    assert_eq!(names(&app), [("action", "no"), ("v", start)]);
    assert!(app.popups.error_log().is_some(), "as for any failed list");
}

#[tokio::test]
async fn another_views_reload_waits_while_the_rest_of_what_it_says_is_told() {
    let config = Config::with_views("", &[("v", "[list]\ncommand = \"true\"\n")]).unwrap();
    let mut app = App::new(config, None, None);
    for (name, reload) in [("first", true), ("second", false)] {
        let view = unstartable(&app, name);
        view.action_tx.send(failed_and_reloading(reload)).unwrap();
        app.lists.others_mut().push(list_of(view));
    }

    app.drain_status();

    // Its list command would fail to start, had it been tried.
    assert_eq!(names(&app), [("action", "no"), ("action", "no")]);
    assert!(app.lists.others()[0].view().reload_on_return);
    assert!(!app.lists.others()[1].view().reload_on_return);
}

#[tokio::test]
async fn a_list_that_fails_off_screen_opens_the_log() {
    let config = Config::with_views("", &[("v", "[list]\ncommand = \"true\"\n")]).unwrap();
    let mut app = App::new(config, None, None);
    let mut other = unstartable(&app, "other");
    let (tx, rx) = updates::channel(&app.wake_signal);
    other.list_rx = Some(rx);
    app.lists.others_mut().push(list_of(other));
    let error = Some("broke".into());
    tx.send(StatusUpdate::ListFinished { error }).unwrap();

    app.drain_status();

    assert_eq!(names(&app), [("other", "broke")]);
    assert!(app.popups.error_log().is_some());
}

#[tokio::test]
async fn nothing_runs_where_portal_is_when_an_items_directory_is_gone() {
    let temp = tempfile::tempdir().unwrap();
    let (ran, gone) = (temp.path().join("ran"), temp.path().join("gone"));
    let run = format!("touch '{}'", ran.display());
    let (mut app, _temp) = details_app_with(
        "echo alpha",
        &run,
        None,
        &format!(
            "[views.listed.keybindings]\n\"m\" = \"touch\"\n\n[views.listed.actions.touch]\nrun = \"{run}\"\nmode = \"background\""
        ),
    );
    finish_list(&mut app).await;
    let path = serde_json::Value::String(gone.display().to_string());
    app.lists.shown_mut().view_mut().items[0].set_value("path", path);

    // First its details, then an action.
    drain_until(&mut app, |app| app.errors.len() == 1).await;
    app.handle_key(KeyEvent::from(KeyCode::Char('m')));
    drain_until(&mut app, |app| app.errors.len() == 2).await;

    assert!(app.errors.iter().all(|(name, _)| name == "alpha"));
    assert!(!ran.exists());
}
