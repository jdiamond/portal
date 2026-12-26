use super::*;

/// The line along the bottom, as drawn on a terminal 40 columns wide.
fn status_line(app: &mut App) -> String {
    status_line_at(app, 40)
}

fn status_line_at(app: &mut App, width: u16) -> String {
    app.take_redraw();
    let mut terminal = Terminal::new(TestBackend::new(width, 10)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..width).map(|x| buffer[(x, 9)].symbol()).collect()
}

#[tokio::test]
async fn the_position_follows_the_cursor_through_the_rows_shown() {
    let (mut app, temp) = file_app("bee\nant\ncat\n");
    let by_name = toml::from_str("field = \"name\"").unwrap();
    app.lists
        .shown_mut()
        .view_mut()
        .config_mut()
        .sorts
        .insert("name".into(), by_name);
    finish_list(&mut app).await;
    assert!(status_line(&mut app).ends_with(" 1 of 3"));
    app.lists.shown_mut().step(1);
    assert!(status_line(&mut app).ends_with(" 2 of 3"));
    app.dispatch_action(Action::JumpBottom);
    assert!(status_line(&mut app).ends_with(" 3 of 3"));

    // It stays on its item as the rows are reordered and replaced.
    sort_by(&mut app, "name");
    assert_eq!(app.lists.shown().current_item().unwrap().id, "cat");
    assert!(status_line(&mut app).ends_with(" 3 of 3"));
    reload_with(&mut app, &temp, "cat\ndog\nemu\nfox\n").await;
    assert!(status_line(&mut app).ends_with(" 1 of 4"));

    filter_by(&mut app, "o");
    assert!(status_line(&mut app).ends_with(" 1 of 2 · 4 total"));
    app.lists.shown_mut().step(1);
    assert!(status_line(&mut app).ends_with(" 2 of 2 · 4 total"));
    filter_by(&mut app, "zzz");
    assert!(status_line(&mut app).ends_with(" 0 · 4 total"));
}

#[tokio::test]
async fn the_position_has_a_plus_as_rows_stream_in() {
    let (mut app, temp) = filtering_app("", "", None);
    flag(&temp, "partial");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    let position = |app: &App| ui::bar::words(app, ui::bar::Slot::Position);
    assert_eq!(position(&app), None, "0 isn't known yet");
    loaded(&mut app, 1).await;
    assert!(status_line(&mut app).ends_with(" 1 of 1+"));
    unflag(&temp, "hold");
    listed(&mut app).await;
    assert!(status_line(&mut app).ends_with(" 1 of 3"));

    // What the list command leaves is what's counted.
    unflag(&temp, "partial");
    filter_by(&mut app, "a");
    listed(&mut app).await;
    assert!(status_line(&mut app).ends_with(" 1 of 2"));
}

#[tokio::test]
async fn the_position_shows_at_a_prompt_with_room_for_it() {
    let (mut app, _temp) = file_app("ant\nbee\n");
    finish_list(&mut app).await;
    app.dispatch_action(Action::Search);
    assert!(status_line(&mut app).ends_with("   1 of 2"));
    // The prompt keeps its width, and a position is never cut.
    let line = status_line_at(&mut app, 30);
    assert!(!line.contains("of") && !line.contains('…'), "{line}");
}

#[tokio::test]
async fn a_list_failing_at_the_filter_prompt_leaves_the_typing_alone() {
    let (mut app, temp) = filtering_app("filter_debounce = 0", "", None);
    open(&mut app).await;
    flag(&temp, "fail");
    type_keys(&mut app, "=a");
    listed(&mut app).await;
    assert!(app.error_log().is_none(), "no popup to take the next key");
    assert_eq!(app.errors.len(), 1);
    let line = status_line(&mut app);
    // The rows are those from before, and saying so takes the position's room.
    assert_eq!(line, "Filter: a                 ⚠ 1 │ outdated");

    unflag(&temp, "fail");
    type_keys(&mut app, "nt");
    assert_eq!((app.filtering(), app.typed()), (true, Some("ant")));
    listed(&mut app).await;
    assert_eq!(shown(&app), ["ant"]);

    press(&mut app, KeyCode::Enter);
    assert!(app.error_log().is_none());
    let line = status_line(&mut app);
    assert!(line.contains('⚠'), "{line}");
}

