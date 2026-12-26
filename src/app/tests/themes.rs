use super::*;

#[test]
fn the_theme_picker_shows_each_theme_as_the_cursor_reaches_it() {
    let mut app = themed_app();
    assert_eq!(app.theme_name, "default");

    press(&mut app, KeyCode::Char('t'));
    let menu = app.menu().unwrap();
    assert_eq!(menu.heading, "Themes");
    // `default` comes first, then the rest by name, all shown by label.
    let labels: Vec<&str> = menu
        .visible()
        .into_iter()
        .map(|entry| entry.label.as_str())
        .collect();
    assert_eq!(
        labels,
        [
            "Default",
            "Catppuccin Frappe",
            "Catppuccin Latte",
            "Catppuccin Macchiato",
            "Catppuccin Mocha"
        ]
    );
    assert_eq!(menu.selected, 0, "it starts on the theme in use");

    for _ in 0..4 {
        press(&mut app, KeyCode::Down);
    }
    assert_eq!(app.theme_name, "catppuccin-mocha");
    let expected = if crate::ui::theme::true_color() {
        ratatui::style::Color::Rgb(0x45, 0x47, 0x5a)
    } else {
        ratatui::style::Color::Indexed(239)
    };
    assert_eq!(app.theme.style("current").bg, Some(expected));

    press(&mut app, KeyCode::Enter);
    assert!(app.menu().is_none());
    assert_eq!(app.theme_name, "catppuccin-mocha");
}

#[test]
fn filtering_the_theme_picker_matches_labels_and_selects_by_name() {
    let mut app = themed_app();

    press_all(
        &mut app,
        &[
            KeyCode::Char('t'),
            KeyCode::Char('m'),
            KeyCode::Char('o'),
            KeyCode::Char('c'),
            KeyCode::Char('h'),
            KeyCode::Char('a'),
        ],
    );
    let menu = app.menu().unwrap();
    let visible = menu.visible();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].label, "Catppuccin Mocha");
    assert_eq!(app.theme_name, "catppuccin-mocha");
}

#[test]
fn the_theme_picker_filters_by_theme_name_as_well_as_label() {
    let (_temp, _path, mut app) = app_from_config_file(
        "[themes.mine]\nlabel = \"Solarized\"\n[themes.mine.classes]\nerror = \"red\"\n",
    );

    press(&mut app, KeyCode::Char('t'));
    type_keys(&mut app, "mine");
    let menu = app.menu().unwrap();
    let visible = menu.visible();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].label, "Solarized");
    assert!(matches!(&visible[0].target, MenuTarget::Theme(name) if name == "mine"));
    assert_eq!(app.theme_name, "mine");

    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('t'));
    type_keys(&mut app, "Solarized");
    let menu = app.menu().unwrap();
    let visible = menu.visible();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].label, "Solarized");
    assert_eq!(app.theme_name, "mine");
}

#[test]
fn a_theme_with_a_blank_label_shows_its_name_in_the_picker() {
    let (_temp, _path, mut app) = app_from_config_file(
        "[themes.blank]\nlabel = \"   \"\n[themes.blank.classes]\nerror = \"red\"\n",
    );

    press(&mut app, KeyCode::Char('t'));
    let menu = app.menu().unwrap();
    let entry = menu
        .visible()
        .into_iter()
        .find(|entry| matches!(&entry.target, MenuTarget::Theme(name) if name == "blank"))
        .unwrap();
    assert_eq!(entry.label, "blank");
}

#[test]
fn the_theme_picker_shows_a_config_label_for_a_built_in_theme() {
    let (_temp, _path, mut app) =
        app_from_config_file("[themes.catppuccin-mocha]\nlabel = \"Mocha Dark\"\n");

    press(&mut app, KeyCode::Char('t'));
    let menu = app.menu().unwrap();
    let entry = menu
        .visible()
        .into_iter()
        .find(
            |entry| matches!(&entry.target, MenuTarget::Theme(name) if name == "catppuccin-mocha"),
        )
        .unwrap();
    assert_eq!(entry.label, "Mocha Dark");
}

