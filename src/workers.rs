/// Background workers: per-item details and action commands, and git fetch,
/// pull, and status refresh.
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;

use anyhow::{Result, bail};
use tokio::process::Command;
use tokio::sync::mpsc::UnboundedSender;

use crate::discovery::RepoEntry;
use crate::git::StatusUpdate;
use crate::item::Item;
use crate::view::parse_details;

/// Max concurrent general-purpose git operations (status refresh).
pub(crate) const WORKER_CONCURRENCY: usize = 8;
/// Max concurrent fetch/pull operations.
pub(crate) const FETCH_CONCURRENCY: usize = 4;
/// Max concurrent per-item details commands.
pub(crate) const DETAILS_CONCURRENCY: usize = 8;
/// Max concurrent background action commands.
pub(crate) const ACTION_CONCURRENCY: usize = 4;

/// One item's background action, with its placeholders already filled in.
pub(crate) struct ActionTarget {
    pub index: usize,
    pub item_id: String,
    pub item_name: String,
    pub command: String,
    pub cwd: Option<PathBuf>,
}

/// Run each target's action, reporting failures against its item. These run to
/// completion even if the view is reloaded, since they may be changing things.
pub(crate) fn spawn_action_workers(
    targets: Vec<ActionTarget>,
    tx: UnboundedSender<StatusUpdate>,
    refresh_details: bool,
    concurrency: usize,
) {
    let semaphore = Arc::new(tokio::sync::Semaphore::new(concurrency));
    for target in targets {
        let index = target.index;
        let _ = tx.send(StatusUpdate::OperationStarted { index });
        let tx = tx.clone();
        let sem = semaphore.clone();

        tokio::spawn(async move {
            let Ok(_permit) = sem.acquire().await else {
                return;
            };
            if let Err(error) = run_action(target).await {
                let _ = tx.send(StatusUpdate::OperationError {
                    index,
                    message: format!("{error:#}"),
                });
            }
            let _ = tx.send(StatusUpdate::OperationFinished { index });
            if refresh_details {
                let _ = tx.send(StatusUpdate::ItemStale { index });
            }
        });
    }
}

async fn run_action(target: ActionTarget) -> Result<()> {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(&target.command)
        .env("REPO", &target.item_id)
        .env("REPO_NAME", &target.item_name)
        .stdin(Stdio::null());
    if let Some(cwd) = target.cwd.filter(|path| path.is_dir()) {
        command.current_dir(cwd);
    }
    let output = command.output().await?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if stderr.is_empty() {
            bail!("exited with {}", output.status);
        }
        bail!("{stderr}");
    }
    Ok(())
}

/// One item's details command, with its placeholders already filled in.
pub(crate) struct DetailsTarget {
    pub index: usize,
    pub item_id: String,
    pub command: String,
    pub cwd: Option<PathBuf>,
}

/// Run each target's details command and send its fields back as an item patch.
/// Commands are abandoned once the view stops listening.
pub(crate) fn spawn_details_workers(
    targets: Vec<DetailsTarget>,
    tx: UnboundedSender<StatusUpdate>,
    concurrency: usize,
) {
    let semaphore = Arc::new(tokio::sync::Semaphore::new(concurrency));
    for target in targets {
        let index = target.index;
        let _ = tx.send(StatusUpdate::OperationStarted { index });
        let tx = tx.clone();
        let sem = semaphore.clone();

        tokio::spawn(async move {
            let Ok(_permit) = sem.acquire().await else {
                return;
            };
            if tx.is_closed() {
                return;
            }
            let result = tokio::select! {
                _ = tx.closed() => return,
                result = run_details(target) => result,
            };
            match result {
                Ok(Some(item)) => {
                    let _ = tx.send(StatusUpdate::SourceItem { item });
                }
                Ok(None) => {}
                Err(error) => {
                    let _ = tx.send(StatusUpdate::OperationError {
                        index,
                        message: format!("{error:#}"),
                    });
                }
            }
            let _ = tx.send(StatusUpdate::OperationFinished { index });
        });
    }
}

async fn run_details(target: DetailsTarget) -> Result<Option<Item>> {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(&target.command)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    if let Some(cwd) = target.cwd.filter(|path| path.is_dir()) {
        command.current_dir(cwd);
    }
    let output = command.output().await?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        bail!("details command exited with {}: {stderr}", output.status);
    }
    parse_details(&target.item_id, &String::from_utf8_lossy(&output.stdout))
}