#[tokio::test]
async fn a_reload_failing_at_the_search_prompt_leaves_the_typing_alone() {
    let (mut app, temp) = file_app("ant\nbee\n");
    finish_list(&mut app).await;
    app.dispatch_action(Action::Search);
    std::fs::remove_file(temp.path().join("list")).unwrap();
    app.lists.shown_mut().load();
    listed(&mut app).await;

    assert!(app.error_log().is_none());
    assert_eq!(app.errors.len(), 1);
    type_keys(&mut app, "be");
    assert_eq!(app.typed(), Some("be"));
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.lists.shown().current_item().unwrap().id, "bee");
    assert!(status_line(&mut app).contains('⚠'));

    // With no prompt open, the log opens as ever.
    app.lists.shown_mut().load();
    listed(&mut app).await;
    assert!(app.error_log().is_some());
}

#[tokio::test]
async fn a_list_that_cant_start_leaves_a_prompt_alone_too() {
    let (mut app, _temp) = filtering_app("", "", None);
    open(&mut app).await;
    app.open_filter_prompt();
    // Nothing can be started with a NUL in its environment.
    let rows = app.lists.shown().view().items.len();
    filter_by(&mut app, "a\0");
    app.drain_status();
    assert!(
        rows > 0 && app.lists.shown().view().items.len() == rows,
        "they stay"
    );
    assert_eq!(app.errors.len(), 1);
    assert!(app.error_log().is_none());
    assert!(app.lists.shown().view().list_failed);

    app.prompt = None;
    filter_by(&mut app, "b\0");
    app.drain_status();
    assert!(app.error_log().is_some());
}

#[tokio::test]
async fn the_sign_of_an_error_is_never_cut_off() {
    let (mut app, _temp) = file_app("ant\n");
    finish_list(&mut app).await;
    app.push_error("v".into(), "broke".into());
    let line = status_line(&mut app);
    assert!(line.ends_with("  ⚠ v: broke (1 total) │ 1 of 1"), "{line}");
    assert!(!line.contains('…'), "nothing is cut: {line}");

    filter_by(&mut app, &"a".repeat(50));
    let line = status_line(&mut app);
    assert!(line.starts_with("Filter: aaa"), "{line}");
    assert!(
        line.ends_with("…   ⚠ v │ 0 · 1 total"),
        "no key is bound here: {line}"
    );

    let key = Key::from(KeyEvent::from(KeyCode::Char('e')));
    app.lists
        .shown_mut()
        .keymap_mut()
        .insert(key, Action::ShowErrors);
    let line = status_line(&mut app);
    assert!(line.ends_with("…   ⚠ v · e to show"), "{line}");
}

/// A themed app with `e` showing errors and these keys besides.
fn barred_app(settings: &str) -> App {
    let config = Config::with_views(&format!("{settings}\n[keybindings]\n\"e\" = \"show_errors\"\n\"q\" = \"quit\"\n\"/\" = \"search\"\n\"=\" = \"filter\"\n"), &[("v", "[list]\ncommand = \"true\"\n")])
    .unwrap();
    App::new(config, None, None)
}

#[test]
fn the_warning_about_unfinished_actions_is_whole_at_40_columns() {
    let mut app = barred_app("");
    app.apply_filter(&"a long filter ".repeat(9));
    app.lists
        .shown_mut()
        .set_search_text("something searched for");
    app.push_error("v".into(), "broke".into());
    app.notice = Some(("Copied".into(), Instant::now()));
    app.lists.shown_mut().view_mut().lost_selected = Some((2, None));
    app.lists.shown_mut().view_mut().listing = true;
    for unfinished in [1, 12, 999] {
        run_actions(&mut app, unfinished);
        app.leave_warned = Some(Instant::now());
        let line = status_line(&mut app);
        let warning = format!("{unfinished} unfinished. Press again to leave");
        assert!(line.starts_with(&warning), "{line}");
    }
    let line = status_line_at(&mut app, 200);
    assert!(
        line.starts_with("Filter: a long"),
        "where there's room: {line}"
    );
    assert!(
        line.contains("999 unfinished actions would be stopped. Press again to leave"),
        "{line}"
    );
}

