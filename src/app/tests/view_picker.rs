use super::*;

#[tokio::test]
async fn the_picker_opens_another_file_at_its_first_view() {
    let (_temp, mut app) = app_with(
        "default_view = \"git\"\n",
        &[("git", "branches worktrees"), ("other", "other")],
    );
    assert_eq!(app.view.name, "branches");

    press_all(&mut app, &[KeyCode::Char('v')]);
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.visible()[menu.selected].label, "git");
    press_all(
        &mut app,
        &[KeyCode::Char('o'), KeyCode::Char('t'), KeyCode::Enter],
    );
    assert!(app.menu.is_none());
    assert_eq!(app.view.name, "other");

    press_all(&mut app, &[KeyCode::Char('v')]);
    press_all(
        &mut app,
        &[KeyCode::Char('g'), KeyCode::Char('i'), KeyCode::Enter],
    );
    assert_eq!(app.view.name, "branches");

    press_all(&mut app, &[KeyCode::Char('v'), KeyCode::Down, KeyCode::Esc]);
    assert_eq!(app.view.name, "branches", "Esc cancels");
}

#[tokio::test]
async fn the_view_picker_shows_file_labels_and_opens_by_file_name() {
    let temp = tempfile::tempdir().unwrap();
    let views = temp.path().join("views");
    std::fs::create_dir(&views).unwrap();
    let write = |name: &str, contents: &str| {
        std::fs::write(views.join(format!("{name}.toml")), contents).unwrap();
    };
    write(
        "alpha",
        "label = \"Alpha File\"\n\
             [views.alpha]\nlabel = \"First View\"\n\
             [views.alpha.list]\ncommand = \"true\"\n",
    );
    write(
        "beta",
        "[views.beta]\nlabel = \"Beta View\"\n\
             [views.beta.list]\ncommand = \"true\"\n",
    );
    write("plain", "[views.plain.list]\ncommand = \"true\"\n");
    write(
        "blank",
        "label = \"   \"\n[views.blank.list]\ncommand = \"true\"\n",
    );
    write("broken", "not toml [");
    let config_path = temp.path().join("config.toml");
    std::fs::write(&config_path, "default_view = \"alpha\"\n").unwrap();
    let mut app = App::new(Config::load(Some(config_path)).unwrap(), None, None);

    press(&mut app, KeyCode::Char('v'));
    let menu = app.menu.as_ref().unwrap();
    let labels: Vec<&str> = menu
        .visible()
        .into_iter()
        .map(|entry| entry.label.as_str())
        .collect();
    assert_eq!(
        labels,
        [
            "Alpha File",
            "Beta View",
            "blank",
            "Outdated Homebrew packages",
            "broken",
            "Directories",
            "Outdated global npm packages",
            "plain",
            "Repositories"
        ]
    );
    assert_eq!(menu.selected, 0, "the current file is selected by name");

    // Filtering matches the label or the file name; choosing opens by name.
    type_keys(&mut app, "Beta");
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.visible().len(), 1);
    assert_eq!(menu.visible()[0].label, "Beta View");
    press(&mut app, KeyCode::Enter);
    assert!(app.menu.is_none());
    assert_eq!(app.view.name, "beta");
    assert_eq!(app.view.file, "beta");

    // A broken file falls back to its name in the picker.
    press(&mut app, KeyCode::Char('v'));
    type_keys(&mut app, "broken");
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.visible().len(), 1);
    assert_eq!(menu.visible()[0].label, "broken");
}

