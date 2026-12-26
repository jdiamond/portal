use super::*;

const FILTER: &str = r#"default_mode = "filter""#;

/// Apply and close the prompt that is open, to get the keys back.
fn leave_prompt(app: &mut App) {
    press(app, KeyCode::Enter);
    assert!(app.prompt().is_none());
}

#[tokio::test]
async fn normal_is_the_default_and_opens_no_prompt() {
    for global in ["", r#"default_mode = "normal""#] {
        let (mut app, _temp) = filtering_app(global, "", None);
        assert!(app.prompt().is_none(), "{global}");
        open(&mut app).await;
        run_named(&mut app, "away");
        assert_eq!(
            (app.lists.shown().view().config.name.as_str(), app.typed()),
            ("w", None)
        );
    }
}

#[tokio::test]
async fn the_first_view_takes_typing_before_its_rows_are_in() {
    let global = format!("{FILTER}\nfilter_debounce = 0");
    let (mut app, temp) = filtering_app(&global, "", None);
    flag(&temp, "hold");
    app.lists.shown().set_rows_on_screen(100);
    app.lists.shown_mut().load();
    assert_eq!(app.typed(), Some(""));

    type_keys(&mut app, "an");
    unflag(&temp, "hold");
    listed(&mut app).await;

    assert_eq!(app.typed(), Some("an"));
    assert_eq!(shown(&app), ["ant"]);
}

#[tokio::test]
async fn a_view_opened_has_the_prompt_and_one_gone_back_to_does_not() {
    let (mut app, _temp) = filtering_app(FILTER, "", None);
    open(&mut app).await;
    leave_prompt(&mut app);

    run_named(&mut app, "away");
    assert_eq!(
        (app.lists.shown().view().config.name.as_str(), app.typed()),
        ("w", Some(""))
    );
    leave_prompt(&mut app);

    app.dispatch_action(Action::Back);
    assert_eq!(
        (app.lists.shown().view().config.name.as_str(), app.typed()),
        ("v", None)
    );
    app.dispatch_action(Action::Forward);
    assert_eq!(
        (app.lists.shown().view().config.name.as_str(), app.typed()),
        ("w", None)
    );
}

#[tokio::test]
async fn a_view_picked_has_the_prompt() {
    let (_temp, mut app) = app_with(
        "default_view = \"branches\"\ndefault_mode = \"filter\"\n",
        &["branches", "other"],
    );
    leave_prompt(&mut app);
    let pick = |app: &mut App, file: &str| {
        press(app, KeyCode::Char('v'));
        type_keys(app, file);
        press(app, KeyCode::Enter);
    };

    pick(&mut app, "bran");
    assert!(app.prompt().is_none(), "already on screen");
    pick(&mut app, "ot");

    assert_eq!(
        (app.lists.shown().view().config.name.as_str(), app.typed()),
        ("other", Some(""))
    );
}

#[tokio::test]
async fn nothing_opens_for_the_view_on_screen_or_a_reload() {
    let (mut app, _temp) = filtering_app(FILTER, "", None);
    open(&mut app).await;
    leave_prompt(&mut app);

    go_to(&mut app, "v", &[]);
    assert!(app.prompt().is_none());
    app.dispatch_action(Action::Reload);
    listed(&mut app).await;
    assert!(app.prompt().is_none());
}

#[tokio::test]
async fn the_prompt_of_a_view_opened_with_a_filter_holds_it() {
    let (mut app, _temp) = filtering_app(FILTER, "", Some("an"));
    assert_eq!(app.typed(), Some("an"));
    type_keys(&mut app, "t");
    assert_eq!(app.typed(), Some("ant"), "typed at the end");

    open(&mut app).await;
    leave_prompt(&mut app);
    run_named(&mut app, "narrow");
    assert_eq!(app.typed(), Some("b"));
}

#[tokio::test]
async fn a_single_startup_match_still_runs_without_the_prompt_in_the_way() {
    let (mut app, temp) = filtering_app(FILTER, "", Some("bee"));

    app.run().await.unwrap();

    let script = std::fs::read_to_string(temp.path().join("handoff")).unwrap();
    assert!(script.contains("ITEM='bee'"), "got: {script}");
}

#[tokio::test]
async fn a_view_that_fails_to_list_leaves_the_typing_alone() {
    let (mut app, temp) = filtering_app(FILTER, "", None);
    flag(&temp, "fail");
    open(&mut app).await;

    assert!(app.error_log().is_none());
    assert_eq!((app.errors.len(), app.typed()), (1, Some("")));
    assert!(app.lists.shown().view().list_failed);
}

#[tokio::test]
async fn a_view_gone_to_whose_list_cant_start_leaves_the_typing_alone_too() {
    let config = Config::with_views(
        "default_mode = \"filter\"\n",
        &[
            (
                "first",
                "[list]\ncommand = \"true\"\n[actions]\naway = { view = \"broken\" }\n",
            ),
            // Nothing can be started with a NUL in its command.
            ("broken", "[list]\ncommand = \"\\u0000\"\n"),
        ],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    leave_prompt(&mut app);

    run_named(&mut app, "away");
    app.drain_status();

    assert!(app.error_log().is_none());
    assert_eq!((app.errors.len(), app.typed()), (1, Some("")));
}
