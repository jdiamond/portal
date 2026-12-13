/// Repo discovery: expand glob includes to find directories.
use std::path::{Component, Path, PathBuf};

use anyhow::Result;

use crate::config::{Config, DirsConfig};
use crate::git::StatusUpdate;
use crate::item::Item;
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

/// Ahead/behind counts from remote-tracking refs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AheadBehind {
    pub ahead: i32,
    pub behind: i32,
}

/// A discovered directory entry with optional git metadata.
#[derive(Debug, Clone)]
pub struct RepoEntry {
    pub display_name: String,
    pub destination: Destination,
    // git status fields — empty/unknown until background tasks populate them
    pub branch: Option<String>,
    /// Upstream ref name (e.g. "origin/main"). `None` = no upstream configured.
    pub upstream: Option<String>,
    /// Ahead/behind counts from remote-tracking refs. `None` = not yet computed.
    pub ahead_behind: Option<AheadBehind>,
    pub dirty: DirtyStatus,
    pub stash_count: Option<usize>,
    /// True once the first local status update has arrived from a worker.
    pub status_loaded: bool,
    /// True once the first remote (upstream/ahead/behind) update has arrived.
    pub remote_loaded: bool,
}

impl RepoEntry {
    /// Convert the repo source's record into the generic item used by the app
    /// and renderer.
    pub fn into_item(self, strip_prefix: bool, base_prefixes: &[String]) -> Item {
        let path = self
            .destination
            .work_dir()
            .expect("directory entries always have a working directory");
        let is_git = self.destination.supports_git();
        let raw_name = self.display_name;
        let display_name = if strip_prefix {
            strip_display_prefix(&raw_name, base_prefixes)
        } else {
            raw_name.clone()
        };
        let mut item = Item::new(path.display().to_string());

        item.set_value("name", serde_json::Value::String(display_name));
        item.set_value("search_name", serde_json::Value::String(raw_name));
        item.set_value(
            "path",
            serde_json::Value::String(path.display().to_string()),
        );
        item.set_value("is_git", serde_json::Value::Bool(is_git));

        if !is_git {
            for field in [
                "branch",
                "upstream",
                "ahead",
                "behind",
                "even",
                "staged",
                "modified",
                "untracked",
                "conflict",
                "stash",
            ] {
                item.set_empty(field);
            }
        } else {
            if self.status_loaded {
                if let Some(branch) = &self.branch {
                    item.set_value("branch", serde_json::Value::String(branch.clone()));
                } else {
                    item.set_empty("branch");
                }
                set_flag(&mut item, "staged", self.dirty.staged);
                set_flag(&mut item, "modified", self.dirty.modified);
                set_flag(&mut item, "untracked", self.dirty.untracked);
                set_flag(&mut item, "conflict", self.dirty.conflicts);
                if let Some(count) = self.stash_count.filter(|count| *count > 0) {
                    item.set_value("stash", serde_json::Value::from(count));
                } else {
                    item.set_empty("stash");
                }
            } else {
                for field in [
                    "branch",
                    "staged",
                    "modified",
                    "untracked",
                    "conflict",
                    "stash",
                ] {
                    item.set_loading(field);
                }
            }

            if self.remote_loaded {
                if let Some(upstream) = &self.upstream {
                    item.set_value("upstream", serde_json::Value::String(upstream.clone()));
                    let ahead = self.ahead_behind.map(|counts| counts.ahead).unwrap_or(0);
                    let behind = self.ahead_behind.map(|counts| counts.behind).unwrap_or(0);
                    if ahead > 0 {
                        item.set_value("ahead", serde_json::Value::from(ahead));
                    } else {
                        item.set_empty("ahead");
                    }
                    if behind > 0 {
                        item.set_value("behind", serde_json::Value::from(behind));
                    } else {
                        item.set_empty("behind");
                    }
                    if ahead == 0 && behind == 0 {
                        item.set_value("even", serde_json::Value::Bool(true));
                    } else {
                        item.set_empty("even");
                    }
                } else {
                    for field in ["upstream", "ahead", "behind", "even"] {
                        item.set_empty(field);
                    }
                }
            } else {
                for field in ["upstream", "ahead", "behind", "even"] {
                    item.set_loading(field);
                }
            }
        }

        item
    }
}