#[tokio::test]
async fn the_view_picker_filters_by_label_or_file_name() {
    let temp = tempfile::tempdir().unwrap();
    let views = temp.path().join("views");
    std::fs::create_dir(&views).unwrap();
    std::fs::write(
        views.join("git.toml"),
        "label = \"Branches\"\n[views.git.list]\ncommand = \"true\"\n",
    )
    .unwrap();
    let config_path = temp.path().join("config.toml");
    std::fs::write(&config_path, "default_view = \"git\"\n").unwrap();
    let mut app = App::new(Config::load(Some(config_path)).unwrap(), None, None);

    press(&mut app, KeyCode::Char('v'));
    type_keys(&mut app, "git");
    let menu = app.menu.as_ref().unwrap();
    let visible = menu.visible();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].label, "Branches");
    assert!(matches!(&visible[0].target, MenuTarget::View(name) if name == "git"));

    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('v'));
    type_keys(&mut app, "Branches");
    let menu = app.menu.as_ref().unwrap();
    let visible = menu.visible();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].label, "Branches");
    assert!(matches!(&visible[0].target, MenuTarget::View(name) if name == "git"));
}

#[tokio::test]
async fn the_view_picker_shows_the_label_of_a_file_opened_by_path() {
    let temp = tempfile::tempdir().unwrap();
    let elsewhere = temp.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    let config_path = temp.path().join("config.toml");
    std::fs::write(&config_path, "").unwrap();
    let view_path = elsewhere.join("custom.toml");
    std::fs::write(
        &view_path,
        "label = \"Path File\"\n[views.custom.list]\ncommand = \"true\"\n",
    )
    .unwrap();
    let config = Config::load_view(Some(config_path), Some(view_path.to_str().unwrap())).unwrap();
    let mut app = App::new(config, None, None);

    press(&mut app, KeyCode::Char('v'));
    let menu = app.menu.as_ref().unwrap();
    let current = &menu.visible()[menu.selected];
    assert_eq!(current.label, "Path File");
    assert!(matches!(&current.target, MenuTarget::View(name) if name == "custom"));
    assert_eq!(current.view_origin(), Some(ViewOrigin::Yours));

    press(&mut app, KeyCode::Tab);
    assert_eq!(app.menu.as_ref().unwrap().active_tab, 0);
    let yours = picker_entries(&app);
    assert_eq!(picker_names(&yours), ["custom"]);
    assert_eq!(yours[0].1, "Path File");
    assert_eq!(yours[0].2, ViewOrigin::Yours);
}

/// An app started on `start` with these raw view files in its config folder.
fn picker_app(files: &[(&str, &str)], start: &str) -> (tempfile::TempDir, App) {
    let temp = tempfile::tempdir().unwrap();
    let views = temp.path().join("views");
    std::fs::create_dir(&views).unwrap();
    for (name, contents) in files {
        std::fs::write(views.join(format!("{name}.toml")), contents).unwrap();
    }
    let config_path = temp.path().join("config.toml");
    std::fs::write(&config_path, format!("default_view = \"{start}\"\n")).unwrap();
    let app = App::new(Config::load(Some(config_path)).unwrap(), None, None);
    (temp, app)
}

fn picker_entries(app: &App) -> Vec<(String, String, ViewOrigin)> {
    app.menu
        .as_ref()
        .unwrap()
        .visible()
        .into_iter()
        .map(|entry| {
            let MenuTarget::View(name) = &entry.target else {
                panic!("the view picker lists view targets");
            };
            (
                name.clone(),
                entry.label.clone(),
                entry.view_origin().expect("a view entry has an origin"),
            )
        })
        .collect()
}

fn picker_names(entries: &[(String, String, ViewOrigin)]) -> Vec<&str> {
    entries.iter().map(|(name, _, _)| name.as_str()).collect()
}

