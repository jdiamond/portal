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
    pub dirs: DirsConfig,
    #[serde(default)]
    pub keybindings: HashMap<String, KeyBindingConfig>,
    #[serde(default)]
    pub commands: HashMap<String, CommandConfig>,
}

#[derive(Debug, Deserialize)]
pub struct DirsConfig {
    #[serde(default)]
    pub includes: Vec<String>,
    #[serde(default = "default_strip_prefix")]
    pub strip_prefix: bool,
}

fn default_strip_prefix() -> bool {
    true
}

impl Default for DirsConfig {
    fn default() -> Self {
        Self {
            includes: Vec::new(),
            strip_prefix: true,
        }
    }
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

#[derive(Debug, Default, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub default_view: DefaultView,
    #[serde(default)]
    pub default_sort: DefaultSort,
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
            // User settings and dirs fully replace defaults.
            config.settings = user.settings;
            config.dirs = user.dirs;
        }

        Ok(config)
    }

    pub(crate) fn from_str(s: &str) -> Result<Self> {
        Ok(toml::from_str(s)?)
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
        assert!(cfg.dirs.includes.is_empty());
        assert!(cfg.keybindings.is_empty());
    }

    #[test]
    fn parse_dirs() {
        let toml = r#"
[dirs]
includes = ["~/code/*", "~/code/*/*"]
"#;
        let cfg: Config = toml::from_str(toml).unwrap();
        assert_eq!(cfg.dirs.includes.len(), 2);
        assert_eq!(cfg.dirs.includes[0], "~/code/*");
        assert_eq!(cfg.dirs.includes[1], "~/code/*/*");
        assert!(cfg.dirs.strip_prefix, "strip_prefix should default to true");
    }

    #[test]
    fn parse_dirs_strip_prefix_false() {
        let toml = r#"
[dirs]
includes = ["~/code/*"]
strip_prefix = false
"#;
        let cfg: Config = toml::from_str(toml).unwrap();
        assert!(!cfg.dirs.strip_prefix);
    }

    #[test]
    fn parse_dirs_strip_prefix_true() {
        let toml = r#"
[dirs]
includes = ["~/code/*"]
strip_prefix = true
"#;
        let cfg: Config = toml::from_str(toml).unwrap();
        assert!(cfg.dirs.strip_prefix);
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
