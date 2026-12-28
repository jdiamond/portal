//! Actions that set vars of the view on screen.

use super::*;

/// The list command logs the vars it was given, then lists three words. While
/// there is a file `hold` it waits before listing.
const LIST_COMMAND: &str = r#"
echo "$hidden $count [$q$order]" >> "$dir/runs"
while [ -e "$dir/hold" ]; do sleep 0.01; done
printf 'ant\nbee\ncat\n'
"#;

/// An app on view `v`, whose list command is `LIST_COMMAND`, and view `w`.
/// `view` goes in the view's table and `list` in its list command's.
fn setting_app(view: &str, list: &str) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().display();
    let keys = r#"
[keybindings]
"<Enter>" = "default_action"
"a" = "action_picker"
"[" = "back"
"]" = "forward"
"=" = "filter"
"s" = "next_sort"
"v" = "view_picker"
"j" = "navigate_down"
"1" = { set = { nope = "x" } }
"2" = { set = { q = "x" } }
"3" = { set = { order = "x", hidden = "true" } }
"#;
    let v = format!(
        r#"
title = '{{"T " + string(vars.hidden) + " " + string(vars.count)}}'
{view}

[vars]
dir = "{dir}"
hidden = false
count = 1
a = "first"
b = "second"
q = ""
order = ""
name = ""

[list]
{list}
command = '''{LIST_COMMAND}'''

[sorts.plain]
field = "name"

[sorts.down]
vars = {{ order = "down" }}

[actions]
toggle = {{ set = {{ hidden = "{{!vars.hidden}}" }} }}
on = {{ set = {{ hidden = "true" }} }}
more = {{ set = {{ count = "{{vars.count + 1}}" }} }}
swap = {{ set = {{ a = "{{vars.b}}", b = "{{vars.a}}" }} }}
follow = {{ set = {{ a = "{{vars.order}}" }} }}
pick = {{ set = {{ name = "{{item.id}}" }}, help = "Pick it" }}
null = {{ set = {{ hidden = "true", name = "{{item.missing}}" }} }}
listed = {{ set = {{ hidden = "true", name = "{{[1]}}" }} }}
nul = {{ set = {{ hidden = "true", name = '{{"a\x00"}}' }} }}
mistyped = {{ set = {{ hidden = "true", count = "many" }} }}
ask = {{ run = "true", confirm = '{{string(vars.hidden)}}' }}
env = {{ run = 'echo "$hidden $count" >> "$dir/ran"', mode = "background" }}
again = {{ view = "v" }}
shown = {{ view = "v", with = {{ hidden = "false" }} }}
there = {{ view = "v", with = {{ hidden = "false", q = "a" }}, cursor = "cat" }}
away = {{ view = "w", with = {{ got = "{{vars.hidden}}" }} }}
"#
    );
    let w = r#"
[vars]
got = ""
hidden = false

[list]
command = 'echo "$got"'
"#;
    let config = Config::with_views(keys, &[("v", &v), ("w", w)]).unwrap();
    (App::new(config, None, None), temp)
}

/// An app as `setting_app` makes, listed.
async fn listed_app(view: &str, list: &str) -> (App, tempfile::TempDir) {
    let (mut app, temp) = setting_app(view, list);
    open(&mut app).await;
    (app, temp)
}

/// What each run of the list command was given.
fn runs(temp: &tempfile::TempDir) -> Vec<String> {
    filters(temp)
}

fn var(app: &App, name: &str) -> String {
    let env = app.lists.shown().view().env();
    env.into_iter().find(|(var, _)| var == name).unwrap().1
}

async fn run(app: &mut App, name: &str) {
    run_named(app, name);
    listed(app).await;
}

#[tokio::test]
async fn a_var_keeps_its_type_however_often_it_is_set() {
    let (mut app, _temp) = listed_app("", "").await;

    for expected in ["true", "false", "true"] {
        run(&mut app, "toggle").await;
        assert_eq!(var(&app, "hidden"), expected);
    }
    run(&mut app, "more").await;
    run(&mut app, "more").await;

    assert_eq!(var(&app, "count"), "3");
    assert!(app.errors.is_empty(), "{:?}", app.errors);
}

