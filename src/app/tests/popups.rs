use super::*;

/// Bind `action` to `key` alone.
fn rebind(app: &mut App, action: Action, key: &str) {
    app.lists
        .shown_mut()
        .keymap_mut()
        .retain(|_, bound| *bound != action);
    app.lists
        .shown_mut()
        .keymap_mut()
        .insert(keymap::parse_key(key).unwrap(), action);
}

/// The short help's rows as drawn, inside its border and padding, and
/// with the border, which shows that it is whole.
fn help_popup(app: &App, width: u16, height: u16) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let rows: Vec<Vec<&str>> = (0..height)
        .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
        .collect();
    let title = concat!("Portal ", env!("CARGO_PKG_VERSION"));
    let top = rows
        .iter()
        .position(|row| row.concat().contains(title))
        .expect("the popup's title");
    let left = rows[top].iter().position(|cell| *cell == "┌").unwrap();
    let right = rows[top].iter().rposition(|cell| *cell == "┐").unwrap();
    let bottom = (top..rows.len())
        .find(|&y| rows[y][left] == "└")
        .expect("the popup's bottom border");
    assert_eq!(rows[bottom][right], "┘");
    rows[top + 1..bottom]
        .iter()
        .map(|row| {
            assert_eq!((row[left], row[right]), ("│", "│"));
            row[left + 2..right - 1].concat().trim_end().to_string()
        })
        .collect()
}

const HELP_AS_SHIPPED: [&str; 10] = [
    "k        up          g        top",
    "j        down        G        bottom",
    "/        search      =        filter",
    "",
    "<Enter>  act on this row",
    "a        all actions, and their keys",
    "v        other things to look at",
    "e        what went wrong",
    "",
    "<Esc>    close       q        quit",
];

#[tokio::test]
async fn the_short_help_fits_at_40_and_80_columns() {
    let mut app = help_app().await;
    press(&mut app, KeyCode::Char('?'));
    assert_eq!(help_popup(&app, 80, 24), HELP_AS_SHIPPED);
    assert_eq!(help_popup(&app, 40, 24), HELP_AS_SHIPPED);

    // Too short for the blank lines.
    let tight: Vec<&str> = HELP_AS_SHIPPED
        .into_iter()
        .filter(|line| !line.is_empty())
        .collect();
    assert_eq!(help_popup(&app, 40, 11), tight);
}

#[tokio::test]
async fn longer_keys_stay_whole_at_40_columns() {
    let mut app = help_app().await;
    rebind(&mut app, Action::NavigateUp, "<Up>");
    rebind(&mut app, Action::NavigateDown, "<Down>");
    rebind(&mut app, Action::Search, "<C-x>");
    press(&mut app, KeyCode::Char('?'));
    assert_eq!(
        help_popup(&app, 40, 24),
        [
            "<Up>     up          g        top",
            "<Down>   down        G        bottom",
            "<C-x>    search      =        filter",
            "",
            "<Enter>  act on this row",
            "a        all actions, and their keys",
            "v        other things to look at",
            "e        what went wrong",
            "",
            "<Esc>    close       q        quit",
        ]
    );

    // Too wide for two columns, so one, and words that wrap under
    // themselves.
    rebind(&mut app, Action::JumpBottom, "<C-A-S-Backspace>");
    let lines = help_popup(&app, 40, 24);
    assert_eq!(
        lines[..7],
        [
            "<Up>               up",
            "<Down>             down",
            "<C-x>              search",
            "g                  top",
            "<C-A-S-Backspace>  bottom",
            "=                  filter",
            "",
        ]
    );
    assert_eq!(
        lines[7..10],
        [
            "<Enter>            act on this row",
            "a                  all actions, and",
            "                   their keys",
        ]
    );
}

#[tokio::test]
async fn the_short_help_shows_the_keys_bound_now_and_leaves_out_the_rest() {
    let mut app = help_app().await;
    rebind(&mut app, Action::Filter, "F");
    for unbound in [Action::NavigateUp, Action::ViewPicker, Action::Quit] {
        app.lists
            .shown_mut()
            .keymap_mut()
            .retain(|_, bound| *bound != unbound);
    }
    press(&mut app, KeyCode::Char('?'));
    assert_eq!(
        help_popup(&app, 80, 24),
        [
            "g        top",
            "j        down        G        bottom",
            "/        search      F        filter",
            "",
            "<Enter>  act on this row",
            "a        all actions, and their keys",
            "e        what went wrong",
            "",
            "<Esc>    close",
        ]
    );
}

