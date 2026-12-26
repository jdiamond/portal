use super::*;
use crate::open_lists::MAX_HISTORY;

#[tokio::test]
async fn back_and_forward_restore_each_view_as_it_was_left() {
    let (_temp, mut app) = app_with(BOUND, &["branches", "other"]);
    for id in ["one", "two", "three"] {
        app.lists.shown_mut().view_mut().upsert_item(Item::new(id));
    }
    // Stands in for a load, so that returning doesn't start one.
    app.lists.shown_mut().view_mut().status_tx = Some(updates::channel(&app.wake_signal).0);
    app.lists.shown_mut().recompute_cache();
    press(&mut app, KeyCode::Char('j'));
    assert_eq!(
        app.lists.shown().view().items[app.lists.shown().list_selected()].id,
        "two"
    );
    press_all(
        &mut app,
        &[
            KeyCode::Char('='),
            KeyCode::Char('t'),
            KeyCode::Enter,
            KeyCode::Char('j'),
        ],
    );
    assert_eq!(
        app.lists.shown().view().items[app.lists.shown().list_selected()].id,
        "three"
    );

    press_all(&mut app, &[KeyCode::Char('['), KeyCode::Char(']')]);
    assert_eq!(
        app.lists.shown().view().config.name,
        "branches",
        "there is nowhere to go yet"
    );
    app.open_view("other");
    assert_eq!(
        (
            app.lists.shown().view().config.name.as_str(),
            app.lists.shown().filter_text()
        ),
        ("other", "")
    );

    press(&mut app, KeyCode::Char('['));
    assert_eq!(
        (
            app.lists.shown().view().config.name.as_str(),
            app.lists.shown().filter_text()
        ),
        ("branches", "t")
    );
    assert_eq!(
        app.lists.shown().view().items[app.lists.shown().list_selected()].id,
        "three"
    );
    press(&mut app, KeyCode::Char(']'));
    assert_eq!(app.lists.shown().view().config.name, "other");
}

/// A file whose first view lists repositories and can go to views about one.
const REPOS: (&str, &[(&str, &str)]) = (
    r#"
[keybindings]
"j" = "navigate_down"
"[" = "back"
"]" = "forward"
"a" = "action_menu"
"#,
    &[
        (
            "repos",
            r#"
[list]
command = "true"
[actions]
branches = { view = "branches", with = { repo = '{item.path}' }, help = "Its branches" }
bare = { view = "tags" }
[keybindings]
"b" = "branches"
"t" = "bare"
"#,
        ),
        (
            "branches",
            r#"
[list]
command = "true"
[vars]
repo = "."
untouched = "x"
[actions]
commits = { view = "commits" }
other = { view = "elsewhere" }
up = { view = "branches", with = { repo = '{vars.repo + "/.."}' } }
pin = { view = "commits", with = { repo = "/pinned" } }
[keybindings]
"c" = "commits"
"o" = "other"
"u" = "up"
"p" = "pin"
"#,
        ),
        (
            "commits",
            r#"
[list]
command = "true"
[vars]
repo = "."
"#,
        ),
        (
            "elsewhere",
            r#"
[list]
command = "true"
"#,
        ),
        (
            "tags",
            r#"
[list]
command = "true"
"#,
        ),
    ],
);

/// An app on `REPOS`, listing these repositories by path.
fn app_on_repos(paths: &[&str]) -> App {
    let mut app = App::new(Config::with_views(REPOS.0, REPOS.1).unwrap(), None, None);
    for path in paths {
        let mut item = Item::new(*path);
        item.set_value("path", serde_json::Value::String((*path).into()));
        app.lists.shown_mut().view_mut().upsert_item(item);
    }
    app.lists.shown_mut().recompute_cache();
    app
}

fn args(app: &App) -> Vec<(&str, &str)> {
    app.lists
        .shown()
        .view()
        .args
        .iter()
        .map(|(var, value)| (var.as_str(), value.as_str()))
        .collect()
}

