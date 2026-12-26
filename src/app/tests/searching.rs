use super::*;

#[test]
fn a_tab_in_a_cell_shows_as_a_space() {
    let mut app = searchable_app(&["ab\tcd"]);
    app.lists.shown_mut().set_search_text("b c");
    let mut terminal = Terminal::new(TestBackend::new(20, 4)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let row: String = (0..20).map(|x| buffer[(x, 1)].symbol()).collect();
    assert_eq!(row.trim_end(), "ab cd");
    // The highlight is on the characters it matched, the space among them.
    let styles: Vec<_> = (0..5).map(|x| buffer[(x, 1)].modifier).collect();
    let highlighted: Vec<bool> = (0..5)
        .map(|x| buffer[(x, 1)].bg != buffer[(0, 1)].bg || styles[x as usize] != styles[0])
        .collect();
    assert_eq!(highlighted, [false, true, true, true, false]);
    // The data is as it was.
    assert_eq!(
        app.lists.shown().view().items[0].text("name"),
        Some("ab\tcd")
    );
}

/// A view filtered by `from` with the cursor on `on`, then filtered by `to`,
/// with a search prompt opened before that list is in.
async fn searching_as_the_list_changes(from: &str, on: &str, to: &str) -> (App, tempfile::TempDir) {
    let (mut app, temp) = filtering_app("", from, None);
    open(&mut app).await;
    let index = app.lists.shown().view().index_of(on).unwrap();
    app.lists.shown_mut().rows_mut().go_to(index);
    flag(&temp, "hold");
    filter_by(&mut app, to);
    press(&mut app, KeyCode::Char('/'));
    unflag(&temp, "hold");
    listed(&mut app).await;
    (app, temp)
}

#[tokio::test]
async fn cancelling_a_search_returns_to_its_row_wherever_the_list_put_it() {
    for (from, on, to) in [("a", "cat", ""), ("", "cat", "a")] {
        let (mut app, _temp) = searching_as_the_list_changes(from, on, to).await;
        press(&mut app, KeyCode::Esc);
        assert_eq!(
            app.lists.shown().current_item().unwrap().id,
            on,
            "{from:?} to {to:?}"
        );
    }
}

#[tokio::test]
async fn a_search_that_matches_nothing_returns_to_its_row() {
    let (mut app, _temp) = searching_as_the_list_changes("a", "cat", "").await;
    type_keys(&mut app, "zzz");
    assert_eq!(app.lists.shown().current_item().unwrap().id, "cat");
    // As does one erased again.
    for _ in 0..3 {
        press(&mut app, KeyCode::Backspace);
    }
    assert_eq!(app.lists.shown().current_item().unwrap().id, "cat");
}

#[tokio::test]
async fn a_search_whose_row_has_gone_leaves_the_cursor_where_it_is() {
    let (mut app, _temp) = searching_as_the_list_changes("", "bee", "a").await;
    type_keys(&mut app, "an");
    assert_eq!(app.lists.shown().current_item().unwrap().id, "ant");
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.lists.shown().current_item().unwrap().id, "ant");
}

#[tokio::test]
async fn a_search_opened_before_any_row_returns_to_the_top() {
    for undo in [KeyCode::Char('z'), KeyCode::Backspace, KeyCode::Esc] {
        let temp = tempfile::tempdir().unwrap();
        let go = temp.path().join("go");
        let config = Config::with_views("", &[("v", &format!("[list]\ncommand = \"while [ ! -e '{}' ]; do sleep 0.01; done; printf 'ant\\\\nbat\\\\nbee\\\\n'\"\n", go.display()))])
            .unwrap();
        let mut app = App::new(config, None, None);
        app.lists.shown_mut().load();
        app.dispatch_action(Action::Search);
        std::fs::write(&go, "").unwrap();
        listed(&mut app).await;

        type_keys(&mut app, "be");
        assert_eq!(app.lists.shown().current_item().unwrap().id, "bee");
        press(&mut app, undo);
        if undo == KeyCode::Backspace {
            press(&mut app, undo);
        }
        assert_eq!(
            app.lists.shown().current_item().unwrap().id,
            "ant",
            "{undo:?}"
        );
        assert!(!app.lists.shown().rows().is_held(), "{undo:?}");
    }
}

