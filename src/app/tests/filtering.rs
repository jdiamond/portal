use super::*;

#[tokio::test]
async fn the_filter_is_cleared_by_its_binding_and_quit_only_quits() {
    let (_temp, mut app) = app_with(BOUND, &["branches"]);
    let keys = [KeyCode::Char('='), KeyCode::Char('q'), KeyCode::Char('x')];

    press_all(&mut app, &keys);
    assert_eq!(
        app.lists.shown().filter_text(),
        "qx",
        "typed characters are text"
    );
    ctrl(&mut app, 'c');
    assert_eq!(
        (app.lists.shown().filter_text(), app.filtering()),
        ("", false)
    );

    press_all(&mut app, &keys);
    press_all(&mut app, &[KeyCode::Enter, KeyCode::Esc]);
    assert_eq!(app.lists.shown().filter_text(), "");

    press_all(&mut app, &keys);
    press_all(&mut app, &[KeyCode::Enter, KeyCode::Char('q')]);
    assert!(!app.running);
}

#[test]
fn filter_empty_returns_all() {
    let app = app_with_repos(&[
        ("alpha", "/home/user/code/alpha"),
        ("beta", "/home/user/code/beta"),
        ("gamma", "/home/user/code/gamma"),
    ]);
    assert_eq!(app.lists.shown().filtered_indices(), [0usize, 1, 2]);
}

#[test]
fn filter_exact_display_name() {
    let mut app = app_with_repos(&[
        ("alpha", "/home/user/code/alpha"),
        ("beta", "/home/user/code/beta"),
    ]);
    app.set_filter("beta");
    app.lists.shown_mut().recompute_cache();
    assert_eq!(app.lists.shown().filtered_indices(), [1usize]);
}

#[test]
fn filter_single_character() {
    let mut app = app_with_repos(&[
        ("alpha", "/home/user/code/alpha"),
        ("beta", "/home/user/code/beta"),
    ]);
    app.set_filter("b");
    app.lists.shown_mut().recompute_cache();
    assert_eq!(app.lists.shown().filtered_indices(), [1usize]);
}

#[test]
fn filter_two_characters() {
    let mut app = app_with_repos(&[
        ("alpha", "/home/user/code/alpha"),
        ("beta", "/home/user/code/beta"),
        ("bash", "/home/user/code/bash"),
    ]);
    app.set_filter("be");
    app.lists.shown_mut().recompute_cache();
    // "beta" matches b-e, "bash" does not (no 'e' after 'b')
    assert_eq!(app.lists.shown().filtered_indices(), [1usize]);
}

#[test]
fn filter_case_insensitive_display_name() {
    let mut app = app_with_repos(&[
        ("Alpha", "/home/user/code/alpha"),
        ("BETA", "/home/user/code/beta"),
    ]);
    app.set_filter("beta");
    app.lists.shown_mut().recompute_cache();
    assert_eq!(app.lists.shown().filtered_indices(), [1usize]);
}

#[test]
fn filter_substring_display_name() {
    let mut app = app_with_repos(&[
        ("portal", "/home/user/code/portal"),
        ("portal-api", "/home/user/code/portal-api"),
        ("other-thing", "/home/user/code/other-thing"),
    ]);
    app.set_filter("portal");
    app.lists.shown_mut().recompute_cache();
    // Fuzzy matching: both "portal" and "portal-api" match.
    assert_eq!(app.lists.shown().filtered_indices(), [0usize, 1]);
}

#[test]
fn filter_ignores_path() {
    let mut app = app_with_repos(&[
        ("foo", "/home/user/work/foo"),
        ("bar", "/home/user/personal/bar"),
    ]);
    // "personal" is in the path but not the display name.
    app.set_filter("personal");
    app.lists.shown_mut().recompute_cache();
    assert!(app.lists.shown().filtered_indices().is_empty());
}

