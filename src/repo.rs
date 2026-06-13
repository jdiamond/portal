/// Type definitions for the Repo model.
///
/// The data model is shared: `RepoEntry` lives in `discovery` for now,
/// but git command wrappers and status types are defined here.
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::discovery::DirtyStatus;

/// Snapshot of git status for a single repo, suitable for caching.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoStatus {
    pub path: PathBuf,
    pub head_hash: String,
    pub branch: String,
    pub ahead_behind: String,
    pub dirty: DirtyStatus,
    pub stash_count: usize,
    pub last_fetch: String, // ISO 8601 timestamp
}

/// Status check mode: what level of git info to fetch.
pub enum CheckMode {
    /// Local-only: branch, dirty, stash (fast, no network).
    Local,
    /// Full: includes fetch, remote ahead/behind (slow, network).
    Full,
}