#[tokio::test]
async fn a_search_returns_to_the_row_selected_after_it_opened() {
    // What the list prints before the search opens, and after.
    for (before, after) in [("", "ant bat bee"), ("ant", "bat bee")] {
        for undo in [&[KeyCode::Char('z'), KeyCode::Esc][..], &[KeyCode::Esc]] {
            let temp = tempfile::tempdir().unwrap();
            let go = temp.path().join("go");
            let config = Config::with_views("", &[("v", &format!("[list]\ncommand = \"for i in {before}; do echo $i; done; while [ ! -e '{}' ]; do sleep 0.01; done; for i in {after}; do echo $i; done\"\n", go.display()))])
            .unwrap();
            let mut app = App::new(config, None, None);
            app.lists.shown_mut().view_mut().sought = Some(Sought {
                id: "bat".into(),
                read: true,
            });
            app.lists.shown_mut().load();
            let listed_first = before.split_whitespace().count();
            drain_until(&mut app, |app| {
                app.lists.shown().view().items.len() == listed_first
            })
            .await;
            app.dispatch_action(Action::Search);
            std::fs::write(&go, "").unwrap();
            listed(&mut app).await;
            assert_eq!(app.lists.shown().current_item().unwrap().id, "bat");

            for &key in undo {
                press(&mut app, key);
                assert_eq!(
                    app.lists.shown().current_item().unwrap().id,
                    "bat",
                    "{before:?} {key:?}"
                );
            }
            assert!(app.lists.shown().rows().is_held());
        }
    }
}

#[test]
fn each_key_of_a_search_looks_from_where_the_prompt_opened() {
    let mut app = searchable_app(&["one", "ab", "abc"]);
    press(&mut app, KeyCode::Char('/'));
    type_keys(&mut app, "abc");
    assert_eq!(app.lists.shown().current_item().unwrap().id, "abc");

    press(&mut app, KeyCode::Backspace);

    assert_eq!(
        app.lists.shown().current_item().unwrap().id,
        "ab",
        "the first from there"
    );
}

#[test]
fn slash_starts_an_empty_incremental_search_without_narrowing_the_list() {
    let mut app = searchable_app(&["one", "two", "three", "four"]);
    press(&mut app, KeyCode::Char('/'));
    assert!(app.searching());
    assert_eq!(app.typed(), Some(""));
    assert_eq!(app.lists.shown().list_selected(), 0);

    type_keys(&mut app, "th");

    assert_eq!(app.lists.shown().search_text(), "th");
    assert_eq!(
        app.lists.shown().list_selected(),
        2,
        "the cursor moves to the first match"
    );
    assert_eq!(shown(&app), ["one", "two", "three", "four"]);

    press(&mut app, KeyCode::Enter);
    assert!(!app.searching());
    assert_eq!(app.lists.shown().search_text(), "th");
    assert_eq!(app.lists.shown().list_selected(), 2);

    press(&mut app, KeyCode::Char('/'));
    assert!(app.searching());
    assert_eq!(app.typed(), Some(""));
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.lists.shown().search_text(), "");
}

#[test]
fn question_mark_searches_backward_from_the_cursor() {
    let mut app = searchable_app(&["one", "two", "three"]);
    app.lists.shown_mut().rows_mut().go_to(2);

    press(&mut app, KeyCode::Char('?'));
    assert_eq!(
        app.lists.shown().search_direction(),
        SearchDirection::Backward
    );
    type_keys(&mut app, "o");

    assert_eq!(
        app.lists.shown().list_selected(),
        1,
        "found two above three"
    );
}

#[test]
fn next_and_previous_move_between_matches_and_wrap() {
    let mut app = searchable_app(&["one", "two", "three", "stone"]);
    press(&mut app, KeyCode::Char('n'));
    press(&mut app, KeyCode::Char('N'));
    assert_eq!(
        app.lists.shown().list_selected(),
        0,
        "nothing happens before a search"
    );

    press(&mut app, KeyCode::Char('/'));
    type_keys(&mut app, "o");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.lists.shown().list_selected(), 0);

    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.lists.shown().list_selected(), 1);
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.lists.shown().list_selected(), 3);
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(
        app.lists.shown().list_selected(),
        0,
        "n wraps to the first match"
    );
    press(&mut app, KeyCode::Char('N'));
    assert_eq!(
        app.lists.shown().list_selected(),
        3,
        "N wraps to the last match"
    );
    press(&mut app, KeyCode::Char('N'));
    assert_eq!(app.lists.shown().list_selected(), 1);
}