#[test]
fn filter_searches_all_view_configured_fields() {
    let config = Config::with_views(
        "",
        &[(
            "packages",
            r#"
search_fields = ["name", "publisher"]
[list]
command = "printf package"
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    let mut item = Item::new("pkg-1");
    item.set_value("name", serde_json::Value::String("widget".into()));
    item.set_value("publisher", serde_json::Value::String("Acme Labs".into()));
    app.lists.shown_mut().view_mut().items.push(item);
    app.set_filter("acme");

    app.lists.shown_mut().recompute_cache();

    assert_eq!(app.lists.shown().filtered_indices(), [0usize]);
}

#[test]
fn filter_no_matches() {
    let mut app = app_with_repos(&[
        ("alpha", "/home/user/code/alpha"),
        ("beta", "/home/user/code/beta"),
    ]);
    app.set_filter("zzz");
    app.lists.shown_mut().recompute_cache();
    assert!(app.lists.shown().filtered_indices().is_empty());
}

#[test]
fn fuzzy_characters_in_order() {
    let mut app = app_with_repos(&[("portal", "/code/portal"), ("other", "/code/other")]);
    app.set_filter("prtl");
    app.lists.shown_mut().recompute_cache();
    assert_eq!(app.lists.shown().filtered_indices(), [0usize]);
}

#[test]
fn fuzzy_characters_out_of_order_no_match() {
    let mut app = app_with_repos(&[("portal", "/code/portal"), ("other", "/code/other")]);
    app.set_filter("latrop");
    app.lists.shown_mut().recompute_cache();
    assert!(app.lists.shown().filtered_indices().is_empty());
}

#[test]
fn fuzzy_case_insensitive() {
    let mut app = app_with_repos(&[("Portal", "/code/Portal"), ("other", "/code/other")]);
    app.set_filter("prtl");
    app.lists.shown_mut().recompute_cache();
    assert_eq!(app.lists.shown().filtered_indices(), [0usize]);
}

#[test]
fn fuzzy_scores_higher_for_better_match() {
    let mut app = app_with_repos(&[
        ("portal", "/code/portal"),
        ("p_o_r_t_a_l", "/code/p_o_r_t_a_l"),
    ]);
    app.set_filter("portal");
    app.lists.shown_mut().recompute_cache();
    // Consecutive match "portal" scores higher than gapped "p_o_r_t_a_l".
    assert_eq!(app.lists.shown().filtered_indices(), [0usize, 1]);
}

#[test]
fn fuzzy_only_matches_display_name() {
    // Portal matches against display_name only, not the hidden full path.
    let mut app = app_with_repos(&[
        ("portal", "/Users/jd/code/portal"),
        ("beatgen", "/Users/jd/code/beatgen"),
    ]);
    // 'e' is in "Users" (path) but not in "portal" (display).
    app.set_filter("e");
    app.lists.shown_mut().recompute_cache();
    // Only "beatgen" has 'e' in its display name.
    assert_eq!(app.lists.shown().filtered_indices(), [1usize]);
}

#[test]
fn fuzzy_excalidraw() {
    let mut app = app_with_repos(&[
        ("excalidraw-diagram-skill", "/code/excalidraw-diagram-skill"),
        ("portal", "/code/portal"),
        ("beatgen", "/code/beatgen"),
    ]);
    // 'e' matches excalidraw and beatgen, but not portal.
    app.set_filter("e");
    app.lists.shown_mut().recompute_cache();
    assert_eq!(app.lists.shown().filtered_indices(), [0usize, 2]);

    // 'ed' only matches excalidraw (e then d in order).
    app.set_filter("ed");
    app.lists.shown_mut().recompute_cache();
    assert_eq!(app.lists.shown().filtered_indices(), [0usize]);

    // 'eds' still matches excalidraw.
    app.set_filter("eds");
    app.lists.shown_mut().recompute_cache();
    assert_eq!(app.lists.shown().filtered_indices(), [0usize]);
}

/// Wait for the listing to send this many updates, without reading them.
async fn queued(app: &App, count: usize) {
    for _ in 0..600 {
        if app.lists.shown().view().list_rx.as_ref().unwrap().len() >= count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the list command didn't send its rows");
}

#[tokio::test]
async fn the_filter_goes_to_the_list_command_exactly_as_typed() {
    let (mut app, temp) = filtering_app("filter_on = \"enter\"", "", None);
    open(&mut app).await;
    let text = r#" a b'"$(touch "$dir/oops")`;* "#;
    press(&mut app, KeyCode::Char('='));
    type_keys(&mut app, text);
    assert_eq!(filters(&temp), ["[]"], "nothing runs before Enter");
    press(&mut app, KeyCode::Enter);
    listed(&mut app).await;

    assert_eq!(filters(&temp), ["[]".to_string(), format!("[{text}]")]);
    assert!(!temp.path().join("oops").exists());
    assert!(shown(&app).is_empty());
}

#[tokio::test]
async fn every_row_a_filtering_list_command_lists_matches() {
    let (mut app, temp) = filtering_app("", "", None);
    flag(&temp, "all");
    open(&mut app).await;
    filter_by(&mut app, "zzz");
    listed(&mut app).await;

    assert_eq!(filters(&temp), ["[]", "[zzz]"]);
    assert_eq!(shown(&app), ["ant", "bee", "cat"]);
    assert_eq!(app.lists.shown().targets(RunOn::Matching).len(), 3);
    assert_eq!(counts_of(&app), "3");
    run_named(&mut app, "each");
    assert_eq!(ran(&mut app, &temp).await, ["ant", "bee", "cat"]);

    // Search still finds its way among the rows listed.
    press(&mut app, KeyCode::Char('/'));
    type_keys(&mut app, "be");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.lists.shown().current_item().unwrap().id, "bee");
}

#[tokio::test]
async fn the_var_is_the_filter_and_a_startup_filter_wins() {
    for (default, initial, filter, rows) in [
        ("e", None, "e", vec!["bee"]),
        ("e", Some("a"), "a", vec!["ant", "cat"]),
        ("e", Some(""), "", vec!["ant", "bee", "cat"]),
        ("", None, "", vec!["ant", "bee", "cat"]),
    ] {
        let (mut app, temp) = filtering_app("", default, initial);
        assert_eq!(app.lists.shown().filter_text(), filter);
        open(&mut app).await;
        press(&mut app, KeyCode::Char('='));
        assert_eq!(app.typed(), Some(filter));
        press(&mut app, KeyCode::Enter);
        assert_eq!(filters(&temp), [format!("[{filter}]")], "it runs once");
        assert_eq!(shown(&app), rows);

        // `Esc` empties the var, whatever it started as.
        press(&mut app, KeyCode::Esc);
        listed(&mut app).await;
        assert_eq!(app.lists.shown().filter_text(), "");
        assert_eq!(shown(&app), ["ant", "bee", "cat"]);
        assert_eq!(filters(&temp).len(), if filter.is_empty() { 1 } else { 2 });
    }
}

#[tokio::test]
async fn only_a_startup_filter_runs_a_single_matchs_action() {
    let (mut app, temp) = filtering_app("", "", Some("be"));
    app.lists.shown_mut().load();
    app.await_direct_jump().await;
    assert!(app.jump_to_only_match());
    assert_eq!(filters(&temp), ["[be]"]);

    let (mut app, _temp) = filtering_app("", "be", None);
    open(&mut app).await;
    assert_eq!(shown(&app), ["bee"]);
    assert!(!app.jump_to_only_match());
}

#[tokio::test]
async fn the_same_text_lists_nothing_again_but_a_reload_does() {
    let (mut app, temp) = filtering_app("filter_on = \"enter\"", "a", None);
    open(&mut app).await;

    press(&mut app, KeyCode::Char('='));
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('='));
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Backspace);
    press(&mut app, KeyCode::Enter);
    assert!(!app.lists.shown().view().listing, "nothing was started");

    // A reload uses the applied text, not what's being typed.
    press(&mut app, KeyCode::Char('='));
    press(&mut app, KeyCode::Char('x'));
    app.dispatch_action(Action::Reload);
    listed(&mut app).await;
    assert_eq!(filters(&temp), ["[a]", "[a]"]);
    assert_eq!(
        (app.typed(), app.lists.shown().filter_text()),
        (Some("ax"), "a")
    );

    press(&mut app, KeyCode::Esc);
    listed(&mut app).await;
    press(&mut app, KeyCode::Char('='));
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Esc);
    assert!(!app.lists.shown().view().listing);
    assert_eq!(filters(&temp), ["[a]", "[a]", "[]"]);
}