#[tokio::test]
async fn going_to_a_view_hands_it_values_from_the_current_item() {
    let mut app = app_on_repos(&["/code/one", "/code/two"]);
    press_all(&mut app, &[KeyCode::Char('j'), KeyCode::Char('b')]);

    assert_eq!(app.lists.shown().view().config.name, "branches");
    assert_eq!(args(&app), [("repo", "/code/two")]);
    let env = |name: &str| {
        app.lists
            .shown()
            .view()
            .env()
            .into_iter()
            .find(|(var, _)| var == name)
            .map(|(_, value)| value)
    };
    let repo = env("repo");
    assert_eq!(
        repo.as_deref(),
        Some("/code/two"),
        "stands in for the default"
    );
    assert_eq!(
        env("untouched").as_deref(),
        Some("x"),
        "the rest keep theirs"
    );
    assert!(
        app.lists
            .shown()
            .keymap()
            .contains_key(&Key::from(KeyCode::Char('c')))
    );
}

#[tokio::test]
async fn the_title_bar_says_what_a_view_was_opened_with() {
    let mut app = app_on_repos(&["/code/one"]);
    assert_eq!(ui::bar::view_title(&app, 1), "repos · 1");

    press(&mut app, KeyCode::Char('b'));

    assert_eq!(ui::bar::view_title(&app, 0), "branches: /code/one · 0+");
}

#[tokio::test]
async fn a_long_title_gives_up_the_start_of_what_the_view_was_opened_with() {
    let mut app = app_on_repos(&["/home/someone/code/portal/src/ui"]);
    press(&mut app, KeyCode::Char('b'));
    app.lists.shown_mut().view_mut().whole = true;
    let width = |text: &str| ratatui::text::Line::from(text).width();

    let room = |cells| ui::bar::view_title_within(&app, 7, cells);
    assert_eq!(
        room(80),
        "branches: /home/someone/code/portal/src/ui · 0",
        "when it fits it is whole"
    );
    let short = room(30);
    assert_eq!(
        short, "branches: …e/portal/src/ui · 0",
        "cut to fit, whole cells"
    );
    assert!(width(&short) <= 30, "{short}");
    assert!(short.ends_with("/src/ui · 0"), "the count stays: {short}");
    // With no room to say anything of it, the label goes next, and then
    // the counts stand alone.
    assert_eq!(room(8), "bra… · 0");
    assert_eq!(room(4), "0");
}

#[tokio::test]
async fn a_goto_with_nothing_to_hand_over_needs_no_item() {
    let mut app = app_on_repos(&[]);
    press(&mut app, KeyCode::Char('t'));

    assert_eq!(app.lists.shown().view().config.name, "tags");
    assert!(app.lists.shown().view().args.is_empty());
}

#[tokio::test]
async fn a_goto_without_the_field_it_names_stays_put_and_says_so() {
    let mut app = app_on_repos(&[]);
    let mut item = Item::new("no path");
    item.set_value("name", serde_json::Value::String("no path".into()));
    app.lists.shown_mut().view_mut().upsert_item(item);
    app.lists.shown_mut().recompute_cache();

    press(&mut app, KeyCode::Char('b'));

    assert_eq!(app.lists.shown().view().config.name, "repos");
    assert!(app.error_log().is_some());
    let (name, message) = app.errors.back().unwrap();
    assert_eq!(name, "branches");
    assert!(message.starts_with("with.repo: gave no value"), "{message}");
}

#[tokio::test]
async fn a_boolean_handed_over_is_one_to_the_next_expression_too() {
    let view = "[vars]\non = false\n[list]\ncommand = \"true\"\n[actions]\n\
                flip = { view = \"v\", with = { on = '{!vars.on}' } }\n\
                bad = { view = \"v\", with = { on = \"yes\" } }\n";
    let config = Config::with_views("", &[("v", view)]).unwrap();
    let mut app = App::new(config, None, None);
    for on in ["true", "false", "true"] {
        run_named(&mut app, "flip");
        assert_eq!(args(&app), [("on", on)]);
        assert!(app.errors.is_empty(), "{:?}", app.errors);
    }

    run_named(&mut app, "bad");
    assert_eq!(args(&app), [("on", "true")], "it stays put");
    let (_, message) = app.errors.back().unwrap();
    assert!(
        message.starts_with("with.on: `yes` isn't `true` or `false`"),
        "{message}"
    );
}