#[tokio::test]
async fn a_change_lists_again_once_and_setting_what_is_set_lists_nothing() {
    let (mut app, temp) = listed_app("", "").await;

    run(&mut app, "on").await;
    run(&mut app, "on").await;

    assert_eq!(runs(&temp), ["false 1 []", "true 1 []"]);
    assert!(!app.lists.shown().view().outdated());
}

#[tokio::test]
async fn every_value_is_worked_out_before_any_is_set() {
    let (mut app, _temp) = listed_app("", "").await;

    run(&mut app, "swap").await;

    assert_eq!(
        (var(&app, "a"), var(&app, "b")),
        ("second".into(), "first".into())
    );
}

#[tokio::test]
async fn a_value_that_fails_sets_nothing_and_says_which() {
    let (mut app, temp) = listed_app("", "").await;

    for (action, message) in [
        ("null", "set.name: gave no value (`null`)"),
        (
            "listed",
            "set.name: must give text or a number, not a list or a map",
        ),
        ("nul", "set.name: holds a NUL, which can't be passed on"),
        (
            "mistyped",
            "set.count: `many` isn't a whole number, as the var's default is",
        ),
    ] {
        run(&mut app, action).await;
        assert_eq!(
            app.errors.pop_back(),
            Some(("v".into(), message.into())),
            "{action}"
        );
        assert_eq!(var(&app, "hidden"), "false", "{action}");
    }
    assert_eq!(runs(&temp).len(), 1);
}

#[tokio::test]
async fn a_set_needs_a_current_item_only_if_a_value_reads_it() {
    let (mut app, _temp) = listed_app("default_action = \"toggle\"", "filter_var = \"q\"").await;
    app.apply_filter("zzz");
    app.lists.shown_mut().view_mut().items.clear();
    app.lists.shown_mut().recompute_cache();
    assert!(app.lists.shown().current_item().is_none());

    run_named(&mut app, "pick");
    assert_eq!(var(&app, "name"), "");
    assert!(app.errors.is_empty(), "{:?}", app.errors);

    press(&mut app, KeyCode::Enter);
    assert_eq!(var(&app, "hidden"), "true", "the default action");
}

#[tokio::test]
async fn the_picker_offers_a_set_with_the_items_actions_and_describes_it_by_its_vars() {
    let (mut app, _temp) = listed_app("", "").await;

    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "Item");
    let labels: Vec<_> = offered(&app).into_iter().map(|(label, _)| label).collect();

    assert!(labels.contains(&"toggle".to_string()), "{labels:?}");
    assert!(labels.contains(&"Pick it".to_string()), "{labels:?}");
    // One written where a key is bound has no name.
    assert!(
        labels.contains(&"Set hidden, order".to_string()),
        "{labels:?}"
    );
}

#[tokio::test]
async fn a_global_key_that_sets_what_the_view_cannot_says_so_and_sets_nothing() {
    let (mut app, temp) = listed_app("", "filter_var = \"q\"").await;

    for (key, message) in [
        ('1', "set.nope: there is no var `nope`; its vars are "),
        (
            '2',
            "set.q: `q` is the view's `filter_var`, which holds the filter",
        ),
        ('3', "set.order: `order` is set by the sort `down`"),
    ] {
        press(&mut app, KeyCode::Char(key));
        let (name, error) = app.errors.pop_back().expect("an error");
        assert_eq!(name, "v");
        assert!(error.starts_with(message), "{error}");
        app.dismiss_errors();
    }
    assert_eq!(var(&app, "hidden"), "false");
    assert_eq!(runs(&temp).len(), 1);
}

