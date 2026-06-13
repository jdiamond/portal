/// Git subprocess helpers.
///
/// All git interactions go through here: branch name, status, fetch, pull, push.
/// Tokio tasks run these with a concurrency cap to avoid swamping the system.
use std::path::Path;
use std::time::SystemTime;

use anyhow::Result;
use tokio::process::Command;

use crate::discovery::{DirtyStatus, RepoEntry};

/// Status updates streamed from background git workers.
#[derive(Debug, Clone)]
pub enum StatusUpdate {
    /// A repo's local status has been refreshed.
    Local {
        index: usize,
        branch: String,
        dirty: DirtyStatus,
        stash_count: usize,
    },
    /// Remote ahead/behind resolved for a repo.
    Remote {
        index: usize,
        ahead_behind: String,
    },
    /// A fetch completed for a repo.
    FetchComplete {
        index: usize,
        success: bool,
    },
}

impl RepoEntry {
    /// Run local status checks: branch, porcelain, stash.
    pub async fn refresh_local(repo_path: &Path) -> Result<(String, DirtyStatus, usize)> {
        let branch = branch_name(repo_path).await?;
        let dirty = dirty_status(repo_path).await?;
        let stash_count = stash_count(repo_path).await?;
        Ok((branch, dirty, stash_count))
    }

    /// Run remote status: ahead/behind counts.
    pub async fn refresh_remote(repo_path: &Path) -> Result<String> {
        ahead_behind(repo_path).await
    }

    /// Fetch from the default remote.
    pub async fn fetch(repo_path: &Path) -> Result<bool> {
        let output = Command::new("git")
            .args(["-C"])
            .arg(repo_path)
            .args(["fetch", "--quiet"])
            .output()
            .await?;
        Ok(output.status.success())
    }

    /// Pull from the default remote (fast-forward only).
    pub async fn pull(repo_path: &Path) -> Result<String> {
        let output = Command::new("git")
            .args(["-C"])
            .arg(repo_path)
            .args(["pull", "--ff-only", "--quiet"])
            .output()
            .await?;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        Ok(stdout)
    }

    /// Push to the default remote.
    pub async fn push(repo_path: &Path) -> Result<String> {
        let output = Command::new("git")
            .args(["-C"])
            .arg(repo_path)
            .args(["push", "--quiet"])
            .output()
            .await?;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        Ok(stdout)
    }
}

async fn branch_name(repo_path: &Path) -> Result<String> {
    let output = Command::new("git")
        .args(["-C"])
        .arg(repo_path)
        .args(["branch", "--show-current"])
        .output()
        .await?;
    let name = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if name.is_empty() {
        // Detached HEAD — get the short hash
        let output = Command::new("git")
            .args(["-C"])
            .arg(repo_path)
            .args(["rev-parse", "--short", "HEAD"])
            .output()
            .await?;
        let hash = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Ok(format!("(HEAD detached at {})", hash))
    } else {
        Ok(name)
    }
}

async fn dirty_status(repo_path: &Path) -> Result<DirtyStatus> {
    let output = Command::new("git")
        .args(["-C"])
        .arg(repo_path)
        .args(["status", "--porcelain"])
        .output()
        .await?;
    let stdout = String::from_utf8_lossy(&output.stdout);

    let mut dirty = DirtyStatus::default();
    for line in stdout.lines() {
        if line.len() < 2 {
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        match (chars[0], chars[1]) {
            // Staged
            ('M', ' ') | ('A', ' ') | ('D', ' ') | ('R', ' ') => dirty.staged = true,
            // Modified in working tree
            (' ', 'M') | (' ', 'D') => dirty.modified = true,
            // Untracked
            ('?', '?') => dirty.untracked = true,
            // Conflicts
            ('U', _) | (_, 'U') | ('A', 'A') | ('D', 'D') => dirty.conflicts = true,
            _ => {}
        }
    }
    Ok(dirty)
}

async fn stash_count(repo_path: &Path) -> Result<usize> {
    let output = Command::new("git")
        .args(["-C"])
        .arg(repo_path)
        .args(["stash", "list"])
        .output()
        .await?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(stdout.lines().filter(|l| !l.is_empty()).count())
}

async fn ahead_behind(repo_path: &Path) -> Result<String> {
    // First check if there's an upstream.
    let upstream = Command::new("git")
        .args(["-C"])
        .arg(repo_path)
        .args(["rev-parse", "--abbrev-ref", "@{u}"])
        .output()
        .await?;

    if !upstream.status.success() {
        return Ok("—".to_string());
    }

    let output = Command::new("git")
        .args(["-C"])
        .arg(repo_path)
        .args(["rev-list", "--left-right", "--count", "@{u}...HEAD"])
        .output()
        .await?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let parts: Vec<&str> = stdout.split_whitespace().collect();
    if parts.len() == 2 {
        let behind: i32 = parts[0].parse().unwrap_or(0);
        let ahead: i32 = parts[1].parse().unwrap_or(0);
        match (ahead, behind) {
            (0, 0) => Ok("—".into()),
            (0, b) => Ok(format!("↓{}", b)),
            (a, 0) => Ok(format!("↑{}", a)),
            (a, b) => Ok(format!("↑{} ↓{}", a, b)),
        }
    } else {
        Ok("—".to_string())
    }
}

/// Read the last fetch time from `.git/FETCH_HEAD` mtime.
/// Returns None if the file doesn't exist (never fetched, no remote, or worktree).
pub fn last_fetch_time(repo_path: &Path) -> Option<SystemTime> {
    let fetch_head = repo_path.join(".git").join("FETCH_HEAD");
    std::fs::metadata(&fetch_head).ok()?.modified().ok()
}
