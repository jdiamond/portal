//! Commands Portal may cancel: those that list, describe, and score items. Each
//! runs in a session of its own, so cancelling one reaches everything it
//! started. With no terminal there, a command that tries to prompt fails.

use std::collections::BTreeSet;
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Result, bail};
use process_wrap::tokio::{ChildWrapper, CommandWrap, ProcessSession};
use signal_hook::consts::{SIGINT, SIGPIPE};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt};
use tokio::process::{ChildStdout, Command};
use tokio::signal::unix::{SignalKind, signal};
use tokio::task::JoinHandle;

/// How much of a command's stderr is kept for error messages.
pub(crate) const STDERR_LIMIT: usize = 8 * 1024;
/// How long a command that has ended is given for the rest of its stderr.
const STDERR_GRACE: Duration = Duration::from_millis(100);
/// Largest list or score line read into memory.
pub(crate) const LINE_LIMIT: usize = 64 * 1024;
/// Largest details output read into memory before parsing JSON.
pub(crate) const DETAILS_LIMIT: usize = 1024 * 1024;

/// The sessions still running, by process group.
static RUNNING: Mutex<BTreeSet<i32>> = Mutex::new(BTreeSet::new());

fn running() -> MutexGuard<'static, BTreeSet<i32>> {
    lock(&RUNNING)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A running command's processes, killed on drop unless it finished.
struct Group(Option<i32>);

impl Group {
    /// The command ended by itself, so leave anything it meant to leave running.
    fn finished(mut self) {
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

/// A script for `/bin/sh` with nothing to read, run in `cwd` if there is one. It
/// can't be started if that isn't a directory, rather than run somewhere else.
pub(crate) fn shell(script: &str, env: Vec<(String, String)>, cwd: Option<&Path>) -> Command {
    let mut command = Command::new("/bin/sh");
    command.arg("-c").arg(script).envs(env).stdin(Stdio::null());
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    command
}

/// A command started in a session of its own, which dropping this kills.
pub(crate) struct Running {
    child: Box<dyn ChildWrapper>,
    group: Group,
    /// The end of what it has written to stderr so far.
    stderr: Arc<Mutex<Vec<u8>>>,
    /// Reads stderr until everything that has it open is gone.
    stderr_reader: JoinHandle<()>,
}

impl Running {
    /// Start a command, whose stdout goes to `stdout`.
    ///
    /// A session keeps a command from reaching the terminal, so one that tries
    /// to prompt fails instead of drawing over Portal. It also makes the command
    /// the leader of a group that can be killed as a whole. Starting a command in
    /// a session needs `setsid` between `fork` and `exec`, which is only possible
    /// with `unsafe` code. The standard library's safe `Command::setsid` isn't
    /// stable yet (<https://github.com/rust-lang/rust/issues/105376>), so
    /// `process-wrap` does it (<https://github.com/watchexec/process-wrap>). Once
    /// that is stable, it can go: use `setsid` on the command instead.
    fn start(mut command: Command, stdout: Stdio) -> io::Result<Self> {
        command
            .stdout(stdout)
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut command = CommandWrap::from(command);
        command.wrap(ProcessSession);
        let mut child = command.spawn()?;
        let group = child.id().map(|id| id as i32);
        if let Some(group) = group {
            running().insert(group);
        }
        let reader = child.stderr().take().expect("piped stderr");
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let tail = stderr.clone();
        Ok(Self {
            child,
            group: Group(group),
            stderr,
            stderr_reader: tokio::spawn(async move {
                read_tail(reader, STDERR_LIMIT, &tail).await;
            }),
        })
    }

    /// Start a command whose stdout is read, and return that too.
    pub(crate) fn piped(command: Command) -> io::Result<(Self, ChildStdout)> {
        let mut running = Self::start(command, Stdio::piped())?;
        let stdout = running.child.stdout().take().expect("piped stdout");
        Ok((running, stdout))
    }

    /// Start a command whose stdout is discarded.
    pub(crate) fn silent(command: Command) -> io::Result<Self> {
        Self::start(command, Stdio::null())
    }

    /// Wait for the command to end, leaving alone anything it meant to leave
    /// running. That may still have stderr open, so once the command itself has
    /// ended, only a moment is given to what is left to read. It is still read
    /// after that, or a write to it would end what was left running.
    pub(crate) async fn finish(mut self) -> io::Result<Finished> {
        let status = self.child.wait().await?;
        let _ = tokio::time::timeout(STDERR_GRACE, &mut self.stderr_reader).await;
        self.group.finished();
        let stderr = lock(&self.stderr);
        Ok(Finished {
            status,
            stderr: String::from_utf8_lossy(&stderr).trim().to_string(),
        })
    }
}

/// How a command ended, and the end of what it wrote to stderr.
pub(crate) struct Finished {
    pub status: ExitStatus,
    pub stderr: String,
}

impl Finished {
    /// An error unless the command succeeded, calling it `what`.
    pub(crate) fn check(&self, what: &str) -> Result<()> {
        let Self { status, stderr } = self;
        match (status.success(), stderr.is_empty()) {
            (true, _) => Ok(()),
            (false, true) => bail!("{what} exited with {status}"),
            (false, false) => bail!("{what} exited with {status}: {stderr}"),
        }
    }
}

/// Read `reader` to the end, keeping only its last `limit` bytes in `tail`.
async fn read_tail<R: AsyncRead + Unpin>(mut reader: R, limit: usize, tail: &Mutex<Vec<u8>>) {
    let mut buf = [0u8; 8192];
    while let Ok(n @ 1..) = reader.read(&mut buf).await {
        let mut tail = lock(tail);
        tail.extend_from_slice(&buf[..n]);
        let excess = tail.len().saturating_sub(limit);
        tail.drain(..excess);
    }
}

/// Read `reader` to the end, keeping only its first `limit` bytes, and say
/// whether anything beyond them was discarded.
pub(crate) async fn read_capped<R: AsyncRead + Unpin>(
    mut reader: R,
    limit: usize,
) -> io::Result<(Vec<u8>, bool)> {
    let mut kept = Vec::with_capacity(limit.min(8192));
    let mut truncated = false;
    let mut buf = [0u8; 8192];
    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            return Ok((kept, truncated));
        }
        if kept.len() < limit {
            let take = (limit - kept.len()).min(n);
            kept.extend_from_slice(&buf[..take]);
            truncated |= take < n;
        } else {
            truncated = true;
        }
    }
}

