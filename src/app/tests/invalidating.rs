use super::*;

/// A view of rows with details, and a second one whose actions change
/// something about the rows of the first.
const INVALIDATING: (&str, &[(&str, &str)]) = (
    r#"
[keybindings]
"j" = "navigate_down"
"[" = "back"
"#,
    &[
        (
            "repos",
            r#"
[list]
command = "true"
[details]
command = "true"
[actions]
go = { view = "tags", with = { repo = '{item.id}' } }
[keybindings]
"g" = "go"
"#,
        ),
        (
            "tags",
            r#"
[list]
command = "true"
[vars]
repo = "."
[actions]
rows = { run = "true", mode = "background", invalidates = { view = "repos", item = '{vars.repo}' } }
every = { run = "true", mode = "background", run_on = "matching", invalidates = { view = "repos", item = '{item.id}' } }
several = { run = "true", mode = "background", invalidates = { view = "repos", item = '{[vars.repo, "one"]}' } }
whole = { run = "true", mode = "background", invalidates = { view = "repos" } }
slow = { run = "sleep 0.3", mode = "background", invalidates = { view = "repos" } }
looked = { run = "true", mode = "background" }
nothing = { run = "true", mode = "background", invalidates = { view = "repos", item = '{item.nothing}' } }
ask = { run = "true", mode = "foreground", invalidates = { view = "repos", item = '{vars.repo}' } }
[keybindings]
"r" = "rows"
"e" = "every"
"s" = "several"
"w" = "whole"
"z" = "slow"
"l" = "looked"
"n" = "nothing"
"a" = "ask"
"#,
        ),
    ],
);

/// An app in the second view, opened for the second repository, with two
/// rows of its own.
fn invalidating_app() -> App {
    let mut app = App::new(
        Config::with_views(INVALIDATING.0, INVALIDATING.1).unwrap(),
        None,
        None,
    );
    for id in ["one", "two", "three"] {
        app.lists.shown_mut().view_mut().upsert_item(Item::new(id));
    }
    app.lists.shown_mut().view_mut().status_tx = Some(updates::channel(&app.wake_signal).0);
    app.lists.shown_mut().recompute_cache();
    press_all(&mut app, &[KeyCode::Char('j'), KeyCode::Char('g')]);
    assert_eq!(app.lists.shown().view().config.name, "tags");
    for id in ["x", "y"] {
        app.lists.shown_mut().view_mut().upsert_item(Item::new(id));
    }
    // Stands in for a listing that has ended.
    app.lists.shown_mut().view_mut().whole = true;
    app.lists.shown_mut().recompute_cache();
    app
}

fn repos_of(app: &App) -> &View {
    app.lists
        .others()
        .iter()
        .map(List::view)
        .find(|view| view.config.name == "repos")
        .expect("the first view")
}

#[tokio::test]
async fn an_action_makes_the_rows_it_names_stale_in_the_view_it_names() {
    let mut app = invalidating_app();
    assert!(repos_of(&app).stale.is_empty());

    press(&mut app, KeyCode::Char('r'));
    finished(&mut app).await;

    let stale = &repos_of(&app).stale;
    assert_eq!(stale.len(), 1);
    assert!(stale.contains("two"), "the repository the view is about");
}

#[tokio::test]
async fn it_does_not_matter_how_the_view_was_reached() {
    // `tags` here was never gone to from a row: it is on screen because it
    // was put there, with the repository it is about, and `repos` is only
    // another view of the same file that happens to be open.
    let mut app = invalidating_app();
    app.lists.forget_back();
    app.lists.shown_mut().view_mut().args = vec![("repo".into(), "one".into())];

    press(&mut app, KeyCode::Char('r'));
    finished(&mut app).await;

    assert_eq!(repos_of(&app).stale.len(), 1);
    assert!(repos_of(&app).stale.contains("one"));
}

#[tokio::test]
async fn an_action_on_many_items_names_the_rows_of_all_of_them() {
    let mut app = invalidating_app();

    press(&mut app, KeyCode::Char('e'));
    finished(&mut app).await;

    // Their IDs are not rows of the first view, so there is nothing to mark.
    assert!(repos_of(&app).stale.is_empty());

    let mut app = invalidating_app();
    for id in ["x", "y"] {
        app.lists
            .others_mut()
            .iter_mut()
            .find(|list| list.view().config.name == "repos")
            .unwrap()
            .view_mut()
            .upsert_item(Item::new(id));
    }
    press(&mut app, KeyCode::Char('e'));
    finished(&mut app).await;
    assert_eq!(repos_of(&app).stale.len(), 2);
}

