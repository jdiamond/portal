/// Integration tests: real git subprocess output against the workspace-browser API.
///
/// These create real git repos in temp directories and exercise discovery,
/// status parsing, stash counting, fetch timestamps, and remote ahead/behind.
use std::path::PathBuf;
use std::process::Command;

use workspace_browser::config::Config;
use workspace_browser::discovery::{self, RepoEntry};
use workspace_browser::git;

// ── Helpers ──────────────────────────────────────────────────────────

/// Run git in `path`. Panics on non-zero exit.
fn git(path: &PathBuf, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(args)
        .status()
        .unwrap_or_else(|e| panic!("git {:?} in {:?}: {e}", args, path));
    assert!(status.success(), "git {:?} in {:?} failed", args, path);
}

/// Run git and return trimmed stdout.
fn git_out(path: &PathBuf, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("git {:?} in {:?}: {e}", args, path));
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// Initialize a git repo at `path` (creating directories as needed)
/// with user config and an initial commit. Used for repos that
/// must live at a specific relative path inside a shared temp dir.
fn init_repo_at(path: &std::path::Path) {
    std::fs::create_dir_all(path).unwrap();
    let p = path.to_path_buf();
    git(&p, &["init", "--initial-branch=main"]);
    git(&p, &["config", "user.email", "test@example.com"]);
    git(&p, &["config", "user.name", "Test"]);
    std::fs::write(p.join("f"), "f").unwrap();
    git(&p, &["add", "f"]);
    git(&p, &["commit", "-m", "init"]);
}

/// A git repo in a temp directory. Cleans up on drop.
struct TempRepo {
    /// Held for Drop cleanup.
    _dir: tempfile::TempDir,
    path: PathBuf,
    /// The primary branch name ("main").
    branch: String,
}

impl TempRepo {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_path_buf();
        init_repo_at(&path);
        Self {
            _dir: dir,
            path,
            branch: "main".into(),
        }
    }

    /// Create a repo at `relative` inside a new temp dir.
    /// The temp dir root serves as the discovery root; the repo
    /// lives at `<root>/<relative>`. Cleans up on drop.
    fn new_at(relative: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(relative);
        init_repo_at(&path);
        Self {
            _dir: dir,
            path,
            branch: "main".into(),
        }
    }

    /// The temp dir root — used as the discovery root in tests.
    fn root(&self) -> PathBuf {
        self._dir.path().to_path_buf()
    }

    /// Create and commit a file. Creates parent directories as needed.
    fn commit(&self, name: &str) {
        let file_path = self.path.join(name);
        if let Some(parent) = file_path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&file_path, name).unwrap();
        git(&self.path, &["add", name]);
        git(&self.path, &["commit", "-m", &format!("add {name}")]);
    }

    /// Modify a tracked file in the working tree.
    fn modify(&self, name: &str) {
        std::fs::write(self.path.join(name), "dirty").unwrap();
    }

    /// Stage a modified file.
    fn stage(&self, name: &str) {
        git(&self.path, &["add", name]);
    }

    /// Create an untracked file.
    fn untracked(&self, name: &str) {
        std::fs::write(self.path.join(name), "untracked").unwrap();
    }

    /// Create a stash by modifying a tracked file and stashing it.
    fn create_stash(&self, name: &str) {
        // Ensure the file exists and is tracked.
        let p = self.path.join(name);
        if !p.exists() {
            self.commit(name);
        }
        std::fs::write(&p, "stashed change").unwrap();
        git(&self.path, &["stash", "push", "-m", name]);
    }

    /// Detach HEAD at the current commit.
    fn detach_head(&self) {
        let hash = git_out(&self.path, &["rev-parse", "HEAD"]);
        git(&self.path, &["checkout", &hash]);
    }
}

/// A bare remote repo in a temp directory. Cleans up on drop.
struct TempRemote {
    /// Held for Drop cleanup.
    _dir: tempfile::TempDir,
    path: PathBuf,
}

impl TempRemote {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_path_buf();
        git(&path, &["init", "--bare", "--initial-branch=main"]);
        Self { _dir: dir, path }
    }
}

/// Set up a local repo with `origin` pointing to a bare remote and an
/// initial commit pushed. Returns (local, remote).
fn setup_remote_pair() -> (TempRepo, TempRemote) {
    let local = TempRepo::new();
    local.commit("README.md");

    let remote = TempRemote::new();
    let remote_url = remote.path.display().to_string();

    git(&local.path, &["remote", "add", "origin", &remote_url]);
    git(&local.path, &["push", "-u", "origin", &local.branch]);

    (local, remote)
}

/// Build a Config for discovery from a root path string.
fn config_with_root(root_path: &str) -> Config {
    Config {
        roots: vec![workspace_browser::config::Root {
            path: root_path.to_string(),
            max_depth: None,
        }],
        ..Config::default()
    }
}

// ── Discovery ────────────────────────────────────────────────────────

