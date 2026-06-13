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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_empty_config() {
        let cfg: Config = toml::from_str("").unwrap();
        assert_eq!(cfg.settings.max_depth, 3);
        assert!(cfg.settings.exclude.contains(&"node_modules".into()));
        assert!(cfg.roots.is_empty());
        assert!(cfg.keybindings.is_empty());
    }

    #[test]
    fn parse_settings() {
        let toml = r#"
[settings]
max_depth = 2
exclude = ["target", ".cache"]
"#;
        let cfg: Config = toml::from_str(toml).unwrap();
        assert_eq!(cfg.settings.max_depth, 2);
        assert_eq!(cfg.settings.exclude, vec!["target", ".cache"]);
    }

    #[test]
    fn parse_roots() {
        let toml = r#"
[[roots]]
path = "~/code"

[[roots]]
path = "/opt/projects"
max_depth = 4
"#;
        let cfg: Config = toml::from_str(toml).unwrap();
        assert_eq!(cfg.roots.len(), 2);
        assert_eq!(cfg.roots[0].path, "~/code");
        assert_eq!(cfg.roots[0].max_depth, None);
        assert_eq!(cfg.roots[1].path, "/opt/projects");
        assert_eq!(cfg.roots[1].max_depth, Some(4));
    }

    #[test]
    fn parse_keybindings() {
        let toml = r#"
[keybindings]
q = "quit"
"/" = "filter"
t = "toggle_view"
"#;
        let cfg: Config = toml::from_str(toml).unwrap();
        assert_eq!(cfg.keybindings.len(), 3);
        match &cfg.keybindings["q"] {
            KeyBindingConfig::Action(name) => assert_eq!(name, "quit"),
            _ => panic!("expected Action"),
        }
    }

    #[test]
    fn parse_keybindings_shell() {
        let toml = r#"
[keybindings.l]
shell = "lazygit"
blocking = false
"#;
        let cfg: Config = toml::from_str(toml).unwrap();
        match &cfg.keybindings["l"] {
            KeyBindingConfig::Shell { shell, blocking } => {
                assert_eq!(shell, "lazygit");
                assert!(!blocking);
            }
            _ => panic!("expected Shell"),
        }
    }

    #[test]
    fn parse_invalid_toml() {
        let result: Result<Config, _> = toml::from_str("[settings\nmax_depth = 1");
        assert!(result.is_err());
    }
}
