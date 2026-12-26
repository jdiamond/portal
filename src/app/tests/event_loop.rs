use super::*;

#[test]
fn a_new_app_draws_once_and_then_waits() {
    let mut app = themed_app();
    assert!(app.take_redraw());
    assert!(!app.take_redraw());
    assert!(!app.take_redraw());
}

#[test]
fn a_key_press_a_resize_or_an_error_asks_for_a_redraw() {
    let mut app = themed_app();
    app.take_redraw();

    // Even a key that does nothing, which the app can't tell from outside.
    app.handle_key(KeyEvent::from(KeyCode::F(12)));
    assert!(app.take_redraw());
    assert!(!app.take_redraw());

    app.push_error("x".into(), "failed".into());
    assert!(app.take_redraw());
    assert!(!app.take_redraw());
}

#[test]
fn a_message_that_expires_asks_for_a_redraw() {
    let mut app = themed_app();
    app.take_redraw();

    app.notice = Some(("Refreshing".into(), Instant::now()));
    assert!(app.take_redraw(), "the message appeared");
    assert!(!app.take_redraw());

    let long_ago = Instant::now() - notice() - Duration::from_secs(1);
    app.notice = Some(("Refreshing".into(), long_ago));
    assert!(app.take_redraw(), "the message went away");
    assert!(!app.take_redraw());
}

#[test]
fn a_message_beside_a_prompt_asks_for_a_redraw_when_it_goes() {
    let mut app = themed_app();
    app.notice = Some(("Refreshing".into(), Instant::now()));
    app.take_redraw();

    app.open_filter_prompt();
    assert!(app.take_redraw(), "the prompt opened");
    app.notice = None;
    assert!(app.take_redraw(), "the message was beside it");
    assert!(!app.take_redraw());
}

#[tokio::test]
async fn updates_from_a_command_ask_for_a_redraw_and_silence_does_not() {
    let mut app = sorted_app("");
    app.take_redraw();

    finish_list(&mut app).await;
    assert!(app.take_redraw(), "the rows arrived");

    app.drain_status();
    app.schedule_details();
    assert!(!app.take_redraw(), "nothing came in");
}

/// How long a notice stays when nothing says.
fn notice() -> Duration {
    Duration::from_millis(NOTICE_DURATION_MS)
}

#[test]
fn an_idle_app_has_nothing_to_wake_for() {
    let app = themed_app();
    assert_eq!(app.next_wake(), None);
}

#[test]
fn a_spinner_wakes_the_app_for_its_next_step() {
    let mut app = themed_app();
    app.view.listing = true;
    let wait = app.next_wake().expect("the spinner turns");
    assert!(wait <= Duration::from_millis(SPINNER_STEP_MS), "{wait:?}");
}

#[test]
fn a_message_wakes_the_app_for_when_it_is_over() {
    let mut app = themed_app();
    app.notice = Some(("Refreshing".into(), Instant::now()));
    let wait = app.next_wake().unwrap();
    assert!(
        wait > notice() - Duration::from_secs(1) && wait <= notice(),
        "{wait:?}"
    );

    app.notice = Some(("Refreshing".into(), Instant::now() - notice() * 2));
    assert_eq!(app.next_wake(), None, "it's over already");
}

#[test]
fn done_wakes_the_app_for_when_it_goes() {
    let mut app = themed_app();
    app.view.operations_done_at = Some(SystemTime::now());
    let wait = app.next_wake().unwrap();
    assert!(wait <= notice(), "{wait:?}");

    app.view.operations_done_at = Some(SystemTime::now() - notice() * 2);
    assert_eq!(app.next_wake(), None);
}

#[test]
fn leaving_is_only_timed_while_actions_are_unfinished() {
    let mut app = themed_app();
    app.leave_warned = Some(Instant::now());
    assert_eq!(app.next_wake(), None, "nothing would be stopped");

    run_actions(&mut app, 2);
    let wait = app.next_wake().unwrap();
    assert!(wait <= LEAVE_CONFIRM, "{wait:?}");
}

#[test]
fn a_cursor_that_has_not_rested_wakes_the_app_when_it_has() {
    let mut app = themed_app();
    app.view.config_mut().details = Some(crate::config::ViewDetailsConfig {
        command: "true".into(),
        load: DetailsLoad::Current,
    });
    app.resting_on = Some(("alpha".into(), Instant::now()));
    let wait = app.next_wake().unwrap();
    assert!(wait <= CURSOR_REST, "{wait:?}");

    app.resting_on = Some(("alpha".into(), Instant::now() - CURSOR_REST * 2));
    assert_eq!(app.next_wake(), None);
}