#[tokio::test(start_paused = true)]
async fn a_filtering_list_command_waits_250_ms_unless_something_says_otherwise() {
    let (mut app, _temp) = filtering_app("", "", None);
    type_keys(&mut app, "=b");
    assert_eq!(app.next_wake(), Some(Duration::from_millis(250)));
    pass(&mut app, 249).await;
    assert_eq!(app.lists.shown().filter_text(), "");
    pass(&mut app, 1).await;
    assert_eq!(app.lists.shown().filter_text(), "b");
    assert!(app.lists.shown().view().listing);

    let (mut app, _temp) = filtering_app("filter_debounce = 0", "", None);
    type_keys(&mut app, "=b");
    assert_eq!(app.lists.shown().filter_text(), "b", "at once");

    let (mut app, _temp) = filtering_app("filter_debounce = 40", "", None);
    assert_eq!(app.filter_debounce(), Duration::from_millis(40));
    go_to(&mut app, "w", &[]);
    assert_eq!(app.lists.shown().view().config.name, "w");
    app.config.filter_debounce = None;
    assert_eq!(app.filter_debounce(), Duration::ZERO, "a local filter");
}

#[tokio::test]
async fn what_a_cancelled_listing_had_sent_never_reaches_the_view() {
    for failing in [false, true] {
        let (mut app, temp) = filtering_app("", "", None);
        if failing {
            flag(&temp, "partial");
            flag(&temp, "fail");
        }
        app.lists.shown_mut().load();
        // Its rows and its end are all waiting to be read.
        queued(&app, if failing { 2 } else { 4 }).await;
        if failing {
            unflag(&temp, "partial");
            unflag(&temp, "fail");
        }
        flag(&temp, "hold");

        filter_by(&mut app, "b");
        app.drain_status();
        assert!(app.lists.shown().view().items.is_empty());
        assert!(
            app.lists.shown().view().listing,
            "the old end isn't the new one's"
        );
        assert!(app.errors.is_empty() && app.error_log().is_none());

        unflag(&temp, "hold");
        listed(&mut app).await;
        assert_eq!(shown(&app), ["bee"]);
        assert!(app.errors.is_empty());
    }
}

#[tokio::test]
async fn a_new_filter_kills_the_listing_and_what_it_started() {
    let (mut app, temp) = filtering_app("", "", None);
    flag(&temp, "spawn");
    app.lists.shown_mut().load();
    let child = || std::fs::read_to_string(temp.path().join("child")).unwrap_or_default();
    drain_until(&mut app, |_| child().ends_with('\n')).await;
    let child: i32 = child().trim().parse().unwrap();
    assert!(alive(child));

    filter_by(&mut app, "b");
    drain_until(&mut app, |_| !alive(child)).await;
    listed(&mut app).await;
    assert_eq!(shown(&app), ["bee"]);
    assert!(app.errors.is_empty());
}

#[tokio::test]
async fn an_action_on_matching_rows_waits_for_the_filters_own() {
    let (mut app, temp) = filtering_app("", "", None);
    open(&mut app).await;
    app.lists.shown_mut().step(1);
    app.lists.shown_mut().toggle_select();
    flag(&temp, "hold");
    filter_by(&mut app, "a");

    // The old rows are still there, and can be used one by one.
    assert_eq!(shown(&app), ["ant", "bee", "cat"]);
    assert_eq!(counts_of(&app), "1 selected │ outdated │ 3");
    run_named(&mut app, "each");
    assert_eq!(app.notice.as_ref().unwrap().0, ROWS_OUTDATED);
    assert!(app.lists.shown().view().actions_running.is_empty());
    run_named(&mut app, "one");
    assert_eq!(ran(&mut app, &temp).await, ["bee"]);
    run_named(&mut app, "marked");
    assert_eq!(ran(&mut app, &temp).await, ["bee"]);

    assert!(app.footer_text().unwrap().starts_with(ROWS_OUTDATED));
    unflag(&temp, "hold");
    listed(&mut app).await;
    let footer = app.footer_text().unwrap_or_default();
    assert!(!footer.contains(ROWS_OUTDATED), "{footer}");
    assert_eq!(counts_of(&app), "1 selected, 1 not shown │ 2");
    run_named(&mut app, "each");
    assert_eq!(ran(&mut app, &temp).await, ["ant", "cat"]);
}

#[tokio::test]
async fn a_failed_listing_doesnt_make_old_rows_match() {
    let (mut app, temp) = filtering_app("", "", None);
    open(&mut app).await;
    flag(&temp, "fail");
    filter_by(&mut app, "a");
    listed(&mut app).await;

    assert_eq!(shown(&app), ["ant", "bee", "cat"]);
    assert!(app.error_log().is_some());
    assert!(app.errors[0].1.contains("broke"));
    assert!(app.lists.shown().rows_unsure().is_some());
    run_named(&mut app, "each");
    assert!(app.lists.shown().view().actions_running.is_empty());
    // The same text isn't tried again by itself.
    filter_by(&mut app, "a");
    assert!(!app.lists.shown().view().listing);

    // The old rows are the empty filter's, even before it has listed again.
    flag(&temp, "hold");
    filter_by(&mut app, "");
    assert!(app.lists.shown().rows_unsure().is_none());
    unflag(&temp, "hold");
    listed(&mut app).await;
}

#[tokio::test]
async fn part_of_a_cut_off_list_isnt_every_match() {
    let (mut app, temp) = filtering_app("", "", None);
    flag(&temp, "partial");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    drain_until(&mut app, |app| !app.lists.shown().view().items.is_empty()).await;
    assert_eq!(app.lists.shown().rows_unsure(), Some(ROWS_PARTIAL));

    filter_by(&mut app, "b");
    assert_eq!(app.lists.shown().rows_unsure(), Some(ROWS_OUTDATED));
    filter_by(&mut app, "");
    assert_eq!(
        app.lists.shown().rows_unsure(),
        Some(ROWS_PARTIAL),
        "only some rows"
    );

    unflag(&temp, "partial");
    unflag(&temp, "hold");
    listed(&mut app).await;
    assert!(app.lists.shown().rows_unsure().is_none());
}