#[test]
fn n_and_capital_n_follow_the_active_search_direction() {
    let mut app = searchable_app(&["one", "two", "three", "four"]);
    app.lists.shown_mut().rows_mut().go_to(2);

    press(&mut app, KeyCode::Char('?'));
    type_keys(&mut app, "o");
    press(&mut app, KeyCode::Enter);
    assert_eq!(
        app.lists.shown().list_selected(),
        1,
        "backward search lands on two"
    );

    press(&mut app, KeyCode::Char('n'));
    assert_eq!(
        app.lists.shown().list_selected(),
        0,
        "n repeats the backward search"
    );
    press(&mut app, KeyCode::Char('N'));
    assert_eq!(app.lists.shown().list_selected(), 1, "N reverses it");
}

#[test]
fn cancelling_a_search_prompt_restores_the_previous_search_direction() {
    let mut app = searchable_app(&["one", "two", "three", "four"]);
    press(&mut app, KeyCode::Char('/'));
    type_keys(&mut app, "o");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.lists.shown().list_selected(), 1);

    press(&mut app, KeyCode::Char('?'));
    type_keys(&mut app, "th");
    press(&mut app, KeyCode::Esc);

    assert_eq!(
        app.lists.shown().search_direction(),
        SearchDirection::Forward
    );
    assert_eq!(
        (
            app.lists.shown().search_text(),
            app.lists.shown().list_selected()
        ),
        ("o", 1)
    );
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.lists.shown().list_selected(), 3, "n still goes forward");
}

#[tokio::test]
async fn switching_views_keeps_the_search_direction() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join("views")).unwrap();
    for name in ["a", "b"] {
        std::fs::write(
            temp.path().join(format!("views/{name}.toml")),
            "[list]\ncommand = \"true\"\n",
        )
        .unwrap();
    }
    let path = temp.path().join("config.toml");
    std::fs::write(
        &path,
        "default_view = \"a\"\n[keybindings]\n\"?\" = \"search_backward\"\n",
    )
    .unwrap();
    let mut app = App::new(Config::load(Some(path)).unwrap(), None, None);
    for id in ["one", "two", "three", "four"] {
        let mut item = Item::new(id);
        item.set_value("name", serde_json::Value::String(id.into()));
        app.lists.shown_mut().view_mut().upsert_item(item);
    }
    app.lists.shown_mut().view_mut().status_tx =
        Some(updates::channel(&app.lists.shown().view().wake).0);
    app.lists.shown_mut().recompute_cache();

    app.lists.shown_mut().rows_mut().go_to(2);
    press(&mut app, KeyCode::Char('?'));
    type_keys(&mut app, "o");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.lists.shown().list_selected(), 1);

    app.open_view("b");
    app.open_view("a");
    assert_eq!(app.lists.shown().view().config.name, "a");
    assert_eq!(
        app.lists.shown().search_direction(),
        SearchDirection::Backward
    );
    assert_eq!(
        (
            app.lists.shown().search_text(),
            app.lists.shown().list_selected()
        ),
        ("o", 1)
    );
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.lists.shown().list_selected(), 0);
}

#[test]
fn escape_cancels_the_search_prompt_without_changing_the_active_search() {
    let mut app = searchable_app(&["one", "two", "three"]);
    press(&mut app, KeyCode::Char('/'));
    type_keys(&mut app, "t");
    press(&mut app, KeyCode::Enter);
    assert_eq!(
        (
            app.lists.shown().search_text(),
            app.lists.shown().list_selected()
        ),
        ("t", 1)
    );

    press(&mut app, KeyCode::Char('/'));
    type_keys(&mut app, "th");
    assert_eq!(
        (
            app.lists.shown().search_text(),
            app.lists.shown().list_selected()
        ),
        ("th", 2)
    );
    press(&mut app, KeyCode::Esc);

    assert!(!app.searching());
    assert_eq!(
        (
            app.lists.shown().search_text(),
            app.lists.shown().list_selected()
        ),
        ("t", 1)
    );
}

#[test]
fn search_is_a_smart_case_substring_not_a_fuzzy_match() {
    let mut app = searchable_app(&["Alpha", "beta", "ALPINE"]);
    press(&mut app, KeyCode::Char('/'));
    type_keys(&mut app, "alp");
    assert_eq!(app.lists.shown().search_text(), "alp");
    assert_eq!(app.lists.shown().list_selected(), 0);

    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('/'));
    type_keys(&mut app, "ALP");
    press(&mut app, KeyCode::Enter);
    assert_eq!(
        app.lists.shown().list_selected(),
        2,
        "uppercase query is case-sensitive"
    );

    press(&mut app, KeyCode::Char('/'));
    type_keys(&mut app, "ap");
    assert_eq!(app.lists.shown().search_text(), "ap");
    assert_eq!(
        app.lists.shown().list_selected(),
        2,
        "substring only: none of these contain ap, so the cursor stays"
    );
}
