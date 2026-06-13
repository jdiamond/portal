/// Repo discovery: walk configured roots to find git repos.
use std::path::PathBuf;
use std::time::SystemTime;

use anyhow::Result;

use crate::config::Config;
use crate::git;

/// A discovered repo with metadata placeholders (filled in later by git workers).
#[derive(Debug, Clone)]
pub struct RepoEntry {
    pub display_name: String,
    pub full_path: PathBuf,
    pub depth: usize,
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

impl DirtyStatus {
    pub fn is_clean(&self) -> bool {
        !self.modified && !self.staged && !self.untracked && !self.conflicts
    }
}

/// Discover all git repos from the configured roots.
pub fn discover(config: &Config) -> Result<Vec<RepoEntry>> {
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
                depth: 0,
                branch: None,
                ahead_behind: None,
                dirty: DirtyStatus::default(),
                stash_count: None,
                last_fetch: git::last_fetch_time(&root_path),
            };
            repos.push(entry);
        } else {
            walk(&root_path, max_depth, &root_path, &config.settings.exclude, &mut repos, 0)?;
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
) -> Result<()> {
    if current_depth > max_depth {
        return Ok(());
    }

    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return Ok(()),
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
                depth: current_depth + 1,
                branch: None,
                ahead_behind: None,
                dirty: DirtyStatus::default(),
                stash_count: None,
                last_fetch: git::last_fetch_time(&path),
            };
            repos.push(entry);
        } else {
            walk(&path, max_depth, root, excludes, repos, current_depth + 1)?;
        }
    }

    Ok(())
}

/// Derive a short human-readable name from a path relative to its root.
fn display_name_for(full_path: &PathBuf, root: &PathBuf) -> String {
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
    fn test_display_name_for() {
        let root = PathBuf::from("/home/user/code");
        let full = PathBuf::from("/home/user/code/github/org/repo");
        assert_eq!(display_name_for(&full, &root), "github/org/repo");
    }
}
