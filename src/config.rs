/// Config loading from `~/.config/portal/config.toml`.
use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::Result;
use serde::Deserialize;

use ratatui::layout::Constraint;

use crate::keymap::{CommandConfig, KeyBindingConfig};

#[derive(Debug, Deserialize, Default)]
pub struct Config {
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub dirs: DirsConfig,
    #[serde(default)]
    pub table: TableConfig,
    #[serde(default)]
    pub keybindings: HashMap<String, KeyBindingConfig>,
    #[serde(default)]
    pub theme: HashMap<String, String>,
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

/// How to sort repos on startup.
#[derive(Debug, Default, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DefaultSort {
    #[default]
    Alphabetical,
    Frecency,
}

// ── Table / column config ────────────────────────────────────────────

/// Configurable table layout: header visibility + ordered column definitions.
#[derive(Debug, Deserialize, Clone)]
pub struct TableConfig {
    #[serde(default = "default_header")]
    pub header: bool,
    #[serde(default)]
    pub columns: Vec<ColumnDef>,
}

fn default_header() -> bool {
    true
}

impl Default for TableConfig {
    fn default() -> Self {
        #[derive(Deserialize)]
        struct Wrapper {
            table: TableConfig,
        }
        toml::from_str::<Wrapper>(include_str!("defaults.toml"))
            .map(|w| w.table)
            .unwrap_or_else(|_| TableConfig {
                header: true,
                columns: Vec::new(),
            })
    }
}

/// A single column definition in the repo table.
#[derive(Debug, Deserialize, Clone)]
pub struct ColumnDef {
    /// Element IDs to render in this column, joined with a space.
    #[serde(default)]
    pub elements: Vec<String>,
    /// Optional override title; auto-derived from element names if absent.
    pub title: Option<String>,
    /// Column width specifier.
    pub width: WidthDef,
    /// Text alignment within the column.
    #[serde(default)]
    pub align: ColumnAlign,
}

/// Column width definition, parsed from TOML string or integer.
#[derive(Debug, Deserialize, Clone)]
#[serde(untagged)]
pub enum WidthDef {
    /// Parsed from a string like "fill", "min:25", "max:30", "pct:52"
    Dynamic(String),
    /// Exact character width
    Exact(u16),
}

impl WidthDef {
    /// Whether this is an auto-sizing column (content-measured at render time).
    pub fn is_auto(&self) -> bool {
        matches!(self, WidthDef::Dynamic(s) if s == "auto")
    }

    /// Convert to a ratatui layout [`Constraint`].
    /// For `"auto"` columns this returns a zero-length placeholder —
    /// real widths are resolved by [`crate::ui::resolve_widths`].
    pub fn to_constraint(&self) -> Constraint {
        match self {
            WidthDef::Dynamic(s) => match s.as_str() {
                "fill" => Constraint::Fill(1),
                "auto" => Constraint::Length(0),
                s if s.starts_with("min:") => {
                    let n: u16 = s[4..].parse().unwrap_or(10);
                    Constraint::Min(n)
                }
                s if s.starts_with("max:") => {
                    let n: u16 = s[4..].parse().unwrap_or(20);
                    Constraint::Max(n)
                }
                s if s.starts_with("pct:") => {
                    let n: u16 = s[4..].parse().unwrap_or(10);
                    Constraint::Percentage(n)
                }
                _ => Constraint::Min(10),
            },
            WidthDef::Exact(n) => Constraint::Length(*n),
        }
    }
}

/// Text alignment for a column.
#[derive(Debug, Default, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ColumnAlign {
    #[default]
    Left,
    Center,
    Right,
}

impl ColumnAlign {
    pub fn to_alignment(self) -> ratatui::layout::Alignment {
        match self {
            ColumnAlign::Left => ratatui::layout::Alignment::Left,
            ColumnAlign::Center => ratatui::layout::Alignment::Center,
            ColumnAlign::Right => ratatui::layout::Alignment::Right,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct Settings {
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
            // User keybindings, commands, and theme override defaults.
            for (k, v) in user.keybindings {
                config.keybindings.insert(k, v);
            }
            for (k, v) in user.commands {
                config.commands.insert(k, v);
            }
            for (k, v) in user.theme {
                config.theme.insert(k, v);
            }
            // User settings, dirs, and table fully replace defaults.
            config.settings = user.settings;
            config.dirs = user.dirs;
            if !user.table.columns.is_empty() {
                config.table = user.table;
            }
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
"#;
        let cfg: Config = toml::from_str(toml).unwrap();
        assert_eq!(cfg.keybindings.len(), 2);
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
    fn parse_default_sort_frecency() {
        let toml = "[settings]\ndefault_sort = \"frecency\"\n";
        let cfg: Config = toml::from_str(toml).unwrap();
        assert_eq!(cfg.settings.default_sort, DefaultSort::Frecency);
    }

    #[test]
    fn parse_default_sort_alphabetical() {
        let toml = "[settings]\ndefault_sort = \"alphabetical\"\n";
        let cfg: Config = toml::from_str(toml).unwrap();
        assert_eq!(cfg.settings.default_sort, DefaultSort::Alphabetical);
    }

    #[test]
    fn parse_invalid_toml() {
        let result: Result<Config, _> = toml::from_str("[settings\nmax_depth = 1");
        assert!(result.is_err());
    }
}