#[tokio::test]
async fn going_back_restores_the_filter_its_var_and_its_rows() {
    let (mut app, temp) = filtering_app("", "", None);
    open(&mut app).await;
    filter_by(&mut app, "a");
    listed(&mut app).await;
    run_named(&mut app, "away");
    assert_eq!(
        (
            app.lists.shown().view().config.name.as_str(),
            app.lists.shown().filter_text()
        ),
        ("w", "")
    );

    app.go_back();
    assert_eq!(app.lists.shown().filter_text(), "a");
    press(&mut app, KeyCode::Char('='));
    assert_eq!(app.typed(), Some("a"));
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.lists.shown().filter_text(), "a");
    assert_eq!(shown(&app), ["ant", "cat"]);
    assert!(!app.lists.shown().view().listing && app.lists.shown().rows_unsure().is_none());
    assert_eq!(filters(&temp), ["[]", "[a]"]);

    // A listing left running finishes while away.
    flag(&temp, "hold");
    filter_by(&mut app, "b");
    app.go_forward();
    unflag(&temp, "hold");
    drain_until(&mut app, |app| {
        app.lists.others().iter().all(|list| !list.view().listing)
    })
    .await;
    app.go_back();
    assert_eq!(
        (app.lists.shown().filter_text(), shown(&app)),
        ("b", vec!["bee"])
    );
    assert!(app.lists.shown().rows_unsure().is_none());
}

#[tokio::test]
async fn a_view_opened_with_a_filter_follows_what_the_var_holds_now() {
    let (mut app, temp) = filtering_app("", "", None);
    open(&mut app).await;
    run_named(&mut app, "narrow");
    listed(&mut app).await;
    assert_eq!(
        (app.lists.shown().filter_text(), shown(&app)),
        ("b", vec!["bee"])
    );
    assert_eq!(
        ui::bar::view_title(&app),
        "v",
        "without a `title`, nothing is added to the label"
    );
    assert_eq!(counts_of(&app), "1", "and there's no total to give");

    filter_by(&mut app, "c");
    listed(&mut app).await;
    run_named(&mut app, "ask");
    assert_eq!(app.take_question(), "q is c");

    // Asking for the same again brings its filter back.
    run_named(&mut app, "narrow");
    listed(&mut app).await;
    assert_eq!(
        (app.lists.shown().filter_text(), shown(&app)),
        ("b", vec!["bee"])
    );
    assert_eq!(filters(&temp), ["[]", "[b]", "[c]", "[b]"]);

    // Back returns with the filter as it is now, and none of it goes along.
    filter_by(&mut app, "c");
    run_named(&mut app, "away");
    assert!(app.lists.shown().view().args.is_empty());
    app.go_back();
    assert_eq!(app.lists.shown().filter_text(), "c");
}

/// An app on a view of `ant`, `bee`, and `cat`, with these lines of
/// `config.toml` and of the view.
pub(super) fn timed_app(global: &str, view: &str) -> App {
    let config = Config::with_views(
        &format!(
            "{global}\n{}\n",
            include_str!("../../../config/defaults.toml").replace("filter_on = \"change\"\n", "")
        ),
        &[("v", &format!("{view}\n[list]\ncommand = \"true\"\n"))],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    for name in ["ant", "bee", "cat"] {
        let mut item = Item::new(name);
        item.set_value("name", serde_json::Value::String(name.into()));
        app.lists.shown_mut().view_mut().upsert_item(item);
    }
    app.lists.shown_mut().recompute_cache();
    app
}

/// Let this much time pass on the paused clock, handling what wakes.
pub(super) async fn pass(app: &mut App, milliseconds: u64) {
    let until = tokio::time::Instant::now() + Duration::from_millis(milliseconds);
    while tokio::time::timeout_at(until, app.wait_for_something(&mut no_events()))
        .await
        .is_ok()
    {}
}

#[test]
fn a_filter_applies_as_it_is_typed_unless_something_says_otherwise() {
    let mut app = timed_app("", "");
    type_keys(&mut app, "=be");
    assert_eq!(shown(&app), ["bee"]);
    assert!(!app.filter_unapplied());
    assert_eq!(app.next_wake(), None, "nothing waits");

    // The shipped defaults say the same.
    let shipped = Config::from_str(include_str!("../../../config/defaults.toml")).unwrap();
    assert_eq!(shipped.filter_on, Some(FilterOn::Change));
    assert_eq!(shipped.filter_debounce, None);
}

#[test]
fn on_enter_nothing_follows_the_typed_text_until_enter() {
    let mut app = timed_app("filter_on = \"enter\"", "");
    press(&mut app, KeyCode::Char(' '));
    type_keys(&mut app, "=be");
    assert!(app.filter_unapplied());
    assert_eq!(app.lists.shown().filter_text(), "");
    assert_eq!(shown(&app), ["ant", "bee", "cat"]);
    assert_eq!(app.lists.shown().targets(RunOn::Matching).len(), 3);
    assert_eq!(app.lists.shown().hidden_selected(), 0);
    assert_eq!(app.next_wake(), None);
    // Nothing is due, however long it's left.
    app.apply_due_filter();
    assert_eq!(app.lists.shown().filter_text(), "");

    press(&mut app, KeyCode::Enter);
    assert_eq!(
        (app.filtering(), app.lists.shown().filter_text()),
        (false, "be")
    );
    assert_eq!(shown(&app), ["bee"]);
    assert_eq!(app.lists.shown().targets(RunOn::Matching).len(), 1);
    assert_eq!(app.lists.shown().hidden_selected(), 1);

    // Emptying the prompt shows the rest only on Enter.
    press(&mut app, KeyCode::Char('='));
    press_all(&mut app, &[KeyCode::Backspace, KeyCode::Backspace]);
    assert!(app.filter_unapplied());
    assert_eq!(shown(&app), ["bee"]);
    press(&mut app, KeyCode::Enter);
    assert_eq!(shown(&app), ["ant", "bee", "cat"]);
}

#[test]
fn each_level_of_settings_overrides_the_ones_below() {
    use FilterOn::{Change, Enter};

    let timing = |global: &str, file: &str, overlay: &str| {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("views")).unwrap();
        std::fs::write(
            dir.path().join("views/v.toml"),
            format!("{file}\n[list]\ncommand = \"true\"\n"),
        )
        .unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, format!("{global}\n[views.v]\n{overlay}\n")).unwrap();
        let config = Config::load_view(Some(path), Some("v")).unwrap();
        let app = App::new(config, None, None);
        (app.filter_on(), app.filter_debounce().as_millis())
    };
    let enter = "filter_on = \"enter\"";
    let change = "filter_on = \"change\"";
    assert_eq!(timing("", "", ""), (Change, 0));
    assert_eq!(timing(enter, "", ""), (Enter, 0));
    assert_eq!(timing(enter, change, ""), (Change, 0));
    assert_eq!(timing(enter, change, enter), (Enter, 0));
    assert_eq!(timing("", enter, change), (Change, 0));
    assert_eq!(timing("filter_debounce = 10", "", ""), (Change, 10));
    assert_eq!(
        timing("filter_debounce = 10", "filter_debounce = 20", ""),
        (Change, 20)
    );
    assert_eq!(
        timing(
            "filter_debounce = 10",
            "filter_debounce = 20",
            "filter_debounce = 0"
        ),
        (Change, 0)
    );
    // Each setting is resolved on its own.
    assert_eq!(timing("filter_debounce = 10", enter, ""), (Enter, 10));
}