#[test]
fn the_view_picker_tabs_split_yours_built_in_and_all_with_shadowing() {
    let (_temp, mut app) = picker_app(
        &[
            (
                "git",
                "label = \"Branches\"\n[views.git.list]\ncommand = \"true\"\n",
            ),
            ("plain", "[views.plain.list]\ncommand = \"true\"\n"),
            (
                "dirs",
                "label = \"My Directories\"\n[views.dirs.list]\ncommand = \"true\"\n",
            ),
        ],
        "git",
    );

    press(&mut app, KeyCode::Char('v'));
    let menu = app.menu.as_ref().unwrap();
    let labels: Vec<&str> = menu.tabs.iter().map(|tab| tab.label).collect();
    assert_eq!(labels, ["Yours", "Built-in", "All"]);
    assert_eq!(menu.active_tab, 2, "All shows by default");

    let all = picker_entries(&app);
    assert_eq!(
        picker_names(&all),
        ["brew", "dirs", "git", "npm-global", "plain", "repos"]
    );
    let entry = |name: &str| {
        all.iter()
            .find(|(entry, _, _)| entry == name)
            .expect("the view is listed")
    };
    assert_eq!(entry("git").1, "Branches");
    assert_eq!(entry("git").2, ViewOrigin::Yours);
    assert_eq!(entry("dirs").1, "My Directories");
    assert_eq!(
        entry("dirs").2,
        ViewOrigin::Yours,
        "your file replaces the built-in"
    );
    assert_eq!(entry("repos").2, ViewOrigin::Builtin);

    press(&mut app, KeyCode::Tab);
    assert_eq!(
        app.menu.as_ref().unwrap().active_tab,
        0,
        "Tab wraps from All to Yours"
    );
    let yours = picker_entries(&app);
    assert_eq!(picker_names(&yours), ["dirs", "git", "plain"]);
    assert!(
        yours
            .iter()
            .all(|(_, _, origin)| *origin == ViewOrigin::Yours)
    );

    press(&mut app, KeyCode::Tab);
    assert_eq!(app.menu.as_ref().unwrap().active_tab, 1);
    let builtin = picker_entries(&app);
    assert_eq!(
        picker_names(&builtin),
        ["brew", "npm-global", "repos"],
        "the shadowed built-in is not listed"
    );
    assert!(
        builtin
            .iter()
            .all(|(_, _, origin)| *origin == ViewOrigin::Builtin)
    );

    press(&mut app, KeyCode::Tab);
    assert_eq!(app.menu.as_ref().unwrap().active_tab, 2);
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.menu.as_ref().unwrap().active_tab, 0);
    press(&mut app, KeyCode::BackTab);
    assert_eq!(
        app.menu.as_ref().unwrap().active_tab,
        2,
        "BackTab wraps backwards from Yours to All"
    );
    press(&mut app, KeyCode::BackTab);
    assert_eq!(app.menu.as_ref().unwrap().active_tab, 1);
    app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::SHIFT));
    assert_eq!(
        app.menu.as_ref().unwrap().active_tab,
        0,
        "Tab with Shift goes backwards too"
    );
}

#[test]
fn switching_view_picker_tabs_keeps_the_query_and_resets_selection() {
    let (_temp, mut app) = picker_app(
        &[(
            "reports",
            "label = \"Reports\"\n[views.reports.list]\ncommand = \"true\"\n",
        )],
        "reports",
    );

    press(&mut app, KeyCode::Char('v'));
    type_keys(&mut app, "repo");
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.query, "repo");
    assert_eq!(menu.selected, 0);
    let entries = picker_entries(&app);
    let names = picker_names(&entries);
    assert_eq!(names.len(), 2, "both Reports and Repositories match");
    assert!(names.contains(&"reports"));
    assert!(names.contains(&"repos"));

    press(&mut app, KeyCode::Down);
    assert_eq!(app.menu.as_ref().unwrap().selected, 1);

    press(&mut app, KeyCode::Tab);
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.active_tab, 0);
    assert_eq!(menu.query, "repo", "the typed query stays");
    assert_eq!(menu.selected, 0, "the selection goes back to the top");
    assert_eq!(picker_names(&picker_entries(&app)), ["reports"]);

    press(&mut app, KeyCode::BackTab);
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.active_tab, 2);
    assert_eq!(menu.query, "repo");
    assert_eq!(menu.selected, 0);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.menu.as_ref().unwrap().selected, 1);

    press(&mut app, KeyCode::BackTab);
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.active_tab, 1);
    assert_eq!(menu.query, "repo");
    assert_eq!(menu.selected, 0);
    assert_eq!(picker_names(&picker_entries(&app)), ["repos"]);
}

