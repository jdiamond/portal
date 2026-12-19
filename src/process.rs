/// Commands Portal may cancel: those that list, describe, and score items. Each
/// runs in a session of its own, so cancelling one reaches everything it
/// started. With no terminal there, a command that tries to prompt fails.
use std::collections::BTreeSet;
use std::io;
use std::process::{Output, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};

use process_wrap::tokio::{ChildWrapper, CommandWrap, ProcessSession};
use tokio::process::Command;
use tokio::signal::unix::{SignalKind, signal};

/// The sessions still running, by process group.
static RUNNING: Mutex<BTreeSet<i32>> = Mutex::new(BTreeSet::new());

fn running() -> MutexGuard<'static, BTreeSet<i32>> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A running command's processes, killed on drop unless it finished.
pub(crate) struct Group(Option<i32>);

impl Group {
    /// The command ended by itself, so leave anything it meant to leave running.
    pub(crate) fn finished(mut self) {
        if let Some(group) = self.0.take() {
            running().remove(&group);
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        if let Some(group) = self.0.take() {
            running().remove(&group);
            kill(group);
        }
    }
}

fn kill(group: i32) {
    if let Some(group) = rustix::process::Pid::from_raw(group) {
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
    }
}

/// Start a command in a session of its own.
///
/// A session keeps a command from reaching the terminal, so one that tries to
/// prompt fails instead of drawing over Portal. It also makes the command the
/// leader of a group that can be killed as a whole. Starting a command in a
/// session needs `setsid` between `fork` and `exec`, which is only possible
/// with `unsafe` code. The standard library's safe `Command::setsid` isn't
/// stable yet (<https://github.com/rust-lang/rust/issues/105376>), so
/// `process-wrap` does it (<https://github.com/watchexec/process-wrap>). Once
/// that is stable, it can go: use `setsid` on the command instead.
pub(crate) fn spawn(mut command: Command) -> io::Result<(Box<dyn ChildWrapper>, Group)> {
    command.kill_on_drop(true);
    let mut command = CommandWrap::from(command);
    command.wrap(ProcessSession);
    let child = command.spawn()?;
    let group = child.id().map(|id| id as i32);
    if let Some(group) = group {
        running().insert(group);
    }
    Ok((child, Group(group)))
}

/// Run a command to completion and collect what it printed.
pub(crate) async fn output(mut command: Command) -> io::Result<Output> {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let (child, group) = spawn(command)?;
    let output = Box::into_pin(child.wait_with_output()).await?;
    group.finished();
    Ok(output)
}

/// A signal that ends Portal doesn't reach other sessions, so kill them first
/// and then let the signal take its usual effect. Call from within a runtime.
pub fn kill_on_signals() -> io::Result<()> {
    for kind in [
        SignalKind::interrupt(),
        SignalKind::terminate(),
        SignalKind::hangup(),
    ] {
        let mut signals = signal(kind)?;
        tokio::spawn(async move {
            signals.recv().await;
            for &group in running().iter() {
                kill(group);
            }
            // Restores the signal's default and raises it.
            let _ = signal_hook::low_level::emulate_default_handler(kind.as_raw_value());
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn alive(process: i32) -> bool {
        // Signal 0 only asks whether the process exists.
        rustix::process::Pid::from_raw(process)
            .is_some_and(|process| rustix::process::test_kill_process(process).is_ok())
    }

    async fn eventually(done: impl Fn() -> bool) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while !done() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("timed out");
    }

    #[tokio::test]
    async fn cancelling_a_command_kills_what_it_started() {
        let file = std::env::temp_dir().join(format!("portal-group-{}", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg("sleep 30 & echo $! > \"$FILE\"; wait")
            .env("FILE", &file);
        let task = tokio::spawn(async move { output(command).await });
        let read = || std::fs::read_to_string(&file).unwrap_or_default();
        eventually(|| read().ends_with('\n')).await;
        let sleep: i32 = read().trim().parse().unwrap();
        assert!(alive(sleep));

        task.abort();

        eventually(|| !alive(sleep)).await;
        std::fs::remove_file(file).unwrap();
    }
}