fn set_flag(item: &mut Item, name: &str, present: bool) {
    if present {
        item.set_value(name, serde_json::Value::Bool(true));
    } else {
        item.set_empty(name);
    }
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
            let entry = RepoEntry {
                display_name: display_name_for(&path, home.as_deref()),
                destination: Destination::Dir {
                    path: path.clone(),
                    is_git,
                },
                branch: None,
                upstream: None,
                ahead_behind: None,
                dirty: DirtyStatus::default(),
                stash_count: None,
                status_loaded: false,
                remote_loaded: false,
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

// ── Prefix stripping ─────────────────────────────────────────────────

/// Extract home-relative base prefixes from include patterns.
///
/// For each pattern containing a `*`, extracts everything before the first `*`
/// (tilde-expanded), converts it to a home-relative path with trailing `/`,
/// and collects it. Patterns without `*` yield no prefix. Prefixes are sorted
/// longest-first so `strip_display_prefix` can match the longest prefix.
pub fn base_prefixes(dirs: &DirsConfig) -> Vec<String> {
    let home = match dirs::home_dir() {
        Some(h) => h,
        None => return Vec::new(),
    };
    base_prefixes_for(&home, &dirs.includes)
}

/// Core logic for `base_prefixes`, taking an explicit home path for testing.
fn base_prefixes_for(home: &std::path::Path, includes: &[String]) -> Vec<String> {
    let home_str = home.to_string_lossy();
    let mut prefixes = Vec::new();

    for pattern in includes {
        // Manual tilde expansion using the provided home so tests can inject
        // an arbitrary home path without relying on the OS home directory.
        let expanded = if let Some(rest) = pattern.strip_prefix("~/") {
            format!("{}/{}", home_str, rest)
        } else {
            pattern.clone()
        };

        if let Some(star_pos) = expanded.find('*') {
            let base = &expanded[..star_pos];
            // Ensure trailing `/` so we only match whole path segments.
            let base_dir = if base.ends_with('/') {
                base.to_string()
            } else {
                format!("{}/", base)
            };
            // Convert to home-relative.
            if let Some(rest) = base_dir.strip_prefix(home_str.as_ref()) {
                let rel = rest.trim_start_matches('/');
                if !rel.is_empty() {
                    prefixes.push(rel.to_string());
                }
            }
        }
    }

    // Sort longest first so we match the longest prefix.
    prefixes.sort_by_key(|b| std::cmp::Reverse(b.len()));
    prefixes.dedup();
    prefixes
}

/// Strip the longest matching base prefix from a display name.
///
/// Falls back to the original name if no prefix matches.
pub fn strip_display_prefix(name: &str, prefixes: &[String]) -> String {
    for prefix in prefixes {
        if name.starts_with(prefix.as_str()) {
            return name[prefix.len()..].to_string();
        }
    }
    name.to_string()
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
    use crate::item::FieldValue;
    use serde_json::Value;

    fn sample_repo(is_git: bool) -> RepoEntry {
        RepoEntry {
            display_name: "code/portal".into(),
            destination: Destination::Dir {
                path: PathBuf::from("/home/user/code/portal"),
                is_git,
            },
            branch: None,
            upstream: None,
            ahead_behind: None,
            dirty: DirtyStatus::default(),
            stash_count: None,
            status_loaded: false,
            remote_loaded: false,
        }
    }

    #[test]
    fn repo_item_has_generic_identity_and_display_fields() {
        let item = sample_repo(true).into_item(true, &["code/".into()]);

        assert_eq!(item.id, "/home/user/code/portal");
        assert_eq!(item.text("name"), Some("portal"));
        assert_eq!(item.text("search_name"), Some("code/portal"));
        assert_eq!(item.text("path"), Some("/home/user/code/portal"));
        assert_eq!(item.boolean("is_git"), Some(true));
        assert_eq!(item.field("branch"), Some(&FieldValue::Loading));
        assert_eq!(item.field("upstream"), Some(&FieldValue::Loading));
        assert_eq!(item.field("ahead"), Some(&FieldValue::Loading));
        assert_eq!(item.field("staged"), Some(&FieldValue::Loading));
        assert_eq!(item.field("stash"), Some(&FieldValue::Loading));
    }

    #[test]
    fn repo_item_maps_loaded_git_fields() {
        let mut repo = sample_repo(true);
        repo.branch = Some("main".into());
        repo.upstream = Some("origin/main".into());
        repo.ahead_behind = Some(AheadBehind {
            ahead: 2,
            behind: 1,
        });
        repo.dirty.staged = true;
        repo.stash_count = Some(3);
        repo.status_loaded = true;
        repo.remote_loaded = true;

        let item = repo.into_item(false, &[]);

        assert_eq!(item.text("branch"), Some("main"));
        assert_eq!(item.text("upstream"), Some("origin/main"));
        assert_eq!(
            item.field("ahead"),
            Some(&FieldValue::Value(Value::from(2)))
        );
        assert_eq!(
            item.field("behind"),
            Some(&FieldValue::Value(Value::from(1)))
        );
        assert_eq!(
            item.field("even"),
            Some(&FieldValue::Empty),
            "a repo with nonzero counts is not even"
        );
        assert_eq!(
            item.field("staged"),
            Some(&FieldValue::Value(Value::Bool(true)))
        );
        assert_eq!(item.field("modified"), Some(&FieldValue::Empty));
        assert_eq!(item.field("untracked"), Some(&FieldValue::Empty));
        assert_eq!(item.field("conflict"), Some(&FieldValue::Empty));
        assert_eq!(
            item.field("stash"),
            Some(&FieldValue::Value(Value::from(3)))
        );
    }

    #[test]
    fn repo_item_marks_even_and_non_git_fields_correctly() {
        let mut repo = sample_repo(true);
        repo.upstream = Some("origin/main".into());
        repo.ahead_behind = Some(AheadBehind {
            ahead: 0,
            behind: 0,
        });
        repo.remote_loaded = true;
        let item = repo.into_item(false, &[]);
        assert_eq!(
            item.field("even"),
            Some(&FieldValue::Value(Value::Bool(true)))
        );

        let non_git = sample_repo(false).into_item(false, &[]);
        assert_eq!(non_git.boolean("is_git"), Some(false));
        assert_eq!(non_git.field("branch"), Some(&FieldValue::Empty));
        assert_eq!(non_git.field("upstream"), Some(&FieldValue::Empty));
        assert_eq!(non_git.field("staged"), Some(&FieldValue::Empty));
        assert_eq!(non_git.field("stash"), Some(&FieldValue::Empty));
    }

    #[test]
    fn repo_item_hides_counts_when_upstream_is_absent() {
        let mut repo = sample_repo(true);
        repo.ahead_behind = Some(AheadBehind {
            ahead: 0,
            behind: 0,
        });
        repo.status_loaded = true;
        repo.remote_loaded = true;

        let item = repo.into_item(false, &[]);

        for field in ["upstream", "ahead", "behind", "even"] {
            assert_eq!(item.field(field), Some(&FieldValue::Empty), "{field}");
        }
    }

    #[test]
    fn repo_item_preserves_untracked_and_conflict_flags() {
        let mut repo = sample_repo(true);
        repo.status_loaded = true;
        repo.dirty.untracked = true;
        repo.dirty.conflicts = true;

        let item = repo.into_item(false, &[]);

        assert_eq!(
            item.field("untracked"),
            Some(&FieldValue::Value(Value::Bool(true)))
        );
        assert_eq!(
            item.field("conflict"),
            Some(&FieldValue::Value(Value::Bool(true)))
        );
        assert_eq!(item.field("staged"), Some(&FieldValue::Empty));
        assert_eq!(item.field("modified"), Some(&FieldValue::Empty));
    }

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

    // ── base_prefixes ───────────────────────────────────────────────────

    #[test]
    fn base_prefixes_simple() {
        let home = Path::new("/home/user");
        let includes = vec!["~/code/*".to_string()];
        assert_eq!(base_prefixes_for(home, &includes), vec!["code/"]);
    }

    #[test]
    fn base_prefixes_multi_segment() {
        let home = Path::new("/home/user");
        let includes = vec!["~/code/oss/*".to_string()];
        assert_eq!(base_prefixes_for(home, &includes), vec!["code/oss/"]);
    }

    #[test]
    fn base_prefixes_multiple_patterns() {
        let home = Path::new("/home/user");
        let includes = vec!["~/code/*".to_string(), "~/work/*".to_string()];
        let mut prefixes = base_prefixes_for(home, &includes);
        prefixes.sort();
        assert_eq!(prefixes, vec!["code/", "work/"]);
    }

    #[test]
    fn base_prefixes_no_star_yields_nothing() {
        let home = Path::new("/home/user");
        let includes = vec!["~/code".to_string()];
        assert!(base_prefixes_for(home, &includes).is_empty());
    }

    #[test]
    fn base_prefixes_star_as_first_component_yields_nothing() {
        let home = Path::new("/home/user");
        let includes = vec!["~/*".to_string()];
        assert!(base_prefixes_for(home, &includes).is_empty());
    }

    #[test]
    fn base_prefixes_glob_in_middle() {
        let home = Path::new("/home/user");
        let includes = vec!["~/code/*/nested/*".to_string()];
        assert_eq!(base_prefixes_for(home, &includes), vec!["code/"]);
    }

    #[test]
    fn base_prefixes_star_adjacent_to_segment() {
        let home = Path::new("/home/user");
        let includes = vec!["~/code*".to_string()];
        assert_eq!(base_prefixes_for(home, &includes), vec!["code/"]);
    }

    #[test]
    fn base_prefixes_empty_includes() {
        let home = Path::new("/home/user");
        let includes: Vec<String> = vec![];
        assert!(base_prefixes_for(home, &includes).is_empty());
    }

    // ── strip_display_prefix ────────────────────────────────────────────

    #[test]
    fn strip_prefix_matches() {
        let prefixes = vec!["code/".to_string()];
        assert_eq!(strip_display_prefix("code/org/repo", &prefixes), "org/repo");
    }

    #[test]
    fn strip_prefix_no_match() {
        let prefixes = vec!["code/".to_string()];
        assert_eq!(strip_display_prefix("other/repo", &prefixes), "other/repo");
    }

    #[test]
    fn strip_prefix_longest_match() {
        // Prefixes must be sorted longest-first (as base_prefixes returns them).
        let prefixes = vec!["code/oss/".to_string(), "code/".to_string()];
        assert_eq!(strip_display_prefix("code/oss/myrepo", &prefixes), "myrepo");
    }

    #[test]
    fn strip_prefix_short_prefix_when_longer_not_matching() {
        let prefixes = vec!["code/".to_string(), "code/oss/".to_string()];
        assert_eq!(
            strip_display_prefix("code/other/repo", &prefixes),
            "other/repo"
        );
    }

    #[test]
    fn strip_prefix_empty_prefixes_no_change() {
        let prefixes: Vec<String> = vec![];
        assert_eq!(strip_display_prefix("code/repo", &prefixes), "code/repo");
    }

    #[test]
    fn strip_prefix_does_not_match_partial_segment() {
        let prefixes = vec!["code/".to_string()];
        assert_eq!(
            strip_display_prefix("codebase/foo", &prefixes),
            "codebase/foo"
        );
    }
}