#[test]
fn the_view_picker_shows_its_source_and_stable_name_when_they_differ() {
    let (_temp, mut app) = picker_app(
        &[
            (
                "git",
                "label = \"Branches\"\n[views.git.list]\ncommand = \"true\"\n",
            ),
            ("plain", "[views.plain.list]\ncommand = \"true\"\n"),
        ],
        "dirs",
    );
    press(&mut app, KeyCode::Char('v'));
    let menu = app.menu.as_ref().unwrap();
    let notes = |name: &str| {
        menu.visible()
            .into_iter()
            .find(|entry| matches!(&entry.target, MenuTarget::View(view) if view == name))
            .unwrap()
            .notes()
    };
    assert_eq!(notes("git"), ["yours", "git"]);
    assert_eq!(
        notes("plain"),
        ["yours"],
        "the stable name isn't repeated when it is the label"
    );
    assert_eq!(notes("repos"), ["built-in", "repos"]);
    assert_eq!(notes("dirs"), ["built-in", "dirs", "(current)"]);

    use ratatui::Terminal;
    let screen = |width: u16| {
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
    let wide = screen(70);
    assert!(wide.contains("Yours"), "{wide}");
    assert!(wide.contains("Built-in"), "{wide}");
    assert!(wide.contains("[All]"), "the active tab is marked: {wide}");
    assert!(wide.contains("yours · git"), "{wide}");
    assert!(wide.contains("built-in · repos"), "{wide}");
    assert!(
        wide.contains("Outdated Homebrew packages  built-in · brew"),
        "a long label and its notes fit: {wide}"
    );

    let narrow = screen(24);
    assert!(
        narrow.contains("[All]"),
        "the active tab marker stays visible on a narrow terminal: {narrow}"
    );
    assert!(
        narrow.contains('…'),
        "a long entry is visibly truncated when it cannot fit: {narrow}"
    );
}

#[tokio::test]
async fn the_view_picker_opens_by_stable_name_from_a_tab() {
    let (_temp, mut app) = picker_app(
        &[
            (
                "git",
                "label = \"Branches\"\n[views.git.list]\ncommand = \"true\"\n",
            ),
            (
                "notes",
                "label = \"Notes\"\n[views.notes.list]\ncommand = \"true\"\n",
            ),
        ],
        "notes",
    );

    press(&mut app, KeyCode::Char('v'));
    press(&mut app, KeyCode::Tab);
    type_keys(&mut app, "git");
    let menu = app.menu.as_ref().unwrap();
    let visible = menu.visible();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].label, "Branches");
    assert!(matches!(&visible[0].target, MenuTarget::View(name) if name == "git"));

    press(&mut app, KeyCode::Enter);
    assert!(app.menu.is_none());
    assert_eq!(app.view.file, "git");
}

#[tokio::test]
async fn only_the_view_and_action_pickers_have_tabs() {
    let (mut app, _temp) = listed_menu_app("").await;
    press(&mut app, KeyCode::Char('a'));
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(
        menu.tabs.iter().map(|tab| tab.label).collect::<Vec<_>>(),
        ["Item", "View", "Global", "All"]
    );
    assert_eq!(menu.active_tab, 3);
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.menu.as_ref().unwrap().active_tab, 0);

    press(&mut app, KeyCode::Esc);
    let mut app = themed_app();
    press(&mut app, KeyCode::Char('t'));
    let menu = app.menu.as_ref().unwrap();
    assert!(menu.tabs.is_empty(), "the theme picker stays single-list");
    press(&mut app, KeyCode::Tab);
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.active_tab, 0);
    assert_eq!(menu.query, "");
}

