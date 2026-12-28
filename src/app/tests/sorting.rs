use super::loading::{ended, list_processes};
use super::*;
use crate::commands::shell_quote;

#[tokio::test]
async fn sorts_cycle_between_a_field_and_command_scores() {
    let mut app = sorted_app(r#"default_sort = "used""#);
    finish_list(&mut app).await;
    drain_until(&mut app, |app| !app.lists.shown().view().scores.is_empty()).await;

    assert_eq!(sort_name(&app), Some("used"));
    assert_eq!(shown(&app), ["alpha", "beta", "charlie"]);
    assert_eq!(
        app.lists.shown().list_selected(),
        2,
        "the cursor follows the top row"
    );

    app.handle_key(KeyEvent::from(KeyCode::Char('s')));
    assert_eq!(sort_name(&app), Some("name"));
    assert_eq!(shown(&app), ["alpha", "beta", "charlie"]);

    app.handle_key(KeyEvent::from(KeyCode::Char('s')));
    assert_eq!(sort_name(&app), Some("used"));
}

fn press_s(app: &mut App) {
    app.handle_key(KeyEvent::from(KeyCode::Char('s')));
}

#[tokio::test]
async fn s_from_unsorted_goes_to_the_first_sort_and_cycles() {
    let mut app = sorted_app("");
    finish_list(&mut app).await;
    assert_eq!(sort_name(&app), None);
    assert_eq!(shown(&app), ["beta", "charlie", "alpha"]);

    press_s(&mut app);
    assert_eq!(sort_name(&app), Some("name"));
    assert_eq!(shown(&app), ["alpha", "beta", "charlie"]);

    press_s(&mut app);
    assert_eq!(sort_name(&app), Some("used"));

    press_s(&mut app);
    assert_eq!(sort_name(&app), Some("name"), "cycles around");
}

#[tokio::test]
async fn a_score_command_waits_until_its_sort_is_chosen() {
    let mut app = sorted_app("");
    finish_list(&mut app).await;
    assert_eq!(app.lists.shown().view().scoring_name(), None);
    assert!(app.lists.shown().view().scores.is_empty());

    press_s(&mut app);
    assert_eq!(sort_name(&app), Some("name"));
    assert_eq!(app.lists.shown().view().scoring_name(), None);

    press_s(&mut app);
    assert_eq!(app.lists.shown().view().scoring_name(), Some("used"));
    drain_until(&mut app, |app| app.lists.shown().view().scoring.is_none()).await;
    assert_eq!(shown(&app), ["alpha", "beta", "charlie"]);

    press_s(&mut app);
    press_s(&mut app);
    assert_eq!(
        app.lists.shown().view().scoring_name(),
        None,
        "the scores are current"
    );
}

#[tokio::test]
async fn leaving_a_sort_cancels_its_command() {
    let mut app = sorted_app("");
    finish_list(&mut app).await;

    press_s(&mut app);
    assert_eq!(sort_name(&app), Some("name"));
    assert_eq!(app.lists.shown().view().scoring_name(), None);
    press_s(&mut app);
    assert_eq!(app.lists.shown().view().scoring_name(), Some("used"));
    press_s(&mut app);

    assert_eq!(sort_name(&app), Some("name"));
    assert_eq!(app.lists.shown().view().scoring_name(), None);
}

#[tokio::test]
async fn a_reload_expires_scores_without_running_unused_commands() {
    let mut app = sorted_app(r#"default_sort = "used""#);
    finish_list(&mut app).await;
    drain_until(&mut app, |app| app.lists.shown().view().scoring.is_none()).await;

    app.lists.shown_mut().load();
    assert_eq!(app.lists.shown().view().scoring_name(), Some("used"));
    finish_list(&mut app).await;
    drain_until(&mut app, |app| app.lists.shown().view().scoring.is_none()).await;

    press_s(&mut app);
    app.lists.shown_mut().load();
    finish_list(&mut app).await;
    assert_eq!(app.lists.shown().view().scoring_name(), None);

    press_s(&mut app);
    assert_eq!(app.lists.shown().view().scoring_name(), Some("used"));
}

#[tokio::test]
async fn a_view_without_a_default_sort_starts_unsorted() {
    let mut app = sorted_app("");
    finish_list(&mut app).await;

    assert_eq!(sort_name(&app), None);
    assert_eq!(shown(&app), ["beta", "charlie", "alpha"]);
    assert_eq!(ui::bar::words(&app, ui::bar::Slot::Sort), None);
    assert_eq!(app.lists.shown().view().scoring_name(), None);
    assert!(app.lists.shown().view().scores.is_empty());
}

#[tokio::test]
async fn a_view_with_a_default_sort_starts_on_it() {
    let mut app = sorted_app(r#"default_sort = "used""#);
    finish_list(&mut app).await;

    assert_eq!(sort_name(&app), Some("used"));
    assert_eq!(
        ui::bar::words(&app, ui::bar::Slot::Sort).as_deref(),
        Some("sort: Popular")
    );
}

#[tokio::test]
async fn the_sort_picker_lists_labels_marks_the_current_sort_and_filters_by_label_and_name() {
    let mut app = sorted_app(r#"default_sort = "used""#);
    finish_list(&mut app).await;
    drain_until(&mut app, |app| app.lists.shown().view().scoring.is_none()).await;

    press(&mut app, KeyCode::Char('S'));
    let menu = app.menu().expect("the sort picker opened");
    assert_eq!(menu.heading, "Sorts");
    assert_eq!(
        offered(&app),
        [
            ("A to Z".to_string(), String::new()),
            ("Popular".to_string(), "(current)".to_string()),
        ]
    );
    assert_eq!(menu.selected, 1, "it starts on the sort in effect");

    press(&mut app, KeyCode::Char('z'));
    assert_eq!(menu_labels(&app), ["A to Z"], "filters by label");
    press(&mut app, KeyCode::Backspace);
    for c in "used".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    assert_eq!(menu_labels(&app), ["Popular"], "filters by sort name");
    press(&mut app, KeyCode::Enter);
    assert!(app.menu().is_none());
    assert_eq!(sort_name(&app), Some("used"));

    press(&mut app, KeyCode::Char('S'));
    for c in "name".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    assert_eq!(menu_labels(&app), ["A to Z"], "filters by stable sort name");
    press(&mut app, KeyCode::Enter);
    assert!(app.menu().is_none());
    assert_eq!(sort_name(&app), Some("name"));
    assert_eq!(shown(&app), ["alpha", "beta", "charlie"]);
}

fn menu_labels(app: &App) -> Vec<String> {
    app.menu()
        .expect("the menu is open")
        .visible()
        .into_iter()
        .map(|entry| entry.label.clone())
        .collect()
}

#[tokio::test]
async fn the_sort_picker_has_no_current_marker_when_unsorted_and_applies_the_choice() {
    let mut app = sorted_app("");
    finish_list(&mut app).await;

    press(&mut app, KeyCode::Char('S'));
    let menu = app.menu().expect("the sort picker opened");
    assert_eq!(menu.heading, "Sorts");
    assert_eq!(
        offered(&app),
        [
            ("A to Z".to_string(), String::new()),
            ("Popular".to_string(), String::new()),
        ]
    );
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert!(app.menu().is_none());
    assert_eq!(sort_name(&app), Some("used"));
}

#[tokio::test]
async fn choosing_the_sort_in_effect_does_not_rerun_its_score_command() {
    let temp = tempfile::tempdir().unwrap();
    let runs = temp.path().join("runs");
    let config = Config::with_views(
        r#"
[keybindings]
"S" = "sort_picker"
"#,
        &[(
            "v",
            &format!(
                r#"
default_sort = "used"

[list]
command = "printf 'beta\\nalpha\\n'"

[sorts.name]
field = "name"

[sorts.used]
score = "echo run >> {}; printf '1 beta\\n9 alpha\\n'"
order = "desc"
"#,
                shell_quote(&runs.display().to_string())
            ),
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    drain_until(&mut app, |app| {
        app.lists.shown().view().scoring.is_none() && !app.lists.shown().view().scores.is_empty()
    })
    .await;
    assert_eq!(std::fs::read_to_string(&runs).unwrap().lines().count(), 1);

    press(&mut app, KeyCode::Char('S'));
    let menu = app.menu().unwrap();
    assert_eq!(menu.selected, 1, "the current sort is selected");
    press(&mut app, KeyCode::Enter);
    assert!(app.menu().is_none());
    assert_eq!(sort_name(&app), Some("used"));
    tokio::time::sleep(Duration::from_millis(100)).await;
    app.drain_status();
    assert_eq!(
        std::fs::read_to_string(&runs).unwrap().lines().count(),
        1,
        "selecting the current sort didn't run its score command again"
    );
}

#[tokio::test]
async fn unsort_clears_the_sort_cancels_scores_and_restores_the_listed_order() {
    let config = Config::with_views(
        r#"
[keybindings]
"s" = "next_sort"
"S" = "sort_picker"
"u" = "unsort"
"j" = "navigate_down"
"#,
        &[(
            "v",
            r#"
default_sort = "name"

[list]
command = """printf 'beta\\ncharlie\\nalpha\\n'"""

[sorts.name]
field = "name"

[sorts.used]
score = "sleep 30; printf '1 beta\\n9 alpha\\n'"
order = "desc"
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    assert_eq!(sort_name(&app), Some("name"));
    assert_eq!(shown(&app), ["alpha", "beta", "charlie"]);

    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('j'));
    assert_eq!(current(&app), "charlie");
    assert_eq!(
        app.lists.shown().list_selected(),
        1,
        "the cursor is on a non-top row"
    );

    press(&mut app, KeyCode::Char('u'));
    assert_eq!(sort_name(&app), None);
    assert_eq!(ui::bar::words(&app, ui::bar::Slot::Sort), None);
    assert_eq!(shown(&app), ["beta", "charlie", "alpha"]);
    assert_eq!(current(&app), "charlie", "the current item stays current");
    assert_eq!(app.lists.shown().list_selected(), 1);
    assert_eq!(app.lists.shown().view().scoring_name(), None);
    assert!(!app.footer_text().unwrap_or_default().contains("Sorting"));

    press_s(&mut app);
    assert_eq!(sort_name(&app), Some("name"));
    press_s(&mut app);
    assert_eq!(app.lists.shown().view().scoring_name(), Some("used"));
    press(&mut app, KeyCode::Char('u'));
    assert_eq!(sort_name(&app), None);
    assert_eq!(
        app.lists.shown().view().scoring_name(),
        None,
        "the score command stops"
    );
    assert_eq!(ui::bar::words(&app, ui::bar::Slot::Sort), None);
    assert_eq!(shown(&app), ["beta", "charlie", "alpha"]);
    app.drain_status();
    assert!(app.errors.is_empty());

    press_s(&mut app);
    assert_eq!(sort_name(&app), Some("name"), "the view stays usable");
}

#[tokio::test]
async fn blank_sort_labels_fall_back_to_the_stable_name() {
    let config = Config::with_views(
        r#"
[keybindings]
"S" = "sort_picker"
"#,
        &[(
            "v",
            r#"
default_sort = "spaces"

[list]
command = """printf 'alpha\\n'"""

[sorts.empty]
field = "name"
label = ""

[sorts.spaces]
field = "name"
label = "   "

[sorts.named]
field = "name"
label = "A to Z"
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    assert_eq!(
        ui::bar::words(&app, ui::bar::Slot::Sort).as_deref(),
        Some("sort: spaces")
    );

    press(&mut app, KeyCode::Char('S'));
    assert_eq!(
        offered(&app),
        [
            ("empty".to_string(), String::new()),
            ("spaces".to_string(), "(current)".to_string()),
            ("A to Z".to_string(), String::new()),
        ]
    );
}

#[tokio::test]
async fn the_sort_picker_chooses_by_stable_name_when_labels_are_the_same() {
    let config = Config::with_views(
        r#"
[keybindings]
"S" = "sort_picker"
"#,
        &[(
            "v",
            r#"
default_sort = "first"

[list]
command = """printf 'beta\\nalpha\\n'"""

[sorts.first]
label = "Same"
field = "name"
order = "asc"

[sorts.second]
label = "Same"
field = "name"
order = "desc"
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    assert_eq!(shown(&app), ["alpha", "beta"]);

    press(&mut app, KeyCode::Char('S'));
    assert_eq!(menu_labels(&app), ["Same", "Same"]);
    for c in "second".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    assert_eq!(menu_labels(&app), ["Same"]);
    press(&mut app, KeyCode::Enter);
    assert!(app.menu().is_none());
    assert_eq!(sort_name(&app), Some("second"));
    assert_eq!(shown(&app), ["beta", "alpha"]);
}

#[tokio::test]
async fn s_and_capital_s_with_no_sorts_say_so_and_do_nothing() {
    let config = Config::with_views(
        r#"
[keybindings]
"s" = "next_sort"
"S" = "sort_picker"
"#,
        &[(
            "v",
            r#"
[list]
command = """printf 'beta\\ncharlie\\nalpha\\n'"""
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    let before: Vec<String> = shown(&app).into_iter().map(str::to_string).collect();
    let selected = app.lists.shown().list_selected();

    for key in ['s', 'S'] {
        app.notice = None;
        press(&mut app, KeyCode::Char(key));
        assert_eq!(sort_name(&app), None);
        assert!(app.menu().is_none());
        let after: Vec<String> = shown(&app).into_iter().map(str::to_string).collect();
        assert_eq!(after, before);
        assert_eq!(app.lists.shown().list_selected(), selected);
        assert!(app.errors.is_empty(), "it's a notice, not an error");
        assert_eq!(app.footer_text().as_deref(), Some("This view has no sorts"));
    }
}

#[tokio::test]
async fn a_failing_score_command_is_reported_and_keeps_the_listed_order() {
    let config = Config::with_views(
        "",
        &[(
            "v",
            r#"
default_sort = "used"

[list]
command = """printf 'beta\\nalpha\\n'"""

[sorts.used]
score = "echo broken >&2; exit 3"
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    drain_until(&mut app, |app| !app.errors.is_empty()).await;

    assert_eq!(shown(&app), ["beta", "alpha"]);
    assert!(app.errors[0].1.starts_with("sort `used`:"));
    assert!(app.errors[0].1.ends_with("broken"));
}

/// A list command that does the sorting: it logs the vars it was given,
/// then lists in that order the words holding `q`. Files beside the log
/// change how it goes: `hold` keeps it waiting, `fail` fails it, `partial`
/// prints a row before waiting, `spawn` has it start a child and wait,
/// once, and `short` has it leave out `bee`.
const SORTING_LIST: &str = r#"
printf '%s[%s]\n' "$order" "$q" >> "$dir/runs"
if [ -e "$dir/spawn" ]; then rm "$dir/spawn"; sleep 30 & echo $! > "$dir/child"; wait; fi
if [ -e "$dir/partial" ]; then echo ant; fi
while [ -e "$dir/hold" ]; do sleep 0.01; done
if [ -e "$dir/fail" ]; then echo broke >&2; exit 1; fi
words="bee ant cat"
if [ "$order" = up ]; then words="ant bee cat"; fi
if [ "$order" = down ]; then words="cat bee ant"; fi
for word in $words; do
  if [ -e "$dir/short" ] && [ $word = bee ]; then continue; fi
  case $word in *"$q"*) echo "$word";; esac
done
"#;

/// An app on view `v`, whose list command sorts by `order` and filters by
/// `q`. `view` goes in the view's table, and `list` in its list command's.
fn sorting_app(view: &str, list: &str) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().display();
    let config = Config::with_views(
        r#"
[keybindings]
"s" = "next_sort"
"S" = "sort_picker"
"u" = "unsort"
"=" = "filter"
"<Esc>" = "clear"
"#,
        &[
            (
                "v",
                &format!(
                    r#"
{view}

[vars]
order = ""
q = ""
tag = "plain"
dir = "{dir}"

[list]
{list}
command = '''{SORTING_LIST}'''

[sorts.up]
vars = {{ order = "up", tag = "upward" }}

[sorts.down]
vars = {{ order = "down" }}
label = "Z to A"

[sorts.name]
field = "name"

[sorts.reversed]
field = "name"
order = "desc"

[sorts.used]
score = 'echo "$order $tag" >> "$dir/scores"; printf "3 cat\n2 ant\n1 bee\n"'

[sorts."also down"]
vars = {{ order = "down" }}

[actions]
each = {{ run = 'echo {{{{name}}}} >> "$dir/ran"', mode = "background", run_on = "matching" }}
one = {{ run = 'echo "$order" >> "$dir/ran"', mode = "background" }}
ask = {{ run = 'true', confirm = '{{vars.order + "/" + vars.tag}}' }}
again = {{ view = "v" }}
there = {{ view = "v", with = {{ order = "down" }} }}
away = {{ view = "w" }}
hand = {{ view = "w", with = {{ got = '{{vars.order}}' }} }}
opened = {{ view = "v", with = {{ order = "down", tag = "given" }} }}
"#
                ),
            ),
            (
                "w",
                r#"
[vars]
order = "w"
got = ""

[list]
command = 'echo "$order:$got"'
"#,
            ),
        ],
    )
    .unwrap();
    let app = App::new(config, None, None);
    (app, temp)
}

/// The `order` and filter each run of the list command was given.
fn listings(temp: &tempfile::TempDir) -> Vec<String> {
    filters(temp)
}

fn var(app: &App, name: &str) -> String {
    let env = app.lists.shown().view().env();
    let (_, value) = env.into_iter().find(|(var, _)| var == name).unwrap();
    value
}

fn asked(app: &mut App) -> String {
    run_named(app, "ask");
    app.take_question()
}

#[tokio::test]
async fn a_vars_sort_lists_again_and_keeps_the_order_printed() {
    let (mut app, temp) = sorting_app("", "");
    open(&mut app).await;
    assert_eq!(shown(&app), ["bee", "ant", "cat"]);

    sort_by(&mut app, "down");
    listed(&mut app).await;
    assert_eq!(shown(&app), ["cat", "bee", "ant"]);
    assert_eq!(
        ui::bar::words(&app, ui::bar::Slot::Sort).as_deref(),
        Some("sort: Z to A")
    );

    // `s` cycles through them with the others.
    press(&mut app, KeyCode::Char('s'));
    assert_eq!(sort_name(&app), Some("name"));
    listed(&mut app).await;
    assert_eq!(shown(&app), ["ant", "bee", "cat"]);
    press(&mut app, KeyCode::Char('S'));
    assert_eq!(app.menu().unwrap().highlighted().unwrap().label, "name");
    assert_eq!(listings(&temp), ["[]", "down[]", "[]"]);
}

#[tokio::test]
async fn leaving_a_sort_puts_back_what_it_alone_set() {
    let (mut app, _temp) = sorting_app("", "");
    open(&mut app).await;
    let both = |app: &App| (var(app, "order"), var(app, "tag"));
    let expected = |order: &str, tag: &str| (order.to_string(), tag.to_string());

    sort_by(&mut app, "up");
    assert_eq!(both(&app), expected("up", "upward"));
    sort_by(&mut app, "down");
    assert_eq!(both(&app), expected("down", "plain"));
    sort_by(&mut app, "up");
    press(&mut app, KeyCode::Char('u'));
    assert_eq!(both(&app), expected("", "plain"));

    // What `with` gave is what comes back.
    run_named(&mut app, "opened");
    listed(&mut app).await;
    assert_eq!(both(&app), expected("down", "given"));
    sort_by(&mut app, "up");
    assert_eq!(both(&app), expected("up", "upward"));
    sort_by(&mut app, "name");
    assert_eq!(both(&app), expected("down", "given"));
    listed(&mut app).await;
}

#[tokio::test]
async fn only_a_change_of_values_lists_again() {
    let (mut app, temp) = sorting_app("", "");
    open(&mut app).await;

    for sort in ["name", "reversed", "name"] {
        sort_by(&mut app, sort);
        assert!(!app.lists.shown().view().listing, "{sort}");
    }
    sort_by(&mut app, "up");
    listed(&mut app).await;
    sort_by(&mut app, "up");
    assert!(
        !app.lists.shown().view().listing,
        "the sort in effect already"
    );
    sort_by(&mut app, "reversed");
    listed(&mut app).await;
    assert_eq!(listings(&temp), ["[]", "up[]", "[]"]);

    // Nor does a sort that sets what the vars hold already: what the view
    // was opened with, or what another sort set.
    run_named(&mut app, "opened");
    listed(&mut app).await;
    sort_by(&mut app, "down");
    assert!(!app.lists.shown().view().listing);
    sort_by(&mut app, "also down");
    assert!(!app.lists.shown().view().listing);
    assert_eq!(listings(&temp).len(), 4);
}

#[tokio::test]
async fn a_default_sort_with_vars_applies_to_the_first_listing() {
    let (mut app, temp) = sorting_app(r#"default_sort = "down""#, "");
    open(&mut app).await;
    assert_eq!(shown(&app), ["cat", "bee", "ant"]);
    assert_eq!(counts_of(&app), "3");
    assert_eq!(listings(&temp), ["down[]"]);
}

#[tokio::test]
async fn expressions_read_what_the_sort_set_and_other_views_dont_get_it() {
    let (mut app, temp) = sorting_app("", "");
    open(&mut app).await;
    sort_by(&mut app, "up");
    listed(&mut app).await;
    assert_eq!(asked(&mut app), "up/upward");
    run_named(&mut app, "one");
    assert_eq!(ran(&mut app, &temp).await, ["up"], "commands see it too");

    // Going to the same view, with nothing new, is going nowhere.
    run_named(&mut app, "again");
    assert!(app.lists.back().is_empty());
    assert_eq!(sort_name(&app), Some("up"));

    // A var of the same name isn't handed what the sort set,
    run_named(&mut app, "away");
    listed(&mut app).await;
    assert!(app.lists.shown().view().args.is_empty());
    assert_eq!(shown(&app), ["w:"]);

    // though an expression can ask for it.
    app.go_back();
    run_named(&mut app, "hand");
    listed(&mut app).await;
    assert_eq!(shown(&app), ["w:up"]);

    // Coming back shows the sort as it was left, running nothing.
    app.go_back();
    assert_eq!(sort_name(&app), Some("up"));
    assert_eq!(
        (var(&app, "order"), counts_of(&app)),
        ("up".into(), "3".into())
    );
    assert_eq!(shown(&app), ["ant", "bee", "cat"]);
    assert!(!app.lists.shown().view().listing);
    assert_eq!(listings(&temp), ["[]", "up[]"]);
}

#[tokio::test]
async fn what_a_view_was_opened_with_is_kept_whatever_the_sort_sets() {
    let (mut app, _temp) = sorting_app(r#"title = '{vars.order + ", " + vars.tag}'"#, "");
    open(&mut app).await;
    run_named(&mut app, "opened");
    listed(&mut app).await;
    sort_by(&mut app, "up");
    listed(&mut app).await;
    assert_eq!(
        ui::bar::view_title(&app),
        "up, upward",
        "the title says what is in effect"
    );
    let opened = [("order", "down"), ("tag", "given")];
    let opened = opened.map(|(var, value)| (var.to_string(), value.to_string()));
    assert_eq!(app.lists.shown().view().args, opened);
    assert_eq!(counts_of(&app), "3");

    run_named(&mut app, "away");
    assert!(
        app.lists.shown().view().args.is_empty(),
        "nothing carries over"
    );
    listed(&mut app).await;

    // The sort is no part of which view it is.
    app.go_back();
    assert_eq!(
        app.lists.shown().view().args[0],
        ("order".to_string(), "down".to_string())
    );
    run_named(&mut app, "opened");
    assert_eq!(sort_name(&app), Some("up"));
    assert_eq!(app.lists.back().len(), 1, "it went nowhere");
}

#[tokio::test]
async fn rows_listed_for_other_vars_are_outdated_until_replaced() {
    let (mut app, temp) = sorting_app("", "");
    open(&mut app).await;
    flag(&temp, "hold");
    sort_by(&mut app, "down");

    assert_eq!(shown(&app), ["bee", "ant", "cat"]);
    assert_eq!(counts_of(&app), "outdated │ 3");
    run_named(&mut app, "each");
    assert_eq!(app.notice.as_ref().unwrap().0, ROWS_OUTDATED);
    assert!(app.lists.shown().view().actions_running.is_empty());

    // Back to the vars they were listed with, they're current again.
    sort_by(&mut app, "name");
    assert_eq!(counts_of(&app), "3");
    run_named(&mut app, "each");
    assert_eq!(ran(&mut app, &temp).await, ["ant", "bee", "cat"]);

    sort_by(&mut app, "down");
    unflag(&temp, "hold");
    listed(&mut app).await;
    assert_eq!(counts_of(&app), "3");
    assert_eq!(shown(&app), ["cat", "bee", "ant"]);

    // A field sort orders the old rows, but they're still old ones.
    flag(&temp, "hold");
    sort_by(&mut app, "name");
    assert_eq!(shown(&app), ["ant", "bee", "cat"]);
    assert_eq!(counts_of(&app), "outdated │ 3");
    unflag(&temp, "hold");
    listed(&mut app).await;
    assert_eq!(counts_of(&app), "3");
}

#[tokio::test]
async fn a_failed_listing_leaves_a_vars_sort_outdated() {
    let (mut app, temp) = sorting_app("", "");
    open(&mut app).await;
    flag(&temp, "fail");
    sort_by(&mut app, "down");
    listed(&mut app).await;

    assert_eq!(shown(&app), ["bee", "ant", "cat"]);
    assert_eq!(counts_of(&app), "outdated │ 3");
    assert!(app.errors[0].1.contains("broke"));
    run_named(&mut app, "each");
    assert!(app.lists.shown().view().actions_running.is_empty());

    // Choosing it again tries nothing, and leaving it lists again.
    sort_by(&mut app, "down");
    assert!(!app.lists.shown().view().listing);
    unflag(&temp, "fail");
    sort_by(&mut app, "name");
    assert_eq!(counts_of(&app), "3");
    listed(&mut app).await;
    assert_eq!(listings(&temp), ["[]", "down[]", "[]"]);
}

#[tokio::test]
async fn part_of_a_list_a_sort_cut_off_isnt_current() {
    let (mut app, temp) = sorting_app("", "");
    flag(&temp, "partial");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    drain_until(&mut app, |app| !app.lists.shown().view().items.is_empty()).await;
    assert_eq!(app.lists.shown().rows_unsure(), Some(ROWS_PARTIAL));

    sort_by(&mut app, "down");
    assert_eq!(app.lists.shown().rows_unsure(), Some(ROWS_OUTDATED));
    sort_by(&mut app, "name");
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
async fn the_details_command_is_given_what_the_sort_set() {
    let details = r#"details = { command = 'printf "{\"by\":\"%s\"}" "$order"' }"#;
    let (mut app, _temp) = sorting_app(details, "");
    open(&mut app).await;
    sort_by(&mut app, "up");
    drain_until(&mut app, |app| {
        let by = |item: &crate::item::Item| item.text("by") == Some("up");
        !app.lists.shown().view().listing && app.lists.shown().view().items.iter().all(by)
    })
    .await;
}

#[tokio::test]
async fn going_to_the_same_view_with_what_the_sort_set_opens_another() {
    let (mut app, _temp) = sorting_app("", "");
    open(&mut app).await;
    sort_by(&mut app, "down");
    listed(&mut app).await;

    // What's on screen wasn't opened with it, whatever the sort set.
    run_named(&mut app, "there");
    assert_eq!(app.lists.back().len(), 1);
    assert_eq!(
        app.lists.shown().view().args,
        [("order".to_string(), "down".to_string())]
    );
    assert_eq!(sort_name(&app), None);
}

#[tokio::test]
async fn switching_sorts_stops_the_listing_in_progress() {
    let (mut app, temp) = sorting_app("", "");
    flag(&temp, "spawn");
    app.lists.shown_mut().load();
    let child = || std::fs::read_to_string(temp.path().join("child")).unwrap_or_default();
    drain_until(&mut app, |_| child().ends_with('\n')).await;
    let child: i32 = child().trim().parse().unwrap();

    // Each cancels the one before, leaving nothing of it behind.
    for sort in ["up", "down", "up", "down"] {
        sort_by(&mut app, sort);
    }
    drain_until(&mut app, |_| !alive(child)).await;
    listed(&mut app).await;
    assert_eq!(shown(&app), ["cat", "bee", "ant"]);
    assert!(app.lists.shown().rows_unsure().is_none());
    assert!(app.errors.is_empty());
}

#[tokio::test]
async fn the_cursor_and_selection_follow_a_vars_sort_as_they_do_a_reload() {
    let (mut app, temp) = sorting_app("", "");
    open(&mut app).await;
    sort_by(&mut app, "down");
    assert_eq!(
        app.lists.shown().current_item().unwrap().id,
        "bee",
        "the old top row"
    );
    listed(&mut app).await;
    assert_eq!(
        app.lists.shown().current_item().unwrap().id,
        "cat",
        "the new one"
    );

    // A cursor that was moved stays on its item,
    app.lists.shown_mut().step(1);
    app.lists.shown_mut().toggle_select();
    sort_by(&mut app, "up");
    listed(&mut app).await;
    assert_eq!(app.lists.shown().current_item().unwrap().id, "bee");
    assert!(app.lists.shown().view().selected.contains("bee"));

    // and what isn't listed any more stays selected, with the copy it has.
    flag(&temp, "short");
    sort_by(&mut app, "down");
    listed(&mut app).await;
    assert!(app.lists.shown().view().selected.contains("bee"));
    assert_eq!(app.lists.shown().hidden_selected(), 1);
}

#[tokio::test]
async fn a_vars_sort_and_the_listed_filter_each_keep_the_other() {
    let (mut app, temp) = sorting_app("", r#"filter_var = "q""#);
    open(&mut app).await;
    sort_by(&mut app, "down");
    listed(&mut app).await;
    filter_by(&mut app, "a");
    listed(&mut app).await;
    assert_eq!(shown(&app), ["cat", "ant"]);
    sort_by(&mut app, "up");
    listed(&mut app).await;
    assert_eq!(shown(&app), ["ant", "cat"]);
    press(&mut app, KeyCode::Char('u'));
    listed(&mut app).await;
    assert_eq!(app.lists.shown().filter_text(), "a");
    assert_eq!(listings(&temp), ["[]", "down[]", "down[a]", "up[a]", "[a]"]);

    // Either one makes rows outdated, and both must be theirs again.
    flag(&temp, "hold");
    sort_by(&mut app, "down");
    filter_by(&mut app, "");
    sort_by(&mut app, "name");
    assert!(app.lists.shown().rows_unsure().is_some());
    filter_by(&mut app, "a");
    assert!(app.lists.shown().rows_unsure().is_none());
    unflag(&temp, "hold");
    listed(&mut app).await;
}

#[tokio::test]
async fn a_local_filter_ranks_the_rows_a_vars_sort_listed() {
    let (mut app, temp) = sorting_app(r#"default_sort = "down""#, "");
    open(&mut app).await;
    filter_by(&mut app, "t");
    assert_eq!(shown(&app), ["cat", "ant"], "ties keep the order listed");
    filter_by(&mut app, "a");
    assert_eq!(shown(&app), ["ant", "cat"], "the best match comes first");
    assert_eq!(listings(&temp), ["down[]"]);
}

#[tokio::test]
async fn a_score_command_runs_once_per_switch_with_the_vars_in_effect() {
    let (mut app, temp) = sorting_app("", "");
    open(&mut app).await;
    let scored = || std::fs::read_to_string(temp.path().join("scores")).unwrap_or_default();
    let settled =
        |app: &App| !app.lists.shown().view().listing && app.lists.shown().view().scoring.is_none();

    for expected in [
        // From a sort that changes no vars,
        " plain\n",
        // and from one that does, which lists again.
        " plain\n plain\n",
    ] {
        sort_by(&mut app, "used");
        drain_until(&mut app, settled).await;
        assert_eq!(scored(), expected);
        assert_eq!(shown(&app), ["bee", "ant", "cat"]);
        sort_by(&mut app, "up");
        drain_until(&mut app, settled).await;
        assert_eq!(scored(), expected);
    }

    // A view opened on other values scores with them.
    run_named(&mut app, "opened");
    drain_until(&mut app, settled).await;
    sort_by(&mut app, "used");
    drain_until(&mut app, settled).await;
    assert_eq!(scored(), " plain\n plain\ndown given\n");
}

/// Prints two rows out of order, then the rest once `hold` is gone.
const OUT_OF_ORDER: &str =
    r#"echo c; echo a; while [ -e "$dir/hold" ]; do sleep 0.01; done; echo b"#;

/// Prints all its rows out of order at once.
const UNSORTED: &str = r"printf 'c\na\nb\n'";

/// Sorts by name from the start.
const BY_NAME: &str = r#"default_sort = "name"
sorts.name = { field = "name" }"#;

/// Sorts from the start by scores that come once `scores` is gone, which
/// order the rows `b`, `c`, `a`. The command leaves its process behind to be
/// asked after. It has a sort by name besides.
const BY_SCORE: &str = r#"default_sort = "used"
sorts.used = { score = 'echo $$ > "$dir/processes"; while [ -e "$dir/scores" ]; do sleep 0.01; done; printf "1 a\n3 b\n2 c\n"', order = "desc" }
sorts.name = { field = "name" }"#;

/// An app whose list has ended while its scores are still to come.
async fn awaiting_scores() -> (App, tempfile::TempDir) {
    let (mut app, temp) = list_app_with(UNSORTED, BY_SCORE, "");
    flag(&temp, "scores");
    app.lists.shown_mut().load();
    drain_until(&mut app, |app| {
        !app.lists.shown().view().listing && temp.path().join("processes").exists()
    })
    .await;
    (app, temp)
}

#[tokio::test]
async fn a_sorted_view_shows_no_rows_until_its_list_has_ended() {
    let details = format!("{BY_NAME}\ndetails = {{ command = 'echo {{}}' }}");
    let (mut app, temp) = list_app_with(OUT_OF_ORDER, &details, "");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    loaded(&mut app, 2).await;
    assert!(shown(&app).is_empty());
    assert!(app.lists.shown().view().details_running.is_empty());
    assert!(app.activity().unwrap().ends_with("Loading v... (2 found)"));
    assert!(screen(&mut app).contains("Loading v..."));

    // Listing an empty view again waits just the same.
    app.dispatch_action(Action::Reload);
    loaded(&mut app, 2).await;
    assert!(shown(&app).is_empty());

    unflag(&temp, "hold");
    listed(&mut app).await;
    assert_eq!(shown(&app), ["a", "b", "c"]);
    assert_eq!(current(&app), "a");
    assert!(!app.lists.shown().loading());
}

#[tokio::test]
async fn a_view_sorted_by_scores_shows_no_rows_until_they_are_in() {
    let (mut app, temp) = awaiting_scores().await;
    assert!(shown(&app).is_empty());
    assert!(app.lists.shown().loading());
    assert!(screen(&mut app).contains("Loading v..."));
    type_keys(&mut app, "/a");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.live_notice(), Some("No match below in 0 loaded rows"));

    unflag(&temp, "scores");
    drain_until(&mut app, |app| !app.lists.shown().loading()).await;
    assert_eq!(shown(&app), ["b", "c", "a"]);
    assert_eq!(current(&app), "b");
}

#[tokio::test]
async fn scores_that_come_before_the_list_has_ended_show_nothing_yet() {
    let (mut app, temp) = list_app_with(OUT_OF_ORDER, BY_SCORE, "");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    drain_until(&mut app, |app| {
        app.lists.shown().view().loaded() == 2 && app.lists.shown().view().scoring.is_none()
    })
    .await;
    assert!(shown(&app).is_empty());

    unflag(&temp, "hold");
    listed(&mut app).await;
    assert_eq!(shown(&app), ["b", "c", "a"]);
}

#[tokio::test]
async fn leaving_the_sort_while_waiting_shows_what_has_come_and_another_sort_waits() {
    let (mut app, temp) = list_app_with(OUT_OF_ORDER, BY_SCORE, "");
    flag(&temp, "hold");
    flag(&temp, "scores");
    app.lists.shown_mut().load();
    loaded(&mut app, 2).await;

    sort_by(&mut app, "name");
    app.drain_status();
    assert!(shown(&app).is_empty());

    app.lists.shown_mut().apply_sort(None);
    assert_eq!(shown(&app), ["c", "a"]);
}

#[tokio::test]
async fn a_sort_that_needs_no_scores_shows_a_list_that_has_ended() {
    let (mut app, _temp) = awaiting_scores().await;
    sort_by(&mut app, "name");
    assert_eq!(shown(&app), ["a", "b", "c"]);
    assert!(!app.lists.shown().loading());
}

#[tokio::test]
async fn escape_while_a_sorted_list_loads_shows_what_has_come_in_order() {
    let (mut app, temp) = list_app_with(OUT_OF_ORDER, BY_NAME, "");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    loaded(&mut app, 2).await;

    press(&mut app, KeyCode::Esc);
    assert_eq!(shown(&app), ["a", "c"]);
    assert_eq!(counts_of(&app), "2+");
    assert!(!app.lists.shown().loading());
}

#[tokio::test]
async fn escape_while_scores_are_awaited_gives_up_on_them() {
    let (mut app, temp) = awaiting_scores().await;
    let scoring = list_processes(&temp);

    press(&mut app, KeyCode::Esc);
    assert_eq!(shown(&app), ["c", "a", "b"]);
    assert_eq!(app.lists.shown().view().scoring_name(), None);
    assert!(!app.lists.shown().loading());
    ended(&mut app, scoring).await;
    assert_eq!(shown(&app), ["c", "a", "b"]);
}

#[tokio::test]
async fn escape_before_the_list_and_the_scores_are_in_gives_up_on_both() {
    let (mut app, temp) = list_app_with(OUT_OF_ORDER, BY_SCORE, "");
    flag(&temp, "hold");
    flag(&temp, "scores");
    app.lists.shown_mut().load();
    loaded(&mut app, 2).await;

    press(&mut app, KeyCode::Esc);
    assert_eq!(shown(&app), ["c", "a"]);
    assert_eq!(app.lists.shown().view().scoring_name(), None);
    assert!(!app.lists.shown().loading());
}

#[tokio::test]
async fn a_sorted_list_that_fails_part_way_shows_what_it_printed() {
    let (mut app, _temp) = list_app_with("echo c; echo a; exit 1", BY_NAME, "");
    app.lists.shown_mut().load();
    listed(&mut app).await;
    assert_eq!(shown(&app), ["a", "c"]);
    assert_eq!(app.errors.len(), 1);
}

#[tokio::test]
async fn a_row_to_put_the_cursor_on_is_kept_while_scores_are_awaited() {
    let (mut app, temp) = list_app_with(UNSORTED, BY_SCORE, "");
    flag(&temp, "scores");
    app.lists.shown_mut().place_cursor("c".into());
    app.lists.shown_mut().load();
    listed(&mut app).await;

    unflag(&temp, "scores");
    drain_until(&mut app, |app| !app.lists.shown().loading()).await;
    assert_eq!(current(&app), "c");
}

#[tokio::test]
async fn a_view_left_while_waiting_goes_on_waiting_or_is_ready_on_return() {
    let (mut app, temp) = list_app_with(OUT_OF_ORDER, BY_NAME, "");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    loaded(&mut app, 2).await;

    run_named(&mut app, "away");
    app.go_back();
    app.drain_status();
    assert!(shown(&app).is_empty());

    run_named(&mut app, "away");
    unflag(&temp, "hold");
    drain_until(&mut app, |app| {
        app.lists.all().all(|list| !list.view().listing)
    })
    .await;
    app.go_back();
    assert_eq!(shown(&app), ["a", "b", "c"]);
}

#[tokio::test]
async fn a_list_that_names_the_same_rows_over_and_over_doesnt_pile_them_up() {
    let list = r#"i=0; while [ $i -lt 500 ]; do echo c; echo a; i=$((i+1)); done; echo b
while [ -e "$dir/hold" ]; do sleep 0.01; done"#;
    let (mut app, temp) = list_app_with(list, BY_NAME, "");
    flag(&temp, "hold");
    app.lists.shown_mut().load();
    loaded(&mut app, 3).await;
    let unplaced = app.lists.shown().unplaced().len();
    assert!(unplaced <= 6, "{unplaced}");

    unflag(&temp, "hold");
    listed(&mut app).await;
    assert_eq!(shown(&app), ["a", "b", "c"]);
}

#[tokio::test]
async fn a_score_command_that_fails_after_the_list_ended_shows_the_rows() {
    let sort = r#"default_sort = "used"
sorts.used = { score = 'while [ -e "$dir/scores" ]; do sleep 0.01; done; exit 1' }"#;
    let (mut app, temp) = list_app_with(UNSORTED, sort, "");
    flag(&temp, "scores");
    app.lists.shown_mut().load();
    listed(&mut app).await;
    assert!(shown(&app).is_empty());

    unflag(&temp, "scores");
    drain_until(&mut app, |app| !app.errors.is_empty()).await;
    assert_eq!(shown(&app), ["c", "a", "b"]);
    assert!(!app.lists.shown().loading());
}
