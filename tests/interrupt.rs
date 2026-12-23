//! `Ctrl+C` while a command has the terminal, with Portal's real signal watcher.
//! It is a test binary of its own, since getting this wrong kills the process.

use std::time::Duration;

use portal::process::{self, Foreground};
use signal_hook::consts::SIGINT;

/// Long enough for the watcher to hear of a signal.
const HEARD: Duration = Duration::from_millis(200);

#[tokio::test(flavor = "multi_thread")]
async fn a_signal_for_a_foreground_command_leaves_portal_running() {
    process::kill_on_signals().unwrap();
    // A turn, for the watcher to start listening.
    tokio::time::sleep(HEARD).await;

    // Heard while the command still has the terminal, more than once.
    let foreground = Foreground::begin().unwrap();
    assert!(!foreground.interrupted());
    for _ in 0..2 {
        signal_hook::low_level::raise(SIGINT).unwrap();
        assert!(foreground.interrupted());
        tokio::time::sleep(HEARD).await;
    }
    drop(foreground);

    // Heard only after the command has given the terminal back.
    let foreground = Foreground::begin().unwrap();
    signal_hook::low_level::raise(SIGINT).unwrap();
    drop(foreground);
    tokio::time::sleep(HEARD).await;

    // A later command starts afresh.
    let foreground = Foreground::begin().unwrap();
    assert!(!foreground.interrupted());
}
