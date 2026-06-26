/// Repo discovery: expand glob includes to find directories.
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use anyhow::Result;

use crate::config::Config;
use crate::git;
use crate::git::StatusUpdate;
use tokio::sync::mpsc::UnboundedSender;

// ── Destination ───────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub enum Destination {
    Dir { path: PathBuf, is_git: bool },
}

impl Destination {
    pub fn supports_git(&self) -> bool {
        match self {
            Destination::Dir { is_git, .. } => *is_git,
        }
    }

    pub fn work_dir(&self) -> Option<PathBuf> {
        match self {
            Destination::Dir { path, .. } => Some(path.clone()),
        }
    }
}

// ── RepoEntry ─────────────────────────────────────────────────────────

/// A discovered directory entry with optional git metadata.
#[derive(Debug, Clone)]
pub struct RepoEntry {
    pub display_name: String,
    pub destination: Destination,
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

// ── Discovery ─────────────────────────────────────────────────────────

/// Discover all directories from the configured glob includes.
///
/// Each include is a glob pattern where `*` expands one path segment.
/// Results are sorted by path and deduplicated.
pub fn discover(
    config: &Config,
    progress: Option<&UnboundedSender<StatusUpdate>>,
) -> Result<Vec<RepoEntry>> {
    let home = dirs::home_dir();
    let mut seen = std::collections::HashSet::new();
    let mut repos = Vec::new();

    for pattern in &config.dirs.includes {
        let expanded = shellexpand::tilde(pattern);
        let paths = expand_glob(expanded.as_ref());

        for path in paths {
            if !path.is_dir() {
                continue;
            }
            // Dedup by canonicalized path so the same dir reached via
            // different includes (or through symlinks) collapses to one
            // entry. The original expanded path is kept for the destination
            // and display name so home-relative naming stays intact.
            let key = path.canonicalize().unwrap_or_else(|_| path.clone());
            if !seen.insert(key) {
                continue;
            }

            let is_git = path.join(".git").exists();
            let last_fetch = if is_git {
                git::last_fetch_time(&path)
            } else {
                None
            };

            let entry = RepoEntry {
                display_name: display_name_for(&path, home.as_deref()),
                destination: Destination::Dir {
                    path: path.clone(),
                    is_git,
                },
                branch: None,
                ahead_behind: None,
                dirty: DirtyStatus::default(),
                stash_count: None,
                last_fetch,
            };
            repos.push(entry);
            if let Some(tx) = progress {
                let _ = tx.send(StatusUpdate::DiscoveryProgress { found: repos.len() });
            }
        }
    }

    repos.sort_by_key(|a| a.destination.work_dir());

    Ok(repos)
}

// ── Glob expansion ────────────────────────────────────────────────────

/// Expand a single glob pattern. Only single-segment `*` is supported.
fn expand_glob(pattern: &str) -> Vec<PathBuf> {
    let path = Path::new(pattern);
    let components: Vec<Component> = path.components().collect();

    let star_idx = components
        .iter()
        .position(|c| matches!(c, Component::Normal(n) if *n == std::ffi::OsStr::new("*")));

    let star_idx = match star_idx {
        Some(i) => i,
        None => return vec![PathBuf::from(pattern)],
    };

    let mut base = PathBuf::new();
    for comp in &components[..star_idx] {
        base.push(comp);
    }

    expand_from(base, &components[star_idx..])
}

fn expand_from(base: PathBuf, parts: &[Component]) -> Vec<PathBuf> {
    if parts.is_empty() {
        return vec![base];
    }

    match &parts[0] {
        Component::Normal(name) if *name == std::ffi::OsStr::new("*") => {
            let mut children: Vec<PathBuf> = match std::fs::read_dir(&base) {
                Ok(rd) => rd
                    .flatten()
                    .filter_map(|e| {
                        let p = e.path();
                        if !p.is_dir() {
                            return None;
                        }
                        let n = p.file_name()?.to_string_lossy().into_owned();
                        if n.starts_with('.') {
                            return None;
                        }
                        Some(p)
                    })
                    .collect(),
                Err(_) => return vec![],
            };
            children.sort();
            children
                .into_iter()
                .flat_map(|child| expand_from(child, &parts[1..]))
                .collect()
        }
        other => expand_from(base.join(other), &parts[1..]),
    }
}

// ── Display names ─────────────────────────────────────────────────────

/// Derive a human-readable name: home-relative if under home, else file_name.
fn display_name_for(path: &Path, home: Option<&Path>) -> String {
    if let Some(home) = home
        && let Ok(rel) = path.strip_prefix(home)
    {
        let s = rel.to_string_lossy();
        if !s.is_empty() {
            return s.to_string();
        }
    }
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_name_home_relative() {
        let home = Path::new("/home/user");
        let path = Path::new("/home/user/code/myrepo");
        assert_eq!(display_name_for(path, Some(home)), "code/myrepo");
    }

    #[test]
    fn display_name_home_relative_single_level() {
        let home = Path::new("/home/user");
        let path = Path::new("/home/user/dotfiles");
        assert_eq!(display_name_for(path, Some(home)), "dotfiles");
    }

    #[test]
    fn display_name_not_under_home() {
        let home = Path::new("/home/user");
        let path = Path::new("/opt/other/repo");
        assert_eq!(display_name_for(path, Some(home)), "repo");
    }

    #[test]
    fn display_name_no_home() {
        let path = Path::new("/opt/other/repo");
        assert_eq!(display_name_for(path, None), "repo");
    }

    #[test]
    fn display_name_path_equals_home() {
        let home = Path::new("/home/user");
        // path == home: strip_prefix yields "", falls back to file_name
        assert_eq!(display_name_for(home, Some(home)), "user");
    }

    // ── expand_glob ───────────────────────────────────────────────────

    #[test]
    fn expand_glob_no_star_returns_literal() {
        let results = expand_glob("/no/star/here");
        assert_eq!(results, vec![PathBuf::from("/no/star/here")]);
    }
}