/// The status bar is where time passing shows, so whenever it shows
/// something that goes away by itself, the app must be waking for it.
#[test]
fn whatever_the_status_shows_that_ends_by_itself_wakes_the_app() {
    let states: [(&str, Step); 5] = [
        ("loading", |app| app.view.listing = true),
        ("busy", |app| {
            app.view.details_running.insert("alpha".into());
        }),
        ("a message", |app| {
            app.notice = Some(("hi".into(), Instant::now()));
        }),
        ("done", |app| {
            app.view.operations_done_at = Some(SystemTime::now());
        }),
        ("leaving", |app| {
            run_actions(app, 1);
            app.leave_warned = Some(Instant::now());
        }),
    ];
    for (name, set) in states {
        let mut app = themed_app();
        set(&mut app);
        assert!(app.footer_text().is_some(), "{name} shows in the status");
        assert!(app.next_wake().is_some(), "{name} doesn't wake the app");
    }
}

#[tokio::test]
async fn an_idle_app_sleeps_instead_of_ticking() {
    let mut app = themed_app();
    let mut events = no_events();

    // Another test's update can wake this one now and then, but a loop
    // that ticks, even at 100ms, would come back a few times in this.
    let mut returned = 0;
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(600) {
        let left = Duration::from_millis(600).saturating_sub(started.elapsed());
        if tokio::time::timeout(left, app.wait_for_something(&mut events))
            .await
            .is_ok()
        {
            returned += 1;
        }
    }
    assert!(returned <= 3, "woke {returned} times with nothing to do");
}

#[tokio::test]
async fn an_update_from_a_command_wakes_the_app_at_once() {
    let mut app = themed_app();
    let (tx, _rx) = updates::channel(&app.view.wake);
    tx.send(StatusUpdate::ListFinished { error: None }).unwrap();

    let woke = tokio::time::timeout(PROMPTLY, app.wait_for_something(&mut no_events())).await;
    assert!(woke.is_ok());
}

#[tokio::test]
async fn a_spinner_wakes_the_app_for_each_step() {
    let mut app = themed_app();
    app.view.listing = true;

    let started = Instant::now();
    let woke = tokio::time::timeout(PROMPTLY, app.wait_for_something(&mut no_events())).await;
    assert!(woke.is_ok());
    assert!(
        started.elapsed() <= Duration::from_millis(SPINNER_STEP_MS + 100),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn a_message_wakes_the_app_when_it_ends() {
    let mut app = themed_app();
    let almost_over = Instant::now() - notice() + Duration::from_millis(150);
    app.notice = Some(("Refreshing".into(), almost_over));

    let started = Instant::now();
    let woke = tokio::time::timeout(PROMPTLY, app.wait_for_something(&mut no_events())).await;
    assert!(woke.is_ok());
    assert!(started.elapsed() <= Duration::from_millis(500));
    assert!(app.take_redraw(), "the screen changes once it's over");
}

#[tokio::test]
async fn a_key_is_handled_and_the_screen_is_redrawn() {
    let mut app = themed_app();
    app.take_redraw();
    let mut events = stream::iter([Ok(Event::Key(KeyEvent::from(KeyCode::Char('t'))))]);

    assert!(app.wait_for_something(&mut events).await.unwrap());
    assert!(app.menu().is_some(), "the theme picker opened");
    assert!(app.take_redraw());
}

#[tokio::test]
async fn a_resize_redraws_and_other_events_do_not() {
    let mut app = themed_app();
    app.take_redraw();

    let mut events = stream::iter([Ok(Event::FocusGained)]);
    assert!(app.wait_for_something(&mut events).await.unwrap());
    assert!(!app.take_redraw());

    let mut events = stream::iter([Ok(Event::Resize(80, 24))]);
    assert!(app.wait_for_something(&mut events).await.unwrap());
    assert!(app.take_redraw());
}

#[tokio::test]
async fn the_wait_ends_with_the_events() {
    let mut app = themed_app();
    let mut events = stream::iter(Vec::<std::io::Result<Event>>::new());
    assert!(!app.wait_for_something(&mut events).await.unwrap());
}