#[tokio::test]
async fn a_goto_that_reads_the_item_needs_one() {
    let mut app = app_on_repos(&[]);

    press(&mut app, KeyCode::Char('b'));

    assert_eq!(app.lists.shown().view().config.name, "repos");
    assert!(
        app.errors.is_empty(),
        "there is no current item, so nothing is said"
    );
}

#[tokio::test]
async fn a_goto_can_work_out_a_value_from_the_vars_of_the_view_it_leaves() {
    let mut app = app_on_repos(&["/code/one"]);

    // Going up needs no item: it reads what `branches` was opened with.
    press(&mut app, KeyCode::Char('b'));
    press(&mut app, KeyCode::Char('u'));
    assert_eq!(app.lists.shown().view().config.name, "branches");
    assert_eq!(args(&app), [("repo", "/code/one/..")]);

    // Each time it reads what it was opened with, not the default.
    press(&mut app, KeyCode::Char('u'));
    assert_eq!(args(&app), [("repo", "/code/one/../..")]);
}

#[tokio::test]
async fn a_goto_can_hand_over_text_as_it_is() {
    let mut app = app_on_repos(&["/code/one"]);
    press_all(&mut app, &[KeyCode::Char('b'), KeyCode::Char('p')]);

    assert_eq!(app.lists.shown().view().config.name, "commits");
    assert_eq!(args(&app), [("repo", "/pinned")]);
}

#[tokio::test]
async fn nothing_carries_to_another_view_but_what_the_goto_passes() {
    let mut app = app_on_repos(&["/code/one"]);
    press_all(&mut app, &[KeyCode::Char('b'), KeyCode::Char('c')]);

    assert_eq!(app.lists.shown().view().config.name, "commits");
    assert!(
        app.lists.shown().view().args.is_empty(),
        "it has a `repo`, at its default"
    );
}

#[tokio::test]
async fn back_and_forward_return_to_a_view_with_what_it_was_opened_with() {
    let mut app = app_on_repos(&["/code/one"]);
    press(&mut app, KeyCode::Char('b'));
    // Stands in for what the view listed.
    app.lists
        .shown_mut()
        .view_mut()
        .upsert_item(Item::new("a branch"));

    press(&mut app, KeyCode::Char('['));
    assert_eq!(
        (
            app.lists.shown().view().config.name.as_str(),
            app.lists.shown().view().args.len()
        ),
        ("repos", 0)
    );
    press(&mut app, KeyCode::Char(']'));
    assert_eq!(app.lists.shown().view().config.name, "branches");
    assert_eq!(args(&app), [("repo", "/code/one")]);
    assert_eq!(
        app.lists.shown().view().items.len(),
        1,
        "as it was left, not listed again"
    );
}

#[tokio::test]
async fn going_to_a_view_lists_it_afresh() {
    let mut app = app_on_repos(&["/code/one"]);
    press(&mut app, KeyCode::Char('b'));
    app.lists
        .shown_mut()
        .view_mut()
        .upsert_item(Item::new("a branch"));
    press(&mut app, KeyCode::Char('['));

    press(&mut app, KeyCode::Char('b'));

    assert_eq!(app.lists.shown().view().config.name, "branches");
    assert!(
        app.lists.shown().view().items.is_empty(),
        "the old one was let go"
    );
    let places = |app: &App, view: &str| {
        app.lists
            .others()
            .iter()
            .filter(|other| other.view().config.name == view)
            .count()
    };
    assert_eq!(places(&app, "branches"), 0, "and not kept beside it");
}

