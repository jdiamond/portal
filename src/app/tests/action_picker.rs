use super::*;

fn handed_off(temp: &tempfile::TempDir) -> String {
    std::fs::read_to_string(temp.path().join("handoff")).unwrap()
}

#[tokio::test]
async fn enter_runs_the_default_action() {
    let (mut app, temp) = listed_menu_app(r#"default_action = "remove""#).await;

    press(&mut app, KeyCode::Enter);

    assert!(handed_off(&temp).ends_with("echo rm 'alpha'\n"));
}

#[tokio::test]
async fn enter_without_a_default_action_opens_the_menu() {
    let (mut app, temp) = listed_menu_app("").await;

    press(&mut app, KeyCode::Enter);

    assert!(app.running);
    assert_eq!(
        offered(&app)[..3],
        [
            ("Upgrade".into(), "u".into()),
            ("remove".into(), String::new()),
            ("remove_all".into(), "U".into()),
        ]
    );
    let menu = app.menu().unwrap();
    assert_eq!(menu.active_tab, 3, "All opens");
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert!(handed_off(&temp).ends_with("echo rm 'alpha'\n"));
}

#[tokio::test]
async fn a_view_without_actions_opens_the_action_picker_on_all_with_reload_in_view() {
    let config = Config::with_views(
        r#"
[keybindings]
"<Enter>" = "default_action"
"a" = "action_picker"
"#,
        &[(
            "v",
            r#"
[list]
command = "echo alpha"
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;

    press(&mut app, KeyCode::Enter);
    assert!(
        app.menu().is_none(),
        "Enter still does nothing without actions"
    );

    press(&mut app, KeyCode::Char('a'));
    let menu = app.menu().expect("the action picker opened");
    assert_eq!(menu.active_tab, 3, "All opens");
    assert_eq!(
        menu.tabs.iter().map(|tab| tab.label).collect::<Vec<_>>(),
        ["Item", "View", "Global", "All"]
    );
    assert_eq!(
        offered(&app)[0],
        ("Reload everything".into(), String::new())
    );
    assert!(
        offered(&app)
            .iter()
            .any(|(label, _)| label == "Reload everything"),
        "Reload moved from Item to View, so All still offers it"
    );
    assert!(
        offered(&app)
            .iter()
            .all(|(label, _)| !label.contains("Refresh")),
        "All also hides refresh entries without details"
    );

    cycle_to_tab(&mut app, "View");
    assert_eq!(
        offered(&app),
        [
            ("Reload everything".into(), String::new()),
            ("Next sort".into(), String::new()),
            ("Choose sort".into(), String::new()),
            ("Clear the sort".into(), String::new()),
            ("Toggle selection".into(), String::new()),
            ("Select a range".into(), String::new()),
            ("Show selected only".into(), String::new()),
            ("Clear the selection".into(), String::new()),
            ("Search forward".into(), String::new()),
            ("Search backward".into(), String::new()),
            ("Next match".into(), String::new()),
            ("Previous match".into(), String::new()),
            ("Clear the search".into(), String::new()),
            ("Filter items".into(), String::new()),
            ("Clear the filter".into(), String::new()),
            ("Clear filter and search".into(), String::new()),
            ("Navigate down".into(), String::new()),
            ("Navigate up".into(), String::new()),
            ("Jump to top".into(), String::new()),
            ("Jump to bottom".into(), String::new()),
        ]
    );
    assert!(
        offered(&app)
            .iter()
            .all(|(label, _)| !label.contains("Refresh")),
        "refresh entries are hidden without details"
    );
    let menu = app.menu().unwrap();
    let reload = menu
        .visible()
        .into_iter()
        .find(|entry| entry.label == "Reload everything")
        .unwrap();
    assert!(matches!(reload.target, MenuTarget::Action(Action::Reload)));
}

#[tokio::test]
async fn the_action_picker_tabs_split_item_view_global_and_all_in_order() {
    let (mut app, _temp) = listed_menu_app(r#"default_action = "remove""#).await;
    let expected = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(label, keys)| (label.to_string(), keys.to_string()))
            .collect()
    };

    press(&mut app, KeyCode::Char('a'));
    let menu = app.menu().unwrap();
    assert_eq!(
        menu.tabs.iter().map(|tab| tab.label).collect::<Vec<_>>(),
        ["Item", "View", "Global", "All"]
    );
    assert_eq!(menu.active_tab, 3, "All opens, with an item too");
    assert_eq!(offered(&app)[0], ("remove".into(), "<Enter>".into()));

    cycle_to_tab(&mut app, "Item");
    let item = expected(&[("remove", "<Enter>"), ("Upgrade", "u"), ("remove_all", "U")]);
    assert_eq!(offered(&app), item);

    cycle_to_tab(&mut app, "View");
    let view = expected(&[
        ("Reload everything", ""),
        ("Next sort", ""),
        ("Choose sort", ""),
        ("Clear the sort", ""),
        ("Toggle selection", ""),
        ("Select a range", ""),
        ("Show selected only", ""),
        ("Clear the selection", ""),
        ("Search forward", ""),
        ("Search backward", ""),
        ("Next match", ""),
        ("Previous match", ""),
        ("Clear the search", ""),
        ("Filter items", ""),
        ("Clear the filter", ""),
        ("Clear filter and search", ""),
        ("Navigate down", ""),
        ("Navigate up", ""),
        ("Jump to top", ""),
        ("Jump to bottom", ""),
    ]);
    assert_eq!(offered(&app), view);

    cycle_to_tab(&mut app, "Global");
    let global = expected(&[
        ("Choose view", ""),
        ("Back to the last view", ""),
        ("Forward again", ""),
        ("Choose theme", ""),
        ("Toggle filtering on Enter", ""),
        ("Toggle help", ""),
        ("Show error log", ""),
        ("Quit", ""),
    ]);
    assert_eq!(offered(&app), global);

    cycle_to_tab(&mut app, "All");
    let all: Vec<_> = item.into_iter().chain(view).chain(global).collect();
    assert_eq!(offered(&app), all, "All lists Item, then View, then Global");
}

#[test]
fn the_action_picker_keeps_the_refresh_key_hint_at_40_columns() {
    let config = Config::with_views(
        r#"
[keybindings]
"a" = "action_picker"
"R" = "refresh"
"#,
        &[(
            "v",
            r#"
[list]
command = "true"

[details]
command = "true"
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "View");
    assert!(
        offered(&app)
            .iter()
            .any(|(label, keys)| label == "Refresh details" && keys == "R"),
        "the live keymap binds Refresh to R"
    );

    let screen = |width: u16| {
        use ratatui::Terminal;
        let mut terminal = Terminal::new(TestBackend::new(width, 20)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..20)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    let at_40 = screen(40);
    let line = at_40
        .lines()
        .find(|line| line.contains("Refresh details"))
        .unwrap_or_else(|| panic!("the View tab entry is shown:\n{at_40}"));
    assert!(
        line.contains("Refresh details  R"),
        "the label and R key hint fit at 40 columns:\n{at_40}"
    );

    let wide = screen(70);
    assert!(
        wide.contains("Refresh details  R"),
        "wide terminals show the whole entry:\n{wide}"
    );

    let narrow = screen(20);
    assert!(
        narrow.contains('…') && narrow.contains("…  R"),
        "narrower popups ellipsize the label but keep the key hint:\n{narrow}"
    );
}

#[tokio::test]
async fn the_view_tab_hides_refresh_entries_without_details_and_shows_them_with_details() {
    for (details, expect_refresh) in [("", false), ("[details]\ncommand = \"true\"\n", true)] {
        let config = Config::with_views(
            r#"
[keybindings]
"a" = "action_picker"
"r" = "refresh_current"
"R" = "refresh"
"#,
            &[(
                "v",
                &format!(
                    r#"
[list]
command = "echo alpha"
{details}
"#
                ),
            )],
        )
        .unwrap();
        let mut app = App::new(config, None, None);
        finish_list(&mut app).await;
        press(&mut app, KeyCode::Char('a'));
        cycle_to_tab(&mut app, "View");
        let labels: Vec<String> = offered(&app).into_iter().map(|(label, _)| label).collect();
        assert!(labels.contains(&"Reload everything".to_string()));
        assert_eq!(
            labels.contains(&"Refresh details".to_string()),
            expect_refresh
        );
        assert_eq!(
            labels.contains(&"Refresh this item".to_string()),
            expect_refresh
        );
    }
}

#[tokio::test]
async fn a_then_enter_runs_the_default_item_action() {
    let (mut app, temp) = listed_menu_app(r#"default_action = "remove""#).await;
    press(&mut app, KeyCode::Char('a'));
    assert_eq!(app.menu().unwrap().active_tab, 3);
    assert_eq!(offered(&app)[0], ("remove".into(), "<Enter>".into()));

    press(&mut app, KeyCode::Enter);
    assert!(app.menu().is_none());
    assert!(handed_off(&temp).ends_with("echo rm 'alpha'\n"));
}

#[tokio::test]
async fn an_empty_list_opens_the_action_picker_on_all_without_item_actions() {
    let config = Config::with_views(
        r#"
[keybindings]
"a" = "action_picker"
"l" = { run = "lazygit" }
"#,
        &[(
            "empty",
            r#"
label = "Empty View"

[list]
command = "true"

[actions]
open = { run = "true", help = "Open" }
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    assert!(app.lists.shown().view().items.is_empty());

    press(&mut app, KeyCode::Char('a'));
    let menu = app.menu().expect("the action picker opened");
    assert_eq!(menu.heading, "Empty View");
    assert_eq!(menu.active_tab, 3, "All opens");
    let labels: Vec<String> = menu
        .visible()
        .into_iter()
        .map(|entry| entry.label.clone())
        .collect();
    assert_eq!(labels[0], "Reload everything");
    assert!(!labels.contains(&"Open".to_string()));
    assert!(
        !labels.contains(&"lazygit".to_string()),
        "its key does nothing without an item"
    );

    cycle_to_tab(&mut app, "Item");
    assert!(app.menu().unwrap().visible().is_empty());
}

#[tokio::test]
async fn cycling_action_picker_tabs_keeps_the_query_and_resets_selection() {
    let (mut app, _temp) = listed_menu_app(r#"default_action = "remove""#).await;
    press(&mut app, KeyCode::Char('a'));
    type_keys(&mut app, "o");
    let menu = app.menu().unwrap();
    assert_eq!((menu.active_tab, menu.query.as_str()), (3, "o"));
    assert_eq!(menu.selected, 0);
    assert!(menu.visible().len() > 1);

    press(&mut app, KeyCode::Down);
    assert_eq!(app.menu().unwrap().selected, 1);

    press(&mut app, KeyCode::Tab);
    let menu = app.menu().unwrap();
    assert_eq!(menu.active_tab, 0, "forward from All wraps to Item");
    assert_eq!(menu.query, "o", "the typed query stays");
    assert_eq!(menu.selected, 0, "the selection goes back to the top");
    assert!(menu.visible().len() > 1);

    press(&mut app, KeyCode::Down);
    assert_eq!(app.menu().unwrap().selected, 1);
    press(&mut app, KeyCode::BackTab);
    let menu = app.menu().unwrap();
    assert_eq!(menu.active_tab, 3, "backward from Item wraps to All");
    assert_eq!(menu.query, "o");
    assert_eq!(menu.selected, 0);

    app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::SHIFT));
    let menu = app.menu().unwrap();
    assert_eq!(menu.active_tab, 2, "Shift+Tab goes backward");
    assert_eq!(menu.query, "o");
    assert_eq!(menu.selected, 0);
}

#[tokio::test]
async fn unsort_is_offered_in_view_with_no_key_and_runs_from_the_picker() {
    let config = Config::with_views(
        r#"
[keybindings]
"a" = "action_picker"
"s" = "next_sort"
"S" = "sort_picker"
"#,
        &[(
            "v",
            r#"
default_sort = "name"

[list]
command = "printf 'beta\\nalpha\\n'"

[sorts.name]
field = "name"
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    assert_eq!(sort_name(&app), Some("name"));
    assert_eq!(shown(&app), ["alpha", "beta"]);

    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "View");
    let menu = app.menu().unwrap();
    let entry = |label: &str| {
        menu.visible()
            .into_iter()
            .find(|entry| entry.label == label)
            .unwrap_or_else(|| panic!("{label} is offered"))
    };
    assert_eq!(entry("Next sort").keys, "s");
    assert_eq!(entry("Choose sort").keys, "S");
    let unsort = entry("Clear the sort");
    assert_eq!(unsort.keys, "", "unbound actions have no key hint");
    assert!(matches!(unsort.target, MenuTarget::Action(Action::Unsort)));

    type_keys(&mut app, "clear the sort");
    assert_eq!(offered(&app), [("Clear the sort".into(), String::new())]);
    press(&mut app, KeyCode::Enter);
    assert!(app.menu().is_none());
    assert_eq!(sort_name(&app), None);
    assert_eq!(shown(&app), ["beta", "alpha"]);
}

#[test]
fn built_in_action_picker_entries_show_keys_from_the_live_keymap() {
    let config = Config::with_views(
        r#"
[keybindings]
"a" = "action_picker"
"v" = "view_picker"
"t" = "theme_picker"
"?" = "help"
"q" = "quit"
"s" = "next_sort"
"S" = "sort_picker"
"r" = "refresh_current"
"R" = "refresh"
"#,
        &[(
            "v",
            r#"
[list]
command = "true"

[details]
command = "true"
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    app.lists
        .shown_mut()
        .keymap_mut()
        .insert(keymap::parse_key("<C-e>").unwrap(), Action::ShowErrors);

    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "View");
    assert_eq!(
        offered(&app),
        [
            ("Reload everything".into(), String::new()),
            ("Refresh details".into(), "R".into()),
            ("Refresh this item".into(), "r".into()),
            ("Next sort".into(), "s".into()),
            ("Choose sort".into(), "S".into()),
            ("Clear the sort".into(), String::new()),
            ("Toggle selection".into(), String::new()),
            ("Select a range".into(), String::new()),
            ("Show selected only".into(), String::new()),
            ("Clear the selection".into(), String::new()),
            ("Search forward".into(), String::new()),
            ("Search backward".into(), String::new()),
            ("Next match".into(), String::new()),
            ("Previous match".into(), String::new()),
            ("Clear the search".into(), String::new()),
            ("Filter items".into(), String::new()),
            ("Clear the filter".into(), String::new()),
            ("Clear filter and search".into(), String::new()),
            ("Navigate down".into(), String::new()),
            ("Navigate up".into(), String::new()),
            ("Jump to top".into(), String::new()),
            ("Jump to bottom".into(), String::new()),
        ]
    );

    cycle_to_tab(&mut app, "Global");
    assert_eq!(
        offered(&app),
        [
            ("Choose view".into(), "v".into()),
            ("Back to the last view".into(), String::new()),
            ("Forward again".into(), String::new()),
            ("Choose theme".into(), "t".into()),
            ("Toggle filtering on Enter".into(), String::new()),
            ("Toggle help".into(), "?".into()),
            ("Show error log".into(), "<C-e>".into()),
            ("Quit".into(), "q".into()),
        ]
    );
}

#[tokio::test]
async fn reload_in_the_view_tab_runs_from_the_picker() {
    let temp = tempfile::tempdir().unwrap();
    let list = temp.path().join("list");
    std::fs::write(&list, "one\n").unwrap();
    let config = Config::with_views(
        r#"
[keybindings]
"a" = "action_picker"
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
    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "View");
    type_keys(&mut app, "everything");
    assert_eq!(offered(&app), [("Reload everything".into(), String::new())]);
    press(&mut app, KeyCode::Enter);
    assert!(app.menu().is_none());
    finish_list(&mut app).await;
    assert_eq!(shown(&app), ["two"]);
}

#[tokio::test]
async fn a_global_action_runs_from_the_action_picker() {
    let (mut app, _temp) = listed_menu_app("").await;
    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "Global");
    type_keys(&mut app, "toggle help");
    assert_eq!(offered(&app), [("Toggle help".into(), String::new())]);
    press(&mut app, KeyCode::Enter);
    assert!(app.menu().is_none());
    assert!(app.help().is_some());

    press(&mut app, KeyCode::Esc);
    assert!(app.help().is_none());
}

#[tokio::test]
async fn another_picker_opened_from_the_action_picker_replaces_it_cleanly() {
    let config = Config::with_views(
        r#"
[keybindings]
"a" = "action_picker"
"v" = "view_picker"
"t" = "theme_picker"
"S" = "sort_picker"
"#,
        &[(
            "v",
            r#"
[list]
command = "printf 'beta\\nalpha\\n'"

[sorts.name]
label = "A to Z"
field = "name"
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;

    // Choose view from the action picker: the view picker replaces it.
    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "Global");
    type_keys(&mut app, "choose view");
    assert_eq!(offered(&app), [("Choose view".into(), "v".into())]);
    press(&mut app, KeyCode::Enter);
    let menu = app.menu().expect("the view picker opened");
    assert_eq!(menu.heading, "Views");
    assert_eq!(menu.active_tab, 2);
    assert!(menu.query.is_empty());
    assert_eq!(
        menu.tabs.iter().map(|tab| tab.label).collect::<Vec<_>>(),
        ["Yours", "Built-in", "All"]
    );
    press(&mut app, KeyCode::Esc);
    assert!(app.menu().is_none());

    // Choose theme: the theme picker opens and previews, then Esc returns.
    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "Global");
    type_keys(&mut app, "choose theme");
    press(&mut app, KeyCode::Enter);
    let menu = app.menu().expect("the theme picker opened");
    assert_eq!(menu.heading, "Themes");
    assert_eq!(menu.active_tab, 0);
    assert!(menu.query.is_empty());
    assert_eq!(app.theme_before_picker.as_deref(), Some("default"));
    press(&mut app, KeyCode::Down);
    assert_eq!(app.theme_name, "catppuccin-frappe");
    press(&mut app, KeyCode::Esc);
    assert!(app.menu().is_none());
    assert_eq!(app.theme_name, "default");

    // Choose sort: the sort picker opens and applies the choice.
    press(&mut app, KeyCode::Char('a'));
    cycle_to_tab(&mut app, "View");
    type_keys(&mut app, "choose sort");
    press(&mut app, KeyCode::Enter);
    let menu = app.menu().expect("the sort picker opened");
    assert_eq!(menu.heading, "Sorts");
    assert_eq!(menu.active_tab, 0);
    assert!(menu.query.is_empty());
    assert_eq!(offered(&app), [("A to Z".into(), String::new())]);
    press(&mut app, KeyCode::Enter);
    assert!(app.menu().is_none());
    assert_eq!(sort_name(&app), Some("name"));
}

#[tokio::test]
async fn the_menu_lists_the_default_first_and_narrows_as_you_type() {
    let (mut app, temp) = listed_menu_app(r#"default_action = "remove""#).await;

    app.handle_key(KeyEvent::new(
        KeyCode::Enter,
        crossterm::event::KeyModifiers::SHIFT,
    ));
    assert_eq!(offered(&app)[0], ("remove".into(), "<Enter>".into()));

    // Letters filter, even ones bound to commands such as quit.
    for c in "upg".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    assert_eq!(offered(&app), [("Upgrade".into(), "u".into())]);

    press(&mut app, KeyCode::Enter);
    assert!(app.menu().is_none());
    assert!(handed_off(&temp).ends_with("echo up 'alpha'\n"));
}

#[tokio::test]
async fn escape_closes_the_menu_without_running_anything() {
    let (mut app, temp) = listed_menu_app("").await;

    press(&mut app, KeyCode::Char('a'));
    press(&mut app, KeyCode::Esc);

    assert!(app.menu().is_none());
    assert!(app.running);
    assert!(!temp.path().join("handoff").exists());
}

#[tokio::test]
async fn every_built_in_is_listed_except_the_two_the_picker_covers() {
    let config = Config::with_views(
        "",
        &[(
            "v",
            r#"
[list]
command = "echo alpha"
[details]
command = "true"
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    app.open_action_picker();

    let menu = app.menu().unwrap();
    for (name, action, group) in keymap::BUILTINS {
        let listed = menu
            .visible()
            .into_iter()
            .filter(|entry| matches!(&entry.target, MenuTarget::Action(other) if other == action))
            .count();
        assert_eq!(listed, usize::from(group.is_some()), "{name}");
    }
    let left_out: Vec<&str> = keymap::BUILTINS
        .iter()
        .filter(|(.., group)| group.is_none())
        .map(|(name, ..)| *name)
        .collect();
    assert_eq!(left_out, ["default_action", "action_picker"]);
}

/// The default keys, with commands bound straight to more of them, and a
/// view whose own keys add to and override those.
fn every_kind_of_key(default: &str) -> App {
    let defaults = include_str!("../../../config/defaults.toml");
    let config = Config::with_views(
        &format!(
            r#"
{defaults}
"z" = "open"
"l" = {{ run = "lazygit" }}
"O" = {{ run = "open .", mode = "background" }}
"<C-o>" = {{ run = "open .", mode = "background" }}
"m" = {{ run = "echo one\necho two" }}
"#
        ),
        &[
            (
                "v",
                &format!(
                    r#"
{default}

[list]
command = "echo alpha"

[details]
command = "true"

[actions]
up = {{ view = "w", help = "Go up" }}
open = {{ run = "true", mode = "handoff" }}

[keybindings]
"h" = "up"
"o" = "open"
"q" = "open"
"L" = "reload"
"s" = {{ run = "echo view" }}
"#
                ),
            ),
            (
                "w",
                r#"
[list]
command = "true"
"#,
            ),
        ],
    )
    .unwrap();
    App::new(config, None, None)
}

/// The keys bound for the view on screen that the action picker doesn't
/// list.
fn keys_not_in_picker(app: &mut App) -> std::collections::BTreeSet<String> {
    let mut missing: std::collections::BTreeSet<String> = app
        .lists
        .shown()
        .keymap()
        .keys()
        .map(keymap::key_display)
        .collect();
    app.open_action_picker();
    for (_, keys) in offered(app) {
        for key in keys.split(" / ") {
            missing.remove(key);
        }
    }
    missing
}

#[tokio::test]
async fn every_bound_key_is_in_the_picker_and_each_thing_is_listed_once() {
    let mut app = every_kind_of_key(r#"default_action = "open""#);
    finish_list(&mut app).await;

    // Only the keys that open the picker.
    assert_eq!(
        keys_not_in_picker(&mut app),
        ["<S-Enter>", "a"].map(String::from).into()
    );
    cycle_to_tab(&mut app, "Item");
    let item = [
        ("open", "o / q / z / <Enter>"),
        ("Go up", "h"),
        ("echo one echo two", "m"),
        ("echo view", "s"),
        ("lazygit", "l"),
        ("open . (bg)", "O / <C-o>"),
    ];
    assert_eq!(
        offered(&app),
        item.map(|(label, keys)| (label.to_string(), keys.to_string()))
    );
}

#[tokio::test]
async fn without_a_default_action_its_key_opens_the_picker_and_is_left_out() {
    let mut app = every_kind_of_key("");
    finish_list(&mut app).await;

    assert_eq!(
        keys_not_in_picker(&mut app),
        ["<Enter>", "<S-Enter>", "a"].map(String::from).into()
    );
}

#[tokio::test]
async fn moving_searching_and_filtering_run_from_the_picker() {
    let (mut app, _temp) = file_app("alpha\nbeta\ngamma\n");
    finish_list(&mut app).await;
    let choose = |app: &mut App, label: &str| {
        app.open_action_picker();
        type_keys(app, label);
        press(app, KeyCode::Enter);
        assert!(app.menu().is_none(), "{label}");
    };

    choose(&mut app, "jump to bottom");
    assert_eq!(current(&app), "gamma");
    choose(&mut app, "navigate up");
    assert_eq!(current(&app), "beta");

    choose(&mut app, "search forward");
    assert!(app.searching());
    type_keys(&mut app, "gam");
    press(&mut app, KeyCode::Enter);
    assert_eq!(current(&app), "gamma");

    choose(&mut app, "filter items");
    assert!(app.filtering());
    type_keys(&mut app, "bet");
    press(&mut app, KeyCode::Enter);
    assert_eq!(shown(&app), ["beta"]);
}

/// A view of the lines in a file, going to another by actions that do and
/// don't read the current item.
fn going_app() -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("list"), "").unwrap();
    let config = Config::with_views(
        r#"
[keybindings]
"<Enter>" = "default_action"
"#,
        &[
            (
                "v",
                &format!(
                    r#"
default_action = "up"

[vars]
at = "here"

[list]
command = """cat '{}'"""

[actions]
open = {{ run = "true" }}
name = {{ copy = "text" }}
into = {{ view = "w", with = {{ of = "{{item.id}}" }} }}
find = {{ view = "w", cursor = "{{item.id}}" }}
up = {{ view = "w", with = {{ of = "{{vars.at}}" }}, cursor = "x", help = "Go up" }}

[keybindings]
"h" = "up"
"#,
                    temp.path().join("list").display()
                ),
            ),
            (
                "w",
                r#"
[vars]
of = ""

[list]
command = "true"
"#,
            ),
        ],
    )
    .unwrap();
    (App::new(config, None, None), temp)
}

#[tokio::test]
async fn an_empty_list_offers_and_runs_the_view_actions_that_need_no_item() {
    let (mut app, _temp) = going_app();
    finish_list(&mut app).await;

    app.open_action_picker();
    cycle_to_tab(&mut app, "Item");
    assert_eq!(offered(&app), [("Go up".into(), "h / <Enter>".into())]);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.lists.shown().view().config.name, "w");
}