fn app_from_config_file(config: &str) -> (tempfile::TempDir, PathBuf, App) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.toml");
    std::fs::write(&path, config).unwrap();
    let app = App::new(Config::load(Some(path.clone())).unwrap(), None, None);
    (temp, path, app)
}

#[test]
fn choosing_a_theme_saves_it_to_the_config_file() {
    let (_temp, path, mut app) = app_from_config_file("border = \"rounded\" # keep\n");

    press(&mut app, KeyCode::Char('t'));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);

    assert_eq!(app.theme_name, "catppuccin-frappe");
    assert!(!app.theme_from_cli);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "border = \"rounded\" # keep\ntheme = \"catppuccin-frappe\"\n"
    );
    assert_eq!(
        Config::load(Some(path)).unwrap().theme_name(),
        "catppuccin-frappe"
    );
}

#[test]
fn the_theme_picker_says_when_the_theme_came_from_the_command_line() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.toml");
    std::fs::write(&path, "theme = \"catppuccin-latte\"\n").unwrap();
    let mut config = Config::load(Some(path.clone())).unwrap();
    config.use_theme("catppuccin-mocha").unwrap();
    let mut app = App::new(config, None, None);

    press(&mut app, KeyCode::Char('t'));
    let menu = app.menu().unwrap();
    let entry = |name: &str| {
        menu.visible()
            .into_iter()
            .find(|entry| matches!(&entry.target, MenuTarget::Theme(theme) if theme == name))
            .unwrap()
    };
    assert_eq!(entry("catppuccin-mocha").label, "Catppuccin Mocha");
    assert_eq!(entry("catppuccin-mocha").keys, "(current, from --theme)");
    assert_eq!(entry("catppuccin-latte").keys, "");

    // Keeping it writes it to the config, so it is no longer just the flag.
    press(&mut app, KeyCode::Enter);
    assert!(!app.theme_from_cli);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "theme = \"catppuccin-mocha\"\n"
    );
}

#[test]
fn the_theme_picker_does_not_call_a_configured_theme_a_command_line_one() {
    let (_temp, _path, mut app) = app_from_config_file("theme = \"catppuccin-mocha\"\n");

    press(&mut app, KeyCode::Char('t'));
    let menu = app.menu().unwrap();
    let current = menu
        .visible()
        .into_iter()
        .find(
            |entry| matches!(&entry.target, MenuTarget::Theme(name) if name == "catppuccin-mocha"),
        )
        .unwrap();
    assert_eq!(current.label, "Catppuccin Mocha");
    assert_eq!(current.keys, "(current)");
}

#[test]
fn cancelling_the_theme_picker_leaves_the_config_file_untouched() {
    let config = "theme = \"catppuccin-latte\"\n";
    let (_temp, path, mut app) = app_from_config_file(config);

    press(&mut app, KeyCode::Char('t'));
    press(&mut app, KeyCode::Up);
    assert_eq!(app.theme_name, "catppuccin-frappe");
    press(&mut app, KeyCode::Esc);

    assert!(app.menu().is_none());
    assert_eq!(app.theme_name, "catppuccin-latte");
    assert!(!app.theme_from_cli);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), config);
}

