use super::*;

/// A view of the lines in a file whose details command logs each item it
/// runs for.
fn logging_app(load: &str, lines: &str) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("list"), lines).unwrap();
    let dir = temp.path().display();
    let config = Config::with_views(
        r#"
[keybindings]
"r" = "refresh_current"
"R" = "refresh"
"G" = "jump_bottom"
"#,
        &[(
            "v",
            &format!(
                r#"
[list]
command = """cat '{dir}/list'"""

[details]
command = """echo {{{{id}}}} >> '{dir}/log'; echo '{{"seen":"yes"}}'"""
{load}
"#
            ),
        )],
    )
    .unwrap();
    (App::new(config, None, None), temp)
}

/// List the view, show `rows` rows of it, and run whatever that asks for.
async fn show(app: &mut App, rows: usize) {
    finish_list(app).await;
    app.lists.shown().set_rows_on_screen(rows);
    finish_operations(app).await;
}

#[tokio::test]
async fn only_rows_on_screen_are_fetched_by_default() {
    let (mut app, temp) = logging_app("", "a\nb\nc\nd\ne\n");

    show(&mut app, 2).await;
    assert_eq!(fetched(&temp), ["a", "b"]);

    app.handle_key(KeyEvent::from(KeyCode::Char('G')));
    finish_operations(&mut app).await;
    assert_eq!(fetched(&temp), ["d", "e"]);

    // Already fetched, so going back runs nothing.
    app.lists.shown_mut().rows_mut().go_to_top();
    finish_operations(&mut app).await;
    assert!(fetched(&temp).is_empty());
}

#[tokio::test]
async fn loading_all_fetches_rows_that_are_not_shown() {
    let (mut app, temp) = logging_app("load = \"all\"", "a\nb\nc\n");

    show(&mut app, 1).await;

    assert_eq!(fetched(&temp), ["a", "b", "c"]);
}

/// Run the list command again, leaving the details it asks for unstarted.
async fn reload(app: &mut App) {
    app.dispatch_action(Action::Reload);
    while app.lists.shown().view().listing {
        tokio::time::sleep(Duration::from_millis(5)).await;
        app.drain_status();
    }
}

/// Which rows, in order, have had their details.
fn loaded(app: &App) -> Vec<&str> {
    let items = app.lists.shown().view().items.iter();
    items
        .filter(|item| item.text("seen").is_some())
        .map(|item| item.id.as_str())
        .collect()
}

#[tokio::test]
async fn listing_a_manual_view_runs_no_details_commands() {
    let (mut app, temp) = logging_app("load = \"manual\"", "a\nb\n");

    show(&mut app, 10).await;
    reload(&mut app).await;
    finish_operations(&mut app).await;

    assert!(fetched(&temp).is_empty());
}

#[tokio::test]
async fn refreshing_the_current_row_of_a_manual_view_loads_its_details_at_once() {
    let (mut app, temp) = logging_app("load = \"manual\"", "a\nb\n");
    show(&mut app, 10).await;

    app.lists.shown_mut().step(1);
    app.handle_key(KeyEvent::from(KeyCode::Char('r')));
    app.schedule_details();
    assert!(
        app.lists.shown().view().details_running.contains("b"),
        "without waiting"
    );
    finish_operations(&mut app).await;

    assert_eq!(fetched(&temp), ["b"]);
    assert_eq!(loaded(&app), ["b"]);
}

#[tokio::test]
async fn refresh_in_a_manual_view_loads_the_matching_rows_as_they_are_shown() {
    let (mut app, temp) = logging_app("load = \"manual\"", "a1\nb\na2\na3\n");
    show(&mut app, 2).await;
    app.apply_filter("a");

    app.handle_key(KeyEvent::from(KeyCode::Char('R')));
    finish_operations(&mut app).await;
    assert_eq!(fetched(&temp), ["a1", "a2"], "those on screen");

    app.handle_key(KeyEvent::from(KeyCode::Char('G')));
    finish_operations(&mut app).await;
    assert_eq!(fetched(&temp), ["a3"]);

    app.apply_filter("");
    finish_operations(&mut app).await;
    assert!(fetched(&temp).is_empty(), "`b` didn't match");
}