#[tokio::test]
async fn only_the_keys_it_shows_do_anything_from_the_short_help() {
    let mut app = help_app().await;
    press(&mut app, KeyCode::Char('?'));
    let cursor = app.lists.shown().list_selected();
    for code in [
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::Char('j'),
        KeyCode::Char('k'),
        KeyCode::Char('g'),
        KeyCode::Char('G'),
        // The default action's own key, and others bound but not shown.
        KeyCode::Char('z'),
        KeyCode::Char(' '),
        KeyCode::Char('t'),
        KeyCode::Char('x'),
    ] {
        press(&mut app, code);
        assert!(app.help().is_some(), "{code:?} closed help");
        assert_eq!(app.lists.shown().list_selected(), cursor, "{code:?} moved");
    }
    assert!(app.pending_spawn.is_none());
    assert!(app.lists.shown().view().selected.is_empty());
    assert!(app.menu().is_none());

    press(&mut app, KeyCode::Char('a'));
    assert!(app.help().is_none());
    assert!(app.menu().is_some());
    press(&mut app, KeyCode::Esc);

    press(&mut app, KeyCode::Char('?'));
    press(&mut app, KeyCode::Char('/'));
    assert!(app.help().is_none());
    assert!(app.searching());
    press(&mut app, KeyCode::Esc);

    press(&mut app, KeyCode::Char('?'));
    press(&mut app, KeyCode::Char('q'));
    assert!(app.help().is_none());
    assert!(!app.running);
}

#[tokio::test]
async fn enter_runs_the_default_action_from_the_short_help() {
    let mut app = help_app().await;
    press(&mut app, KeyCode::Char('?'));
    press(&mut app, KeyCode::Enter);
    assert!(app.help().is_none());
    let spawn = app.pending_spawn.expect("the default action runs");
    let ran: Vec<&str> = spawn
        .rows
        .iter()
        .map(|(target, _)| target.item_id.as_str())
        .collect();
    assert_eq!(ran, ["beta"]);
}

#[tokio::test]
async fn a_second_key_for_an_action_works_from_the_short_help() {
    let mut app = help_app().await;
    app.lists
        .shown_mut()
        .keymap_mut()
        .insert(keymap::parse_key("<C-f>").unwrap(), Action::Search);
    press(&mut app, KeyCode::Char('?'));
    ctrl(&mut app, 'f');
    assert!(app.help().is_none());
    assert!(app.searching());
}

#[tokio::test]
async fn closing_the_short_help_clears_nothing() {
    let mut app = help_app().await;
    press(&mut app, KeyCode::Char(' '));
    app.set_filter("bet");
    app.lists.shown_mut().recompute_cache();
    for close in ["<Esc>", "?", "<C-c>"] {
        press(&mut app, KeyCode::Char('?'));
        assert!(app.help().is_some());
        let key = keymap::parse_key(close).unwrap();
        app.handle_key(KeyEvent::new(key.code, {
            if key.ctrl {
                KeyModifiers::CONTROL
            } else {
                KeyModifiers::NONE
            }
        }));
        assert!(app.help().is_none(), "{close}");
        assert_eq!(app.lists.shown().filter_text(), "bet", "{close}");
        assert_eq!(app.lists.shown().view().selected.len(), 1, "{close}");
    }
}

/// The screen at this size, row by row.
fn screen_rows(app: &App, width: u16, height: u16) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
        .collect()
}

/// What a popup's bottom border says about where it is, if anything.
fn said_place(rows: &[String]) -> Option<String> {
    let bottom = rows.iter().find(|row| row.contains('└'))?;
    let upto = bottom.split('┘').next()?;
    let said = upto.rsplit(['─', '└']).next()?.trim();
    (!said.is_empty()).then(|| said.to_string())
}

/// The place as drawn at this size, as the two numbers.
fn place_at(app: &App, width: u16, height: u16) -> Option<(usize, usize)> {
    let place = said_place(&screen_rows(app, width, height))?;
    let (at, of) = place.split_once(" of ").expect("a place");
    Some((at.parse().unwrap(), of.parse().unwrap()))
}