#[tokio::test]
async fn an_expression_can_name_several_rows() {
    let mut app = invalidating_app();

    press(&mut app, KeyCode::Char('s'));
    finished(&mut app).await;

    let mut stale: Vec<_> = repos_of(&app).stale.iter().cloned().collect();
    stale.sort();
    assert_eq!(stale, ["one", "two"]);
}

#[tokio::test]
async fn without_rows_the_whole_view_runs_again_when_it_is_next_shown() {
    let mut app = invalidating_app();
    press(&mut app, KeyCode::Char('w'));
    finished(&mut app).await;
    assert!(repos_of(&app).reload_on_return);
    assert!(repos_of(&app).stale.is_empty(), "not only some rows");
    assert!(!repos_of(&app).listing, "not while it's out of sight");

    press(&mut app, KeyCode::Char('['));

    assert_eq!(app.lists.shown().view().config.name, "repos");
    assert!(
        app.lists.shown().view().listing,
        "its list command runs again"
    );
    assert!(!app.lists.shown().view().reload_on_return, "once");
}

#[tokio::test]
async fn the_view_on_screen_runs_again_at_once() {
    let mut app = invalidating_app();
    press_all(&mut app, &[KeyCode::Char('z'), KeyCode::Char('[')]);
    assert_eq!(app.lists.shown().view().config.name, "repos");
    assert!(!app.lists.shown().view().listing);

    drain_until(&mut app, |app| app.lists.shown().view().listing).await;

    assert_eq!(app.lists.shown().view().config.name, "repos");
}

#[tokio::test]
async fn an_action_that_says_nothing_or_names_nothing_leaves_every_view_alone() {
    for key in ['l', 'n'] {
        let mut app = invalidating_app();

        press(&mut app, KeyCode::Char(key));
        finished(&mut app).await;

        assert!(repos_of(&app).stale.is_empty(), "{key}");
        assert!(!repos_of(&app).reload_on_return, "{key}");
    }
}

#[tokio::test]
async fn a_foreground_action_carries_what_it_changes_to_where_it_ends() {
    let mut app = invalidating_app();

    press(&mut app, KeyCode::Char('a'));

    let spawn = app.pending_spawn.as_ref().expect("it is to run");
    assert_eq!(
        spawn.rows[0].1,
        Some(Invalidation {
            view: "repos".into(),
            items: Some(vec!["two".into()]),
        })
    );
}

/// An app on a directory of files, listed by a command that logs each run.
fn files_app(temp: &tempfile::TempDir, action: &str) -> App {
    let dir = temp.path().join("files");
    std::fs::create_dir(&dir).unwrap();
    for name in ["a", "b", "c"] {
        std::fs::write(dir.join(name), "").unwrap();
    }
    let (dir, log) = (
        dir.display(),
        temp.path().join("runs").display().to_string(),
    );
    let config = Config::with_views(
        "",
        &[(
            "files",
            &format!(
                r#"
[list]
command = "echo run >> '{log}'; ls '{dir}'"
[actions]
drop = {{ run = "{action}", mode = "background", refresh = "list", run_on = "matching" }}
[keybindings]
"x" = "drop"
"#
            ),
        )],
    )
    .unwrap();
    App::new(config, None, None)
}

fn runs(temp: &tempfile::TempDir) -> usize {
    std::fs::read_to_string(temp.path().join("runs"))
        .map(|log| log.lines().count())
        .unwrap_or(0)
}

#[tokio::test]
async fn a_background_action_that_refreshes_lists_the_view_again_once_all_are_done() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("files").display().to_string();
    let mut app = files_app(&temp, &format!("rm '{dir}/{{{{id}}}}'"));
    app.lists.shown_mut().load();
    wait_for_lists(&mut app).await;
    assert_eq!(app.lists.shown().view().items.len(), 3);
    assert_eq!(runs(&temp), 1);

    press(&mut app, KeyCode::Char('x'));
    drain_until(&mut app, |app| {
        app.lists.shown().view().items.is_empty() && !app.lists.shown().view().listing
    })
    .await;

    assert_eq!(runs(&temp), 2, "once, not once for each of the three");
    assert!(app.errors.is_empty(), "{:?}", app.errors);
}