#[tokio::test]
async fn an_action_in_a_manual_view_loads_the_details_of_the_rows_it_ran_on() {
    for mode in ["background", "foreground"] {
        let (mut app, _temp) = details_app_with(
            "printf 'alpha\\nbeta\\n'",
            "echo '{\"branch\":\"main\"}'",
            None,
            &format!(
                "[views.listed.keybindings]\n\"m\" = \"mark\"\n\n[views.listed.actions.mark]\nrun = 'true'\nmode = \"{mode}\"\nrefresh = \"details\""
            ),
        );
        app.lists
            .shown_mut()
            .view_mut()
            .config_mut()
            .details
            .as_mut()
            .unwrap()
            .load = DetailsLoad::Manual;
        finish_list(&mut app).await;
        finish_operations(&mut app).await;

        app.handle_key(KeyEvent::from(KeyCode::Char('m')));
        if app.pending_spawn.is_some() {
            run_waiting(&mut app);
        }
        drain_until(&mut app, |app| {
            app.lists.shown().view().items[0].field("branch").is_some()
                && !app.lists.shown().view().is_busy()
        })
        .await;

        assert_eq!(
            app.lists.shown().view().items[1].field("branch"),
            None,
            "{mode}"
        );
    }
}

#[tokio::test]
async fn a_reload_of_a_manual_view_refreshes_only_rows_whose_details_were_loaded() {
    let (mut app, temp) = logging_app("load = \"manual\"", "a\nb\nc\n");
    show(&mut app, 10).await;
    app.lists.shown_mut().step(1);
    app.handle_key(KeyEvent::from(KeyCode::Char('r')));
    finish_operations(&mut app).await;
    assert_eq!(fetched(&temp), ["b"]);

    reload(&mut app).await;
    finish_operations(&mut app).await;
    assert_eq!(fetched(&temp), ["b"]);

    // A reload that is stopped keeps the rows, and refreshes the same ones.
    app.dispatch_action(Action::Reload);
    app.lists.shown_mut().view_mut().stop_loading();
    finish_operations(&mut app).await;
    assert_eq!(fetched(&temp), ["b"]);
}

#[tokio::test]
async fn a_reload_keeps_asking_for_details_that_have_not_arrived() {
    let (mut app, _temp) = logging_app("load = \"manual\"", "a\nb\nc\n");
    show(&mut app, 10).await;
    app.apply_filter("a");
    app.handle_key(KeyEvent::from(KeyCode::Char('r')));
    // One command is running, and another row has yet to have one started.
    app.schedule_details();
    assert!(app.lists.shown().view().details_running.contains("a"));
    app.apply_filter("b");
    app.handle_key(KeyEvent::from(KeyCode::Char('r')));
    app.apply_filter("");

    reload(&mut app).await;
    finish_operations(&mut app).await;

    assert_eq!(loaded(&app), ["a", "b"]);
}

#[tokio::test]
async fn another_view_refreshes_only_the_manual_rows_that_were_asked_for() {
    let (mut app, temp) = logging_app("load = \"manual\"", "a\nb\nc\nd\n");
    show(&mut app, 10).await;
    // One loaded, one running, one waiting, and one nobody asked for.
    app.handle_key(KeyEvent::from(KeyCode::Char('r')));
    finish_operations(&mut app).await;
    app.lists.shown_mut().step(1);
    app.handle_key(KeyEvent::from(KeyCode::Char('r')));
    app.schedule_details();
    app.lists.shown_mut().step(1);
    app.handle_key(KeyEvent::from(KeyCode::Char('r')));
    fetched(&temp);

    let ids = ["a", "b", "c", "d"].map(str::to_string);
    app.invalidate(&Invalidation {
        view: "v".into(),
        items: Some(ids.to_vec()),
    });
    let mut stale: Vec<_> = app.lists.shown().view().stale.iter().cloned().collect();
    stale.sort();

    assert_eq!(stale, ["a", "b", "c"]);
    finish_operations(&mut app).await;
    assert_eq!(loaded(&app), ["a", "b", "c"]);
}

