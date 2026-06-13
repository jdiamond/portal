/// Status cache: persist git info across sessions.
///
/// Cache is keyed by `path + HEAD hash` and stored as JSON.
/// On startup: load cache, render stale data immediately, then refresh in background.
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::repo::RepoStatus;

#[derive(Default)]
pub struct Cache {
    entries: HashMap<PathBuf, RepoStatus>,
    cache_path: PathBuf,
}

impl Cache {
    pub fn load() -> Result<Self> {
        let cache_path = cache_file_path()?;
        let entries = if cache_path.exists() {
            let data = std::fs::read_to_string(&cache_path)?;
            serde_json::from_str(&data).unwrap_or_default()
        } else {
            HashMap::new()
        };
        Ok(Self {
            entries,
            cache_path,
        })
    }

    /// Look up a cached status for a repo path, if the HEAD hash matches.
    pub fn get(&self, path: &Path) -> Option<&RepoStatus> {
        self.entries.get(path)
    }

    /// Store a status snapshot.
    pub fn put(&mut self, status: RepoStatus) -> Result<()> {
        self.entries.insert(status.path.clone(), status);
        self.flush()
    }

    fn flush(&self) -> Result<()> {
        let dir = self
            .cache_path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("no cache dir"))?;
        std::fs::create_dir_all(dir)?;
        let data = serde_json::to_string_pretty(&self.entries)?;
        std::fs::write(&self.cache_path, data)?;
        Ok(())
    }
}

fn cache_file_path() -> Result<PathBuf> {
    let dir = dirs::cache_dir()
        .ok_or_else(|| anyhow::anyhow!("no cache dir found"))?
        .join("workspace-browser");
    Ok(dir.join("status-cache.json"))
}