#[test]
fn bad_filter_settings_are_refused_and_name_the_setting() {
    for (global, view, name) in [
        ("filter_on = \"later\"", "", "filter_on"),
        ("filter_debounce = -1", "", "filter_debounce"),
        ("", "filter_on = true", "filter_on"),
        ("", "filter_debounce = \"1s\"", "filter_debounce"),
    ] {
        let error = Config::with_views(
            &format!("{global}\n"),
            &[("v", &format!("{view}\n[list]\ncommand = \"true\"\n"))],
        )
        .unwrap_err();
        assert!(format!("{error:#}").contains(name), "{error:#}");
    }
}

#[test]
fn the_session_toggle_wins_over_every_view() {
    let mut app = timed_app("", "filter_on = \"change\"");
    app.dispatch_action(Action::ToggleFilterOn);
    assert_eq!(app.filter_on(), FilterOn::Enter);
    assert_eq!(app.notice.as_ref().unwrap().0, "Filtering on Enter");
    type_keys(&mut app, "=be");
    assert_eq!(shown(&app).len(), 3);
    press(&mut app, KeyCode::Enter);

    app.lists.shown_mut().view_mut().config_mut().filter_on = Some(FilterOn::Change);
    assert_eq!(app.filter_on(), FilterOn::Enter);
    app.dispatch_action(Action::ToggleFilterOn);
    app.lists.shown_mut().view_mut().config_mut().filter_on = Some(FilterOn::Enter);
    assert_eq!(app.filter_on(), FilterOn::Change);
}

#[tokio::test(start_paused = true)]
async fn a_debounce_waits_for_typing_to_pause() {
    let mut app = timed_app("filter_debounce = 500", "");
    type_keys(&mut app, "=b");
    assert_eq!(app.next_wake(), Some(Duration::from_millis(500)));
    pass(&mut app, 400).await;
    type_keys(&mut app, "e");
    pass(&mut app, 400).await;
    assert!(app.filter_unapplied(), "typing restarted the wait");
    assert_eq!(shown(&app).len(), 3);
    // Moving in the text doesn't.
    press(&mut app, KeyCode::Left);
    app.take_redraw();
    pass(&mut app, 100).await;
    assert_eq!(shown(&app), ["bee"]);
    assert!(app.filtering() && !app.filter_unapplied());
    assert!(app.take_redraw());
    assert_eq!(app.next_wake(), None);
}

#[test]
fn text_changed_by_a_paste_of_nothing_is_still_a_change() {
    let mut app = timed_app("", "");
    type_keys(&mut app, "=beet");
    assert!(shown(&app).is_empty());
    // Pasting with nothing yanked only deletes what is selected.
    app.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
    app.handle_key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL));
    assert_eq!(
        (app.typed(), app.lists.shown().filter_text()),
        (Some("bee"), "bee")
    );
    assert_eq!(shown(&app), ["bee"]);
}

#[tokio::test]
async fn a_reload_follows_the_applied_filter_and_keeps_the_typed_text() {
    let (mut app, temp) = file_app("ant\nbee\ncat\n");
    finish_list(&mut app).await;
    app.lists.shown_mut().view_mut().config_mut().filter_on = Some(FilterOn::Enter);
    app.dispatch_action(Action::Filter);
    type_keys(&mut app, "a");
    press(&mut app, KeyCode::Enter);
    app.dispatch_action(Action::Filter);
    type_keys(&mut app, "n");

    std::fs::write(temp.path().join("list"), "ant\nbee\ncow\nyak\n").unwrap();
    app.lists.shown_mut().load();
    finish_list(&mut app).await;

    assert_eq!(shown(&app), ["ant", "yak"]);
    assert_eq!(
        (app.typed(), app.lists.shown().filter_text()),
        (Some("an"), "a")
    );
    assert!(app.filtering());
}

#[tokio::test(start_paused = true)]
async fn typing_back_to_the_applied_filter_waits_for_nothing() {
    let mut app = timed_app("filter_debounce = 500", "");
    type_keys(&mut app, "=b");
    press(&mut app, KeyCode::Backspace);
    assert!(!app.filter_unapplied());
    assert_eq!(app.next_wake(), None);
}

#[tokio::test(start_paused = true)]
async fn enter_and_escape_end_a_debounce_at_once() {
    let mut app = timed_app("filter_debounce = 500", "");
    type_keys(&mut app, "=be");
    press(&mut app, KeyCode::Enter);
    assert_eq!(shown(&app), ["bee"]);
    assert_eq!(app.next_wake(), None);

    press(&mut app, KeyCode::Char('='));
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Esc);
    assert_eq!((app.lists.shown().filter_text(), app.typed()), ("", None));
    assert_eq!(shown(&app).len(), 3);
    assert_eq!(app.next_wake(), None);
    pass(&mut app, 1000).await;
    assert_eq!(shown(&app).len(), 3);
}

