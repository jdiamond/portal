/// Repo discovery: walk configured roots to find git repos.
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::Result;

use crate::config::Config;
use crate::git;
use crate::git::StatusUpdate;
use tokio::sync::mpsc::UnboundedSender;

/// A discovered repo with metadata placeholders (filled in later by git workers).
#[derive(Debug, Clone)]
pub struct RepoEntry {
    pub display_name: String,
    pub full_path: PathBuf,
    // git status fields — empty/unknown until background tasks populate them
    pub branch: Option<String>,
    pub ahead_behind: Option<String>,
    pub dirty: DirtyStatus,
    pub stash_count: Option<usize>,
    pub last_fetch: Option<SystemTime>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct DirtyStatus {
    pub modified: bool,
    pub staged: bool,
    pub untracked: bool,
    pub conflicts: bool,
}

/// Discover all git repos from the configured roots.
///
/// If `progress` is provided, sends `DiscoveryProgress` after each found repo
/// and `DiscoveryError` for non-fatal filesystem errors.
pub fn discover(
    config: &Config,
    progress: Option<&UnboundedSender<StatusUpdate>>,
) -> Result<Vec<RepoEntry>> {
    let mut repos = Vec::new();

    for root in config.roots.iter() {
        let root_path = Config::resolve_path(&root.path)?;
        let max_depth = root.max_depth.unwrap_or(config.settings.max_depth);

        if !root_path.exists() {
            continue;
        }

        if root_path.join(".git").exists() {
            let entry = RepoEntry {
                display_name: display_name_for(&root_path, &root_path),
                full_path: root_path.clone(),
                branch: None,
                ahead_behind: None,
                dirty: DirtyStatus::default(),
                stash_count: None,
                last_fetch: git::last_fetch_time(&root_path),
            };
            repos.push(entry);
            if let Some(tx) = progress {
                let _ = tx.send(StatusUpdate::DiscoveryProgress { found: repos.len() });
            }
        } else {
            walk(
                &root_path,
                max_depth,
                &root_path,
                &config.settings.exclude,
                &mut repos,
                0,
                progress,
            )?;
        }
    }

    // Deduplicate and sort
    repos.sort_by(|a, b| a.full_path.cmp(&b.full_path));
    repos.dedup_by(|a, b| a.full_path == b.full_path);

    Ok(repos)
}

/// Recursively walk directories looking for `.git`.
fn walk(
    dir: &PathBuf,
    max_depth: usize,
    root: &PathBuf,
    excludes: &[String],
    repos: &mut Vec<RepoEntry>,
    current_depth: usize,
    progress: Option<&UnboundedSender<StatusUpdate>>,
) -> Result<()> {
    if current_depth > max_depth {
        return Ok(());
    }

    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            if let Some(tx) = progress {
                let _ = tx.send(StatusUpdate::DiscoveryError {
                    path: dir.display().to_string(),
                    message: e.to_string(),
                });
            }
            return Ok(());
        }
    };

    for entry in entries.flatten() {
        let path = entry.path();

        // Skip non-directories, hidden files, and excluded patterns.
        if !path.is_dir() {
            continue;
        }
        let dir_name = path.file_name().unwrap_or_default().to_string_lossy();
        if dir_name.starts_with('.') {
            continue;
        }
        if excludes.iter().any(|e| e == dir_name.as_ref()) {
            continue;
        }

        if path.join(".git").exists() {
            let entry = RepoEntry {
                display_name: display_name_for(&path, root),
                full_path: path.clone(),
                branch: None,
                ahead_behind: None,
                dirty: DirtyStatus::default(),
                stash_count: None,
                last_fetch: git::last_fetch_time(&path),
            };
            repos.push(entry);
            if let Some(tx) = progress {
                let _ = tx.send(StatusUpdate::DiscoveryProgress { found: repos.len() });
            }
        } else {
            walk(
                &path,
                max_depth,
                root,
                excludes,
                repos,
                current_depth + 1,
                progress,
            )?;
        }
    }

    Ok(())
}

/// Derive a short human-readable name from a path relative to its root.
fn display_name_for(full_path: &Path, root: &PathBuf) -> String {
    if let Ok(relative) = full_path.strip_prefix(root) {
        let s = relative.to_string_lossy();
        if s.is_empty() {
            full_path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string()
        } else {
            s.to_string()
        }
    } else {
        full_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_name_relative_path() {
        let root = PathBuf::from("/home/user/code");
        let full = PathBuf::from("/home/user/code/github/org/repo");
        assert_eq!(display_name_for(&full, &root), "github/org/repo");
    }

    #[test]
    fn display_name_equals_root() {
        let root = PathBuf::from("/home/user/code");
        // Path *is* the root — strip_prefix yields "", falls back to file_name.
        assert_eq!(display_name_for(&root, &root), "code");
    }

    #[test]
    fn display_name_not_under_root() {
        let root = PathBuf::from("/home/user/code");
        let full = PathBuf::from("/opt/other/repo");
        assert_eq!(display_name_for(&full, &root), "repo");
    }

    #[test]
    fn display_name_no_filename() {
        // Root filesystem has no file_name component.
        let root = PathBuf::from("/");
        let full = PathBuf::from("/");
        assert_eq!(display_name_for(&full, &root), "");
    }

    #[test]
    fn display_name_single_level() {
        let root = PathBuf::from("/home/user/code");
        let full = PathBuf::from("/home/user/code/myproject");
        assert_eq!(display_name_for(&full, &root), "myproject");
    }
}