/// An error of this many short lines, with the log open on it.
async fn long_log(lines: usize) -> App {
    let mut app = help_app().await;
    let message: Vec<String> = (1..=lines).map(|i| format!("line {i}.")).collect();
    app.push_error("v".into(), message.join("\n"));
    press(&mut app, KeyCode::Char('e'));
    app
}

#[tokio::test]
async fn a_long_error_can_be_read_to_its_last_line() {
    for (width, height) in [(40, 12), (80, 24)] {
        let mut app = long_log(60).await;
        let mut read = screen_rows(&app, width, height).join("\n");
        assert!(read.contains("Errors (c clears, Esc closes)"), "{read}");
        let (mut at, all) = place_at(&app, width, height).expect("more than fits");
        assert_eq!(all, 60);
        while at < all {
            press(&mut app, KeyCode::PageDown);
            read += &screen_rows(&app, width, height).join("\n");
            let next = place_at(&app, width, height).unwrap().0;
            assert!(next > at, "{width}x{height} stuck at {at}");
            at = next;
        }
        for line in 1..=60 {
            assert!(read.contains(&format!("line {line}.")), "no line {line}");
        }
    }
}

#[tokio::test]
async fn moving_keys_scroll_the_error_log_and_dont_close_it() {
    let mut app = long_log(60).await;
    let cursor = app.lists.shown().list_selected();
    let (first, _) = place_at(&app, 40, 12).unwrap();
    // A page is what shows, less one line, and as many show as the first
    // place says.
    let page = first - 1;
    for (code, at) in [
        (KeyCode::Char('j'), first + 1),
        (KeyCode::Down, first + 2),
        (KeyCode::Char('k'), first + 1),
        (KeyCode::Up, first),
        (KeyCode::Up, first),
        (KeyCode::PageDown, first + page),
        (KeyCode::PageUp, first),
        (KeyCode::Char('G'), 60),
        (KeyCode::Char('g'), first),
        (KeyCode::End, 60),
        (KeyCode::Home, first),
    ] {
        press(&mut app, code);
        assert_eq!(place_at(&app, 40, 12), Some((at, 60)), "{code:?}");
    }
    assert_eq!(
        app.lists.shown().list_selected(),
        cursor,
        "the list under it stayed"
    );
}

#[tokio::test]
async fn only_the_closing_keys_close_the_error_log_and_none_quits() {
    let mut app = long_log(60).await;
    let cursor = app.lists.shown().list_selected();
    screen_rows(&app, 40, 12);
    press(&mut app, KeyCode::PageDown);
    let place = place_at(&app, 40, 12);
    for key in ['a', 'x', 'C', ' ', '?', '/', '=', 'v', 't', 's', 'r', 'z'] {
        press(&mut app, KeyCode::Char(key));
        assert!(app.error_log().is_some(), "{key:?} closed it");
    }
    press(&mut app, KeyCode::Enter);
    ctrl(&mut app, 'j');
    assert_eq!(place_at(&app, 40, 12), place);
    assert!(app.menu().is_none() && app.help().is_none() && app.pending_spawn.is_none());
    assert!(app.prompt.is_none());
    assert!(app.lists.shown().view().selected.is_empty());
    assert_eq!(app.lists.shown().list_selected(), cursor);

    for close in [
        KeyEvent::from(KeyCode::Esc),
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        KeyEvent::from(KeyCode::Char('q')),
        KeyEvent::from(KeyCode::Char('e')),
    ] {
        app.open_errors();
        app.handle_key(close);
        assert!(app.error_log().is_none(), "{close:?}");
        assert!(app.running, "{close:?}");
        assert_eq!(app.errors.len(), 1, "{close:?}");
    }
    assert!(app.footer_text().unwrap().contains("⚠ v: line 1."));
    // It opens at the top again.
    press(&mut app, KeyCode::Char('e'));
    assert!(screen_rows(&app, 40, 12).join("\n").contains("line 1."));
}