/// An app that has gone to a view, started an action there that is held back,
/// and gone back. Each run of that view's list command and details command is
/// logged, and `$dir/go` lets the action end.
async fn app_that_left_an_action(key: char) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().display();
    // Ends too if the test fails and takes its directory with it.
    let held = format!("while [ -d {dir} ] && [ ! -e {dir}/go ]; do sleep 0.01; done");
    let config = Config::with_views(
        r#"
[keybindings]
"q" = "quit"
"[" = "back"
"#,
        &[
            (
                "first",
                r#"
[list]
command = "true"
[actions]
there = { view = "second" }
[keybindings]
"g" = "there"
"#,
            ),
            (
                "second",
                &format!(
                    r#"
[list]
command = "echo run >> {dir}/runs; echo one"
[details]
load = "manual"
command = "echo {{{{id}}}} >> {dir}/log"
[actions]
fail = {{ run = "{held}; echo no >&2; exit 1", mode = "background" }}
peek = {{ run = "{held}", mode = "background", refresh = "details" }}
drop = {{ run = "{held}", mode = "background", refresh = "list" }}
[keybindings]
"f" = "fail"
"p" = "peek"
"d" = "drop"
"#
                ),
            ),
        ],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    press(&mut app, KeyCode::Char('g'));
    finish_list(&mut app).await;
    press_all(&mut app, &[KeyCode::Char(key), KeyCode::Char('[')]);
    assert_eq!(app.lists.shown().view().config.name, "first");
    (app, temp)
}

/// Let the action held back by `app_that_left_an_action` end, and take in what
/// it says.
async fn let_it_end(app: &mut App, temp: &tempfile::TempDir) {
    std::fs::write(temp.path().join("go"), "").unwrap();
    drain_until(app, |app| {
        app.unfinished_actions() == 0 && !app.lists.shown().view().listing
    })
    .await;
}

fn list_runs(temp: &tempfile::TempDir) -> usize {
    std::fs::read_to_string(temp.path().join("runs"))
        .map(|log| log.lines().count())
        .unwrap_or(0)
}

#[tokio::test]
async fn an_action_still_running_in_a_view_gone_to_again_is_not_forgotten() {
    let (mut app, temp) = app_that_left_an_action('f').await;

    press(&mut app, KeyCode::Char('g'));
    finish_list(&mut app).await;

    assert_eq!(app.unfinished_actions(), 1);
    press(&mut app, KeyCode::Char('q'));
    assert!(app.running, "leaving would stop it");
    assert_eq!(app.leave_warning(), Some(1));

    let_it_end(&mut app, &temp).await;

    let errors: Vec<_> = app.errors.iter().cloned().collect();
    assert_eq!(errors, [("one".to_string(), "no".to_string())]);
}

#[tokio::test]
async fn an_action_that_ends_in_a_view_gone_to_again_still_refreshes_its_details() {
    let (mut app, temp) = app_that_left_an_action('p').await;
    press(&mut app, KeyCode::Char('g'));
    finish_list(&mut app).await;
    assert!(fetched(&temp).is_empty(), "nothing asked for them yet");

    let_it_end(&mut app, &temp).await;
    finish_operations(&mut app).await;

    assert_eq!(fetched(&temp), ["one"]);
}

#[tokio::test]
async fn details_asked_for_before_a_view_gone_to_again_is_listed_are_still_run() {
    let (mut app, temp) = app_that_left_an_action('p').await;
    std::fs::write(temp.path().join("go"), "").unwrap();
    // It has ended before the view is listed again, and isn't heard from until
    // then.
    tokio::time::sleep(Duration::from_millis(300)).await;

    press(&mut app, KeyCode::Char('g'));
    assert!(app.lists.shown().view().items.is_empty());
    drain_until(&mut app, |app| {
        app.unfinished_actions() == 0 && !app.lists.shown().view().listing
    })
    .await;
    finish_operations(&mut app).await;

    assert_eq!(fetched(&temp), ["one"]);
}

