//! What the title bar says of a view with a `title`, as its vars change.

use super::*;
use crate::expr::Argument;

/// An app on a view `v` with this `title`, which a filter, a sort, and going to
/// it again from itself each give other vars.
fn titled(title: &str) -> App {
    let view = format!(
        r#"
title = '{title}'
label = "Things"

[vars]
at = "top"
q = ""
order = ""

[list]
command = "true"
filter_var = "q"

[sorts.newest]
vars = {{ order = "new" }}

[actions]
in = {{ view = "v", with = {{ at = "in" }} }}

[keybindings]
"i" = "in"
"#
    );
    let keys = r#"
[keybindings]
"[" = "back"
"]" = "forward"
"s" = "next_sort"
"=" = "filter"
"#;
    App::new(
        Config::with_views(keys, &[("v", &view)]).unwrap(),
        None,
        None,
    )
}

/// What a turn of the event loop does with the bars and what they report.
fn draw(app: &mut App) {
    app.take_redraw();
    app.collect_reports();
}

#[tokio::test]
async fn a_filter_a_sort_back_and_forward_each_show_the_right_title() {
    let mut app = titled(r#"{vars.at + "|" + vars.q + "|" + vars.order}"#);
    assert_eq!(ui::bar::view_title(&app), "top||");

    press_all(
        &mut app,
        &[KeyCode::Char('='), KeyCode::Char('a'), KeyCode::Enter],
    );
    assert_eq!(ui::bar::view_title(&app), "top|a|");
    press(&mut app, KeyCode::Char('s'));
    assert_eq!(ui::bar::view_title(&app), "top|a|new");

    press(&mut app, KeyCode::Char('i'));
    assert_eq!(ui::bar::view_title(&app), "in||");
    press(&mut app, KeyCode::Char('['));
    assert_eq!(ui::bar::view_title(&app), "top|a|new");
    press(&mut app, KeyCode::Char(']'));
    assert_eq!(ui::bar::view_title(&app), "in||");
}

#[tokio::test]
async fn a_title_is_worked_out_again_only_once_the_vars_change() {
    let mut app = titled("{vars.at}");
    draw(&mut app);
    assert_eq!(ui::bar::view_title(&app), "top");

    // Another expression in its place shows whether it is run.
    app.lists.shown_mut().view_mut().config_mut().title =
        Some(Argument::title(r#"{"again " + vars.q}"#).unwrap());
    draw(&mut app);
    draw(&mut app);
    assert_eq!(ui::bar::view_title(&app), "top", "nothing changed");

    press_all(
        &mut app,
        &[KeyCode::Char('='), KeyCode::Char('a'), KeyCode::Enter],
    );
    assert_eq!(ui::bar::view_title(&app), "again a");
}

#[tokio::test]
async fn a_title_that_comes_to_blank_text_is_the_label() {
    for title in ["  ", r#"{vars.q + " "}"#] {
        assert_eq!(ui::bar::view_title(&titled(title)), "Things", "{title:?}");
    }
}

#[tokio::test]
async fn a_tab_in_a_title_is_a_space() {
    let app = titled(r#"{"a\tb"}"#);
    assert_eq!(ui::bar::view_title(&app), "a b");
}

#[tokio::test]
async fn a_title_that_fails_with_other_values_shows_the_label_and_is_told_once() {
    for (other, told) in [
        ("vars.nothing", "No such key: nothing"),
        ("null", "gave no value"),
        ("[vars.at]", "must give text or a number"),
    ] {
        let mut app = titled(&format!(
            r#"{{vars.at == "top" ? dyn("Top") : dyn({other})}}"#
        ));
        draw(&mut app);
        assert!(app.errors.is_empty(), "{other}");

        press(&mut app, KeyCode::Char('i'));
        draw(&mut app);
        assert_eq!(ui::bar::view_title(&app), "Things", "{other}");
        press(&mut app, KeyCode::Char('s'));
        draw(&mut app);
        draw(&mut app);

        assert_eq!(app.errors.len(), 1, "{other}: {:?}", app.errors);
        let (name, message) = &app.errors[0];
        assert_eq!(name, "v");
        assert!(message.starts_with("views.v.title: "), "{message}");
        assert!(message.contains(told), "{message}");
    }
}