#[tokio::test]
async fn the_error_log_closes_on_the_keys_in_effect() {
    let mut app = long_log(3).await;
    rebind(&mut app, Action::Quit, "Q");
    rebind(&mut app, Action::ShowErrors, "E");
    for key in ['q', 'e'] {
        press(&mut app, KeyCode::Char(key));
        assert!(app.error_log().is_some(), "{key}");
    }
    for key in ['Q', 'E'] {
        app.open_errors();
        press(&mut app, KeyCode::Char(key));
        assert!(app.error_log().is_none() && app.running, "{key}");
    }
}

#[tokio::test]
async fn the_offset_never_goes_past_the_end() {
    let mut app = help_app().await;
    // Lines that wrap in a narrow popup and not in a wide one.
    let message = vec!["alpha bravo charlie delta echo"; 30].join("\n");
    app.push_error("v".into(), message);
    app.open_errors();
    let (_, narrow) = place_at(&app, 40, 12).unwrap();
    press(&mut app, KeyCode::End);
    assert_eq!(place_at(&app, 40, 12), Some((narrow, narrow)));
    press(&mut app, KeyCode::PageDown);
    press(&mut app, KeyCode::Down);

    // Wider and taller, so there's less below.
    let (at, wide) = place_at(&app, 80, 24).unwrap();
    assert!(wide < narrow);
    assert_eq!(at, wide);
    // The first step up counts, with nothing to make up.
    press(&mut app, KeyCode::Up);
    assert_eq!(place_at(&app, 80, 24), Some((wide - 1, wide)));
    // And back to where it all fits.
    assert_eq!(place_at(&app, 80, 80), None);
    assert!(screen_rows(&app, 80, 80).join("\n").contains("1. v: alpha"));
}

#[tokio::test]
async fn a_new_error_takes_the_open_log_back_to_the_top() {
    let mut app = long_log(60).await;
    screen_rows(&app, 40, 12);
    press(&mut app, KeyCode::End);
    assert_eq!(place_at(&app, 40, 12), Some((60, 60)));

    app.push_error("v".into(), "newest".into());

    let shown = screen_rows(&app, 40, 12).join("\n");
    assert!(shown.contains("2. v: newest"), "{shown}");
    assert!(app.error_log().is_some());
}

#[tokio::test]
async fn the_place_shows_only_when_not_everything_fits() {
    let app = long_log(3).await;
    assert_eq!(place_at(&app, 40, 12), None);
    // Six lines fit at 40x12, and a seventh doesn't.
    assert_eq!(place_at(&long_log(6).await, 40, 12), None);
    assert_eq!(place_at(&long_log(7).await, 40, 12), Some((6, 7)));
}

#[tokio::test]
async fn a_picker_says_the_highlighted_place_when_not_all_entries_fit() {
    let mut app = help_app().await;
    press(&mut app, KeyCode::Char('a'));
    let all = app.menu().unwrap().visible().len();
    assert_eq!(place_at(&app, 80, 80), None, "they all fit");
    assert_eq!(place_at(&app, 40, 12), Some((1, all)));
    press(&mut app, KeyCode::Down);
    assert_eq!(place_at(&app, 40, 12), Some((2, all)));

    // It is of the entries narrowed to, and gone once those fit.
    press(&mut app, KeyCode::Char('o'));
    let narrowed = app.menu().unwrap().visible().len();
    assert!(narrowed < all);
    assert_eq!(place_at(&app, 40, 12), Some((1, narrowed)));
    press(&mut app, KeyCode::Backspace);
    for c in "theme".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    assert!(app.menu().unwrap().visible().len() <= 4);
    assert_eq!(place_at(&app, 40, 12), None);
}

#[tokio::test]
async fn page_keys_move_through_a_picker() {
    let mut app = help_app().await;
    press(&mut app, KeyCode::Char('a'));
    let all = app.menu().unwrap().visible().len();
    screen_rows(&app, 40, 12);
    let shown = app.menu().unwrap().shown.get();
    assert!(shown > 2 && shown < all);
    for (code, at) in [
        (KeyCode::PageDown, shown),
        (KeyCode::PageDown, 2 * shown - 1),
        (KeyCode::PageUp, shown),
        (KeyCode::End, all),
        (KeyCode::PageDown, all),
        (KeyCode::Home, 1),
        (KeyCode::PageUp, 1),
    ] {
        press(&mut app, code);
        assert_eq!(place_at(&app, 40, 12), Some((at, all)), "{code:?}");
    }
    // The keys that scroll elsewhere are text here.
    press(&mut app, KeyCode::Char('G'));
    assert_eq!(app.menu().unwrap().query, "G");
}