#[tokio::test(start_paused = true)]
async fn leaving_a_view_drops_the_filter_waiting_to_apply() {
    let (_temp, mut app) = app_with(
        "default_view = \"branches\"\nfilter_debounce = 500\n",
        &["branches", "other"],
    );
    type_keys(&mut app, "=zz");
    app.open_view("other");
    // The wait is the prompt's, so it goes with it.
    assert_eq!((app.typed(), app.lists.shown().filter_text()), (None, ""));
    app.go_back();
    assert_eq!((app.typed(), app.lists.shown().filter_text()), (None, ""));
}

#[tokio::test]
async fn a_startup_filter_applies_at_once_in_every_mode() {
    for global in ["filter_on = \"enter\"", "filter_debounce = 60000"] {
        let config = Config::with_views(&format!("{global}\n"), &[("v", "default_action = \"go\"\n[list]\ncommand = \"echo ant; echo bee\"\n[actions.go]\nrun = \"true\"\nmode = \"handoff\"\n")])
        .unwrap();
        let mut app = App::new(config, None, Some("be".into()));
        app.lists.shown_mut().load();
        wait_for_lists(&mut app).await;
        assert_eq!(shown(&app), ["bee"]);
        assert_eq!(app.lists.shown().filter_text(), "be");

        // Which is what the single match's action goes by.
        let handoff = tempfile::NamedTempFile::new().unwrap();
        app.handoff_file = Some(handoff.path().into());
        assert!(app.jump_to_only_match());
    }
}

#[test]
fn clearing_the_filter_keeps_the_current_item() {
    let mut app = searchable_app(&["one", "two", "three"]);
    press(&mut app, KeyCode::Char('='));
    type_keys(&mut app, "three");
    press(&mut app, KeyCode::Enter);
    assert_eq!(shown(&app), ["three"]);
    assert_eq!(
        app.lists.shown().view().items[app.lists.shown().list_selected()].id,
        "three"
    );

    press(&mut app, KeyCode::Esc);
    assert_eq!(app.lists.shown().filter_text(), "");
    assert_eq!(shown(&app), ["one", "two", "three"]);
    assert_eq!(
        app.lists.shown().view().items[app.lists.shown().list_selected()].id,
        "three",
        "the cursor stays on the item chosen through the filter"
    );
}

#[test]
fn clearing_without_a_filter_leaves_the_cursor_where_it_is() {
    let mut app = searchable_app(&["one", "two", "three"]);
    press(&mut app, KeyCode::Char('j'));
    assert_eq!(
        app.lists.shown().view().items[app.lists.shown().list_selected()].id,
        "two"
    );

    press(&mut app, KeyCode::Esc);
    assert_eq!(
        app.lists.shown().view().items[app.lists.shown().list_selected()].id,
        "two"
    );

    app.lists.shown_mut().clear_filter();
    assert_eq!(
        app.lists.shown().view().items[app.lists.shown().list_selected()].id,
        "two"
    );
}

#[test]
fn escape_and_ctrl_c_clear_filter_and_search() {
    let mut app = searchable_app(&["one", "two", "three"]);
    let set_both = |app: &mut App| {
        press(app, KeyCode::Char('='));
        type_keys(app, "t");
        press(app, KeyCode::Enter);
        press(app, KeyCode::Char('/'));
        type_keys(app, "o");
        press(app, KeyCode::Enter);
        assert_eq!(
            (
                app.lists.shown().filter_text(),
                app.lists.shown().search_text()
            ),
            ("t", "o")
        );
    };

    set_both(&mut app);
    press(&mut app, KeyCode::Esc);
    assert_eq!(
        (
            app.lists.shown().filter_text(),
            app.lists.shown().search_text()
        ),
        ("", "")
    );

    set_both(&mut app);
    ctrl(&mut app, 'c');
    assert_eq!(
        (
            app.lists.shown().filter_text(),
            app.lists.shown().search_text()
        ),
        ("", "")
    );
}

#[test]
fn clear_filter_and_clear_search_actions_only_clear_their_own_state() {
    let mut app = searchable_app(&["one", "two", "three"]);
    app.lists
        .shown_mut()
        .keymap_mut()
        .insert(Key::from(KeyCode::Char('x')), Action::ClearFilter);
    app.lists
        .shown_mut()
        .keymap_mut()
        .insert(Key::from(KeyCode::Char('y')), Action::ClearSearch);
    let set_both = |app: &mut App| {
        press(app, KeyCode::Char('='));
        type_keys(app, "t");
        press(app, KeyCode::Enter);
        press(app, KeyCode::Char('/'));
        type_keys(app, "o");
        press(app, KeyCode::Enter);
    };

    set_both(&mut app);
    press(&mut app, KeyCode::Char('x'));
    assert_eq!(
        (
            app.lists.shown().filter_text(),
            app.lists.shown().search_text()
        ),
        ("", "o")
    );

    set_both(&mut app);
    press(&mut app, KeyCode::Char('y'));
    assert_eq!(
        (
            app.lists.shown().filter_text(),
            app.lists.shown().search_text()
        ),
        ("t", "")
    );
}

#[test]
fn typing_a_filter_keeps_the_cursor_while_the_current_item_matches() {
    let mut app = searchable_app(&["alpha", "beta", "omega"]);
    press_all(&mut app, &[KeyCode::Char('j'), KeyCode::Char('j')]);
    assert_eq!(
        app.lists.shown().view().items[app.lists.shown().list_selected()].id,
        "omega"
    );

    press(&mut app, KeyCode::Char('='));
    type_keys(&mut app, "a");

    assert_eq!(app.lists.shown().filter_text(), "a", "all three match");
    assert_eq!(
        app.lists.shown().view().items[app.lists.shown().list_selected()].id,
        "omega",
        "the cursor stays on the matching current item"
    );

    press(&mut app, KeyCode::Backspace);
    type_keys(&mut app, "ph");
    assert_eq!(app.lists.shown().filter_text(), "ph");
    assert_eq!(
        app.lists.shown().view().items[app.lists.shown().list_selected()].id,
        "alpha",
        "only alpha matches, so the cursor moves to it"
    );
}