#[tokio::test]
async fn a_view_that_cannot_open_is_reported() {
    let (temp, mut app) = app_with("default_view = \"git\"\n", &[("git", "branches")]);
    std::fs::write(temp.path().join("views/broken.toml"), "not toml [").unwrap();

    press_all(
        &mut app,
        &[KeyCode::Char('v'), KeyCode::Char('b'), KeyCode::Char('r')],
    );
    press_all(&mut app, &[KeyCode::Char('o'), KeyCode::Enter]);

    assert_eq!(app.view.name, "branches");
    assert!(app.error_log.is_some());
    assert_eq!(app.errors.len(), 1);
}

#[tokio::test]
async fn a_file_opens_on_its_first_visible_view_and_goto_reaches_hidden_ones() {
    let (_temp, mut app) = picker_app(
        &[
            (
                "mixed",
                "label = \"Mixed File\"\n\
                     [views.secret]\nhidden = true\n\
                     [views.secret.list]\ncommand = \"true\"\n\
                     [views.shown]\nlabel = \"Shown\"\n\
                     [views.shown.list]\ncommand = \"true\"\n\
                     [views.shown.actions]\npeek = { view = \"secret\" }\n\
                     [views.shown.keybindings]\n\"p\" = \"peek\"\n",
            ),
            ("other", "[views.other.list]\ncommand = \"true\"\n"),
        ],
        "mixed",
    );

    assert_eq!(app.view.name, "shown", "starts on the first visible view");
    press(&mut app, KeyCode::Char('p'));
    assert_eq!(app.view.name, "secret", "goto reaches a hidden view");

    press(&mut app, KeyCode::Char('['));
    assert_eq!(app.view.name, "shown");
    app.open_view("other");
    assert_eq!(app.view.name, "other");
    app.open_view("mixed");
    assert_eq!(
        app.view.name, "shown",
        "an already-open file also opens on its first visible view"
    );
}