/// An app asking a question of many lines, with the default keys.
fn long_question() -> App {
    let defaults = include_str!("../../../config/defaults.toml");
    let config = Config::with_views(defaults, ASKING.1).unwrap();
    let mut app = App::new(config, None, None);
    let words: Vec<String> = (1..=200).map(|i| format!("w{i}.")).collect();
    let mut item = Item::new("alpha");
    item.set_value("name", serde_json::Value::String(words.join(" ")));
    app.lists.shown_mut().view_mut().upsert_item(item);
    app.lists.shown_mut().recompute_cache();
    press(&mut app, KeyCode::Char('d'));
    app
}

#[test]
fn a_long_question_scrolls_above_its_answers() {
    for (width, height) in [(40, 12), (80, 24), (40, 5)] {
        let mut app = long_question();
        let mut read = String::new();
        let (mut at, all) = place_at(&app, width, height).expect("more than fits");
        loop {
            let shown = screen_rows(&app, width, height).join("\n");
            assert!(shown.contains("Enter or y: yes"), "{shown}");
            assert!(shown.contains("any other key: no"), "{shown}");
            read += &shown;
            if at == all {
                break;
            }
            press(&mut app, KeyCode::PageDown);
            let next = place_at(&app, width, height).unwrap().0;
            assert!(next > at, "{width}x{height} stuck at {at}");
            at = next;
        }
        for word in 1..=200 {
            assert!(read.contains(&format!("w{word}.")), "no word {word}");
        }
    }
}

#[test]
fn moving_through_a_question_never_answers_it() {
    let mut app = long_question();
    let (first, all) = place_at(&app, 40, 12).unwrap();
    for code in [
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::PageUp,
        KeyCode::PageDown,
        KeyCode::Home,
        KeyCode::End,
        KeyCode::Char('j'),
        KeyCode::Char('k'),
        KeyCode::Char('g'),
        KeyCode::Char('G'),
    ] {
        press(&mut app, code);
        assert!(app.confirming().is_some(), "{code:?} answered");
        screen_rows(&app, 40, 12);
    }
    assert_eq!(place_at(&app, 40, 12), Some((all, all)));
    assert!(first < all);
    assert!(app.pending_spawn.is_none());

    // The answers are as before, wherever it has been read to.
    for yes in [KeyCode::Enter, KeyCode::Char('y')] {
        let mut app = long_question();
        screen_rows(&app, 40, 12);
        press(&mut app, KeyCode::PageDown);
        press(&mut app, yes);
        assert!(app.confirming().is_none() && app.pending_spawn.is_some());
    }
    for no in [KeyCode::Char('n'), KeyCode::Char('q'), KeyCode::Esc] {
        let mut app = long_question();
        screen_rows(&app, 40, 12);
        press(&mut app, no);
        assert!(app.confirming().is_none() && app.pending_spawn.is_none());
        assert!(app.running);
    }
}

#[test]
fn a_short_question_ignores_moving_keys() {
    let mut app = asking_app(&["alpha"]);
    press(&mut app, KeyCode::Char('d'));
    let before = screen_rows(&app, 40, 12);
    assert_eq!(said_place(&before), None);

    press_all(&mut app, &[KeyCode::Down, KeyCode::PageDown, KeyCode::End]);

    assert_eq!(screen_rows(&app, 40, 12), before);
    assert!(app.confirming().is_some());
}

#[tokio::test]
async fn the_short_help_scrolls_where_it_doesnt_fit() {
    let mut app = help_app().await;
    press(&mut app, KeyCode::Char('?'));
    assert_eq!(place_at(&app, 80, 24), None);
    assert_eq!(place_at(&app, 40, 8), Some((6, 8)));
    press(&mut app, KeyCode::Char('j'));
    assert_eq!(place_at(&app, 40, 8), Some((7, 8)));
    press(&mut app, KeyCode::End);
    let shown = screen_rows(&app, 40, 8);
    assert_eq!(said_place(&shown).as_deref(), Some("8 of 8"));
    assert!(shown.join("\n").contains("quit"));
    press(&mut app, KeyCode::Esc);
    assert!(app.help().is_none());

    press(&mut app, KeyCode::Char('?'));
    assert_eq!(place_at(&app, 40, 8), Some((6, 8)), "from the top again");
}