#[test]
fn discover_repo_at_root() {
    let tmp = TempRepo::new();
    let cfg = config_with_root(&tmp.path.display().to_string());

    let repos = discovery::discover(&cfg, None).unwrap();
    assert_eq!(repos.len(), 1);
    // Canonicalize both sides — macOS resolves /var → /private/var
    assert_eq!(
        repos[0].full_path.canonicalize().unwrap(),
        tmp.path.canonicalize().unwrap(),
    );
    assert!(!repos[0].display_name.is_empty());
}

#[test]
fn discover_nested_repo_within_depth() {
    let tmp = TempRepo::new_at("a/b");

    let cfg = Config {
        settings: workspace_browser::config::Settings {
            max_depth: 3,
            exclude: vec![],
        },
        roots: vec![workspace_browser::config::Root {
            path: tmp.root().display().to_string(),
            max_depth: None,
        }],
        ..Config::default()
    };

    let repos = discovery::discover(&cfg, None).unwrap();
    assert_eq!(repos.len(), 1);
    assert_eq!(
        repos[0].full_path.canonicalize().unwrap(),
        tmp.path.canonicalize().unwrap(),
    );
    assert_eq!(repos[0].display_name, "a/b");
}

#[test]
fn discover_respects_max_depth() {
    let tmp = TempRepo::new_at("x/y/z/w");

    let cfg = Config {
        settings: workspace_browser::config::Settings {
            max_depth: 2,
            exclude: vec![],
        },
        roots: vec![workspace_browser::config::Root {
            path: tmp.root().display().to_string(),
            max_depth: None,
        }],
        ..Config::default()
    };

    let repos = discovery::discover(&cfg, None).unwrap();
    // Repo at depth 4 should not be found with max_depth=2
    assert!(repos.is_empty());
}

#[test]
fn discover_skips_excluded_dirs() {
    let tmp = TempRepo::new_at("node_modules/my-repo");

    let cfg = Config {
        settings: workspace_browser::config::Settings {
            max_depth: 3,
            exclude: vec!["node_modules".into()],
        },
        roots: vec![workspace_browser::config::Root {
            path: tmp.root().display().to_string(),
            max_depth: None,
        }],
        ..Config::default()
    };

    let repos = discovery::discover(&cfg, None).unwrap();
    assert!(repos.is_empty());
}

#[test]
fn discover_skips_hidden_dirs() {
    let tmp = TempRepo::new_at(".hidden/repo");

    let cfg = config_with_root(&tmp.root().display().to_string());

    let repos = discovery::discover(&cfg, None).unwrap();
    assert!(repos.is_empty());
}

#[test]
fn discover_multiple_repos() {
    let outer = tempfile::tempdir().unwrap();
    let outer_path = outer.path().to_path_buf();

    for name in &["alpha", "beta", "gamma"] {
        init_repo_at(&outer_path.join(name));
    }

    let cfg = config_with_root(&outer_path.display().to_string());
    let repos = discovery::discover(&cfg, None).unwrap();
    assert_eq!(repos.len(), 3);

    let paths: Vec<&str> = repos
        .iter()
        .map(|r| r.full_path.file_name().unwrap().to_str().unwrap())
        .collect();
    assert!(paths.contains(&"alpha"));
    assert!(paths.contains(&"beta"));
    assert!(paths.contains(&"gamma"));
}

// ── Local status (real git porcelain output) ─────────────────────────

#[tokio::test]
async fn refresh_local_clean_repo() {
    let repo = TempRepo::new();
    repo.commit("src/lib.rs");

    let (branch, dirty, stash) = RepoEntry::refresh_local(&repo.path).await.unwrap();

    assert_eq!(branch, "main");
    assert!(!dirty.modified);
    assert!(!dirty.staged);
    assert!(!dirty.untracked);
    assert!(!dirty.conflicts);
    assert_eq!(stash, 0);
}

#[tokio::test]
async fn refresh_local_modified() {
    let repo = TempRepo::new();
    repo.commit("src/main.rs");
    repo.modify("src/main.rs");

    let (_, dirty, _) = RepoEntry::refresh_local(&repo.path).await.unwrap();

    assert!(dirty.modified);
    assert!(!dirty.staged);
    assert!(!dirty.untracked);
}

#[tokio::test]
async fn refresh_local_staged_and_modified() {
    let repo = TempRepo::new();
    repo.commit("src/lib.rs");
    repo.modify("src/lib.rs");
    repo.stage("src/lib.rs");

    let (_, dirty, _) = RepoEntry::refresh_local(&repo.path).await.unwrap();

    // After staging, the file is both staged (index) and no longer
    // shows as working-tree modified (unless you change it again).
    assert!(dirty.staged);
}