/// Spawn background workers to refresh git status (local + remote) for the given repos.
pub(crate) fn spawn_status_workers(
    targets: Vec<(usize, PathBuf)>,
    tx: UnboundedSender<StatusUpdate>,
    concurrency: usize,
) {
    for (i, _) in &targets {
        let _ = tx.send(StatusUpdate::OperationStarted { index: *i });
    }

    tokio::spawn(async move {
        let semaphore = Arc::new(tokio::sync::Semaphore::new(concurrency));
        let handles: Vec<_> = targets
            .into_iter()
            .map(|(i, repo_path)| {
                let tx = tx.clone();
                let sem = semaphore.clone();
                tokio::spawn(async move {
                    let _permit = match sem.acquire().await {
                        Ok(permit) => permit,
                        Err(_) => {
                            let _ = tx.send(StatusUpdate::OperationFinished { index: i });
                            return;
                        }
                    };
                    if let Ok((branch, dirty, stash_count)) =
                        RepoEntry::refresh_local(&repo_path).await
                    {
                        let _ = tx.send(StatusUpdate::Local {
                            index: i,
                            branch,
                            dirty,
                            stash_count,
                        });
                    }
                    if let Ok((upstream, ab)) = RepoEntry::refresh_remote(&repo_path).await {
                        let _ = tx.send(StatusUpdate::Remote {
                            index: i,
                            upstream,
                            behind: ab.behind,
                            ahead: ab.ahead,
                        });
                    }
                    let _ = tx.send(StatusUpdate::OperationFinished { index: i });
                })
            })
            .collect();
        for handle in handles {
            let _ = handle.await;
        }
    });
}

/// Spawn fetch workers for the given target repos.
pub(crate) fn spawn_fetch_workers(
    targets: Vec<(usize, PathBuf)>,
    tx: UnboundedSender<StatusUpdate>,
    concurrency: usize,
) {
    for (i, _) in &targets {
        let _ = tx.send(StatusUpdate::OperationStarted { index: *i });
    }

    tokio::spawn(async move {
        let semaphore = Arc::new(tokio::sync::Semaphore::new(concurrency));

        for (i, repo_path) in targets {
            let tx = tx.clone();
            let sem = semaphore.clone();

            tokio::spawn(async move {
                let _permit = match sem.acquire().await {
                    Ok(permit) => permit,
                    Err(_) => {
                        let _ = tx.send(StatusUpdate::OperationFinished { index: i });
                        return;
                    }
                };

                match RepoEntry::fetch(&repo_path).await {
                    Ok(_) => {
                        if let Ok((upstream, ab)) = RepoEntry::refresh_remote(&repo_path).await {
                            let _ = tx.send(StatusUpdate::Remote {
                                index: i,
                                upstream,
                                behind: ab.behind,
                                ahead: ab.ahead,
                            });
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(StatusUpdate::OperationError {
                            index: i,
                            message: e.to_string(),
                        });
                    }
                }
                let _ = tx.send(StatusUpdate::OperationFinished { index: i });
            });
        }
    });
}

/// Spawn pull workers for the given target repos.
pub(crate) fn spawn_pull_workers(
    targets: Vec<(usize, PathBuf)>,
    tx: UnboundedSender<StatusUpdate>,
    concurrency: usize,
) {
    for (i, _) in &targets {
        let _ = tx.send(StatusUpdate::OperationStarted { index: *i });
    }

    tokio::spawn(async move {
        let semaphore = Arc::new(tokio::sync::Semaphore::new(concurrency));

        for (i, repo_path) in targets {
            let tx = tx.clone();
            let sem = semaphore.clone();

            tokio::spawn(async move {
                let _permit = match sem.acquire().await {
                    Ok(permit) => permit,
                    Err(_) => {
                        let _ = tx.send(StatusUpdate::OperationFinished { index: i });
                        return;
                    }
                };

                match RepoEntry::pull(&repo_path).await {
                    Ok(_) => {
                        if let Ok((branch, dirty, stash_count)) =
                            RepoEntry::refresh_local(&repo_path).await
                        {
                            let _ = tx.send(StatusUpdate::Local {
                                index: i,
                                branch,
                                dirty,
                                stash_count,
                            });
                        }
                        if let Ok((upstream, ab)) = RepoEntry::refresh_remote(&repo_path).await {
                            let _ = tx.send(StatusUpdate::Remote {
                                index: i,
                                upstream,
                                behind: ab.behind,
                                ahead: ab.ahead,
                            });
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(StatusUpdate::OperationError {
                            index: i,
                            message: e.to_string(),
                        });
                    }
                }
                let _ = tx.send(StatusUpdate::OperationFinished { index: i });
            });
        }
    });
}