#[tokio::test]
async fn keys_go_to_the_error_log_where_it_covers_the_help() {
    let mut app = help_app().await;
    press(&mut app, KeyCode::Char('?'));
    app.push_error("v".into(), "broke".into());
    // As a list that fails does.
    app.show_list_failure();

    press(&mut app, KeyCode::Char('q'));

    assert!(app.running);
    assert!(app.error_log().is_none());
    assert!(app.help().is_some());
}

#[tokio::test]
async fn popups_draw_on_terminals_too_small_for_them() {
    let sizes = [(1, 1), (3, 3), (10, 4), (20, 2), (40, 3), (40, 4)];
    let draw = |app: &App| {
        for (width, height) in sizes {
            screen_rows(app, width, height);
        }
    };
    let mut app = long_log(20).await;
    draw(&app);
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('?'));
    draw(&app);
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('a'));
    draw(&app);
    draw(&long_question());
}

/// Whether the popup `alone` shows over the screen `under` it, all of it shows
/// on `screen` too.
fn shows_whole(under: &[String], alone: &[String], screen: &[String]) -> bool {
    let cells = |rows: &[String]| -> Vec<Vec<char>> {
        rows.iter().map(|row| row.chars().collect()).collect()
    };
    let (under, alone, screen) = (cells(under), cells(alone), cells(screen));
    let changed: Vec<(usize, usize)> = (0..alone.len())
        .flat_map(|y| (0..alone[y].len()).map(move |x| (y, x)))
        .filter(|&(y, x)| alone[y][x] != under[y][x])
        .collect();
    let rows = changed.iter().map(|&(y, _)| y);
    let columns = changed.iter().map(|&(_, x)| x);
    let (top, bottom) = (rows.clone().min().unwrap(), rows.max().unwrap());
    let (left, right) = (columns.clone().min().unwrap(), columns.max().unwrap());
    (top..=bottom).all(|y| screen[y][left..=right] == alone[y][left..=right])
}

#[tokio::test]
async fn the_popup_drawn_on_top_gets_the_key_when_an_error_arrives() {
    let which = |app: &App| {
        [
            app.help().is_some(),
            app.error_log().is_some(),
            app.menu().is_some(),
            app.confirming().is_some(),
        ]
    };
    for (opens, log_on_top) in [('?', true), ('a', false), ('d', false)] {
        let mut app = if opens == 'd' {
            asking_app(&["alpha"])
        } else {
            help_app().await
        };
        let shot = |app: &App| screen_rows(app, 60, 20);
        app.push_error("v".into(), ["broke"; 30].join("\n"));
        let under = shot(&app);
        app.open_errors();
        let log = shot(&app);
        app.dismiss_errors();
        press(&mut app, KeyCode::Char(opens));
        let other = shot(&app);
        let before = which(&app);

        // As a list that fails does.
        app.show_list_failure();
        let both = shot(&app);
        let (front, behind) = if log_on_top {
            (&log, &other)
        } else {
            (&other, &log)
        };
        assert!(shows_whole(&under, front, &both), "{opens}: {both:#?}");
        assert!(!shows_whole(&under, behind, &both), "{opens}: {both:#?}");

        // `Esc` closes any of them, so which one goes says who got it.
        press(&mut app, KeyCode::Esc);
        let left = if log_on_top {
            before
        } else {
            [false, true, false, false]
        };
        assert_eq!(which(&app), left, "{opens}");
        assert_eq!(shot(&app), *behind, "{opens}");
    }
}

#[tokio::test]
async fn help_picked_over_the_error_log_opens_under_it() {
    let mut app = help_app().await;
    press(&mut app, KeyCode::Char('a'));
    app.push_error("v".into(), "broke".into());
    app.show_list_failure();
    for c in "toggle help".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    assert!(app.menu().is_none() && app.help().is_some());

    press(&mut app, KeyCode::Esc);

    assert!(app.error_log().is_none(), "the log had the key");
    assert!(app.help().is_some());
}
