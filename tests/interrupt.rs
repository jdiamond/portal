//! `Ctrl+C` while a command has the terminal, with Portal's real signal watcher.
//! It is a test binary of its own, since getting this wrong kills the process.

#![expect(clippy::unwrap_used, reason = "a test should fail loudly")]

use std::os::unix::process::ExitStatusExt;
use std::process::Command;
use std::time::Duration;

use portal::process::{self, Foreground};
use signal_hook::consts::SIGINT;

/// Long enough for the watcher to hear of a signal.
const HEARD: Duration = Duration::from_millis(200);

async fn heard() {
    tokio::time::sleep(HEARD).await;
}

async fn watch() {
    process::kill_on_signals().unwrap();
    // A turn, for the watcher to start listening.
    heard().await;
}

fn press() {
    signal_hook::low_level::raise(SIGINT).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signal_for_a_foreground_command_leaves_portal_running() {
    watch().await;

    // Heard while the command still has the terminal, more than once.
    let foreground = Foreground::begin().unwrap();
    assert!(!foreground.interrupted());
    for _ in 0..2 {
        press();
        assert!(foreground.interrupted());
        heard().await;
    }
    drop(foreground);

    // Heard only after the command has given the terminal back.
    let foreground = Foreground::begin().unwrap();
    press();
    drop(foreground);
    heard().await;

    // Pressed again, just before the terminal is taken back, once the first has
    // been heard. It takes the watcher losing a race, so more than once.
    for _ in 0..10 {
        let foreground = Foreground::begin().unwrap();
        press();
        heard().await;
        press();
        drop(foreground);
        heard().await;
    }

    // A later command starts afresh.
    let foreground = Foreground::begin().unwrap();
    assert!(!foreground.interrupted());
}

/// Set for the copy of this test binary that is meant to die.
const DOOMED: &str = "PORTAL_TEST_DOOMED";
/// What that copy says before the signal that should end it.
const LAST: &str = "one more";

#[test]
fn a_signal_after_a_foreground_command_still_ends_portal() {
    if std::env::var_os(DOOMED).is_some() {
        return be_interrupted();
    }
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_signal_after_a_foreground_command_still_ends_portal",
            "--nocapture",
        ])
        .env(DOOMED, "1")
        .output()
        .unwrap();

    let said = String::from_utf8_lossy(&output.stdout);
    assert!(said.contains(LAST), "it died too soon: {output:?}");
    assert_eq!(output.status.signal(), Some(SIGINT), "{output:?}");
}

#[tokio::main(flavor = "multi_thread")]
async fn be_interrupted() {
    watch().await;

    // Two that the watcher may hear as one, for a command that has gone by then.
    // Neither is left over to take the place of the next.
    let foreground = Foreground::begin().unwrap();
    press();
    press();
    drop(foreground);
    heard().await;

    println!("{LAST}");
    press();
    // Time to die of it.
    tokio::time::sleep(Duration::from_secs(10)).await;
}