#[test]
fn opening_a_prompt_withdraws_the_warning_about_leaving() {
    for open in ['=', '/'] {
        let mut app = barred_app("");
        run_actions(&mut app, 2);
        press(&mut app, KeyCode::Char('q'));
        assert!(app.leave_warning().is_some());

        press(&mut app, KeyCode::Char(open));
        assert!(app.leave_warning().is_none());
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Char('q'));
        assert!(app.running, "it asks again");
    }
}

#[test]
fn errors_stay_beside_the_position_as_other_things_come_and_go() {
    let mut app = barred_app("");
    app.push_error("v".into(), "broke".into());
    let error = "⚠ v: broke (1 total) · e to show │ 0";
    let changes: [fn(&mut App); 5] = [
        |_| {},
        |app| app.lists.shown_mut().view_mut().operations_done_at = Some(Instant::now()),
        |app| app.notice = Some(("Copied".into(), Instant::now())),
        |app| app.apply_filter("abc"),
        App::open_filter_prompt,
    ];
    for change in changes {
        change(&mut app);
        let line = status_line_at(&mut app, 80);
        let shown = if app.filtering() {
            "  ⚠ 1 │ 0"
        } else {
            error
        };
        assert!(line.ends_with(shown), "{line}");
    }
    app.prompt = None;
    let line = status_line_at(&mut app, 80);
    assert!(
        line.starts_with("Filter: abc │ Copied │ ✓ Done │ "),
        "{line}"
    );
}