#[tokio::test]
async fn every_kind_of_command_and_expression_sees_what_was_set() {
    let view = r#"
details = { command = 'printf "{\"seen\":\"%s\"}" "$hidden"' }
"#;
    let (mut app, temp) = listed_app(view, "").await;
    app.lists.shown_mut().view_mut().config_mut().sorts.insert(
        "used".into(),
        crate::config::SortConfig {
            label: None,
            by: crate::config::SortBy::Score {
                command: r#"echo "$hidden" >> "$dir/scored""#.into(),
                order: crate::config::SortOrder::default(),
            },
        },
    );

    run(&mut app, "on").await;
    assert_eq!(runs(&temp)[1], "true 1 []", "the list");

    drain_until(&mut app, |app| {
        let seen = |item: &Item| item.text("seen") == Some("true");
        app.lists.shown().view().items.iter().all(seen)
    })
    .await;

    let used = app.lists.shown().view().config.sorts.get_index_of("used");
    app.lists.shown_mut().apply_sort(used);
    drain_until(&mut app, |app| app.lists.shown().view().scoring.is_none()).await;
    let scored = std::fs::read_to_string(temp.path().join("scored")).unwrap();
    assert_eq!(scored, "true\n", "the score");

    run_named(&mut app, "env");
    assert_eq!(ran(&mut app, &temp).await, ["true 1"], "an action");

    run_named(&mut app, "ask");
    assert_eq!(app.take_question(), "true", "a question");
    assert_eq!(ui::bar::view_title(&app), "T true 1", "the title");

    run_named(&mut app, "away");
    assert_eq!(
        app.lists.shown().view().args,
        [("got".to_string(), "true".to_string())],
        "what another view is given"
    );
}

#[tokio::test]
async fn what_was_set_is_no_step_in_the_history_and_stays_with_the_view_left() {
    let (mut app, temp) = listed_app("", "").await;

    run(&mut app, "on").await;
    assert!(app.lists.back().is_empty());

    run(&mut app, "away").await;
    assert_eq!(var(&app, "hidden"), "false", "only what `with` passes");
    press(&mut app, KeyCode::Char('['));
    assert_eq!(var(&app, "hidden"), "true");
    press(&mut app, KeyCode::Char(']'));
    press(&mut app, KeyCode::Char('['));
    assert_eq!(var(&app, "hidden"), "true");
    assert_eq!(app.lists.shown().view().location().args, []);
    assert_eq!(runs(&temp).len(), 2, "going there and back runs nothing");
}

#[tokio::test]
async fn a_view_gone_to_afresh_has_nothing_set() {
    let (mut app, _temp) = listed_app("", "").await;
    run(&mut app, "on").await;
    run(&mut app, "away").await;

    go_to(&mut app, "v", &[]);
    listed(&mut app).await;

    assert_eq!(var(&app, "hidden"), "false");
}

#[tokio::test]
async fn choosing_the_view_on_screen_in_the_picker_changes_nothing() {
    let (mut app, temp) = listed_app("", "").await;
    run(&mut app, "on").await;

    app.open_view("v");

    assert_eq!(var(&app, "hidden"), "true");
    assert!(app.lists.back().is_empty());
    assert_eq!(runs(&temp).len(), 2);
}

#[tokio::test]
async fn going_to_the_view_on_screen_puts_back_what_it_names_and_keeps_the_rest() {
    let (mut app, temp) = listed_app("", "filter_var = \"q\"").await;
    go_to(&mut app, "v", &[("hidden", "false"), ("q", "a")]);
    listed(&mut app).await;
    app.apply_filter("b");
    listed(&mut app).await;
    run(&mut app, "on").await;
    run(&mut app, "more").await;
    let before = runs(&temp).len();

    run(&mut app, "there").await;

    assert_eq!(
        (var(&app, "hidden"), var(&app, "q"), var(&app, "count")),
        ("false".into(), "a".into(), "2".into())
    );
    assert_eq!(runs(&temp)[before..], ["false 2 [a]"], "in one listing");
    assert_eq!(current_id(&app), Some("cat"), "`cursor` still applies");
    assert_eq!(app.lists.back().len(), 1);
}