#[tokio::test]
async fn an_action_that_ends_in_a_view_gone_to_again_still_lists_it_again() {
    let (mut app, temp) = app_that_left_an_action('d').await;
    press(&mut app, KeyCode::Char('g'));
    finish_list(&mut app).await;
    let before = list_runs(&temp);

    let_it_end(&mut app, &temp).await;

    assert_eq!(list_runs(&temp), before + 1);
}

#[tokio::test]
async fn views_opened_with_values_are_let_go_once_history_forgets_them() {
    let mut app = app_on_repos(&["/code/one", "/code/two"]);
    press(&mut app, KeyCode::Char('b'));
    press(&mut app, KeyCode::Char('['));
    let kept = |app: &App| {
        app.lists
            .others()
            .iter()
            .filter(|list| !list.view().args.is_empty())
            .count()
    };
    assert_eq!(kept(&app), 1, "forward still leads to it");

    press_all(&mut app, &[KeyCode::Char('j'), KeyCode::Char('b')]);

    assert_eq!(args(&app), [("repo", "/code/two")]);
    assert_eq!(
        kept(&app),
        0,
        "going somewhere new dropped what was forward"
    );
    assert!(app.lists.forward().is_empty());
    press(&mut app, KeyCode::Char('['));
    assert_eq!(app.lists.shown().view().config.name, "repos");
    assert_eq!(kept(&app), 1, "the one just left is still a way forward");
}

/// A file whose first view can go to a list of letters, with the cursor on one.
const LETTERS: (&str, &[(&str, &str)]) = (
    "",
    &[
        (
            "repos",
            r#"
[list]
command = "true"
[actions]
at_c = { view = "letters", select = "c" }
at_item = { view = "letters", select = '{item.path}' }
at_none = { view = "letters", select = '{item.nothing}' }
at_nowhere = { view = "letters", select = "zzz" }
at_root = { view = "letters", select = '{absolute(vars.where)}' }
[vars]
where = "/a/b/../c"
[keybindings]
"c" = "at_c"
"i" = "at_item"
"n" = "at_none"
"z" = "at_nowhere"
"r" = "at_root"
"#,
        ),
        (
            "letters",
            r#"
[list]
command = "printf 'a\\nb\\nc\\nd\\n/a/c\\n'"
"#,
        ),
    ],
);

/// An app on `LETTERS`, with one repository to select from.
fn app_on_letters() -> App {
    let mut app = App::new(
        Config::with_views(LETTERS.0, LETTERS.1).unwrap(),
        None,
        None,
    );
    let mut item = Item::new("/code/one");
    item.set_value("path", serde_json::Value::String("d".into()));
    app.lists.shown_mut().view_mut().upsert_item(item);
    app.lists.shown_mut().recompute_cache();
    app
}

fn selected_id(app: &App) -> Option<&str> {
    app.lists
        .shown()
        .current_item()
        .map(|item| item.id.as_str())
}

#[tokio::test]
async fn a_goto_puts_the_cursor_on_the_item_it_selects_once_the_list_has_it() {
    let mut app = app_on_letters();

    press(&mut app, KeyCode::Char('c'));
    assert_eq!(app.lists.shown().view().config.name, "letters");
    assert!(
        app.lists.shown().view().items.is_empty(),
        "nothing is listed yet"
    );
    wait_for_lists(&mut app).await;

    assert_eq!(selected_id(&app), Some("c"));
    assert!(app.lists.shown().rows().is_held());
    assert!(
        app.lists.shown().view().sought.is_none(),
        "it was asked for once"
    );
}

#[tokio::test]
async fn what_a_goto_selects_can_come_from_the_item_or_the_vars() {
    let mut app = app_on_letters();
    press(&mut app, KeyCode::Char('i'));
    wait_for_lists(&mut app).await;
    assert_eq!(selected_id(&app), Some("d"));

    // `absolute` works out `..`, and where Portal is for a relative path.
    let mut app = app_on_letters();
    press(&mut app, KeyCode::Char('r'));
    wait_for_lists(&mut app).await;
    assert_eq!(selected_id(&app), Some("/a/c"));
}