#[tokio::test]
async fn a_failed_action_still_lists_again_and_says_what_went_wrong() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = files_app(&temp, "echo no >&2; exit 1");
    app.lists.shown_mut().load();
    wait_for_lists(&mut app).await;

    press(&mut app, KeyCode::Char('x'));
    drain_until(&mut app, |app| runs(&temp) == 2 && app.errors.len() == 3).await;

    assert_eq!(
        app.lists.shown().view().items.len(),
        3,
        "nothing was removed"
    );
    assert!(app.errors.iter().all(|(_, message)| message == "no"));
}

#[tokio::test]
async fn an_action_that_ends_off_screen_lists_its_view_again_once_it_is_shown() {
    let temp = tempfile::tempdir().unwrap();
    let runs_log = temp.path().join("runs").display().to_string();
    let config = Config::with_views(
        r#"
[keybindings]
"[" = "back"
"#,
        &[
            (
                "files",
                &format!(
                    r#"
[list]
command = "echo run >> '{runs_log}'; echo one"
[actions]
touch = {{ run = "true", mode = "background", refresh = "list" }}
away = {{ view = "other" }}
[keybindings]
"x" = "touch"
"g" = "away"
"#
                ),
            ),
            ("other", "[list]\ncommand = \"true\""),
        ],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    // Two actions, each of which asks for the list again.
    press_all(&mut app, &[KeyCode::Char('x'), KeyCode::Char('x')]);
    press(&mut app, KeyCode::Char('g'));

    drain_until(&mut app, |app| app.unfinished_actions() == 0).await;
    wait_for_lists(&mut app).await;

    let files = app.lists.others()[0].view();
    assert!(!files.listing, "not while it's out of sight");
    assert_eq!(runs(&temp), 1);

    press(&mut app, KeyCode::Char('['));
    assert!(app.lists.shown().view().listing);
    assert_eq!(
        app.lists.shown().view().items.len(),
        1,
        "the old rows show meanwhile"
    );
    wait_for_lists(&mut app).await;

    assert_eq!(runs(&temp), 2, "once, however many actions ended");
}

#[tokio::test]
async fn rows_made_stale_stay_so_when_the_same_news_lists_the_view_again() {
    let mut app = App::new(
        Config::with_views(INVALIDATING.0, INVALIDATING.1).unwrap(),
        None,
        None,
    );
    app.lists
        .shown_mut()
        .view_mut()
        .upsert_item(Item::new("one"));
    app.lists
        .shown()
        .view()
        .action_tx
        .send(StatusUpdate::ActionFinished {
            id: "one".into(),
            name: "one".into(),
            error: None,
            refresh_details: false,
            reload: true,
            invalidates: Some(Box::new(Invalidation {
                view: "repos".into(),
                items: Some(vec!["one".into()]),
            })),
        })
        .unwrap();

    app.drain_status();

    assert!(app.lists.shown().view().listing);
    // Listing again forgets what was stale, so this came after it.
    assert!(app.lists.shown().view().stale.contains("one"));
}

#[tokio::test]
async fn invalidating_a_view_reaches_those_that_extend_it() {
    let base = "[list]\ncommand = \"true\"\n[details]\ncommand = \"true\"\n";
    let views = [
        ("repos", base),
        ("work", "extends = \"repos\"\n"),
        ("deeper", "extends = \"work\"\n"),
        ("home", "extends = \"repos\"\n"),
    ];
    for (invalidated, reached) in [
        ("repos", &["deeper", "home", "repos", "work"][..]),
        ("work", &["deeper", "work"]),
        ("deeper", &["deeper"]),
    ] {
        let mut app = App::new(Config::with_views("", &views).unwrap(), None, None);
        for view in ["repos", "work", "deeper", "home"] {
            go_to(&mut app, view, &[]);
            app.lists
                .shown_mut()
                .view_mut()
                .upsert_item(Item::new("one"));
            app.lists.shown_mut().view_mut().stale.clear();
        }

        app.invalidate(Invalidation {
            view: invalidated.into(),
            items: Some(vec!["one".into()]),
        });

        let shown = std::iter::once(app.lists.shown());
        let mut stale: Vec<_> = shown
            .chain(app.lists.others())
            .map(List::view)
            .filter(|view| view.stale.contains("one"))
            .map(|view| view.config.name.as_str())
            .collect();
        stale.sort();
        assert_eq!(stale, reached, "{invalidated}");
    }
}