#[test]
fn opening_the_filter_prompt_keeps_the_cursor_in_place() {
    let mut app = searchable_app(&["one", "two", "three"]);
    press(&mut app, KeyCode::Char('j'));
    assert_eq!(
        app.lists.shown().view().items[app.lists.shown().list_selected()].id,
        "two"
    );

    press(&mut app, KeyCode::Char('='));

    assert!(app.filtering());
    assert_eq!(
        app.lists.shown().view().items[app.lists.shown().list_selected()].id,
        "two"
    );
}

#[test]
fn reopening_the_filter_prompt_types_at_the_end_of_the_filter() {
    let mut app = searchable_app(&["abc"]);
    type_keys(&mut app, "=ab");
    press_all(&mut app, &[KeyCode::Left, KeyCode::Left, KeyCode::Enter]);

    type_keys(&mut app, "=c");

    assert_eq!(app.typed(), Some("abc"));
}

/// An app whose list command can never be started, for the NUL in it, with `a`
/// as its filter.
fn unstartable_app() -> App {
    let config = Config::with_views(&format!("{}\n", include_str!("../../../config/defaults.toml")), &[("v", "filter_on = \"enter\"\n[vars]\nq = \"a\"\n[list]\ncommand = \"\\u0000\"\nfilter_var = \"q\"\n")])
    .unwrap();
    App::new(config, None, None)
}

#[tokio::test]
async fn a_list_that_cant_start_as_the_prompt_closes_opens_the_log() {
    for keys in [vec![KeyCode::Char('b'), KeyCode::Enter], vec![KeyCode::Esc]] {
        let mut app = unstartable_app();
        press(&mut app, KeyCode::Char('='));
        assert!(app.error_log().is_none());

        press_all(&mut app, &keys);
        app.drain_status();

        assert!(app.error_log().is_some(), "{keys:?}");
    }
}

#[test]
fn a_total_shows_only_once_a_filter_has_text_to_match() {
    let mut app = searchable_app(&["one", "two"]);
    let listed = counts_of(&app);
    assert_eq!(listed, "2");

    press(&mut app, KeyCode::Char('='));
    assert_eq!(counts_of(&app), listed, "nothing typed yet");
    type_keys(&mut app, "tw");
    assert_eq!(counts_of(&app), "1 · 2 total");
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('/'));
    type_keys(&mut app, "tw");
    assert_eq!(counts_of(&app), listed, "a search leaves every row");
}

#[test]
fn filter_preserves_text_on_second_key() {
    let mut app = app_with_repos(&[
        ("alpha", "/code/alpha"),
        ("beta", "/code/beta"),
        ("gamma", "/code/gamma"),
    ]);
    app.set_filter("alpha");
    app.lists.shown_mut().recompute_cache();

    let key = KeyEvent::new(KeyCode::Char('='), crossterm::event::KeyModifiers::NONE);
    app.handle_key(key);

    assert!(app.filtering(), "should enter filtering mode");
    assert_eq!(
        app.lists.shown().filter_text(),
        "alpha",
        "filter text should be preserved"
    );
}

#[test]
fn the_filter_prompt_moves_through_the_list_and_enter_runs_nothing() {
    let filter = r#""=" = "filter""#;
    let (mut app, temp) = details_app_with("true", "true", None, filter);
    for name in ["ant", "bee", "cat"] {
        app.lists
            .shown_mut()
            .view_mut()
            .upsert_item(Item::new(name));
    }
    app.lists.shown_mut().recompute_cache();

    press(&mut app, KeyCode::Char('='));
    press(&mut app, KeyCode::Down);
    ctrl(&mut app, 'n');
    assert_eq!(current(&app), "cat");
    ctrl(&mut app, 'k');
    assert_eq!(current(&app), "bee");
    ctrl(&mut app, 'j');
    ctrl(&mut app, 'p');
    press(&mut app, KeyCode::Up);
    assert_eq!(current(&app), "ant");
    press(&mut app, KeyCode::Down);
    assert_eq!(
        (app.typed(), app.lists.shown().filter_text()),
        (Some(""), "")
    );

    press(&mut app, KeyCode::Enter);
    assert_eq!((current(&app), app.typed()), ("bee", None));
    assert!(app.running);
    assert!(!temp.path().join("handoff").exists(), "nothing ran");
}

#[test]
fn a_row_moved_to_is_kept_while_it_matches_and_when_the_filter_is_cleared() {
    let mut app = searchable_app(&["ant", "bat", "bee"]);
    press(&mut app, KeyCode::Char('='));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    type_keys(&mut app, "b");
    assert_eq!(current(&app), "bee", "it still matches");
    type_keys(&mut app, "a");
    assert_eq!(current(&app), "bat", "it no longer does, so the top row");

    press(&mut app, KeyCode::Backspace);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Esc);
    assert_eq!(
        (current(&app), app.lists.shown().filter_text()),
        ("bee", "")
    );
}

#[test]
fn moving_with_no_rows_shown_keeps_the_cursors_item() {
    // At the prompt, and in the list once `Enter` has left it.
    for at_prompt in [true, false] {
        let mut app = searchable_app(&["ant", "bee"]);
        press(&mut app, KeyCode::Char('j'));
        type_keys(&mut app, "=zz");
        if at_prompt {
            press(&mut app, KeyCode::Down);
            press(&mut app, KeyCode::Up);
        } else {
            press(&mut app, KeyCode::Enter);
            type_keys(&mut app, "jk=");
        }
        assert!(app.lists.shown().current_item().is_none());
        press(&mut app, KeyCode::Backspace);
        press(&mut app, KeyCode::Backspace);
        assert_eq!(current(&app), "bee", "at the prompt: {at_prompt}");
    }
}

