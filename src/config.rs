/// Config loading from `~/.config/portal/config.toml`.
use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::Result;
use serde::Deserialize;

use crate::keymap::{CommandConfig, KeyBindingConfig};

#[derive(Debug, Deserialize, Default)]
pub struct Config {
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub roots: Vec<Root>,
    #[serde(default)]
    pub keybindings: HashMap<String, KeyBindingConfig>,
    #[serde(default)]
    pub commands: HashMap<String, CommandConfig>,
}

/// Which view to show on startup.
#[derive(Debug, Default, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DefaultView {
    #[default]
    List,
    Tree,
}

/// How to sort repos on startup.
#[derive(Debug, Default, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DefaultSort {
    #[default]
    Alphabetical,
    Frecency,
}

#[derive(Debug, Deserialize)]
pub struct Settings {
    #[serde(default = "default_max_depth")]
    pub max_depth: usize,
    #[serde(default = "default_excludes")]
    pub exclude: Vec<String>,
    #[serde(default)]
    pub default_view: DefaultView,
    #[serde(default)]
    pub default_sort: DefaultSort,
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
            default_view: DefaultView::default(),
            default_sort: DefaultSort::default(),
        }
    }
}

impl Config {
    pub fn load(path_override: Option<PathBuf>) -> Result<Self> {
        let mut config = Config::from_str(include_str!("defaults.toml"))?;

        let path = path_override.unwrap_or(config_path()?);
        if path.exists() {
            let contents = std::fs::read_to_string(&path)?;
            let user: Config = toml::from_str(&contents)?;
            // User keybindings and commands override defaults.
            for (k, v) in user.keybindings {
                config.keybindings.insert(k, v);
            }
            for (k, v) in user.commands {
                config.commands.insert(k, v);
            }
            // User settings and roots fully replace defaults.
            config.settings = user.settings;
            config.roots = user.roots;
        }

        Ok(config)
    }

    pub(crate) fn from_str(s: &str) -> Result<Self> {
        Ok(toml::from_str(s)?)
    }

    /// Resolve a path string (expand `~`, env vars) to an absolute path.
    pub fn resolve_path(raw: &str) -> Result<PathBuf> {
        let expanded = shellexpand::tilde(raw);
        let path = PathBuf::from(expanded.as_ref());
        Ok(path.canonicalize().unwrap_or(path))
    }
}

pub fn config_path() -> Result<PathBuf> {
    let home = dirs::home_dir().ok_or_else(|| anyhow::anyhow!("no home dir found"))?;
    let dir = home.join(".config").join("portal");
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
mode = "background"
"#;
        let cfg: Config = toml::from_str(toml).unwrap();
        match &cfg.keybindings["l"] {
            KeyBindingConfig::Shell { shell, mode } => {
                assert_eq!(shell, "lazygit");
                assert_eq!(*mode, crate::keymap::ShellMode::Background);
            }
            _ => panic!("expected Shell"),
        }
    }

    #[test]
    fn parse_default_view_tree() {
        let toml = "[settings]\ndefault_view = \"tree\"\n";
        let cfg: Config = toml::from_str(toml).unwrap();
        assert_eq!(cfg.settings.default_view, DefaultView::Tree);
        assert_eq!(cfg.settings.default_sort, DefaultSort::Alphabetical);
    }

    #[test]
    fn parse_default_view_list() {
        let toml = "[settings]\ndefault_view = \"list\"\n";
        let cfg: Config = toml::from_str(toml).unwrap();
        assert_eq!(cfg.settings.default_view, DefaultView::List);
    }

    #[test]
    fn parse_default_sort_frecency() {
        let toml = "[settings]\ndefault_sort = \"frecency\"\n";
        let cfg: Config = toml::from_str(toml).unwrap();
        assert_eq!(cfg.settings.default_view, DefaultView::List);
        assert_eq!(cfg.settings.default_sort, DefaultSort::Frecency);
    }

    #[test]
    fn parse_default_sort_alphabetical() {
        let toml = "[settings]\ndefault_sort = \"alphabetical\"\n";
        let cfg: Config = toml::from_str(toml).unwrap();
        assert_eq!(cfg.settings.default_sort, DefaultSort::Alphabetical);
    }

    #[test]
    fn parse_both_default_view_and_sort() {
        let toml = "[settings]\ndefault_view = \"tree\"\ndefault_sort = \"frecency\"\n";
        let cfg: Config = toml::from_str(toml).unwrap();
        assert_eq!(cfg.settings.default_view, DefaultView::Tree);
        assert_eq!(cfg.settings.default_sort, DefaultSort::Frecency);
    }

    #[test]
    fn parse_invalid_toml() {
        let result: Result<Config, _> = toml::from_str("[settings\nmax_depth = 1");
        assert!(result.is_err());
    }
}