#[tokio::test]
async fn refresh_without_a_filter_refreshes_all_details_without_listing_again() {
    let (mut app, temp) = logging_app("", "apple\nbanana\n");
    show(&mut app, 10).await;
    fetched(&temp);
    std::fs::write(temp.path().join("list"), "apple\nbanana\napricot\n").unwrap();

    app.handle_key(KeyEvent::from(KeyCode::Char('R')));
    finish_operations(&mut app).await;

    assert!(
        !app.lists.shown().view().listing,
        "the list command did not run again"
    );
    assert_eq!(fetched(&temp), ["apple", "banana"]);
    assert_eq!(app.lists.shown().view().items.len(), 2, "not listed again");
    assert!(app.notice.is_none(), "no reload notice");
    assert!(app.errors.is_empty());
}

#[tokio::test]
async fn refresh_with_a_filter_refreshes_only_matching_details_without_listing_again() {
    let (mut app, temp) = logging_app("", "apple\nbanana\n");
    show(&mut app, 10).await;
    fetched(&temp);
    std::fs::write(temp.path().join("list"), "apple\nbanana\napricot\n").unwrap();

    app.apply_filter("ap");
    app.handle_key(KeyEvent::from(KeyCode::Char('R')));
    finish_operations(&mut app).await;

    assert!(
        !app.lists.shown().view().listing,
        "the list command did not run again"
    );
    assert_eq!(fetched(&temp), ["apple"]);
    assert_eq!(app.lists.shown().view().items.len(), 2, "not listed again");
    assert_eq!(
        app.footer_text().unwrap().split(" │ ").next(),
        Some("Refreshing 1 matching, list not reloaded")
    );
    assert!(app.errors.is_empty());
}

#[tokio::test]
async fn refresh_without_a_filter_on_a_visible_view_fetches_only_on_screen_rows() {
    let (mut app, temp) = logging_app("load = \"visible\"", "a\nb\nc\n");
    show(&mut app, 1).await;
    assert_eq!(fetched(&temp), ["a"]);

    app.handle_key(KeyEvent::from(KeyCode::Char('R')));
    finish_operations(&mut app).await;

    assert_eq!(fetched(&temp), ["a"], "only the on-screen row is fetched");
    assert!(app.lists.shown().view().stale.contains("b"));
    assert!(app.lists.shown().view().stale.contains("c"));
    assert_eq!(app.lists.shown().view().items[1].field("seen"), None);
    assert_eq!(app.lists.shown().view().items[2].field("seen"), None);
}

#[tokio::test]
async fn details_run_only_a_few_at_a_time() {
    let lines: String = (0..20).map(|n| format!("{n}\n")).collect();
    let (mut app, temp) = logging_app("", &lines);
    finish_list(&mut app).await;

    app.schedule_details();
    assert_eq!(
        app.lists.shown().view().details_running.len(),
        workers::DETAILS_CONCURRENCY
    );

    finish_operations(&mut app).await;
    assert_eq!(fetched(&temp).len(), 20);
}

#[test]
fn refresh_keys_stay_refresh_without_details() {
    let config = Config::with_views(
        r#"
[keybindings]
"r" = "refresh_current"
"R" = "refresh"
"#,
        &[(
            "v",
            r#"
[list]
command = "true"

[keybindings]
"x" = "refresh_current"
"y" = "refresh"
"#,
        )],
    )
    .unwrap();
    let app = App::new(config, None, None);
    let key = |c| app.lists.shown().keymap().get(&Key::from(KeyCode::Char(c)));

    assert_eq!(key('r'), Some(&Action::RefreshCurrent));
    assert_eq!(key('R'), Some(&Action::Refresh));
    assert_eq!(key('x'), Some(&Action::RefreshCurrent));
    assert_eq!(key('y'), Some(&Action::Refresh));
    assert!(
        !app.lists
            .shown()
            .keymap()
            .values()
            .any(|action| matches!(action, Action::Reload)),
        "nothing was rewritten to Reload"
    );
}

