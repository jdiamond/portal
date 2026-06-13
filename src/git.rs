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
    Remote { index: usize, ahead_behind: String },
    /// A fetch completed for a repo.
    FetchComplete { index: usize },
    /// An async operation started on a repo (fetch, pull, refresh).
    OperationStarted { index: usize },
    /// An async operation finished on a repo.
    OperationFinished { index: usize },
    /// An operation failed on a repo.
    OperationError { index: usize, message: String },
    /// Discovery progress counter (sent after each repo is found).
    DiscoveryProgress { found: usize },
    /// Discovery encountered a non-fatal error on a path.
    DiscoveryError { path: String, message: String },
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

/// Parse `git status --porcelain` output into a `DirtyStatus`.
///
/// Each line of porcelain output represents one file. The first two characters
/// encode the index (staging area) and working tree status respectively.
pub fn parse_porcelain(output: &str) -> DirtyStatus {
    let mut dirty = DirtyStatus::default();
    for line in output.lines() {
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
    dirty
}

async fn dirty_status(repo_path: &Path) -> Result<DirtyStatus> {
    let output = Command::new("git")
        .args(["-C"])
        .arg(repo_path)
        .args(["status", "--porcelain"])
        .output()
        .await?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(parse_porcelain(&stdout))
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

/// Format a "<behind> <ahead>" rev-list count pair into a human-readable string.
pub fn format_ahead_behind(behind: i32, ahead: i32) -> String {
    match (ahead, behind) {
        (0, 0) => "—".into(),
        (0, b) => format!("↓{}", b),
        (a, 0) => format!("↑{}", a),
        (a, b) => format!("↑{} ↓{}", a, b),
    }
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
        Ok(format_ahead_behind(behind, ahead))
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

#[cfg(test)]
mod tests {
    use super::*;

    // ── parse_porcelain ──────────────────────────────────────────────

    #[test]
    fn porcelain_clean_repo() {
        let s = parse_porcelain("");
        assert!(!s.modified);
        assert!(!s.staged);
        assert!(!s.untracked);
        assert!(!s.conflicts);
    }

    #[test]
    fn porcelain_modified_only() {
        let s = parse_porcelain(" M src/main.rs");
        assert!(s.modified);
        assert!(!s.staged);
        assert!(!s.untracked);
        assert!(!s.conflicts);
    }

    #[test]
    fn porcelain_staged_modified() {
        let s = parse_porcelain("M  Cargo.toml");
        assert!(s.staged);
        assert!(!s.modified);
    }

    #[test]
    fn porcelain_added_staged() {
        let s = parse_porcelain("A  new_file.rs");
        assert!(s.staged);
        assert!(!s.modified);
    }

    #[test]
    fn porcelain_deleted_staged() {
        let s = parse_porcelain("D  removed.rs");
        assert!(s.staged);
    }

    #[test]
    fn porcelain_renamed_staged() {
        let s = parse_porcelain("R  old.rs -> new.rs");
        assert!(s.staged);
    }

    #[test]
    fn porcelain_deleted_working_tree() {
        let s = parse_porcelain(" D missing.txt");
        assert!(s.modified);
        assert!(!s.staged);
    }

    #[test]
    fn porcelain_untracked() {
        let s = parse_porcelain("?? untracked.log");
        assert!(s.untracked);
        assert!(!s.modified);
        assert!(!s.staged);
    }

    #[test]
    fn porcelain_conflict_both_modified() {
        let s = parse_porcelain("UU conflict.txt");
        assert!(s.conflicts);
    }

    #[test]
    fn porcelain_conflict_we_modified() {
        let s = parse_porcelain("UD conflict.txt");
        assert!(s.conflicts);
    }

    #[test]
    fn porcelain_conflict_they_modified() {
        let s = parse_porcelain("DU conflict.txt");
        assert!(s.conflicts);
    }

    #[test]
    fn porcelain_conflict_both_added() {
        let s = parse_porcelain("AA conflict.txt");
        assert!(s.conflicts);
    }

    #[test]
    fn porcelain_conflict_both_deleted() {
        let s = parse_porcelain("DD conflict.txt");
        assert!(s.conflicts);
    }

    #[test]
    fn porcelain_mixed_status() {
        let input = "M  staged.rs\n M modified.rs\n?? untracked.txt\n";
        let s = parse_porcelain(input);
        assert!(s.staged);
        assert!(s.modified);
        assert!(s.untracked);
        assert!(!s.conflicts);
    }

    #[test]
    fn porcelain_all_flags() {
        let input = "M  staged.txt\n M modified.txt\n?? new.txt\nUU conflict.txt\n";
        let s = parse_porcelain(input);
        assert!(s.staged);
        assert!(s.modified);
        assert!(s.untracked);
        assert!(s.conflicts);
    }

    #[test]
    fn porcelain_ignores_renamed_with_modifications() {
        // R with a score (e.g. "R100") — only first two chars matter
        let s = parse_porcelain("R  old -> new");
        assert!(s.staged);
    }

    // ── format_ahead_behind ──────────────────────────────────────────

    #[test]
    fn ahead_behind_even() {
        assert_eq!(format_ahead_behind(0, 0), "—");
    }

    #[test]
    fn ahead_behind_only_ahead() {
        assert_eq!(format_ahead_behind(0, 5), "↑5");
    }

    #[test]
    fn ahead_behind_only_behind() {
        assert_eq!(format_ahead_behind(3, 0), "↓3");
    }

    #[test]
    fn ahead_behind_both() {
        assert_eq!(format_ahead_behind(2, 4), "↑4 ↓2");
    }

    #[test]
    fn ahead_behind_large_numbers() {
        assert_eq!(format_ahead_behind(99, 150), "↑150 ↓99");
    }
}
