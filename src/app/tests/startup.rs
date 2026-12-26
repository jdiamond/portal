use super::*;

#[tokio::test]
async fn only_a_handoff_default_action_runs_from_the_startup_filter() {
    let config = Config::with_views(
        "",
        &[(
            "v",
            r#"
default_action = "change"

[list]
command = """printf 'alpha\\n'"""

[actions]
change = { run = "exit 0" }
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, Some("alpha".into()));
    finish_list(&mut app).await;

    assert!(!app.jump_to_only_match());
    assert!(app.pending_spawn.is_none());
}

#[tokio::test]
async fn single_match_query_jumps_without_running_details() {
    let marker = tempfile::tempdir().unwrap();
    let ran = marker.path().join("ran");
    let (mut app, temp) = details_app(
        "sleep 0.1; printf 'alpha\\nbeta\\n'",
        &format!("touch '{}'", ran.display()),
        Some("beta"),
    );

    app.run().await.unwrap();

    let script = std::fs::read_to_string(temp.path().join("handoff")).unwrap();
    assert!(script.contains("ITEM='beta'"), "got: {script}");
    assert!(!ran.exists());
}

#[tokio::test]
async fn single_match_query_without_handoff_opens_the_tui_with_a_warning() {
    let (mut app, _temp) = details_app("printf 'alpha\\nbeta\\n'", "true", Some("beta"));
    app.handoff_file = None;
    finish_list(&mut app).await;

    assert!(!app.jump_to_only_match());
    assert!(app.running);
    assert!(app.error_log().is_some());
    assert_eq!(app.lists.shown().filter_text(), "beta");
    let (_, message) = app.errors.back().unwrap();
    assert!(
        message.contains(r#"eval "$(portal --init zsh)""#),
        "got: {message}"
    );
}

#[tokio::test]
async fn single_match_query_with_unwritable_handoff_opens_the_tui_with_a_warning() {
    let (mut app, temp) = details_app("printf 'alpha\\nbeta\\n'", "true", Some("beta"));
    let handoff_file = temp.path().join("missing").join("handoff");
    app.handoff_file = Some(handoff_file.clone());
    finish_list(&mut app).await;

    assert!(!app.jump_to_only_match());
    assert!(app.running);
    assert!(app.error_log().is_some());
    assert_eq!(app.lists.shown().filter_text(), "beta");
    let (_, message) = app.errors.back().unwrap();
    assert!(
        message.contains(&handoff_file.display().to_string()),
        "got: {message}"
    );
}

#[tokio::test]
async fn second_match_stops_waiting_for_the_list() {
    let (mut app, _temp) = details_app("printf 'aa\\nab\\n'; sleep 2", "true", Some("a"));
    app.lists.shown_mut().load();

    app.await_direct_jump().await;

    assert!(app.lists.shown().view().listing);
    assert_eq!(app.lists.shown().filtered_indices().len(), 2);
}

/// A one-view app whose actions are handoff `enter`, handoff `other`,
/// confirmed handoff `asked`, and foreground `stay`. `top` is written
/// before the view table, and `view` is written inside `[views.v]`.
fn startup_app(
    list: &str,
    filter: Option<&str>,
    top: &str,
    view: &str,
) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let config = Config::with_views(
        &format!(
            r#"
{top}

[keybindings]
"<Enter>" = "default_action"
"=" = "filter"
"#
        ),
        &[(
            "v",
            &format!(
                r#"
{view}

[list]
command = '''{list}'''

[actions]
enter = {{ run = 'echo enter {{{{id}}}}', mode = "handoff" }}
other = {{ run = 'echo other {{{{id}}}}', mode = "handoff" }}
asked = {{ run = 'echo asked {{{{id}}}}', mode = "handoff", confirm = "really?" }}
stay = {{ run = 'echo stay {{{{id}}}}' }}
"#
            ),
        )],
    )
    .unwrap();
    let handoff = temp.path().join("handoff");
    (
        App::new(config, Some(handoff), filter.map(str::to_string)),
        temp,
    )
}

#[tokio::test]
async fn run_runs_a_per_view_startup_action_that_names_a_view_action() {
    let temp = tempfile::tempdir().unwrap();
    let config = Config::with_views(
        "",
        &[(
            "v",
            r#"
default_action = "enter"
startup_single_match_action = "open"

[list]
command = "printf 'alpha\\nbeta\\n'"

[actions]
enter = { run = 'echo enter {{id}}', mode = "handoff" }
open = { run = 'echo open {{id}}', mode = "handoff" }
"#,
        )],
    )
    .unwrap();
    let handoff = temp.path().join("handoff");
    let mut app = App::new(config, Some(handoff.clone()), Some("beta".into()));

    app.run().await.unwrap();

    assert!(!app.running);
    let script = std::fs::read_to_string(handoff).unwrap();
    assert!(script.contains("ITEM='beta'"), "got: {script}");
    assert!(script.contains("echo open 'beta'"), "got: {script}");
    assert!(!script.contains("echo enter"), "got: {script}");
}

#[tokio::test]
async fn a_confirmed_disabled_or_non_handoff_action_does_not_hold_the_startup_filter() {
    for view in [
        "default_action = \"asked\"",
        "default_action = \"enter\"\nstartup_single_match_action = false",
        "default_action = \"enter\"\nstartup_single_match_action = \"stay\"",
    ] {
        let (mut app, _temp) = startup_app("printf 'alpha\\n'; sleep 2", Some("alpha"), "", view);
        app.lists.shown_mut().load();

        tokio::time::timeout(Duration::from_secs(1), app.await_direct_jump())
            .await
            .expect("await_direct_jump should not wait for the list command");

        assert!(app.lists.shown().view().listing);
    }
}

#[tokio::test]
async fn a_view_can_name_its_own_startup_single_match_action() {
    for view in [
        "default_action = \"enter\"\nstartup_single_match_action = \"other\"",
        "startup_single_match_action = \"other\"",
    ] {
        let (mut app, temp) = startup_app("printf 'alpha\\nbeta\\n'", Some("beta"), "", view);
        finish_list(&mut app).await;

        assert!(app.jump_to_only_match());
        assert!(!app.running);
        let script = std::fs::read_to_string(temp.path().join("handoff")).unwrap();
        assert!(script.contains("ITEM='beta'"), "got: {script}");
        assert!(script.contains("echo other 'beta'"), "got: {script}");
        assert!(!script.contains("echo enter"), "got: {script}");
    }
}

#[tokio::test]
async fn a_view_can_disable_the_startup_shortcut_even_when_the_default_is_on() {
    for top in ["", "startup_single_match_action = true\n"] {
        let (mut app, temp) = startup_app(
            "printf 'alpha\\nbeta\\n'",
            Some("beta"),
            top,
            "default_action = \"enter\"\nstartup_single_match_action = false",
        );
        finish_list(&mut app).await;

        assert!(!app.jump_to_only_match());
        assert!(app.running);
        assert!(!temp.path().join("handoff").exists());
        assert_eq!(app.lists.shown().filter_text(), "beta");
        assert!(!app.filtering());
        assert_eq!(
            app.lists.shown().list_selected(),
            app.lists.shown().view().index_of("beta").unwrap()
        );
    }
}

#[tokio::test]
async fn the_global_default_is_off_for_unset_views_unless_one_opts_in() {
    let (mut app, temp) = startup_app(
        "printf 'alpha\\nbeta\\n'",
        Some("beta"),
        "startup_single_match_action = false\n",
        "default_action = \"enter\"",
    );
    finish_list(&mut app).await;
    assert!(!app.jump_to_only_match());
    assert!(app.running);
    assert!(!temp.path().join("handoff").exists());
    assert_eq!(app.lists.shown().filter_text(), "beta");

    let (mut app, temp) = startup_app(
        "printf 'alpha\\nbeta\\n'",
        Some("beta"),
        "startup_single_match_action = false\n",
        "default_action = \"enter\"\nstartup_single_match_action = \"other\"",
    );
    finish_list(&mut app).await;
    assert!(app.jump_to_only_match());
    let script = std::fs::read_to_string(temp.path().join("handoff")).unwrap();
    assert!(script.contains("echo other 'beta'"), "got: {script}");

    // An explicit `true` keeps the absent-key behavior, running
    // `default_action`.
    let (mut app, temp) = startup_app(
        "printf 'alpha\\nbeta\\n'",
        Some("beta"),
        "startup_single_match_action = true\n",
        "default_action = \"enter\"",
    );
    finish_list(&mut app).await;
    assert!(app.jump_to_only_match());
    let script = std::fs::read_to_string(temp.path().join("handoff")).unwrap();
    assert!(script.contains("echo enter 'beta'"), "got: {script}");
}

#[tokio::test]
async fn the_global_veto_ignores_every_views_startup_action() {
    for view in [
        "default_action = \"enter\"",
        "default_action = \"enter\"\nstartup_single_match_action = \"other\"",
    ] {
        let (mut app, temp) = startup_app(
            "printf 'alpha\\nbeta\\n'",
            Some("beta"),
            "startup_single_match_action = true\ndisable_startup_single_match_action = true\n",
            view,
        );
        finish_list(&mut app).await;

        assert!(!app.jump_to_only_match());
        assert!(app.running);
        assert!(!temp.path().join("handoff").exists());
        assert_eq!(app.lists.shown().filter_text(), "beta");
        assert!(!app.filtering());
        assert_eq!(
            app.lists.shown().list_selected(),
            app.lists.shown().view().index_of("beta").unwrap()
        );
    }
}

#[tokio::test]
async fn the_cli_flag_disables_startup_actions_but_keeps_the_filter() {
    let (app, temp) = startup_app(
        "printf 'alpha\\nbeta\\n'",
        Some("beta"),
        "",
        "default_action = \"enter\"\nstartup_single_match_action = \"other\"",
    );
    let mut app = app.without_startup_actions();
    finish_list(&mut app).await;

    assert!(!app.jump_to_only_match());
    assert!(app.running);
    assert!(!temp.path().join("handoff").exists());
    assert_eq!(app.lists.shown().filter_text(), "beta");
    assert!(!app.filtering());
    assert_eq!(
        app.lists.shown().list_selected(),
        app.lists.shown().view().index_of("beta").unwrap()
    );
}

#[tokio::test]
async fn a_confirmed_startup_action_does_not_run_or_open_the_question() {
    for view in [
        "default_action = \"asked\"",
        "default_action = \"enter\"\nstartup_single_match_action = \"asked\"",
    ] {
        let (mut app, temp) = startup_app("printf 'alpha\\nbeta\\n'", Some("beta"), "", view);
        finish_list(&mut app).await;

        assert!(!app.jump_to_only_match());
        assert!(app.running);
        assert!(app.confirming().is_none());
        assert!(!temp.path().join("handoff").exists());
        assert_eq!(app.lists.shown().filter_text(), "beta");
        assert!(!app.filtering());
        assert_eq!(
            app.lists.shown().list_selected(),
            app.lists.shown().view().index_of("beta").unwrap()
        );
    }
}

#[tokio::test]
async fn a_non_handoff_startup_action_opens_the_tui() {
    let (mut app, temp) = startup_app(
        "printf 'alpha\\nbeta\\n'",
        Some("beta"),
        "",
        "default_action = \"enter\"\nstartup_single_match_action = \"stay\"",
    );
    finish_list(&mut app).await;

    assert!(!app.jump_to_only_match());
    assert!(app.running);
    assert!(app.pending_spawn.is_none());
    assert!(!temp.path().join("handoff").exists());
    assert_eq!(app.lists.shown().filter_text(), "beta");
    assert!(!app.filtering());
    assert_eq!(
        app.lists.shown().list_selected(),
        app.lists.shown().view().index_of("beta").unwrap()
    );
}

#[tokio::test]
async fn a_failing_list_command_does_not_run_the_startup_action() {
    let (mut app, temp) = startup_app(
        "printf 'beta\\n'; exit 1",
        Some("beta"),
        "",
        "default_action = \"enter\"",
    );
    finish_list(&mut app).await;

    assert!(app.error_log().is_some());
    assert!(!app.jump_to_only_match());
    assert!(app.running);
    assert!(!temp.path().join("handoff").exists());
    assert_eq!(app.lists.shown().filter_text(), "beta");
    assert_eq!(
        app.lists.shown().list_selected(),
        app.lists.shown().view().index_of("beta").unwrap()
    );
}

#[tokio::test]
async fn zero_or_several_startup_matches_open_the_tui_with_the_filter_applied() {
    let (mut app, temp) = startup_app(
        "printf 'beta\\nalpha\\n'",
        Some("a"),
        "",
        "default_action = \"enter\"",
    );
    finish_list(&mut app).await;

    assert!(!app.jump_to_only_match());
    assert!(app.running);
    assert_eq!(app.lists.shown().filtered_indices().len(), 2);
    assert_eq!(app.lists.shown().filter_text(), "a");
    assert!(!app.filtering());
    assert!(!app.searching());
    assert_eq!(
        app.lists.shown().list_selected(),
        app.lists.shown().filtered_indices()[0]
    );
    assert!(!temp.path().join("handoff").exists());

    let (mut app, temp) = startup_app(
        "printf 'alpha\\nbeta\\n'",
        Some("zzz"),
        "",
        "default_action = \"enter\"",
    );
    finish_list(&mut app).await;

    assert!(!app.jump_to_only_match());
    assert!(app.running);
    assert!(app.lists.shown().filtered_indices().is_empty());
    assert_eq!(app.lists.shown().filter_text(), "zzz");
    assert!(!app.filtering());
    assert!(!app.searching());
    assert!(!temp.path().join("handoff").exists());
}

#[tokio::test]
async fn filtering_later_never_runs_an_action() {
    let (mut app, temp) = startup_app(
        "printf 'alpha\\nbeta\\n'",
        None,
        "",
        "default_action = \"enter\"",
    );
    finish_list(&mut app).await;

    app.handle_key(KeyEvent::from(KeyCode::Char('=')));
    assert!(app.filtering());
    for c in "beta".chars() {
        app.handle_key(KeyEvent::from(KeyCode::Char(c)));
    }
    assert_eq!(app.lists.shown().filter_text(), "beta");
    assert_eq!(app.lists.shown().filtered_indices().len(), 1);
    assert!(app.running);
    assert!(!temp.path().join("handoff").exists());

    app.handle_key(KeyEvent::from(KeyCode::Enter));
    assert!(!app.filtering());
    assert!(app.running);
    assert!(!temp.path().join("handoff").exists());
}

#[tokio::test]
async fn a_startup_filter_acts_on_a_lazy_list_with_one_match() {
    for (list, jumps) in [(r#"echo "$q""#, true), (r#"echo "$q"; echo again"#, false)] {
        let temp = tempfile::tempdir().unwrap();
        let config = Config::with_views("", &[("v", &format!("default_action = \"go\"\n[vars]\nq = \"\"\n[list]\nlazy = true\nfilter_var = \"q\"\ncommand = '{list}'\n[actions]\ngo = {{ run = \"true\", mode = \"handoff\" }}\n"))])
        .unwrap();
        let handoff = Some(temp.path().join("handoff"));
        let mut app = App::new(config, handoff, Some("500".into()));
        app.lists.shown_mut().load();
        app.await_direct_jump().await;
        assert_eq!(app.jump_to_only_match(), jumps, "{list}");
    }
}

/// Sorts by scores that are slow to come.
const SLOW_SCORES: &str = r#"default_action = "enter"
default_sort = "used"
sorts.used = { score = "sleep 5" }"#;

#[tokio::test]
async fn a_single_startup_match_is_jumped_to_without_waiting_for_scores() {
    let (mut app, temp) = startup_app("printf 'alpha\\nbeta\\n'", Some("beta"), "", SLOW_SCORES);
    app.lists.shown_mut().load();
    app.await_direct_jump().await;

    assert!(app.jump_to_only_match());
    let script = std::fs::read_to_string(temp.path().join("handoff")).unwrap();
    assert!(script.contains("ITEM='beta'"), "got: {script}");
}

#[tokio::test]
async fn several_startup_matches_of_a_sorted_view_are_still_waited_for() {
    let (mut app, _temp) = startup_app("printf 'alpha\\nalps\\n'", Some("al"), "", SLOW_SCORES);
    app.lists.shown_mut().load();
    app.await_direct_jump().await;
    assert!(!app.jump_to_only_match());
    app.lists.shown_mut().hold_back();

    assert!(shown(&app).is_empty());
    assert!(app.lists.shown().loading());
}
