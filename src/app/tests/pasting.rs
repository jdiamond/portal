use super::filtering::{pass, timed_app};
use super::*;

fn paste(app: &mut App, text: &str) {
    app.handle_event(Event::Paste(text.into()));
}

#[test]
fn a_paste_is_one_line_in_an_open_prompt_which_stays_open() {
    for open in ['=', '/', '?'] {
        for (pasted, line) in [("apple\n", "apple"), ("apple\r\npie\r", "apple pie")] {
            let mut app = searchable_app(&["apple pie", "banana"]);
            press(&mut app, KeyCode::Char(open));
            paste(&mut app, pasted);
            assert_eq!(app.typed(), Some(line), "{open} {pasted:?}");
        }
    }
}

#[test]
fn the_list_follows_a_paste_as_it_does_typing() {
    let mut app = searchable_app(&["ant", "bee", "cat"]);
    press(&mut app, KeyCode::Char('='));
    app.take_redraw();
    paste(&mut app, "be\n");
    assert_eq!(
        (app.lists.shown().filter_text(), shown(&app)),
        ("be", vec!["bee"])
    );
    assert!(app.take_redraw());
    press(&mut app, KeyCode::Enter);
    assert_eq!(
        (app.filtering(), app.lists.shown().filter_text()),
        (false, "be")
    );

    let mut app = searchable_app(&["ant", "bee", "cat"]);
    press(&mut app, KeyCode::Char('/'));
    paste(&mut app, "cat\r");
    assert_eq!(
        (
            app.lists.shown().search_text(),
            app.lists.shown().list_selected()
        ),
        ("cat", 2)
    );
}

#[test]
fn a_paste_goes_in_at_the_text_cursor() {
    let mut app = searchable_app(&["abcd"]);
    type_keys(&mut app, "=ad");
    press(&mut app, KeyCode::Left);
    paste(&mut app, "bc");
    assert_eq!(app.typed(), Some("abcd"));
    assert_eq!(app.lists.shown().filter_text(), "abcd");
}

#[tokio::test(start_paused = true)]
async fn a_paste_waits_out_the_debounce_as_typing_does() {
    let mut app = timed_app("filter_debounce = 500", "");
    type_keys(&mut app, "=");
    paste(&mut app, "b");
    assert_eq!(app.next_wake(), Some(Duration::from_millis(500)));
    pass(&mut app, 400).await;
    paste(&mut app, "e");
    pass(&mut app, 400).await;
    assert!(app.filter_unapplied(), "pasting restarted the wait");
    // A paste that comes to nothing doesn't.
    paste(&mut app, "\n");
    pass(&mut app, 100).await;
    assert_eq!(shown(&app), ["bee"]);

    let mut app = timed_app("filter_on = \"enter\"", "");
    type_keys(&mut app, "=");
    paste(&mut app, "be");
    assert!(app.filter_unapplied());
    assert_eq!(app.next_wake(), None);
}

#[test]
fn a_paste_in_the_list_does_nothing() {
    let mut app = searchable_app(&["ant", "bee"]);
    app.take_redraw();
    // Each of these would act if typed.
    paste(&mut app, "j =be\rq");
    assert!(app.running && !app.take_redraw());
    assert!(app.prompt().is_none() && app.menu().is_none());
    assert_eq!(
        (
            app.lists.shown().list_selected(),
            app.lists.shown().filter_text()
        ),
        (0, "")
    );
    assert!(app.lists.shown().view().selected.is_empty());
}

#[test]
fn a_paste_answers_no_question_and_closes_no_popup() {
    let mut app = asking_app(&["one"]);
    press(&mut app, KeyCode::Char('d'));
    app.take_redraw();
    paste(&mut app, "y\r\u{1b}n");
    assert!(question(&app).is_some() && app.pending_spawn.is_none());
    assert!(!app.take_redraw());

    let mut app = searchable_app(&["ant"]);
    app.dispatch_action(Action::Help);
    paste(&mut app, "q\r\u{1b}");
    assert!(app.running && app.help().is_some());

    let mut app = searchable_app(&["ant"]);
    app.push_error("ant".into(), "nope".into());
    app.open_errors();
    paste(&mut app, "cq\r");
    assert!(app.running && app.error_log().is_some());
    assert_eq!(app.errors.len(), 1);
}

#[test]
fn a_paste_is_added_to_a_pickers_query_and_runs_nothing() {
    let (mut app, _temp) = menu_app("");
    let mut item = Item::new("alpha");
    item.set_value("name", serde_json::Value::String("alpha".into()));
    app.lists.shown_mut().view_mut().upsert_item(item);
    app.lists.shown_mut().recompute_cache();
    app.dispatch_action(Action::ActionPicker);
    press(&mut app, KeyCode::Down);
    paste(&mut app, "re\nmove\r\n");
    let menu = app.menu().expect("still open");
    assert_eq!((menu.query.as_str(), menu.selected), ("re move", 0));
    assert!(app.pending_spawn.is_none());
}

#[test]
fn a_paste_in_the_theme_picker_shows_the_theme_it_reaches() {
    let mut app = themed_app();
    press(&mut app, KeyCode::Char('t'));
    paste(&mut app, "mocha\n");
    assert_eq!(app.theme_name, "catppuccin-mocha");
}

#[test]
fn a_popup_over_a_prompt_takes_the_paste_from_it() {
    let mut app = searchable_app(&["ant"]);
    type_keys(&mut app, "=a");
    app.dispatch_action(Action::ThemePicker);
    paste(&mut app, "mo");
    assert_eq!(app.menu().unwrap().query, "mo");
    assert_eq!(app.typed(), Some("a"));

    app.popups.close();
    app.dispatch_action(Action::Help);
    paste(&mut app, "nt");
    assert_eq!(app.typed(), Some("a"));
}
