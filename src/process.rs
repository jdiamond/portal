/// Commands Portal may cancel: those that list, describe, and score items. Each
/// runs in a session of its own, so cancelling one reaches everything it
/// started. With no terminal there, a command that tries to prompt fails.
use std::collections::BTreeSet;
use std::io;
use std::process::{Output, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};

use tokio::process::{Child, Command};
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
    // SAFETY: killpg takes plain integers and touches no memory of ours.
    unsafe {
        libc::killpg(group, libc::SIGKILL);
    }
}

pub(crate) fn spawn(command: &mut Command) -> io::Result<(Child, Group)> {
    // SAFETY: setsid is async-signal-safe, as code between fork and exec must be.
    unsafe {
        command.pre_exec(|| match libc::setsid() {
            -1 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        });
    }
    let child = command.kill_on_drop(true).spawn()?;
    let group = child.id().map(|id| id as i32);
    if let Some(group) = group {
        running().insert(group);
    }
    Ok((child, Group(group)))
}

/// Run a command to completion and collect what it printed.
pub(crate) async fn output(command: &mut Command) -> io::Result<Output> {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let (child, group) = spawn(command)?;
    let output = child.wait_with_output().await?;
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
            // SAFETY: restoring a signal's default and raising it is sound.
            unsafe {
                libc::signal(kind.as_raw_value(), libc::SIG_DFL);
                libc::raise(kind.as_raw_value());
            }
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn alive(process: i32) -> bool {
        // SAFETY: signal 0 only asks whether the process exists.
        unsafe { libc::kill(process, 0) == 0 }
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
        let task = tokio::spawn(async move { output(&mut command).await });
        let read = || std::fs::read_to_string(&file).unwrap_or_default();
        eventually(|| read().ends_with('\n')).await;
        let sleep: i32 = read().trim().parse().unwrap();
        assert!(alive(sleep));

        task.abort();

        eventually(|| !alive(sleep)).await;
        std::fs::remove_file(file).unwrap();
    }
}
