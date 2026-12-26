/// Background workers that run a view's per-item details and action commands.
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Result, bail};
use tokio::process::Command;
use tokio::sync::Semaphore;

use crate::item::Item;
use crate::process;
use crate::updates::UpdateSender;
use crate::view::{Invalidation, StatusUpdate, parse_details};

/// Max concurrent per-item details commands.
pub(crate) const DETAILS_CONCURRENCY: usize = 8;

/// One item's background action, with its placeholders already filled in.
pub(crate) struct ActionTarget {
    /// The item's ID, which the result is reported against.
    pub id: String,
    pub env: Vec<(String, String)>,
    /// The `ITEM` variable.
    pub item_id: String,
    pub item_name: String,
    pub command: String,
    pub cwd: Option<PathBuf>,
}

/// Run each target's action, reporting how it went. These run to completion
/// even if the view is reloaded, since they may be changing things. They start
/// in the order given, each holding one of the action's `turns`. `queued` counts
/// those still waiting for a turn, which leaving Portal would drop.
pub(crate) fn spawn_action_workers(
    targets: Vec<ActionTarget>,
    tx: UpdateSender,
    refresh_details: bool,
    reload: bool,
    invalidates: Option<Invalidation>,
    turns: Arc<Semaphore>,
    queued: &Arc<AtomicUsize>,
) {
    queued.fetch_add(targets.len(), Ordering::Relaxed);
    // How many are still to finish, so that the last one can say to reload.
    let unfinished = Arc::new(AtomicUsize::new(targets.len()));
    let queued = queued.clone();
    // One task asks for the turns, one row at a time, since tasks asking each
    // for itself would be served in whatever order they happened to start.
    tokio::spawn(async move {
        for target in targets {
            let Ok(permit) = turns.clone().acquire_owned().await else {
                return;
            };
            queued.fetch_sub(1, Ordering::Relaxed);
            // The count is on screen while leaving is being confirmed.
            tx.wake();
            let tx = tx.clone();
            let unfinished = unfinished.clone();
            let invalidates = invalidates.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let id = target.id.clone();
                let name = target.item_name.clone();
                let error = run_action(target)
                    .await
                    .err()
                    .map(|error| format!("{error:#}"));
                let last = unfinished.fetch_sub(1, Ordering::Relaxed) == 1;
                let _ = tx.send(StatusUpdate::ActionFinished {
                    id,
                    name,
                    error,
                    refresh_details,
                    reload: reload && last,
                    invalidates: invalidates.filter(|_| last).map(Box::new),
                });
            });
        }
    });
}

async fn run_action(target: ActionTarget) -> Result<()> {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(&target.command)
        .envs(target.env)
        .env("ITEM", &target.item_id)
        .env("ITEM_NAME", &target.item_name)
        .stdin(Stdio::null());
    if let Some(cwd) = target.cwd.filter(|path| path.is_dir()) {
        command.current_dir(cwd);
    }
    let (status, stderr) = process::discard_stdout(command).await?;
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr).trim().to_string();
        if stderr.is_empty() {
            bail!("exited with {status}");
        }
        bail!("{stderr}");
    }
    Ok(())
}

/// One item's details command, with its placeholders already filled in.
pub(crate) struct DetailsTarget {
    pub env: Vec<(String, String)>,
    pub item_id: String,
    pub command: String,
    pub cwd: Option<PathBuf>,
}

/// Run each target's details command and report the fields it printed.
/// Commands are abandoned once the view stops listening.
pub(crate) fn spawn_details_workers(
    targets: Vec<DetailsTarget>,
    tx: UpdateSender,
    concurrency: usize,
) {
    let semaphore = Arc::new(Semaphore::new(concurrency));
    for target in targets {
        let tx = tx.clone();
        let sem = semaphore.clone();

        tokio::spawn(async move {
            let Ok(_permit) = sem.acquire().await else {
                return;
            };
            if tx.is_closed() {
                return;
            }
            let id = target.item_id.clone();
            let result = tokio::select! {
                _ = tx.closed() => return,
                result = run_details(target) => result,
            };
            let result = result.map_err(|error| format!("{error:#}"));
            let _ = tx.send(StatusUpdate::DetailsFinished { id, result });
        });
    }
}

async fn run_details(target: DetailsTarget) -> Result<Option<Item>> {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(&target.command)
        .envs(target.env)
        .stdin(Stdio::null());
    if let Some(cwd) = target.cwd.filter(|path| path.is_dir()) {
        command.current_dir(cwd);
    }
    let output = process::capture(command, process::DETAILS_LIMIT).await?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        bail!("details command exited with {}: {stderr}", output.status);
    }
    if output.stdout_truncated {
        bail!("details output exceeds {} bytes", process::DETAILS_LIMIT);
    }
    parse_details(&target.item_id, &String::from_utf8_lossy(&output.stdout))
}
