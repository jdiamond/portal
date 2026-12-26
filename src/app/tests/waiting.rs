//! What commands send waits while a picker or a question is open, so that what
//! is chosen there is about what's on screen.

use super::*;

const LIST: &str = r#"{"id":"1","name":"bran"}
{"id":"2","name":"cat"}
{"id":"3","name":"dog"}
"#;

/// A view of `LIST` sorted by name, filtered to the names holding an `a` or an
/// `o`, with the cursor on the second, `cat`. Its list command waits while
/// there is a file named `hold`.
async fn waiting_app() -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().display();
    std::fs::write(temp.path().join("list"), LIST).unwrap();
    let config = Config::with_views(&format!(r#"{defaults}
"#, defaults = include_str!("../../../config/defaults.toml")), &[("v", &format!(r#"
default_sort = "name"

[list]
format = "jsonl"
key_field = "id"
command = """while [ -e '{dir}/hold' ]; do sleep 0.01; done; cat '{dir}/list'"""

[sorts.name]
field = "name"

[actions]
note = {{ run = "echo {{{{name}}}} >> '{dir}/ran'", mode = "background" }}
ask = {{ run = "echo {{{{name}}}} >> '{dir}/ran'", mode = "background", confirm = '{{"Note " + item.name + "?"}}' }}

[keybindings]
"c" = "ask"
"#))])
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    type_keys(&mut app, "j");
    assert_eq!(current(&app), "2");
    (app, temp)
}

/// Lists that drop `cat`, move it, and put a row above it.
const DROPPED: &str = r#"{"id":"1","name":"bran"}
{"id":"3","name":"dog"}
"#;
const RENAMED: &str = r#"{"id":"1","name":"bran"}
{"id":"2","name":"zoo"}
{"id":"3","name":"dog"}
"#;
const ADDED: &str = r#"{"id":"0","name":"ant"}
{"id":"1","name":"bran"}
{"id":"2","name":"cat"}
{"id":"3","name":"dog"}
"#;

fn names(app: &App) -> Vec<String> {
    let indices = app.lists.shown().filtered_indices().iter();
    indices
        .map(|&index| {
            app.lists.shown().view().items[index]
                .display_name()
                .to_string()
        })
        .collect()
}

/// Start listing `lines`, to arrive once something has been opened.
fn list_later(app: &mut App, temp: &tempfile::TempDir, lines: &str) {
    flag(temp, "hold");
    std::fs::write(temp.path().join("list"), lines).unwrap();
    app.lists.shown_mut().load();
}

/// Give the list command long enough to send everything, and take turns as the
/// event loop does.
async fn arrive(app: &mut App, temp: &tempfile::TempDir) {
    unflag(temp, "hold");
    for _ in 0..30 {
        tokio::time::sleep(Duration::from_millis(10)).await;
        app.drain_status();
        app.schedule_details();
    }
}

#[tokio::test]
async fn a_new_list_waits_while_a_picker_or_a_question_is_open() {
    // The actions, the views, the themes, the sorts, and a question. Then a
    // picker opened from a picker, and a question.
    let opened: [&[&str]; 7] = [
        &["a"],
        &["v"],
        &["t"],
        &["S"],
        &["c"],
        &["a", "choose sort"],
        &["a", "ask"],
    ];
    for steps in opened {
        for lines in [DROPPED, RENAMED, ADDED] {
            let (mut app, temp) = waiting_app().await;
            list_later(&mut app, &temp, lines);
            type_keys(&mut app, steps[0]);
            for label in &steps[1..] {
                type_keys(&mut app, label);
                press(&mut app, KeyCode::Enter);
            }
            assert!(app.popups.choosing(), "{steps:?}");

            arrive(&mut app, &temp).await;
            assert_eq!(names(&app), ["bran", "cat", "dog"], "{steps:?}");
            assert_eq!(current(&app), "2", "{steps:?}");

            press(&mut app, KeyCode::Esc);
            assert!(!app.popups.choosing(), "{steps:?}");
            listed(&mut app).await;
            assert_ne!(names(&app), ["bran", "cat", "dog"], "{steps:?}");
        }
    }
}

#[tokio::test]
async fn what_is_chosen_runs_on_what_it_was_opened_for_and_then_the_rows_catch_up() {
    for steps in [&["a", "note"][..], &["a", "ask", "y"], &["c", "y"]] {
        for lines in [DROPPED, RENAMED, ADDED] {
            let (mut app, temp) = waiting_app().await;
            list_later(&mut app, &temp, lines);
            type_keys(&mut app, steps[0]);
            arrive(&mut app, &temp).await;

            for step in &steps[1..] {
                type_keys(&mut app, step);
                if *step != "y" {
                    press(&mut app, KeyCode::Enter);
                }
            }
            assert!(!app.popups.choosing(), "{steps:?}");
            listed(&mut app).await;
            finished(&mut app).await;

            let ran = std::fs::read_to_string(temp.path().join("ran")).unwrap();
            assert_eq!(ran, "cat\n", "{steps:?}");
            assert_eq!(
                app.lists.shown().view().items.len(),
                lines.lines().count(),
                "{steps:?}"
            );
        }
    }
}

#[tokio::test]
async fn help_and_the_error_log_hold_nothing_back() {
    for key in ['?', 'e'] {
        let (mut app, temp) = waiting_app().await;
        app.push_error("v".into(), "failed".into());
        list_later(&mut app, &temp, ADDED);
        press(&mut app, KeyCode::Char(key));

        arrive(&mut app, &temp).await;

        assert_eq!(names(&app), ["ant", "bran", "cat", "dog"], "{key}");
    }
}

#[tokio::test]
async fn what_waited_is_drawn_on_the_turn_after_closing_with_no_further_key() {
    let (mut app, temp) = waiting_app().await;
    let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
    list_later(&mut app, &temp, ADDED);
    press(&mut app, KeyCode::Char('a'));
    arrive(&mut app, &temp).await;
    app.drain_status();
    app.take_redraw();

    // The updates still waiting ask for no frame.
    app.drain_status();
    assert!(!app.redraw);

    let mut keys = stream::iter([Ok(Event::Key(KeyEvent::from(KeyCode::Esc)))]);
    app.turn(&mut terminal, &mut keys).await.unwrap();
    assert_eq!(names(&app), ["bran", "cat", "dog"]);
    app.turn(&mut terminal, &mut no_events()).await.unwrap();
    assert!(names(&app).contains(&"ant".to_string()));
}