#[tokio::test]
async fn a_selection_nothing_matches_leaves_the_cursor_at_the_top() {
    for key in ['z', 'n'] {
        let mut app = app_on_letters();

        press(&mut app, KeyCode::Char(key));
        wait_for_lists(&mut app).await;

        assert_eq!(
            app.lists.shown().view().config.name,
            "letters",
            "{key}: it still went there"
        );
        assert_eq!(selected_id(&app), Some("a"), "{key}");
        assert!(!app.lists.shown().rows().is_held(), "{key}");
        assert!(
            app.lists.shown().view().sought.is_none(),
            "{key}: and let it go"
        );
        assert!(app.errors.is_empty(), "{key}: nothing was wrong");
    }
}

#[tokio::test]
async fn a_cursor_the_user_moved_is_left_where_it_is() {
    let mut app = app_on_letters();
    press(&mut app, KeyCode::Char('c'));
    app.lists.shown_mut().rows_mut().go_to(0);
    app.lists.shown_mut().view_mut().upsert_item(Item::new("a"));

    app.lists.shown_mut().read_on();
    app.lists.shown_mut().catch_up();

    assert_eq!(app.lists.shown().list_selected(), 0);
    assert!(app.lists.shown().view().sought.is_none());
}

#[tokio::test]
async fn going_to_the_view_already_on_screen_does_nothing() {
    let mut app = app_on_repos(&["/code/one"]);
    press(&mut app, KeyCode::Char('b'));
    let depth = app.lists.back().len();

    go_to(&mut app, "branches", &[("repo", "{item.path}")]);

    assert_eq!(app.lists.back().len(), depth);
}

#[tokio::test]
async fn history_keeps_only_the_most_recent_places() {
    let mut app = app_on_repos(&["/code/one"]);
    for _ in 0..MAX_HISTORY + 10 {
        let view = if app.lists.shown().view().config.name == "tags" {
            "repos"
        } else {
            "tags"
        };
        go_to(&mut app, view, &[]);
    }
    assert_eq!(app.lists.back().len(), MAX_HISTORY);
}

#[tokio::test]
async fn history_past_its_limit_drops_the_oldest_place() {
    let mut app = app_on_repos(&["/code/one"]);
    go_to(&mut app, "elsewhere", &[]);
    for _ in 0..MAX_HISTORY / 2 {
        go_to(&mut app, "tags", &[]);
        go_to(&mut app, "commits", &[]);
    }

    // The first place left was `repos`, so it's the one to go.
    assert_eq!(app.lists.back()[0].view, "elsewhere");
    assert_eq!(app.lists.back().last().unwrap().view, "tags");
}

#[tokio::test]
async fn the_action_menu_lists_a_goto_with_its_help_and_key() {
    let mut app = app_on_repos(&["/code/one"]);
    press(&mut app, KeyCode::Char('a'));

    let menu = app.menu().unwrap();
    let entry = menu
        .visible()
        .into_iter()
        .find(|entry| entry.label == "Its branches")
        .expect("the goto is offered");
    assert_eq!(entry.keys, "b");

    // Choosing it from the menu goes there, as its key does.
    press_all(
        &mut app,
        &[KeyCode::Char('I'), KeyCode::Char('t'), KeyCode::Enter],
    );
    assert_eq!(app.lists.shown().view().config.name, "branches");
}

#[tokio::test]
async fn going_to_what_is_already_on_screen_goes_nowhere() {
    let (mut app, temp) = filtering_app("", "", None);
    open(&mut app).await;
    run_named(&mut app, "narrow");
    listed(&mut app).await;
    filter_by(&mut app, "c");
    listed(&mut app).await;
    let history = app.lists.back().len();

    go_to(&mut app, "v", &[("q", "c")]);
    assert_eq!(app.lists.back().len(), history);
    assert!(!app.lists.shown().view().listing, "not listed again");
    assert_eq!(filters(&temp), ["[]", "[b]", "[c]"]);
}