#[tokio::test]
async fn refresh_keys_do_nothing_on_a_view_without_details() {
    let temp = tempfile::tempdir().unwrap();
    let list = temp.path().join("list");
    std::fs::write(&list, "one\n").unwrap();
    let config = Config::with_views(
        r#"
[keybindings]
"r" = "refresh_current"
"R" = "refresh"
"G" = "jump_bottom"
"#,
        &[(
            "v",
            &format!(
                r#"
[list]
command = "cat '{}'"
"#,
                list.display()
            ),
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    assert_eq!(shown(&app), ["one"]);

    std::fs::write(&list, "two\n").unwrap();
    for key in ['r', 'R'] {
        app.handle_key(KeyEvent::from(KeyCode::Char(key)));
        assert!(
            !app.lists.shown().view().listing,
            "{key}: the list command did not run again"
        );
        assert_eq!(shown(&app), ["one"], "{key}");
        assert!(app.lists.shown().view().stale.is_empty(), "{key}");
        assert!(app.errors.is_empty(), "{key}");
    }
    app.drain_status();
    assert_eq!(shown(&app), ["one"], "neither key reloaded the list");
}

#[tokio::test]
async fn details_fill_in_each_listed_item() {
    let (mut app, _temp) = details_app(
        "printf 'alpha\\nbeta\\n'",
        "printf '{\"branch\":\"on-%s\"}' {{id}}",
        None,
    );
    finish_list(&mut app).await;

    app.schedule_details();
    assert_eq!(app.lists.shown().view().items[0].field("branch"), None);
    finish_operations(&mut app).await;

    let branches: Vec<_> = app
        .lists
        .shown()
        .view()
        .items
        .iter()
        .map(|i| i.text("branch"))
        .collect();
    assert_eq!(branches, [Some("on-alpha"), Some("on-beta")]);
}

#[tokio::test]
async fn failed_details_report_the_item_and_leave_its_fields_alone() {
    let (mut app, _temp) = details_app("echo alpha", "echo broken >&2; exit 3", None);
    finish_list(&mut app).await;

    app.schedule_details();
    finish_operations(&mut app).await;

    assert_eq!(app.lists.shown().view().items[0].field("branch"), None);
    let (name, message) = app.errors.back().unwrap();
    assert_eq!(name, "alpha");
    assert!(message.contains("broken"), "got: {message}");
}

#[tokio::test]
async fn details_output_over_the_limit_is_reported_without_parsing() {
    let details = format!("yes x | head -c {}", crate::process::DETAILS_LIMIT + 1);
    let (mut app, _temp) = details_app("echo alpha", &details, None);
    finish_list(&mut app).await;

    app.schedule_details();
    finish_operations(&mut app).await;

    assert_eq!(app.lists.shown().view().items[0].field("branch"), None);
    let (_, message) = app.errors.back().unwrap();
    assert!(message.contains("details output exceeds"), "got: {message}");
}

fn says_done(app: &App) -> bool {
    app.activity().as_deref() == Some("✓ Done")
}

#[tokio::test]
async fn done_is_said_only_when_every_command_of_a_run_succeeded() {
    // Whichever finishes last.
    for slow in ["alpha", "beta"] {
        let marks = tempfile::tempdir().unwrap();
        let fixed = marks.path().join("fixed");
        let run = format!(
            "[ {{{{id}}}} != {slow} ] || sleep 0.2; [ {{{{id}}}} != beta ] || [ -e {} ]",
            fixed.display()
        );
        let (mut app, _temp) = details_app_with(
            "printf 'alpha\\nbeta\\ngamma\\n'",
            "echo '{}'",
            None,
            &format!(
                "[views.listed.keybindings]\n\"m\" = \"mark\"\n\n[views.listed.actions.mark]\nrun = '{run}'\nmode = \"background\"\nrun_on = \"matching\"\nrefresh = false"
            ),
        );
        finish_list(&mut app).await;
        finish_operations(&mut app).await;
        assert!(says_done(&app), "the details all loaded");

        app.handle_key(KeyEvent::from(KeyCode::Char('m')));
        finish_operations(&mut app).await;
        assert_eq!(app.errors.len(), 1);
        assert!(!says_done(&app), "{slow} finished last");

        // The next run says it, with the old error still in the log.
        std::fs::write(&fixed, "").unwrap();
        app.handle_key(KeyEvent::from(KeyCode::Char('m')));
        finish_operations(&mut app).await;
        assert_eq!(app.errors.len(), 1);
        assert!(says_done(&app));
    }
}

#[tokio::test]
async fn a_failed_details_command_leaves_done_unsaid() {
    // One that fails as it runs, and one that can't be built.
    for details in ["[ {{id}} != beta ] && echo '{}'", "echo {{branch}}"] {
        let (mut app, _temp) = details_app("printf 'alpha\\nbeta\\n'", details, None);
        finish_list(&mut app).await;
        app.lists.shown_mut().view_mut().items[0].set_value("branch", "{}".into());
        app.schedule_details();
        finish_operations(&mut app).await;
        app.schedule_details();

        assert_eq!(app.errors.len(), 1, "{details}: {:?}", app.errors);
        assert!(!says_done(&app), "{details}");
    }
}

#[tokio::test]
async fn a_failure_still_counts_once_its_action_has_reloaded_the_list() {
    let (mut app, _temp) = details_app_with(
        "echo alpha",
        "echo '{}'",
        None,
        "[views.listed.keybindings]\n\"m\" = \"mark\"\n\n[views.listed.actions.mark]\nrun = 'false'\nmode = \"background\"\nrefresh = \"list\"",
    );
    finish_list(&mut app).await;
    finish_operations(&mut app).await;

    app.handle_key(KeyEvent::from(KeyCode::Char('m')));
    drain_until(&mut app, |app| {
        !app.errors.is_empty()
            && !app.lists.shown().view().listing
            && !app.lists.shown().view().is_busy()
    })
    .await;
    app.schedule_details();
    assert!(!says_done(&app));
}

#[tokio::test]
async fn background_action_on_all_items_refreshes_their_details() {
    let marks = tempfile::tempdir().unwrap();
    let dir = marks.path().display();
    let (mut app, _temp) = details_app_with(
        "printf 'alpha\\nbeta\\n'",
        &format!(
            "if [ -e {dir}/{{{{id}}}} ]; then echo '{{\"branch\":\"marked\"}}'; else echo '{{\"branch\":\"new\"}}'; fi"
        ),
        None,
        &format!(
            "[views.listed.keybindings]\n\"m\" = \"mark\"\n\n[views.listed.actions.mark]\nrun = 'touch {dir}/{{{{id}}}}'\nmode = \"background\"\nrun_on = \"matching\"\nrefresh = \"details\""
        ),
    );
    finish_list(&mut app).await;
    app.schedule_details();
    finish_operations(&mut app).await;
    assert_eq!(
        app.lists.shown().view().items[1].text("branch"),
        Some("new")
    );

    app.handle_key(KeyEvent::from(KeyCode::Char('m')));

    drain_until(&mut app, |app| {
        app.lists
            .shown()
            .view()
            .items
            .iter()
            .all(|item| item.text("branch") == Some("marked"))
    })
    .await;
    assert!(app.errors.is_empty());
}

#[tokio::test]
async fn a_row_moved_to_at_the_filter_prompt_has_its_details_fetched() {
    let (mut app, temp) = logging_app("", "a\nb\n");
    show(&mut app, 1).await;
    fetched(&temp);
    app.dispatch_action(Action::Filter);
    press(&mut app, KeyCode::Down);
    finish_operations(&mut app).await;
    assert_eq!(fetched(&temp), ["b"]);
}