#[tokio::test]
async fn refresh_local_untracked() {
    let repo = TempRepo::new();
    repo.commit("tracked.rs");
    repo.untracked("new_file.rs");

    let (_, dirty, _) = RepoEntry::refresh_local(&repo.path).await.unwrap();

    assert!(dirty.untracked);
    assert!(!dirty.modified);
    assert!(!dirty.staged);
}

#[tokio::test]
async fn refresh_local_detached_head() {
    let repo = TempRepo::new();
    repo.commit("src/main.rs");
    repo.detach_head();

    let (branch, _, _) = RepoEntry::refresh_local(&repo.path).await.unwrap();

    assert!(branch.starts_with("(HEAD detached at "));
}

// ── Stash count ──────────────────────────────────────────────────────

#[tokio::test]
async fn stash_count_zero() {
    let repo = TempRepo::new();
    repo.commit("file.txt");

    let (_, _, count) = RepoEntry::refresh_local(&repo.path).await.unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn stash_count_one() {
    let repo = TempRepo::new();
    repo.commit("file.txt");
    repo.create_stash("file.txt");

    let (_, _, count) = RepoEntry::refresh_local(&repo.path).await.unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn stash_count_many() {
    let repo = TempRepo::new();
    repo.commit("a.txt");
    repo.commit("b.txt");

    repo.create_stash("a.txt");
    repo.create_stash("b.txt");

    let (_, _, count) = RepoEntry::refresh_local(&repo.path).await.unwrap();
    assert_eq!(count, 2);
}

// ── Last-fetch time ──────────────────────────────────────────────────

#[test]
fn last_fetch_time_none_when_no_fetch_head() {
    let repo = TempRepo::new();
    repo.commit("f.txt");

    let result = git::last_fetch_time(&repo.path);
    assert!(result.is_none());
}

#[tokio::test]
async fn last_fetch_time_after_fetch() {
    let (local, _remote) = setup_remote_pair();

    // Fetch should create/update .git/FETCH_HEAD.
    let result = RepoEntry::fetch(&local.path).await;
    assert!(result.is_ok());

    let timestamp = git::last_fetch_time(&local.path);
    assert!(timestamp.is_some());
}

// ── Ahead / behind ───────────────────────────────────────────────────

#[tokio::test]
async fn ahead_behind_no_upstream() {
    let repo = TempRepo::new();
    repo.commit("f.txt");

    let result = RepoEntry::refresh_remote(&repo.path).await.unwrap();
    assert_eq!(result, "—");
}

#[tokio::test]
async fn ahead_behind_even_after_push() {
    let (local, _remote) = setup_remote_pair();

    let result = RepoEntry::refresh_remote(&local.path).await.unwrap();
    assert_eq!(result, "—");
}

#[tokio::test]
async fn ahead_behind_ahead_by_local_commits() {
    let (local, _remote) = setup_remote_pair();

    // Make a new commit locally without pushing.
    local.commit("extra.rs");

    let result = RepoEntry::refresh_remote(&local.path).await.unwrap();
    assert_eq!(result, "↑1");
}

#[tokio::test]
async fn ahead_behind_behind_after_remote_advances() {
    let (local, remote) = setup_remote_pair();

    // Make a commit on a second clone and push to the bare remote.
    let other = TempRepo::new();
    git(
        &other.path,
        &[
            "remote",
            "add",
            "origin",
            &remote.path.display().to_string(),
        ],
    );
    git(&other.path, &["fetch", "origin"]);
    git(&other.path, &["reset", "--hard", "origin/main"]);
    other.commit("remote-only.rs");
    git(&other.path, &["push", "origin", "main"]);

    // Fetch in the original to update origin/main tracking ref.
    let fetch_ok = RepoEntry::fetch(&local.path).await;
    assert!(fetch_ok.is_ok());

    let result = RepoEntry::refresh_remote(&local.path).await.unwrap();
    assert_eq!(result, "↓1");
}

// ── Pull ─────────────────────────────────────────────────────────────

#[tokio::test]
async fn pull_fast_forward() {
    let (local, remote) = setup_remote_pair();

    // Advance the remote from a second clone.
    let other = TempRepo::new();
    git(
        &other.path,
        &[
            "remote",
            "add",
            "origin",
            &remote.path.display().to_string(),
        ],
    );
    git(&other.path, &["fetch", "origin"]);
    git(&other.path, &["reset", "--hard", "origin/main"]);
    other.commit("pulled.rs");
    git(&other.path, &["push", "origin", "main"]);

    // Pull into the original.
    let pull_result = RepoEntry::pull(&local.path).await;
    assert!(pull_result.is_ok());

    // Local should now be even with remote.
    let result = RepoEntry::refresh_remote(&local.path).await.unwrap();
    assert_eq!(result, "—");
}

// ── Fetch ────────────────────────────────────────────────────────────

#[tokio::test]
async fn fetch_succeeds() {
    let (local, _remote) = setup_remote_pair();

    let result = RepoEntry::fetch(&local.path).await;
    assert!(result.is_ok());
}
