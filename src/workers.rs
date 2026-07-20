/// Background workers: spawn tokio tasks for git fetch, pull, and status refresh.
use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::mpsc::UnboundedSender;

use crate::discovery::RepoEntry;
use crate::git::StatusUpdate;

/// Max concurrent general-purpose git operations (status refresh).
pub(crate) const WORKER_CONCURRENCY: usize = 8;
/// Max concurrent fetch/pull operations.
pub(crate) const FETCH_CONCURRENCY: usize = 4;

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
