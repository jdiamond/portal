//! Background workers that run a view's per-item details and action commands.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Result, bail};
use tokio::sync::Semaphore;

use crate::item::Item;
use crate::process::{self, Running};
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
/// in the order given, each holding one of the action's `turns`.
pub(crate) fn spawn_action_workers(
    targets: Vec<ActionTarget>,
    tx: UpdateSender,
    refresh_details: bool,
    reload: bool,
    invalidates: Option<Invalidation>,
    turns: Arc<Semaphore>,
) {
    // How many are still to finish, so that the last one can say to reload.
    let unfinished = Arc::new(AtomicUsize::new(targets.len()));
    // One task asks for the turns, one row at a time, since tasks asking each
    // for itself would be served in whatever order they happened to start.
    tokio::spawn(async move {
        for target in targets {
            let Ok(permit) = turns.clone().acquire_owned().await else {
                return;
            };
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
    let mut command = process::shell(&target.command, target.env, target.cwd.as_deref());
    command
        .env("ITEM", &target.item_id)
        .env("ITEM_NAME", &target.item_name);
    let process::Finished { status, stderr } = Running::silent(command)?.finish().await?;
    match (status.success(), stderr.is_empty()) {
        (true, _) => Ok(()),
        (false, true) => bail!("exited with {status}"),
        (false, false) => bail!("{stderr}"),
    }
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
    tx: &UpdateSender,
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
                () = tx.closed() => return,
                result = run_details(target) => result,
            };
            let result = result.map_err(|error| format!("{error:#}"));
            let _ = tx.send(StatusUpdate::DetailsFinished { id, result });
        });
    }
}

async fn run_details(target: DetailsTarget) -> Result<Option<Item>> {
    let command = process::shell(&target.command, target.env, target.cwd.as_deref());
    let (running, stdout) = Running::piped(command)?;
    let (output, truncated) = process::read_capped(stdout, process::DETAILS_LIMIT).await?;
    running.finish().await?.check("details command")?;
    if truncated {
        bail!("details output exceeds {} bytes", process::DETAILS_LIMIT);
    }
    parse_details(&target.item_id, &String::from_utf8_lossy(&output))
}