#[test]
fn an_open_prompt_keeps_its_width_and_scrolls_as_it_is_typed_in() {
    let mut app = barred_app("");
    app.push_error("v".into(), "a rather long error message".into());
    app.lists.shown_mut().view_mut().operations_done_at = Some(Instant::now());
    let draw = |app: &mut App| {
        let mut terminal = Terminal::new(TestBackend::new(60, 10)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        let line: String = (0..60).map(|x| buffer[(x, 9)].symbol()).collect();
        let cursor = (0..60).find(|&x| {
            buffer[(x, 9)]
                .modifier
                .contains(ratatui::style::Modifier::REVERSED)
        });
        (line, cursor)
    };
    press(&mut app, KeyCode::Char('='));
    let (empty, cursor) = draw(&mut app);
    assert_eq!(cursor, Some(8), "after the label: {empty}");
    let beside = |line: &str| line[line.find(" │ ").unwrap()..].to_string();

    type_keys(&mut app, "abc");
    let (short, cursor) = draw(&mut app);
    assert_eq!(cursor, Some(11), "{short}");
    assert_eq!(beside(&short), beside(&empty), "nothing moved");

    type_keys(&mut app, &"0123456789".repeat(4));
    let (long, cursor) = draw(&mut app);
    assert_eq!(beside(&long), beside(&empty), "nothing moved");
    assert!(long.starts_with("Filter: "), "{long}");
    assert!(long.contains("789"), "the end shows: {long}");
    assert!(!long.contains("abc"), "the start has scrolled off: {long}");
    assert!(cursor.is_some_and(|x| x > 11), "{long}");
}

#[test]
fn an_error_at_a_prompt_takes_only_the_room_of_its_count() {
    for open in ['=', '/'] {
        let mut app = barred_app("");
        press(&mut app, KeyCode::Char(open));
        type_keys(&mut app, &"a".repeat(150));
        // The line, and the column of the cursor at the end of the input.
        let draw = |app: &mut App| {
            let mut terminal = Terminal::new(TestBackend::new(120, 10)).unwrap();
            terminal.draw(|frame| app.draw(frame)).unwrap();
            let buffer = terminal.backend().buffer();
            let line: String = (0..120).map(|x| buffer[(x, 9)].symbol()).collect();
            let cursor = (0..120).find(|&x| {
                buffer[(x, 9)]
                    .modifier
                    .contains(ratatui::style::Modifier::REVERSED)
            });
            (line, cursor)
        };
        assert_eq!(draw(&mut app).1, Some(115), "all but the position");

        app.push_error("v".into(), "connection timed out".into());
        let (line, cursor) = draw(&mut app);
        assert_eq!(cursor, Some(109), "{line}");
        assert!(line.ends_with("a    ⚠ 1 │ 0"), "{line}");

        press(&mut app, KeyCode::Enter);
        let line = status_line_at(&mut app, 120);
        assert!(
            line.ends_with("⚠ v: connection timed out (1 total) · e to show │ 0"),
            "{line}"
        );
    }
}

#[test]
fn the_idle_line_at_40_columns_starts_with_help() {
    let config = Config::with_views(
        &format!("{}\n", include_str!("../../../config/defaults.toml")),
        &[("v", "[list]\ncommand = \"true\"\n")],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    assert_eq!(
        status_line(&mut app),
        "? help · / search · = filter           0"
    );
    assert_eq!(status_line_at(&mut app, 12), "? help     0");
}

#[test]
fn an_error_without_room_for_its_message_keeps_its_name() {
    let mut app = barred_app("");
    app.push_error(
        "owner/some-repository-with-a-long-name".into(),
        "could not reach the server".into(),
    );
    assert_eq!(
        status_line(&mut app).trim(),
        "⚠ owner/some-repository… · e to show │ 0"
    );
    // With room for some of the message, that is said instead.
    assert_eq!(
        status_line_at(&mut app, 80),
        "⚠ owner/some-repository-with-a-long-name: could not r… (1 total) · e to show │ 0"
    );
}

#[test]
fn hints_use_the_room_left_and_none_of_a_prompt() {
    let mut app = barred_app("");
    app.lists.shown_mut().view_mut().operations_done_at = Some(Instant::now());
    let line = status_line_at(&mut app, 80);
    assert!(line.starts_with("✓ Done │ / search · = filter"), "{line}");
    assert_eq!(status_line_at(&mut app, 24), "✓ Done │ / search      0");
    press(&mut app, KeyCode::Char('='));
    let line = status_line_at(&mut app, 80);
    assert!(!line.contains("search"), "keys are text here: {line}");
}

#[test]
fn notice_duration_says_how_long_notices_and_done_show() {
    let millis = Duration::from_millis;
    for (setting, lasts) in [("", 3000), ("notice_duration = 100", 100)] {
        let mut app = barred_app(setting);
        for (ago, shown) in [(lasts - 50, true), (lasts + 50, false)] {
            app.notice = Some(("Copied".into(), Instant::now() - millis(ago)));
            app.lists.shown_mut().view_mut().lost_selected =
                Some((1, Some(Instant::now() - millis(ago))));
            app.lists.shown_mut().view_mut().operations_done_at =
                Some(Instant::now() - millis(ago));
            assert_eq!(app.live_notice().is_some(), shown, "{setting}");
            assert_eq!(app.lost_selected().is_some(), shown, "{setting}");
            assert_eq!(app.activity().is_some(), shown, "{setting}");
            let wake = app.next_wake();
            assert_eq!(wake.is_some(), shown, "{setting} {wake:?}");
            assert!(wake.is_none_or(|wait| wait <= millis(50)), "{wake:?}");
        }
    }
}

#[test]
fn a_notice_duration_of_zero_shows_none_and_wakes_for_none() {
    let mut app = barred_app("notice_duration = 0");
    app.take_redraw();
    app.notice = Some(("Copied".into(), Instant::now()));
    app.lists.shown_mut().view_mut().lost_selected = Some((1, None));
    app.lists.shown_mut().view_mut().operations_done_at = Some(Instant::now());
    app.take_redraw();
    std::thread::sleep(Duration::from_millis(2));
    assert_eq!(app.footer_text(), None);
    assert_eq!(app.next_wake(), None);
    // Leaving has its own time.
    run_actions(&mut app, 1);
    press(&mut app, KeyCode::Char('q'));
    assert!(app.leave_warning().is_some());
}

#[test]
fn a_notice_duration_that_isnt_milliseconds_is_refused() {
    for value in ["-1", "\"3s\""] {
        let error = Config::from_str(&format!("notice_duration = {value}")).unwrap_err();
        assert!(
            format!("{error:#}").contains("notice_duration"),
            "{error:#}"
        );
    }
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.toml");
    std::fs::write(&path, "notice_duration = 5\n").unwrap();
    let config = Config::load_view(Some(path), None).unwrap();
    assert_eq!(config.notice_duration, Some(5));
}

#[tokio::test]
async fn a_new_list_says_how_many_selected_rows_it_dropped() {
    let (mut app, temp) = file_app("ant\nbee\ncat\ndog\n");
    finish_list(&mut app).await;
    select(&mut app, &["ant", "bee", "cat"]);
    reload_with(&mut app, &temp, "cat\ndog\n").await;
    assert_eq!(
        app.footer_text().unwrap(),
        "2 selected rows no longer listed"
    );
    // Ahead of a filter long enough to push it off the line.
    filter_by(&mut app, &"c".repeat(30));
    let line = status_line(&mut app);
    assert!(
        line.starts_with("2 selected rows no longer listed"),
        "{line}"
    );

    filter_by(&mut app, "");
    reload_with(&mut app, &temp, "dog\n").await;
    assert_eq!(
        app.footer_text().unwrap(),
        "1 selected row no longer listed"
    );

    // Losing none says nothing.
    app.lists.shown_mut().view_mut().lost_selected = None;
    reload_with(&mut app, &temp, "elk\n").await;
    assert_eq!(app.footer_text(), None);
}

#[tokio::test]
async fn a_loss_at_a_prompt_or_in_another_view_is_told_when_it_can_be_seen() {
    let (mut app, temp) = filtering_app("filter_debounce = 0", "", None);
    open(&mut app).await;
    select(&mut app, &["bee"]);
    type_keys(&mut app, "=a");
    listed(&mut app).await;
    let line = status_line(&mut app);
    assert!(
        line.contains("1 selected gone"),
        "beside the prompt: {line}"
    );
    assert!(
        matches!(app.lists.shown().view().lost_selected, Some((1, Some(_)))),
        "it can be seen, so its time has started"
    );
    press(&mut app, KeyCode::Enter);
    let line = status_line(&mut app);
    assert!(line.contains("1 selected row no longer listed"), "{line}");

    app.lists.shown_mut().view_mut().lost_selected = None;
    select(&mut app, &["ant"]);
    flag(&temp, "hold");
    filter_by(&mut app, "b");
    run_named(&mut app, "away");
    unflag(&temp, "hold");
    drain_until(&mut app, |app| {
        app.lists.others().iter().all(|list| !list.view().listing)
    })
    .await;
    assert!(!status_line(&mut app).contains("selected"), "another view");
    app.go_back();
    let line = status_line(&mut app);
    assert!(
        line.starts_with("1 selected row no longer listed"),
        "{line}"
    );
}

#[tokio::test]
async fn rows_an_action_removed_are_not_said_to_be_lost() {
    let temp = tempfile::tempdir().unwrap();
    let list = temp.path().join("list");
    std::fs::write(&list, "ant\nbee\ncat\ndog\n").unwrap();
    let dir = temp.path().display();
    let config = Config::with_views(
        "",
        &[(
            "v",
            &format!(
                r#"
[list]
command = "cat '{dir}/list'"

[actions.remove]
run = """cd '{dir}' && grep -vx "$ITEM" list > "$ITEM" && mv "$ITEM" list"""
mode = "background"
run_on = "selected"
refresh = "list"
"#
            ),
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    // One row at a time, so they don't write over each other.
    for id in ["ant", "bee"] {
        select(&mut app, &[id]);
        run_named(&mut app, "remove");
        drain_until(&mut app, |app| {
            app.lists.shown().view().index_of(id).is_none() && !app.lists.shown().view().listing
        })
        .await;
    }
    assert!(app.lists.shown().view().lost_selected.is_none());

    // A row that goes some other way still counts.
    select(&mut app, &["cat"]);
    reload_with(&mut app, &temp, "dog\n").await;
    assert_eq!(app.lost_selected(), Some(1));

    // Nor does one a foreground action removed.
    app.lists.shown_mut().view_mut().lost_selected = None;
    select(&mut app, &["dog"]);
    std::fs::write(&list, "elk\n").unwrap();
    app.after_foreground(Ran {
        refresh: Refresh::List,
        ids: vec!["dog".into()],
        invalidation: None,
        interrupted: None,
        foreground_pause: false,
        errors: Vec::new(),
    });
    listed(&mut app).await;
    assert!(app.lists.shown().view().index_of("elk").is_some());
    assert!(app.lists.shown().view().lost_selected.is_none());
}

#[tokio::test]
async fn an_empty_view_whose_listing_failed_doesnt_say_it_found_nothing() {
    let (mut app, temp) = filtering_app("filter_debounce = 0", "", None);
    app.open_filter_prompt();
    flag(&temp, "fail");
    open(&mut app).await;
    let failed = screen(&mut app);
    assert!(failed.contains("Listing 'v' failed"), "{failed}");
    assert!(!failed.contains("No items"), "{failed}");

    // Until another listing starts, and then for as long as none fails.
    unflag(&temp, "fail");
    flag(&temp, "hold");
    filter_by(&mut app, "zzz");
    let loading = screen(&mut app);
    assert!(loading.contains("Loading v..."), "{loading}");
    unflag(&temp, "hold");
    listed(&mut app).await;
    let nothing = screen(&mut app);
    assert!(nothing.contains("Nothing matches \"zzz\""), "{nothing}");
    filter_by(&mut app, "");
    listed(&mut app).await;
    flag(&temp, "all");
    app.lists.shown_mut().view_mut().items.clear();
    app.lists.shown_mut().recompute_cache();
    let empty = screen(&mut app);
    assert!(empty.contains("No items found"), "{empty}");

    // A long name carries on to the next line.
    app.lists.shown_mut().view_mut().config_mut().name = "a-view-with-quite-a-long-name".into();
    app.lists.shown_mut().view_mut().list_failed = true;
    let wrapped = screen(&mut app);
    assert!(
        wrapped.contains("a-view-with-quite-a-long-name"),
        "{wrapped}"
    );
    assert!(wrapped.contains("failed"), "{wrapped}");
}

#[tokio::test]
async fn a_view_says_what_empty_means_only_of_a_whole_unfiltered_list() {
    const MEANS: &str = "All is well";
    let empty = format!("empty = \"{MEANS}\"");
    // The list command does the filtering here.
    let (mut app, temp) = filtering_app("filter_debounce = 0", "", None);
    app.lists.shown_mut().view_mut().config_mut().empty = Some(MEANS.into());
    app.open_filter_prompt();
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    assert!(screen(&mut app).contains("Loading v..."));
    assert!(!screen(&mut app).contains(MEANS));
    unflag(&temp, "hold");
    flag(&temp, "fail");
    listed(&mut app).await;
    assert!(screen(&mut app).contains("Listing 'v' failed"));
    assert!(!screen(&mut app).contains(MEANS));
    unflag(&temp, "fail");
    app.dismiss_errors();
    filter_by(&mut app, "zzz");
    listed(&mut app).await;
    assert!(screen(&mut app).contains("Nothing matches \"zzz\""));
    assert!(!screen(&mut app).contains(MEANS));

    // Portal does the filtering here.
    let (mut app, temp) = list_app_with(HELD, &empty, "");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    loaded(&mut app, 10).await;
    filter_by(&mut app, "zzz");
    assert!(!screen(&mut app).contains(MEANS));
    press(&mut app, KeyCode::Esc);
    app.drain_status();
    assert!(screen(&mut app).contains("Stopped loading v"));
    assert!(!screen(&mut app).contains(MEANS));
    unflag(&temp, "hold");

    let (mut app, _temp) = list_app_with("seq 5", &empty, "");
    app.lists.shown_mut().load();
    listed(&mut app).await;
    filter_by(&mut app, "zzz");
    assert!(screen(&mut app).contains("Nothing matches \"zzz\""));
    assert!(!screen(&mut app).contains(MEANS));

    let (mut app, _temp) = list_app_with("true", &empty, "");
    app.lists.shown_mut().load();
    listed(&mut app).await;
    let shown = screen(&mut app);
    assert!(shown.contains(MEANS), "{shown}");
    assert!(!shown.contains("No items found"), "{shown}");

    // A long one carries on to the next line.
    app.lists.shown_mut().view_mut().config_mut().empty =
        Some("Everything here is up to date, so go outside".into());
    let shown = screen(&mut app);
    assert!(
        shown.contains("Everything here is up to date, so go"),
        "{shown}"
    );
    assert!(shown.contains("outside"), "{shown}");
}

#[tokio::test]
async fn a_list_that_is_only_part_isnt_said_to_have_no_match() {
    // Portal does the filtering here.
    let (mut app, temp) = list_app_with(HELD, "", "");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    loaded(&mut app, 10).await;
    filter_by(&mut app, "zzz");
    let loading = screen(&mut app);
    assert!(loading.contains("Loading v..."), "{loading}");
    press(&mut app, KeyCode::Esc);
    app.drain_status();
    let stopped = screen(&mut app);
    assert!(stopped.contains("Stopped loading v"), "{stopped}");
    assert!(!stopped.contains("Nothing matches"), "{stopped}");
    unflag(&temp, "hold");

    let (mut app, _temp) = list_app_with("seq 5; exit 1", "", "");
    app.lists.shown_mut().load();
    listed(&mut app).await;
    app.dismiss_errors();
    filter_by(&mut app, "zzz");
    let failed = screen(&mut app);
    assert!(failed.contains("Listing 'v' failed"), "{failed}");
}

#[tokio::test]
async fn a_long_filter_gives_way_to_a_notice() {
    let (mut app, temp) = filtering_app("", "", None);
    open(&mut app).await;
    flag(&temp, "hold");
    filter_by(&mut app, &"a".repeat(30));
    app.lists.shown_mut().view_mut().lost_selected = Some((2, None));
    run_named(&mut app, "each");

    let line = status_line(&mut app);
    assert!(line.starts_with(ROWS_OUTDATED), "{line}");
    let footer = app.footer_text().unwrap();
    assert!(
        footer.starts_with("Rows outdated, nothing ran │ 2 selected rows"),
        "{footer}"
    );

    // Any notice does.
    app.notice = Some(("Copied".into(), Instant::now()));
    app.lists.shown_mut().view_mut().lost_selected = None;
    let line = status_line(&mut app);
    assert!(line.contains("… │ Copied"), "{line}");
    unflag(&temp, "hold");
    listed(&mut app).await;
}

#[tokio::test]
async fn nothing_is_counted_while_the_rows_to_match_are_still_coming() {
    let (mut app, temp) = list_app_with(HELD, "", "");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    loaded(&mut app, 10).await;
    filter_by(&mut app, "zzz");
    assert!(app.lists.shown().loading());
    assert_eq!(ui::bar::words(&app, ui::bar::Slot::Position), None);

    unflag(&temp, "hold");
    listed(&mut app).await;
    assert!(status_line(&mut app).ends_with(" 0 · 1000 total"));
}