/// Read one line, without a trailing newline, as long as it is at most `limit`
/// bytes. Bytes that aren't UTF-8 become `U+FFFD`. Returns `None` at end of
/// input.
pub(crate) async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    limit: usize,
) -> io::Result<Option<String>> {
    let mut bytes = Vec::with_capacity(limit.min(8192));
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            if bytes.is_empty() {
                return Ok(None);
            }
            break;
        }
        let newline = available.iter().position(|&byte| byte == b'\n');
        let chunk = newline.map_or(available.len(), |position| position + 1);
        let terminator = match newline {
            Some(position) if position > 0 && available[position - 1] == b'\r' => 2,
            Some(_) => 1,
            None => 0,
        };
        let content = chunk - terminator;
        if bytes.len() + content > limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("line exceeds {limit} bytes"),
            ));
        }
        bytes.extend_from_slice(&available[..chunk]);
        reader.consume(chunk);
        if newline.is_some() {
            break;
        }
    }
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
    }
    if bytes.last() == Some(&b'\r') {
        bytes.pop();
    }
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

/// Whose a `SIGINT` is. A command in the foreground shares Portal's process
/// group, so `Ctrl+C` there reaches both, and it is meant for the command.
/// Portal hears of a signal some time after it arrives, perhaps after the
/// command has gone, and may hear of several as one. So instead of matching each
/// with what it hears, this keeps one mark for any that have arrived, and giving
/// the terminal back clears it: all of those were the command's.
#[derive(Debug, Default)]
struct Interrupts {
    /// A command has the terminal.
    foreground: bool,
    /// The signal handler has been told to set `arrived`.
    watching: bool,
    /// A `SIGINT` has arrived that nothing has answered for. The signal handler
    /// itself sets it, so it is up to date as soon as the signal has arrived.
    arrived: Arc<AtomicBool>,
}

impl Interrupts {
    /// Have the signal handler mark each `SIGINT`. Actions on a signal run in
    /// the order they were registered, so call this before anything listens for
    /// one, and the mark is there before a listener hears of the signal.
    fn watch(&mut self) -> io::Result<()> {
        if !self.watching {
            signal_hook::flag::register(SIGINT, self.arrived.clone())?;
            self.watching = true;
        }
        Ok(())
    }

    fn begin(&mut self) {
        self.foreground = true;
    }

    /// The command gave the terminal back.
    fn end(&mut self) {
        self.arrived.store(false, Ordering::SeqCst);
        self.foreground = false;
    }