#[tokio::test]
async fn a_mistake_in_an_expression_is_told_once_for_each_time_a_view_is_opened() {
    let config = Config::with_views(
        "",
        &[
            (
                "v",
                r#"
[list]
command = "echo x"
[table]
show_header = false
[[table.columns]]
selector = "{item.count + 1}"
width = "fill"
[actions]
away = { view = "w" }
"#,
            ),
            (
                "w",
                "[list]\ncommand = \"true\"\n[actions]\nagain = { view = \"v\" }\n",
            ),
        ],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    let mut terminal = Terminal::new(TestBackend::new(40, 6)).unwrap();
    let mut draw = |app: &mut App| {
        terminal.draw(|frame| app.draw(frame)).unwrap();
        app.collect_reports();
        app.errors.len()
    };
    finish_list(&mut app).await;
    assert_eq!(draw(&mut app), 1);

    run_named(&mut app, "away");
    app.go_back();
    assert_eq!(draw(&mut app), 1, "gone back to, it has been told");

    run_named(&mut app, "away");
    run_named(&mut app, "again");
    finish_list(&mut app).await;
    assert_eq!(draw(&mut app), 2, "opened afresh");
}

#[tokio::test]
async fn a_goto_to_the_view_on_screen_moves_the_cursor_without_listing_again() {
    let (mut app, temp) = list_app_with("seq 5", "", "");
    app.lists.shown_mut().load();
    listed(&mut app).await;
    press(&mut app, KeyCode::Char('j'));
    let runs = filters(&temp).len();

    select_here(&mut app, "4");
    app.drain_status();
    assert_eq!(selected_id(&app), Some("4"));
    assert_eq!(app.lists.back().len(), 0, "it went nowhere");

    select_here(&mut app, "zzz");
    app.drain_status();
    assert_eq!(selected_id(&app), Some("4"), "no such row");
    assert!(app.lists.shown().view().sought.is_none());
    assert!(!app.lists.shown().view().listing);
    assert_eq!(filters(&temp).len(), runs);
}

#[tokio::test]
async fn a_goto_to_the_view_on_screen_reads_on_for_a_row_still_to_come() {
    let (mut app, _temp) = list_app_with("seq 1000", "", "lazy = true\nfilter_var = \"q\"");
    app.lists.shown_mut().load();
    drain_until(&mut app, |app| {
        let view = app.lists.shown().view();
        view.listing && view.loaded() > 0 && !view.is_reading()
    })
    .await;
    // A cursor moved before it was asked for doesn't count against it.
    press(&mut app, KeyCode::Char('j'));

    select_here(&mut app, "500");
    drain_until(&mut app, |app| app.lists.shown().view().sought.is_none()).await;
    assert_eq!(selected_id(&app), Some("500"));
}

#[tokio::test]
async fn a_goto_that_puts_a_filter_back_moves_the_cursor_too() {
    let (mut app, _temp) = list_app_with("seq 5", "", "filter_var = \"q\"");
    app.lists.shown_mut().load();
    listed(&mut app).await;
    let with_q =
        |select: &str| goto_here(&format!("with = {{ q = \"a\" }}, select = \"{select}\""));
    app.goto(&with_q("2"));
    listed(&mut app).await;
    app.apply_filter("b");
    listed(&mut app).await;

    app.goto(&with_q("4"));
    listed(&mut app).await;
    assert_eq!(app.lists.shown().view().filter(), "a");
    assert_eq!(selected_id(&app), Some("4"));
}

/// A `goto` to view `v` with these other keys.
fn goto_here(keys: &str) -> GotoConfig {
    let view = format!("[list]\ncommand = \"true\"\n[actions]\ngo = {{ view = \"v\", {keys} }}\n");
    let config = Config::with_views("", &[("v", &view)]).unwrap();
    match &config.active_view().actions["go"].kind {
        ActionKind::Goto(goto) => goto.clone(),
        _ => panic!("it goes to a view"),
    }
}

fn select_here(app: &mut App, id: &str) {
    app.goto(&goto_here(&format!("select = \"{id}\"")));
}