#[tokio::test]
async fn going_to_the_view_on_screen_with_nothing_keeps_what_was_set() {
    let (mut app, temp) = listed_app("", "").await;
    run(&mut app, "on").await;

    run(&mut app, "again").await;

    assert_eq!(var(&app, "hidden"), "true");
    assert!(app.lists.back().is_empty());
    assert_eq!(runs(&temp).len(), 2);
}

#[tokio::test]
async fn a_set_while_the_list_is_running_starts_it_over() {
    let (mut app, temp) = setting_app("", "");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    drain_until(&mut app, |_| runs(&temp).len() == 1).await;

    run_named(&mut app, "on");
    unflag(&temp, "hold");
    listed(&mut app).await;

    assert_eq!(runs(&temp), ["false 1 []", "true 1 []"]);
    assert_eq!(shown(&app), ["ant", "bee", "cat"]);
    assert!(app.lists.shown().rows_unsure().is_none());
}

#[tokio::test]
async fn a_view_left_while_listing_for_what_was_set_has_it_on_return() {
    let (mut app, temp) = listed_app("", "").await;
    flag(&temp, "hold");
    run_named(&mut app, "on");
    assert!(app.lists.shown().view().outdated(), "the old rows stay");
    assert_eq!(shown(&app), ["ant", "bee", "cat"]);

    run_named(&mut app, "away");
    unflag(&temp, "hold");
    wait_for_lists(&mut app).await;
    press(&mut app, KeyCode::Char('['));

    assert_eq!(var(&app, "hidden"), "true");
    assert!(!app.lists.shown().view().outdated());
    assert_eq!(runs(&temp).len(), 2);
}

#[tokio::test]
async fn portals_filter_and_the_cursor_stay_through_a_set() {
    let (mut app, temp) = listed_app("", "").await;
    app.apply_filter("a");
    press(&mut app, KeyCode::Char('j'));
    let current = current_id(&app).map(str::to_string);
    select(&mut app, &["ant"]);
    app.lists.shown_mut().set_search_text("c");

    run(&mut app, "on").await;

    assert!(app.lists.shown().view().selected.contains("ant"));
    assert_eq!(app.lists.shown().search_text(), "c");

    assert_eq!(app.lists.shown().filter_text(), "a");
    assert_eq!(shown(&app), ["ant", "cat"]);
    assert_eq!(current_id(&app), current.as_deref());
    assert_eq!(runs(&temp).len(), 2);
}

#[tokio::test]
async fn a_set_lists_with_the_filter_var_and_the_vars_sort_in_effect() {
    let (mut app, temp) = listed_app("default_sort = \"down\"", "filter_var = \"q\"").await;
    app.apply_filter("x");
    listed(&mut app).await;

    run(&mut app, "on").await;

    assert_eq!(
        runs(&temp),
        ["false 1 [down]", "false 1 [xdown]", "true 1 [xdown]"]
    );
    assert_eq!(app.lists.shown().view().active_sort, Some(1));
}

#[tokio::test]
async fn going_to_just_what_is_on_screen_stays_whatever_order_it_was_set_in() {
    let (mut app, temp) = listed_app("", "").await;
    go_to(&mut app, "v", &[("hidden", "true")]);
    listed(&mut app).await;
    run(&mut app, "more").await;
    let (back, ran) = (app.lists.back().len(), runs(&temp).len());

    go_to(&mut app, "v", &[("count", "2"), ("hidden", "true")]);

    assert_eq!(app.lists.back().len(), back);
    listed(&mut app).await;
    assert_eq!(runs(&temp).len(), ran);
}

#[tokio::test]
async fn a_set_sees_what_the_sort_sets_and_never_covers_it() {
    let (mut app, _temp) = listed_app("", "").await;
    go_to(&mut app, "v", &[("order", "up")]);
    listed(&mut app).await;
    sort_by(&mut app, "down");
    listed(&mut app).await;

    run(&mut app, "follow").await;
    assert_eq!(var(&app, "a"), "down");

    // It asks for the order the view was opened with, which waits for the sort
    // to be left.
    go_to(&mut app, "v", &[("order", "up")]);
    listed(&mut app).await;
    assert_eq!(var(&app, "order"), "down");
}