#[test]
fn a_failed_theme_save_reports_an_error_and_leaves_the_session_consistent() {
    let broken = "theme = \"unclosed\n";

    // A different theme chosen in the picker is no longer from `--theme`.
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.toml");
    std::fs::write(&path, "theme = \"catppuccin-latte\"\n").unwrap();
    let mut config = Config::load(Some(path.clone())).unwrap();
    config.use_theme("catppuccin-mocha").unwrap();
    let mut app = App::new(config, None, None);
    std::fs::write(&path, broken).unwrap();

    press(&mut app, KeyCode::Char('t'));
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Enter);

    assert_eq!(app.theme_name, "catppuccin-macchiato");
    assert!(!app.theme_from_cli);
    assert!(app.error_log().is_some());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
    let (name, message) = app.errors.back().unwrap();
    assert_eq!(name, "theme");
    assert!(message.contains("parsing config"), "{message}");

    // Keeping the same CLI theme on failure still shows where it came from.
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.toml");
    std::fs::write(&path, "theme = \"catppuccin-latte\"\n").unwrap();
    let mut config = Config::load(Some(path.clone())).unwrap();
    config.use_theme("catppuccin-mocha").unwrap();
    let mut app = App::new(config, None, None);
    std::fs::write(&path, broken).unwrap();

    press(&mut app, KeyCode::Char('t'));
    press(&mut app, KeyCode::Enter);

    assert_eq!(app.theme_name, "catppuccin-mocha");
    assert!(app.theme_from_cli);
    assert!(app.error_log().is_some());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('t'));
    let menu = app.menu().unwrap();
    let current = menu
        .visible()
        .into_iter()
        .find(
            |entry| matches!(&entry.target, MenuTarget::Theme(name) if name == "catppuccin-mocha"),
        )
        .unwrap();
    assert_eq!(current.keys, "(current, from --theme)");
}

#[test]
fn cancelling_the_theme_picker_goes_back_to_the_theme_in_use() {
    let mut app = themed_app();

    press(&mut app, KeyCode::Char('t'));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    assert_ne!(app.theme_name, "default");
    press(&mut app, KeyCode::Esc);

    assert!(app.menu().is_none());
    assert_eq!(app.theme_name, "default");
    assert_eq!(
        app.theme.style("current").bg,
        Some(ratatui::style::Color::Indexed(237))
    );
}

#[test]
fn a_theme_with_a_body_paints_the_whole_screen() {
    use ratatui::Terminal;
    use ratatui::style::Color;

    let mut app = themed_app();
    let screen = |app: &App| {
        let mut terminal = Terminal::new(TestBackend::new(30, 6)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        terminal.backend().buffer().clone()
    };

    // The default theme leaves the terminal's own colors.
    assert_eq!(screen(&app)[(28, 5)].bg, Color::Reset);

    app.use_theme("catppuccin-mocha");
    let buffer = screen(&app);
    let base = if crate::ui::theme::true_color() {
        Color::Rgb(0x1e, 0x1e, 0x2e)
    } else {
        Color::Indexed(235)
    };
    for (x, y) in [(0, 0), (29, 5), (15, 3)] {
        assert_eq!(buffer[(x, y)].bg, base, "at {x},{y}");
    }
}

#[test]
fn a_prompt_is_drawn_in_the_theme_in_use() {
    use ratatui::Terminal;

    let mut app = themed_app();
    // Each change leaves nothing of the theme before.
    for theme in ["catppuccin-mocha", "catppuccin-latte", "default"] {
        app.use_theme(theme);
        for (open, label) in [('=', "Filter: "), ('/', "Search ↓: ")] {
            press(&mut app, KeyCode::Char(open));
            type_keys(&mut app, "al");
            let mut terminal = Terminal::new(TestBackend::new(30, 6)).unwrap();
            terminal.draw(|frame| app.draw(frame)).unwrap();
            let buffer = terminal.backend().buffer();
            let line: String = (0..30).map(|x| buffer[(x, 5)].symbol()).collect();
            assert!(line.starts_with(&format!("{label}al")), "{line}");

            let typed = label.chars().count() as u16;
            let colors = |x: u16| (buffer[(x, 5)].fg, buffer[(x, 5)].bg);
            for x in [typed, typed + 1] {
                assert_eq!(colors(x), colors(0), "{theme}, {label}at {x}");
            }
            press(&mut app, KeyCode::Esc);
        }
    }
}