#[test]
fn the_view_picker_toggles_hidden_files_with_ctrl_h_across_tabs() {
    let temp = tempfile::tempdir().unwrap();
    let views = temp.path().join("views");
    std::fs::create_dir(&views).unwrap();
    std::fs::write(
        views.join("visible.toml"),
        "[views.visible.list]\ncommand = \"true\"\n",
    )
    .unwrap();
    std::fs::write(
        views.join("mixed.toml"),
        "label = \"Mixed File\"\n\
             [views.secret]\nhidden = true\n\
             [views.secret.list]\ncommand = \"true\"\n\
             [views.shown]\n[views.shown.list]\ncommand = \"true\"\n",
    )
    .unwrap();
    std::fs::write(
        views.join("secret.toml"),
        "label = \"Secret File\"\n\
             [views.secret]\nhidden = true\n\
             [views.secret.list]\ncommand = \"true\"\n",
    )
    .unwrap();
    let config_path = temp.path().join("config.toml");
    std::fs::write(
        &config_path,
        "default_view = \"visible\"\n[views.npm-global]\nhidden = true\n",
    )
    .unwrap();
    let mut app = App::new(Config::load(Some(config_path)).unwrap(), None, None);

    press(&mut app, KeyCode::Char('v'));
    let menu = app.menu.as_ref().unwrap();
    assert!(menu.hidden_toggle);
    assert!(!menu.show_hidden, "the toggle starts off");
    assert_eq!(menu.active_tab, 2);
    assert_eq!(
        menu.tabs.iter().map(|tab| tab.label).collect::<Vec<_>>(),
        ["Yours", "Built-in", "All"]
    );
    let entries = picker_entries(&app);
    let names = picker_names(&entries);
    assert!(names.contains(&"mixed"), "a partly hidden file is listed");
    assert!(!names.contains(&"secret"));
    assert!(!names.contains(&"npm-global"));

    let screen = |app: &App, width: u16| {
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
    let off = screen(&app, 80);
    assert!(off.contains("show hidden: off"), "{off}");
    assert!(!off.contains("Secret File"), "{off}");

    type_keys(&mut app, "secret");
    assert!(
        app.menu.as_ref().unwrap().visible().is_empty(),
        "hidden files stay out even when the query matches"
    );

    ctrl(&mut app, 'h');
    let menu = app.menu.as_ref().unwrap();
    assert!(menu.show_hidden);
    assert_eq!(menu.query, "secret", "the typed query stays");
    assert_eq!(menu.selected, 0);
    let visible = menu.visible();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].label, "Secret File");
    assert!(visible[0].hidden);
    assert_eq!(visible[0].notes(), ["yours", "hidden", "secret"]);

    let on = screen(&app, 80);
    assert!(on.contains("show hidden: on"), "{on}");
    assert!(on.contains("Secret File"), "{on}");
    assert!(on.contains("yours · hidden · secret"), "{on}");

    press(&mut app, KeyCode::Tab);
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.active_tab, 0, "All wraps to Yours");
    assert_eq!(menu.query, "secret");
    assert_eq!(menu.selected, 0);
    assert_eq!(picker_names(&picker_entries(&app)), ["secret"]);

    press(&mut app, KeyCode::BackTab);
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.active_tab, 2);
    assert_eq!(menu.query, "secret");
    assert_eq!(picker_names(&picker_entries(&app)), ["secret"]);

    press(&mut app, KeyCode::BackTab);
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.active_tab, 1, "Built-in");
    assert_eq!(menu.query, "secret");
    assert!(picker_entries(&app).is_empty());

    for _ in 0.."secret".len() {
        press(&mut app, KeyCode::Backspace);
    }
    let builtin = picker_entries(&app);
    let names = picker_names(&builtin);
    assert!(names.contains(&"npm-global"));
    assert!(!names.contains(&"secret"), "secret is yours, not built-in");
    let npm = builtin
        .iter()
        .find(|(name, ..)| name == "npm-global")
        .unwrap();
    assert_eq!(npm.1, "Outdated global npm packages");
    assert_eq!(npm.2, ViewOrigin::Builtin);
    let menu = app.menu.as_ref().unwrap();
    let notes = menu
        .visible()
        .into_iter()
        .find(|entry| matches!(&entry.target, MenuTarget::View(name) if name == "npm-global"))
        .unwrap()
        .notes();
    assert_eq!(notes, ["built-in", "hidden", "npm-global"]);
    let builtin_screen = screen(&app, 80);
    assert!(
        builtin_screen.contains("built-in · hidden · npm-global"),
        "{builtin_screen}"
    );

    ctrl(&mut app, 'h');
    assert!(!app.menu.as_ref().unwrap().show_hidden);
    assert!(!picker_names(&picker_entries(&app)).contains(&"npm-global"));
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.menu.as_ref().unwrap().active_tab, 2);
    let all_entries = picker_entries(&app);
    let all = picker_names(&all_entries);
    assert!(!all.contains(&"secret"));
    assert!(!all.contains(&"npm-global"));
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.menu.as_ref().unwrap().active_tab, 0);
    assert!(!picker_names(&picker_entries(&app)).contains(&"secret"));

    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('v'));
    let menu = app.menu.as_ref().unwrap();
    assert!(
        !menu.show_hidden,
        "each picker open starts with the toggle off"
    );
    assert_eq!(menu.active_tab, 2);
    assert!(!picker_names(&picker_entries(&app)).contains(&"secret"));

    ctrl(&mut app, 'h');
    let narrow = screen(&app, 24);
    assert!(narrow.contains("[All]"), "{narrow}");
    assert!(narrow.contains("show hidden: on"), "{narrow}");
    assert!(narrow.contains('…'), "{narrow}");

    type_keys(&mut app, "secret");
    press(&mut app, KeyCode::Enter);
    assert!(app.menu.is_none());
    assert_eq!(app.view.name, "visible");
    assert!(app.error_log.is_some());
    let (_, message) = app.errors.back().unwrap();
    assert!(message.contains("every view"), "{message}");
    assert!(message.contains("hidden"), "{message}");
}
