/// Config loading from `~/.config/workspace-browser/config.toml`.
use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::Result;
use serde::Deserialize;

use crate::keymap::KeyBindingConfig;

#[derive(Debug, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub roots: Vec<Root>,
    #[serde(default)]
    pub keybindings: HashMap<String, KeyBindingConfig>,
}

#[derive(Debug, Deserialize)]
pub struct Settings {
    #[serde(default = "default_max_depth")]
    pub max_depth: usize,
    #[serde(default = "default_excludes")]
    pub exclude: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct Root {
    pub path: String,
    pub max_depth: Option<usize>,
}

fn default_max_depth() -> usize {
    3
}

fn default_excludes() -> Vec<String> {
    vec![
        "node_modules".into(),
        ".cache".into(),
        "vendor".into(),
        "target".into(),
        ".direnv".into(),
    ]
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            max_depth: default_max_depth(),
            exclude: default_excludes(),
        }
    }
}

impl Config {
    pub fn load() -> Result<Self> {
        let path = config_path()?;
        if !path.exists() {
            return Ok(Self::default());
        }
        let contents = std::fs::read_to_string(&path)?;
        let config: Config = toml::from_str(&contents)?;
        Ok(config)
    }

    /// Resolve a path string (expand `~`, env vars) to an absolute path.
    pub fn resolve_path(raw: &str) -> Result<PathBuf> {
        let expanded = shellexpand::tilde(raw);
        let path = PathBuf::from(expanded.as_ref());
        Ok(path.canonicalize().unwrap_or(path))
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            settings: Settings::default(),
            roots: Vec::new(),
            keybindings: HashMap::new(),
        }
    }
}

fn config_path() -> Result<PathBuf> {
    let home = dirs::home_dir()
        .ok_or_else(|| anyhow::anyhow!("no home dir found"))?;
    let dir = home.join(".config").join("workspace-browser");
    std::fs::create_dir_all(&dir)?;
    Ok(dir.join("config.toml"))
}