    /// Portal heard of a `SIGINT`. Returns whether to quit on it.
    fn hear(&mut self) -> bool {
        self.arrived.swap(false, Ordering::SeqCst) && !self.foreground
    }
}

static INTERRUPTS: LazyLock<Mutex<Interrupts>> = LazyLock::new(Mutex::default);

fn interrupts() -> MutexGuard<'static, Interrupts> {
    lock(&INTERRUPTS)
}

/// Held while commands have the terminal: `Ctrl+C` then stops them and leaves
/// Portal running. Take it before leaving raw mode, where `Ctrl+C` is only a
/// key, and drop it after returning to it.
pub struct Foreground {
    /// Set by the signal handler itself, so it is up to date as soon as the
    /// signal has arrived.
    signaled: Arc<AtomicBool>,
    handler: signal_hook::SigId,
}

impl Foreground {
    pub fn begin() -> io::Result<Self> {
        let signaled = Arc::new(AtomicBool::new(false));
        let handler = signal_hook::flag::register(SIGINT, signaled.clone())?;
        interrupts().begin();
        Ok(Self { signaled, handler })
    }

    /// Whether `Ctrl+C` has been pressed since this began.
    pub fn interrupted(&self) -> bool {
        self.signaled.load(Ordering::SeqCst)
    }
}

impl Drop for Foreground {
    fn drop(&mut self) {
        interrupts().end();
        signal_hook::low_level::unregister(self.handler);
    }
}

/// Whether a command ended because of `Ctrl+C`: killed by `SIGINT`, or saying
/// so with status 130, as a program does that reads the key itself.
pub(crate) fn ended_by_interrupt(status: ExitStatus) -> bool {
    status.signal() == Some(SIGINT) || status.code() == Some(128 + SIGINT)
}

/// Whether a command ended because what was reading its output had quit, as a
/// pager does when left before the end: killed by `SIGPIPE`, or a shell saying
/// so with status 141.
pub(crate) fn ended_by_broken_pipe(status: ExitStatus) -> bool {
    status.signal() == Some(SIGPIPE) || status.code() == Some(128 + SIGPIPE)
}