#[tokio::test]
async fn moving_before_any_row_has_come_leaves_the_cursor_following_the_top() {
    for at_prompt in [true, false] {
        let list = r#"
            while [ ! -e "$dir/first" ]; do sleep 0.01; done; echo xab
            while [ ! -e "$dir/second" ]; do sleep 0.01; done; echo ab"#;
        let (mut app, temp) = list_app_with(list, "", "");
        app.lists.shown_mut().load();
        type_keys(&mut app, "=ab");
        if at_prompt {
            press(&mut app, KeyCode::Down);
        } else {
            press(&mut app, KeyCode::Enter);
            press(&mut app, KeyCode::Char('j'));
        }
        flag(&temp, "first");
        loaded(&mut app, 1).await;
        assert_eq!(current(&app), "xab");
        flag(&temp, "second");
        listed(&mut app).await;
        assert_eq!(current(&app), "ab", "at the prompt: {at_prompt}");
    }
}

#[tokio::test(start_paused = true)]
async fn moving_neither_restarts_nor_drops_a_debounce() {
    let mut app = timed_app("filter_debounce = 500", "");
    type_keys(&mut app, "=t");
    pass(&mut app, 400).await;
    press(&mut app, KeyCode::Down);
    assert!(app.filter_unapplied());
    assert_eq!(current(&app), "bee");
    pass(&mut app, 100).await;
    assert_eq!(shown(&app), ["ant", "cat"]);
    assert_eq!(current(&app), "ant", "bee doesn't match, so the top row");

    // A row moved to during the wait stays, where it matches what is applied.
    press(&mut app, KeyCode::Backspace);
    press(&mut app, KeyCode::Down);
    pass(&mut app, 500).await;
    assert_eq!((shown(&app).len(), current(&app)), (3, "cat"));
}

#[test]
fn on_enter_the_keys_move_among_the_rows_shown() {
    let mut app = timed_app("filter_on = \"enter\"", "");
    type_keys(&mut app, "=t");
    press(&mut app, KeyCode::Down);
    assert_eq!((current(&app), shown(&app).len()), ("bee", 3));
    ctrl(&mut app, 'm');
    assert_eq!((app.typed(), app.lists.shown().filter_text()), (None, "t"));
    assert_eq!(current(&app), "ant");

    press(&mut app, KeyCode::Char('='));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    assert_eq!(current(&app), "cat");
}

#[tokio::test]
async fn a_row_moved_to_at_the_prompt_is_kept_as_better_matches_stream_in() {
    for moved in [false, true] {
        let list = r#"echo xab; echo xxab; while [ ! -e "$dir/go" ]; do sleep 0.01; done; echo ab"#;
        let (mut app, temp) = list_app_with(list, "", "");
        app.lists.shown_mut().load();
        loaded(&mut app, 2).await;
        type_keys(&mut app, "=ab");
        if moved {
            // Even a step that the top stops holds the cursor.
            press(&mut app, KeyCode::Up);
        }
        flag(&temp, "go");
        listed(&mut app).await;
        assert_eq!(shown(&app), ["ab", "xab", "xxab"]);
        assert_eq!(current(&app), if moved { "xab" } else { "ab" });
    }
}

/// Prints two matches of `ab`, then the best one once `go` is there.
const BEST_LAST: &str =
    r#"echo xab; echo xxab; while [ ! -e "$dir/go" ]; do sleep 0.01; done; echo ab"#;

#[tokio::test]
async fn a_list_filtered_from_the_start_shows_no_rows_until_it_has_ended() {
    let (mut app, temp) = list_app_with(BEST_LAST, "", "");
    app.lists.shown_mut().start_with_filter("ab");
    app.lists.shown_mut().load();
    loaded(&mut app, 2).await;
    assert!(shown(&app).is_empty());
    assert!(app.lists.shown().loading());

    // Another filter still ranks them.
    filter_by(&mut app, "xab");
    assert!(shown(&app).is_empty());

    filter_by(&mut app, "ab");
    flag(&temp, "go");
    listed(&mut app).await;
    assert_eq!(shown(&app), ["ab", "xab", "xxab"]);
}

#[tokio::test]
async fn clearing_the_filter_of_an_unsorted_list_shows_what_has_come() {
    let (mut app, _temp) = list_app_with(BEST_LAST, "", "");
    app.lists.shown_mut().start_with_filter("ab");
    app.lists.shown_mut().load();
    loaded(&mut app, 2).await;

    app.lists.shown_mut().clear_filter();
    assert_eq!(shown(&app), ["xab", "xxab"]);
}

#[tokio::test]
async fn a_filter_typed_while_an_unsorted_list_loads_hides_no_rows() {
    let (mut app, _temp) = list_app_with(BEST_LAST, "", "");
    app.lists.shown_mut().load();
    loaded(&mut app, 2).await;

    type_keys(&mut app, "=ab");
    assert_eq!(shown(&app), ["xab", "xxab"]);
}

#[tokio::test]
async fn a_filter_typed_or_cleared_while_a_sorted_view_waits_shows_no_rows() {
    let sort = "default_sort = \"name\"\nsorts.name = { field = \"name\" }";
    let (mut app, _temp) = list_app_with(BEST_LAST, sort, "");
    app.lists.shown_mut().load();
    loaded(&mut app, 2).await;

    type_keys(&mut app, "=ab");
    assert!(shown(&app).is_empty());
    press(&mut app, KeyCode::Enter);
    app.lists.shown_mut().clear_filter();
    assert!(shown(&app).is_empty());
}

#[tokio::test]
async fn a_filter_typed_before_an_unsorted_lists_first_row_waits_for_the_list() {
    let list = r#"while [ ! -e "$dir/go" ]; do sleep 0.01; done; echo xab
while [ -e "$dir/hold" ]; do sleep 0.01; done; echo ab"#;
    let (mut app, temp) = list_app_with(list, "", "");
    app.lists.shown_mut().load();

    type_keys(&mut app, "=ab");
    flag(&temp, "hold");
    flag(&temp, "go");
    loaded(&mut app, 1).await;
    assert!(shown(&app).is_empty());

    unflag(&temp, "hold");
    listed(&mut app).await;
    assert_eq!(shown(&app), ["ab", "xab"]);
}