/// A signal that ends Portal doesn't reach other sessions, so kill them first
/// and then let the signal take its usual effect. A `SIGINT` meant for a
/// command in the [`Foreground`] is left to it. Call from within a runtime.
pub fn kill_on_signals() -> io::Result<()> {
    // Before tokio registers its own action, below.
    interrupts().watch()?;
    for kind in [
        SignalKind::interrupt(),
        SignalKind::terminate(),
        SignalKind::hangup(),
    ] {
        let mut signals = signal(kind)?;
        tokio::spawn(async move {
            while signals.recv().await.is_some() {
                if kind != SignalKind::interrupt() || interrupts().hear() {
                    break;
                }
            }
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

    fn alive(process: i32) -> bool {
        // Signal 0 only asks whether the process exists.
        rustix::process::Pid::from_raw(process)
            .is_some_and(|process| rustix::process::test_kill_process(process).is_ok())
    }

    fn kill_process(process: i32) {
        let process = rustix::process::Pid::from_raw(process).unwrap();
        rustix::process::kill_process(process, rustix::process::Signal::KILL).unwrap();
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
        let env = vec![("FILE".to_string(), file.to_string_lossy().into_owned())];
        let script = "sleep 30 & echo $! > \"$FILE\"; wait";
        let running = Running::silent(shell(script, env, None)).unwrap();
        let task = tokio::spawn(running.finish());
        let read = || std::fs::read_to_string(&file).unwrap_or_default();
        eventually(|| read().ends_with('\n')).await;
        let sleep: i32 = read().trim().parse().unwrap();
        assert!(alive(sleep));

        task.abort();

        eventually(|| !alive(sleep)).await;
        std::fs::remove_file(file).unwrap();
    }

    #[tokio::test]
    async fn what_a_command_leaves_running_neither_holds_it_up_nor_ends_with_it() {
        let script = "sleep 30 & echo $! >&2";
        let running = Running::silent(shell(script, Vec::new(), None)).unwrap();

        // It inherited stderr, and has that open for as long as it runs.
        let finished = tokio::time::timeout(Duration::from_secs(5), running.finish())
            .await
            .expect("the command has ended")
            .unwrap();

        assert!(finished.status.success());
        let sleep: i32 = finished.stderr.parse().unwrap();
        assert!(alive(sleep));
        kill_process(sleep);
        eventually(|| !alive(sleep)).await;
    }

    #[test]
    fn a_signal_is_portals_only_if_no_command_had_the_terminal() {
        let mut interrupts = Interrupts::default();
        // As the signal handler does.
        let arrive = |interrupts: &Interrupts| interrupts.arrived.store(true, Ordering::SeqCst);

        arrive(&interrupts);
        assert!(interrupts.hear(), "nothing has the terminal");

        // Heard while the command still runs, then another that is heard only
        // after it has gone.
        interrupts.begin();
        arrive(&interrupts);
        assert!(!interrupts.hear());
        arrive(&interrupts);
        interrupts.end();
        assert!(!interrupts.hear());

        // Nothing is left over, and one heard along with the command's is
        // still Portal's.
        interrupts.begin();
        arrive(&interrupts);
        interrupts.end();
        arrive(&interrupts);
        assert!(interrupts.hear());
    }

    #[test]
    fn an_interrupted_command_is_told_from_a_failed_one() {
        let status = |script: &str| {
            std::process::Command::new("/bin/sh")
                .args(["-c", script])
                .status()
                .unwrap()
        };
        assert!(ended_by_interrupt(status("kill -INT $$")));
        assert!(ended_by_interrupt(status("exit 130")));
        assert!(!ended_by_interrupt(status("exit 1")));
        assert!(!ended_by_interrupt(status("kill -TERM $$")));
        assert!(!ended_by_interrupt(status("true")));
    }

    #[test]
    fn a_command_whose_reader_quit_is_told_from_a_failed_one() {
        let status = |script: &str| {
            std::process::Command::new("/bin/sh")
                .args(["-c", script])
                .status()
                .unwrap()
        };
        assert!(ended_by_broken_pipe(status("kill -PIPE $$")));
        assert!(ended_by_broken_pipe(status("exit 141")));
        assert!(!ended_by_broken_pipe(status("exit 1")));
        assert!(!ended_by_broken_pipe(status("kill -TERM $$")));
        assert!(!ended_by_broken_pipe(status("true")));
    }

    #[tokio::test]
    async fn read_tail_keeps_only_the_end() {
        let tail = Mutex::new(Vec::new());
        read_tail(&b"abcdef"[..], 3, &tail).await;
        assert_eq!(*lock(&tail), b"def");

        let tail = Mutex::new(Vec::new());
        read_tail(&b"abcdef"[..], 10, &tail).await;
        assert_eq!(*lock(&tail), b"abcdef");
    }

    #[tokio::test]
    async fn read_capped_keeps_only_the_start_and_flags_truncation() {
        let (kept, truncated) = read_capped(&b"abcdef"[..], 3).await.unwrap();
        assert_eq!(kept, b"abc");
        assert!(truncated);

        let (kept, truncated) = read_capped(&b"abcdef"[..], 6).await.unwrap();
        assert_eq!(kept, b"abcdef");
        assert!(!truncated);
    }

    #[tokio::test]
    async fn read_bounded_line_reads_lines_up_to_the_limit() {
        let mut reader = tokio::io::BufReader::new(&b"alpha\r\n\nbeta"[..]);
        assert_eq!(
            read_bounded_line(&mut reader, 5).await.unwrap().as_deref(),
            Some("alpha")
        );
        assert_eq!(
            read_bounded_line(&mut reader, 0).await.unwrap().as_deref(),
            Some("")
        );
        assert_eq!(
            read_bounded_line(&mut reader, 4).await.unwrap().as_deref(),
            Some("beta")
        );
        assert_eq!(read_bounded_line(&mut reader, 4).await.unwrap(), None);
    }

    #[tokio::test]
    async fn read_bounded_line_replaces_what_isnt_utf8() {
        let mut reader = tokio::io::BufReader::new(&b"J\xf6rg\nnext\n"[..]);
        assert_eq!(
            read_bounded_line(&mut reader, 8).await.unwrap().as_deref(),
            Some("J\u{fffd}rg")
        );
        assert_eq!(
            read_bounded_line(&mut reader, 8).await.unwrap().as_deref(),
            Some("next")
        );
    }

    #[tokio::test]
    async fn read_bounded_line_rejects_a_line_over_the_limit() {
        let mut reader = tokio::io::BufReader::new(&b"abcdef\n"[..]);
        let error = read_bounded_line(&mut reader, 5).await.unwrap_err();
        assert!(
            error.to_string().contains("exceeds 5 bytes"),
            "got: {error}"
        );
    }
}
