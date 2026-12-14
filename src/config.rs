/// Config loading from `~/.config/portal/config.toml`.
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::Deserialize;

use ratatui::layout::Constraint;

use crate::keymap::{CommandConfig, KeyBindingConfig, Refresh, ShellMode, parse_action, parse_key};

#[derive(Debug, Deserialize, Default)]
pub struct Config {
    #[serde(default)]
    pub settings: Settings,
    /// Which view files to load, in order: `builtin:NAME`, or a path or glob
    /// relative to the config file. `None` means [`DEFAULT_VIEW_FILES`].
    #[serde(default)]
    pub view_files: Option<Vec<String>>,
    #[serde(default)]
    pub views: Vec<ViewConfig>,
    #[serde(default)]
    pub keybindings: HashMap<String, KeyBindingConfig>,
    #[serde(default)]
    pub theme: HashMap<String, String>,
    #[serde(default)]
    pub commands: HashMap<String, CommandConfig>,
}

/// How to sort items on startup.
#[derive(Debug, Default, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DefaultSort {
    #[default]
    Alphabetical,
    Frecency,
}

/// What loads when the config doesn't list `view_files`.
const DEFAULT_VIEW_FILES: [&str; 2] = ["builtin:repos", "views/*.toml"];

/// Views that ship with Portal, loaded only when `view_files` names them.
const BUILTIN_VIEWS: [(&str, &str); 2] = [
    ("repos", include_str!("../views/repos.toml")),
    ("npm-global", include_str!("../views/npm-global.toml")),
];

/// One named presentation backed by a single source.
#[derive(Debug, Deserialize, Clone)]
pub struct ViewConfig {
    pub name: String,
    #[serde(default)]
    pub source: ViewSourceConfig,
    #[serde(default = "default_table")]
    pub table: TableConfig,
    #[serde(default)]
    pub search_fields: Vec<String>,
    #[serde(default)]
    pub actions: HashMap<String, CommandConfig>,
    /// Keys that apply only while this view is on screen.
    #[serde(default)]
    pub keybindings: HashMap<String, KeyBindingConfig>,
    /// Optional per-item command run after a command source has listed its items.
    #[serde(default)]
    pub details: Option<ViewDetailsConfig>,
}

/// A file that contributes views and nothing else.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ViewFile {
    #[serde(default)]
    views: Vec<ViewConfig>,
}

/// Inline shell command that prints one JSON object of extra fields for an item.
#[derive(Debug, Deserialize, Clone, PartialEq, Eq)]
pub struct ViewDetailsConfig {
    pub command: String,
}

/// The inline shell command that lists a view's items, and how to read it.
#[derive(Debug, Deserialize, Clone, PartialEq, Eq)]
pub struct ViewSourceConfig {
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub format: SourceFormat,
    #[serde(default)]
    pub fields: Vec<String>,
    #[serde(default)]
    pub key_field: Option<String>,
    #[serde(default = "default_delimiter")]
    pub delimiter: String,
}

impl Default for ViewSourceConfig {
    fn default() -> Self {
        Self {
            command: String::new(),
            format: SourceFormat::Lines,
            fields: Vec::new(),
            key_field: None,
            delimiter: default_delimiter(),
        }
    }
}

#[derive(Debug, Deserialize, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SourceFormat {
    #[default]
    Lines,
    Tsv,
    Jsonl,
}

fn default_delimiter() -> String {
    "\t".into()
}

// ── Table / column config ────────────────────────────────────────────

/// Configurable table layout: header visibility + ordered column definitions.
#[derive(Debug, Deserialize, Clone)]
pub struct TableConfig {
    #[serde(default = "default_show_header")]
    pub show_header: bool,
    #[serde(default)]
    pub columns: Vec<ColumnDef>,
}

fn default_show_header() -> bool {
    true
}

impl Default for TableConfig {
    fn default() -> Self {
        default_table()
    }
}

/// A view without a table of its own shows just the item names.
fn default_table() -> TableConfig {
    TableConfig {
        show_header: false,
        columns: vec![ColumnDef {
            elements: vec![ElementDef::Shorthand("name".into())],
            header: None,
            width: WidthDef::Dynamic("fill".into()),
            align: ColumnAlign::Left,
            joiner: None,
        }],
    }
}

/// A single column definition in the repo table.
#[derive(Debug, Deserialize, Clone)]
pub struct ColumnDef {
    /// Elements to render in this column, joined with `joiner`.
    #[serde(default)]
    pub elements: Vec<ElementDef>,
    /// Column header text. Required when `table.show_header` is true.
    pub header: Option<String>,
    /// Column width specifier.
    pub width: WidthDef,
    /// Text alignment within the column.
    #[serde(default)]
    pub align: ColumnAlign,
    /// String joining adjacent elements (default: a single space).
    pub joiner: Option<String>,
}

/// A row element: shorthand (plain selector name) or a full inline table.
#[derive(Debug, Deserialize, Clone)]
#[serde(untagged)]
pub enum ElementDef {
    /// Plain selector name, e.g. `"branch"`.
    Shorthand(String),
    /// Full element config.
    Full(Box<ElementConfig>),
}

/// Full element configuration. All fields optional except `selector`.
#[derive(Debug, Deserialize, Clone)]
pub struct ElementConfig {
    /// Selector name, resolved against the element registry.
    pub selector: String,
    /// Theme key for the whole span (default: the selector name).
    pub style: Option<String>,
    /// Text prepended to the value.
    pub prefix: Option<String>,
    /// Text appended to the value.
    pub suffix: Option<String>,
    /// Literal replacement for the natural value (`""` suppresses it).
    pub value: Option<String>,
    /// Rendered when the selector is known-absent (default: nothing).
    pub empty_value: Option<String>,
    /// Rendered while the worker hasn't reported (default: nothing).
    pub loading_value: Option<String>,
}

impl ElementDef {
    pub fn selector(&self) -> &str {
        match self {
            ElementDef::Shorthand(s) => s,
            ElementDef::Full(c) => &c.selector,
        }
    }

    fn full(&self) -> Option<&ElementConfig> {
        match self {
            ElementDef::Shorthand(_) => None,
            ElementDef::Full(c) => Some(c),
        }
    }

    /// Theme key for this element: explicit `style`, else the selector name.
    pub fn style_key(&self) -> &str {
        self.full()
            .and_then(|c| c.style.as_deref())
            .unwrap_or_else(|| self.selector())
    }

    pub fn prefix(&self) -> Option<&str> {
        self.full().and_then(|c| c.prefix.as_deref())
    }

    pub fn suffix(&self) -> Option<&str> {
        self.full().and_then(|c| c.suffix.as_deref())
    }

    pub fn value(&self) -> Option<&str> {
        self.full().and_then(|c| c.value.as_deref())
    }

    pub fn empty_value(&self) -> Option<&str> {
        self.full().and_then(|c| c.empty_value.as_deref())
    }

    pub fn loading_value(&self) -> Option<&str> {
        self.full().and_then(|c| c.loading_value.as_deref())
    }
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
    /// The view Portal starts on. Loading guarantees there is one.
    pub fn active_view(&self) -> ViewConfig {
        self.views
            .first()
            .cloned()
            .expect("a loaded config has a view")
    }

    pub fn view_configs(&self) -> Vec<ViewConfig> {
        self.views.clone()
    }

    pub fn load(path_override: Option<PathBuf>) -> Result<Self> {
        Self::load_with_view_files(path_override, &[], None)
    }

    /// The defaults, then the config file, then the views it lists, then the
    /// views it defines inline.
    fn load_layers(path_override: Option<PathBuf>) -> Result<Self> {
        let mut config = Config::from_str(include_str!("defaults.toml"))?;

        let explicit = path_override.is_some();
        let path = match path_override {
            Some(path) => path,
            None => config_path()?,
        };
        let user: Config = if path.exists() {
            let contents = std::fs::read_to_string(&path)
                .with_context(|| format!("reading config {}", path.display()))?;
            toml::from_str(&contents)
                .with_context(|| format!("parsing config {}", path.display()))?
        } else if explicit {
            anyhow::bail!("config {} does not exist", path.display());
        } else {
            Config::default()
        };
        user.validate()?;
        // User keybindings, commands, and theme override defaults.
        config.keybindings.extend(user.keybindings);
        config.commands.extend(user.commands);
        config.theme.extend(user.theme);
        config.settings = user.settings;

        let directory = path.parent().unwrap_or(std::path::Path::new(""));
        let listed = user
            .view_files
            .unwrap_or_else(|| DEFAULT_VIEW_FILES.map(String::from).to_vec());
        for entry in &listed {
            for views in load_listed_views(entry, directory)? {
                merge_views(&mut config.views, views);
            }
        }
        merge_views(&mut config.views, user.views);
        Ok(config)
    }

    /// Load the regular config, then overlay additional files containing views.
    pub fn load_with_view_files(
        path_override: Option<PathBuf>,
        view_files: &[PathBuf],
        initial_view: Option<&str>,
    ) -> Result<Self> {
        let mut config = Self::load_layers(path_override)?;
        let mut first_view_from_files = None;

        for path in view_files {
            let views = read_view_file(path)?;
            first_view_from_files.get_or_insert_with(|| views[0].name.clone());
            merge_views(&mut config.views, views);
        }

        config.validate()?;
        config.check_view_keys()?;
        if config.views.is_empty() {
            anyhow::bail!("no views are loaded; add one to `view_files` in your config");
        }
        if let Some(name) = initial_view.or(first_view_from_files.as_deref()) {
            let Some(index) = config.views.iter().position(|view| view.name == name) else {
                anyhow::bail!("no view named `{name}` is configured");
            };
            config.views.rotate_left(index);
        }
        Ok(config)
    }

    pub(crate) fn from_str(s: &str) -> Result<Self> {
        let config: Config = toml::from_str(s)?;
        config.validate()?;
        config.check_view_keys()?;
        Ok(config)
    }

    /// Every view key must be a real key that leads to an action. Checked once
    /// all layers are merged, since it may name a global command.
    fn check_view_keys(&self) -> Result<()> {
        for view in &self.views {
            let mut commands = self.commands.clone();
            commands.extend(view.actions.clone());
            for (key, binding) in &view.keybindings {
                let path = format!("views.{}.keybindings.{key}", view.name);
                if parse_key(key).is_none() {
                    anyhow::bail!("{path}: `{key}` is not a key");
                }
                if parse_action(binding, &commands).is_none() {
                    anyhow::bail!("{path}: there is no action with that name");
                }
                if let KeyBindingConfig::Shell {
                    mode, refresh, all, ..
                } = binding
                {
                    validate_action(mode, *refresh, *all, &path)?;
                }
            }
        }
        Ok(())
    }

    /// Hard config errors: fail at startup rather than render lies.
    fn validate(&self) -> Result<()> {
        let mut names = HashSet::new();
        for view in &self.views {
            if view.name.trim().is_empty() {
                anyhow::bail!("every [[views]] entry needs a non-empty `name`");
            }
            if !names.insert(&view.name) {
                anyhow::bail!("view names must be unique: `{}`", view.name);
            }
            validate_source(&view.source, &view.name)?;
            if let Some(details) = &view.details
                && details.command.trim().is_empty()
            {
                anyhow::bail!("view `{}`: `details.command` cannot be empty", view.name);
            }
            let mut search_fields = HashSet::new();
            for field in &view.search_fields {
                if field.trim().is_empty() || !search_fields.insert(field) {
                    anyhow::bail!(
                        "view `{}`: search fields must be non-empty and unique",
                        view.name
                    );
                }
            }
            for (name, action) in &view.actions {
                if name.trim().is_empty() || action.run.trim().is_empty() {
                    anyhow::bail!(
                        "view `{}`: actions need non-empty names and `run` commands",
                        view.name
                    );
                }
                let path = format!("views.{}.actions.{name}", view.name);
                validate_action(&action.mode, action.refresh, action.all, &path)?;
                if action.refresh == Refresh::Details && view.details.is_none() {
                    anyhow::bail!("{path}: `refresh = \"details\"` requires `[views.details]`");
                }
            }
            validate_table(&view.table, &format!("views.{}.table", view.name))?;
        }
        for (name, command) in &self.commands {
            if command.run.trim().is_empty() {
                anyhow::bail!("command `{name}` needs a non-empty `run`");
            }
            let path = format!("commands.{name}");
            validate_action(&command.mode, command.refresh, command.all, &path)?;
        }
        for (key, binding) in &self.keybindings {
            if let KeyBindingConfig::Shell {
                mode, refresh, all, ..
            } = binding
            {
                validate_action(mode, *refresh, *all, &format!("keybindings.{key}"))?;
            }
        }
        Ok(())
    }
}

fn merge_views(views: &mut Vec<ViewConfig>, incoming: Vec<ViewConfig>) {
    for incoming_view in incoming {
        if let Some(view) = views
            .iter_mut()
            .find(|view| view.name == incoming_view.name)
        {
            *view = incoming_view;
        } else {
            views.push(incoming_view);
        }
    }
}

/// The views behind one `view_files` entry, a list per file.
fn load_listed_views(entry: &str, directory: &std::path::Path) -> Result<Vec<Vec<ViewConfig>>> {
    if let Some(name) = entry.strip_prefix("builtin:") {
        let Some((_, contents)) = BUILTIN_VIEWS.iter().find(|(builtin, _)| *builtin == name) else {
            let names = BUILTIN_VIEWS.map(|(builtin, _)| builtin).join(", ");
            anyhow::bail!("there is no built-in view `{name}`; the built-ins are {names}");
        };
        return Ok(vec![parse_view_file(contents, entry)?]);
    }

    let path = match entry.strip_prefix("~/") {
        Some(rest) => dirs::home_dir()
            .ok_or_else(|| anyhow::anyhow!("no home dir found"))?
            .join(rest),
        None => directory.join(entry),
    };
    let paths = if entry.contains('*') {
        expand_glob(&path)?
    } else {
        vec![path]
    };
    paths.iter().map(|path| read_view_file(path)).collect()
}

fn read_view_file(path: &std::path::Path) -> Result<Vec<ViewConfig>> {
    let contents = std::fs::read_to_string(path)
        .with_context(|| format!("reading view config {}", path.display()))?;
    parse_view_file(&contents, &path.display().to_string())
}

fn parse_view_file(contents: &str, name: &str) -> Result<Vec<ViewConfig>> {
    let file: ViewFile = toml::from_str(contents).with_context(|| {
        format!(
            "parsing view config {name} (it holds only [[views]]; bind keys in [views.keybindings])"
        )
    })?;
    if file.views.is_empty() {
        anyhow::bail!("view config {name} must define at least one [[views]] entry");
    }
    let config = Config {
        views: file.views,
        ..Config::default()
    };
    config
        .validate()
        .with_context(|| format!("validating view config {name}"))?;
    Ok(config.views)
}

/// Files matching a pattern in which each `*` stands for part of one name,
/// sorted. A `*` skips hidden names unless its pattern starts with `.`.
fn expand_glob(pattern: &std::path::Path) -> Result<Vec<PathBuf>> {
    let mut paths = vec![PathBuf::new()];
    for component in pattern.components() {
        let part = component.as_os_str().to_string_lossy();
        if !part.contains('*') {
            for path in &mut paths {
                path.push(component);
            }
            continue;
        }
        let mut matched = Vec::new();
        for directory in &paths {
            let directory = if directory.as_os_str().is_empty() {
                std::path::Path::new(".")
            } else {
                directory
            };
            let entries = match std::fs::read_dir(directory) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) if error.kind() == std::io::ErrorKind::NotADirectory => continue,
                Err(error) => {
                    return Err(error).with_context(|| format!("reading {}", directory.display()));
                }
            };
            for entry in entries {
                let entry = entry.with_context(|| format!("reading {}", directory.display()))?;
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if (part.starts_with('.') || !name.starts_with('.')) && wildcard_match(&part, &name)
                {
                    matched.push(entry.path());
                }
            }
        }
        paths = matched;
    }
    paths.retain(|path| path.is_file());
    paths.sort();
    Ok(paths)
}

/// Whether `name` fits a pattern containing at least one `*`.
fn wildcard_match(pattern: &str, name: &str) -> bool {
    let mut pieces: Vec<&str> = pattern.split('*').collect();
    let suffix = pieces.pop().unwrap_or_default();
    let prefix = pieces.remove(0);
    let Some(mut rest) = name
        .strip_prefix(prefix)
        .and_then(|rest| rest.strip_suffix(suffix))
    else {
        return false;
    };
    pieces.iter().all(|piece| match rest.find(piece) {
        Some(at) => {
            rest = &rest[at + piece.len()..];
            true
        }
        None => false,
    })
}

fn validate_action(mode: &ShellMode, refresh: Refresh, all: bool, name: &str) -> Result<()> {
    if refresh == Refresh::View && *mode != ShellMode::Foreground {
        anyhow::bail!("{name}: `refresh = true` requires foreground mode");
    }
    if refresh == Refresh::Details && *mode == ShellMode::Handoff {
        anyhow::bail!("{name}: a handoff quits Portal, so it cannot refresh");
    }
    if all && *mode != ShellMode::Background {
        anyhow::bail!("{name}: `all = true` requires background mode");
    }
    Ok(())
}

fn validate_source(source: &ViewSourceConfig, view_name: &str) -> Result<()> {
    if source.command.trim().is_empty() {
        anyhow::bail!("view `{view_name}` needs a non-empty `source.command`");
    }
    match source.format {
        SourceFormat::Lines => {
            if !source.fields.is_empty() || source.key_field.is_some() {
                anyhow::bail!(
                    "view `{view_name}`: `fields` and `key_field` are only used by structured sources"
                );
            }
        }
        SourceFormat::Tsv => {
            if source.delimiter.is_empty() {
                anyhow::bail!("view `{view_name}`: TSV delimiter cannot be empty");
            }
            validate_fields(&source.fields, view_name)?;
            let Some(key_field) = source.key_field.as_deref() else {
                anyhow::bail!("view `{view_name}`: TSV sources need a `key_field`");
            };
            if !source.fields.iter().any(|field| field == key_field) {
                anyhow::bail!("view `{view_name}`: `key_field` must be listed in `fields`");
            }
        }
        SourceFormat::Jsonl => {
            if !source.fields.is_empty() {
                anyhow::bail!("view `{view_name}`: `fields` is only used by TSV sources");
            }
            if source
                .key_field
                .as_deref()
                .is_none_or(|field| field.trim().is_empty())
            {
                anyhow::bail!("view `{view_name}`: JSONL sources need a `key_field`");
            }
        }
    }
    Ok(())
}

fn validate_fields(fields: &[String], view_name: &str) -> Result<()> {
    if fields.is_empty() {
        anyhow::bail!("view `{view_name}`: TSV sources need a non-empty `fields` list");
    }
    let mut names = HashSet::new();
    for field in fields {
        if field.trim().is_empty() || !names.insert(field) {
            anyhow::bail!("view `{view_name}`: TSV field names must be non-empty and unique");
        }
    }
    Ok(())
}

fn validate_table(table: &TableConfig, name: &str) -> Result<()> {
    if table.show_header {
        for column in &table.columns {
            if column.header.as_deref().unwrap_or("").is_empty() {
                anyhow::bail!("{name}.show_header is true: every column entry needs a `header`");
            }
        }
    }
    Ok(())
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
        assert!(cfg.keybindings.is_empty());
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
            KeyBindingConfig::Shell { shell, mode, .. } => {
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

    #[test]
    fn parse_element_shorthand_and_full() {
        let toml = r#"
[[views]]
name = "repos"

[[views.table.columns]]
header = "Repo"
joiner = ""
elements = [
  "name",
  { selector = "branch", loading_value = "..." },
  { selector = "ahead", prefix = "↑", suffix = " commits", style = "ahead", value = "x", empty_value = "none" },
]
width = "fill"
"#;
        let cfg: Config = toml::from_str(toml).unwrap();
        let col = &cfg.views[0].table.columns[0];
        assert_eq!(col.joiner.as_deref(), Some(""));
        assert_eq!(col.elements.len(), 3);

        let short = &col.elements[0];
        assert_eq!(short.selector(), "name");
        assert_eq!(short.style_key(), "name");
        assert_eq!(short.loading_value(), None);

        let branch = &col.elements[1];
        assert_eq!(branch.selector(), "branch");
        assert_eq!(branch.loading_value(), Some("..."));

        let ahead = &col.elements[2];
        assert_eq!(ahead.selector(), "ahead");
        assert_eq!(ahead.prefix(), Some("↑"));
        assert_eq!(ahead.suffix(), Some(" commits"));
        assert_eq!(ahead.style_key(), "ahead");
        assert_eq!(ahead.value(), Some("x"));
        assert_eq!(ahead.empty_value(), Some("none"));
    }

    #[test]
    fn validate_requires_header_when_show_header_on() {
        let toml = r#"
[[views]]
name = "repos"

[views.source]
command = "true"

[[views.table.columns]]
elements = ["name"]
width = "fill"
"#;
        let result = Config::from_str(toml);
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("header"));
    }

    #[test]
    fn validate_allows_missing_header_when_show_header_off() {
        let toml = r#"
[[views]]
name = "repos"

[views.source]
command = "true"

[views.table]
show_header = false

[[views.table.columns]]
elements = ["name"]
width = "fill"
"#;
        assert!(Config::from_str(toml).is_ok());
    }

    /// Write `contents` as `config.toml` in a new directory.
    fn config_dir(contents: &str) -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config.toml");
        std::fs::write(&path, contents).unwrap();
        (temp, path)
    }

    fn view_toml(name: &str) -> String {
        format!("[[views]]\nname = \"{name}\"\n[views.source]\ncommand = \"true\"\n")
    }

    fn names(config: &Config) -> Vec<&str> {
        config.views.iter().map(|view| view.name.as_str()).collect()
    }

    fn builtin_view(name: &str) -> ViewConfig {
        load_listed_views(&format!("builtin:{name}"), std::path::Path::new(""))
            .unwrap()
            .remove(0)
            .remove(0)
    }

    #[test]
    fn a_config_without_view_files_loads_the_repo_view_and_views_directory() {
        let (temp, path) = config_dir("[settings]\ndefault_sort = \"frecency\"\n");
        std::fs::create_dir(temp.path().join("views")).unwrap();
        std::fs::write(temp.path().join("views/mine.toml"), view_toml("mine")).unwrap();

        let config = Config::load(Some(path)).unwrap();

        assert_eq!(names(&config), ["repos", "mine"]);
        assert_eq!(config.settings.default_sort, DefaultSort::Frecency);
    }

    #[test]
    fn view_files_replaces_the_default_list_and_sets_the_order() {
        let (temp, path) =
            config_dir("view_files = [\"extra/b-*.toml\", \"builtin:npm-global\", \"one.toml\"]\n");
        std::fs::create_dir_all(temp.path().join("extra")).unwrap();
        std::fs::create_dir(temp.path().join("views")).unwrap();
        for (file, name) in [
            ("extra/b-2.toml", "second"),
            ("extra/b-1.toml", "first"),
            ("extra/a.toml", "unmatched"),
            ("extra/b-3.txt", "not-toml"),
            ("views/mine.toml", "unlisted"),
            ("one.toml", "one"),
        ] {
            std::fs::write(temp.path().join(file), view_toml(name)).unwrap();
        }

        let config = Config::load(Some(path)).unwrap();

        assert_eq!(names(&config), ["first", "second", "npm-global", "one"]);
    }

    #[test]
    fn view_files_entries_that_cannot_load_are_errors() {
        let error = |view_files: &str| {
            let (_temp, path) = config_dir(&format!("view_files = {view_files}\n"));
            format!("{:#}", Config::load(Some(path)).unwrap_err())
        };

        assert!(error("[\"builtin:nope\"]").contains("repos, npm-global"));
        assert!(error("[\"missing.toml\"]").contains("missing.toml"));
        assert!(error("[]").contains("no views"));
        assert!(error("[\"views/*.toml\"]").contains("no views"));
    }

    #[test]
    fn a_named_config_file_must_exist() {
        let temp = tempfile::tempdir().unwrap();

        let error = Config::load(Some(temp.path().join("nope.toml"))).unwrap_err();

        assert!(error.to_string().contains("does not exist"));
    }

    #[test]
    fn a_view_without_a_table_shows_names() {
        let config = Config::from_str(&view_toml("plain")).unwrap();

        let table = &config.views[0].table;
        assert!(!table.show_header);
        assert_eq!(table.columns[0].elements[0].selector(), "name");
    }

    #[test]
    fn wildcards_match_within_a_name() {
        assert!(wildcard_match("*.toml", "a.toml"));
        assert!(wildcard_match("a-*-z*", "a-mid-zed"));
        assert!(!wildcard_match("*.toml", "a.toml.bak"));
        assert!(!wildcard_match("a*a", "a"));
    }

    #[test]
    fn loading_a_new_view_keeps_the_embedded_repo_view() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config.toml");
        std::fs::write(
            &path,
            r#"
[[views]]
name = "home-repos"
[views.source]
command = "printf /tmp/repo"
"#,
        )
        .unwrap();

        let config = Config::load(Some(path)).unwrap();
        let views = config.view_configs();
        assert_eq!(views.len(), 2);
        assert_eq!(views[0].name, "repos");
        assert_eq!(views[1].name, "home-repos");
        assert_eq!(views[1].source.command, "printf /tmp/repo");
    }

    #[test]
    fn view_file_adds_view_without_replacing_personal_settings() {
        let temp = tempfile::tempdir().unwrap();
        let base_config = temp.path().join("config.toml");
        let view_file = temp.path().join("npm-global.toml");
        std::fs::write(
            &base_config,
            r#"
[dirs]
includes = ["~/code/*"]
"#,
        )
        .unwrap();
        std::fs::write(&view_file, include_str!("../views/npm-global.toml")).unwrap();

        let config = Config::load_with_view_files(Some(base_config), &[view_file], None).unwrap();

        assert_eq!(config.views[0].name, "npm-global");
        assert_eq!(config.views[1].name, "repos");
        assert!(config.views[0].keybindings.contains_key("u"));
    }

    #[test]
    fn config_load_discovers_sorted_views_directory_files() {
        let temp = tempfile::tempdir().unwrap();
        let config_path = temp.path().join("config.toml");
        let views_dir = temp.path().join("views");
        std::fs::create_dir(&views_dir).unwrap();
        std::fs::write(
            &config_path,
            r#"
[dirs]
includes = ["~/repos/*"]
"#,
        )
        .unwrap();
        std::fs::write(
            views_dir.join("20-second.toml"),
            r#"
[[views]]
name = "second"
[views.source]
command = "printf second"
"#,
        )
        .unwrap();
        std::fs::write(
            views_dir.join("10-first.toml"),
            r#"
[[views]]
name = "first"
[views.source]
command = "printf first"
"#,
        )
        .unwrap();
        std::fs::write(
            views_dir.join("00-repos.toml"),
            r#"
[[views]]
name = "repos"
[views.source]
command = "printf overridden"
"#,
        )
        .unwrap();
        std::fs::write(views_dir.join("notes.txt"), "not a view").unwrap();

        let config = Config::load(Some(config_path)).unwrap();

        assert_eq!(
            config
                .views
                .iter()
                .map(|view| view.name.as_str())
                .collect::<Vec<_>>(),
            ["repos", "first", "second"]
        );
        assert_eq!(config.views[0].source.command, "printf overridden");
    }

    #[test]
    fn multiple_views_are_preserved_in_config_order() {
        let toml = r#"
[[views]]
name = "repos"
[views.source]
command = "true"

[[views]]
name = "other"
[views.source]
command = "true"
"#;
        let config = Config::from_str(toml).unwrap();
        let views = config.view_configs();
        assert_eq!(views.len(), 2);
        assert_eq!(views[0].name, "repos");
        assert_eq!(views[1].name, "other");
    }

    #[test]
    fn views_need_a_source_command() {
        let error = Config::from_str("[[views]]\nname = \"empty\"\n").unwrap_err();
        assert!(error.to_string().contains("source.command"));
    }

    #[test]
    fn delimited_sources_require_a_schema_and_key() {
        let missing_fields = r#"
[[views]]
name = "packages"
[views.source]
command = "printf item"
format = "tsv"
key_field = "id"
"#;
        assert!(
            Config::from_str(missing_fields)
                .unwrap_err()
                .to_string()
                .contains("fields")
        );

        let missing_key = r#"
[[views]]
name = "packages"
[views.source]
command = "printf item"
format = "tsv"
fields = ["id", "name"]
"#;
        assert!(
            Config::from_str(missing_key)
                .unwrap_err()
                .to_string()
                .contains("key_field")
        );
    }

    #[test]
    fn jsonl_sources_require_a_key_field() {
        let toml = r#"
[[views]]
name = "packages"
[views.source]
command = "printf item"
format = "jsonl"
"#;
        assert!(
            Config::from_str(toml)
                .unwrap_err()
                .to_string()
                .contains("key_field")
        );
    }

    #[test]
    fn defaults_toml_passes_validation() {
        assert!(Config::from_str(include_str!("defaults.toml")).is_ok());
    }

    #[test]
    fn npm_global_outdated_example_passes_validation() {
        let view = builtin_view("npm-global");
        assert_eq!(view.name, "npm-global");
        assert_eq!(view.source.format, SourceFormat::Jsonl);
        assert_eq!(view.source.key_field.as_deref(), Some("id"));
        assert_eq!(view.actions["upgrade"].refresh, Refresh::View);
    }

    #[test]
    fn embedded_repo_view_defines_its_details_and_actions() {
        let view = builtin_view("repos");
        assert_eq!(view.name, "repos");
        assert_eq!(view.source.format, SourceFormat::Jsonl);
        assert_eq!(view.table.columns.len(), 5);
        assert!(view.details.is_some());
        for name in ["fetch", "fetch_all", "pull", "pull_all", "lazygit"] {
            assert_eq!(view.actions[name].refresh, Refresh::Details, "{name}");
        }
    }

    #[test]
    fn view_keys_must_lead_to_an_action() {
        let error = |keys: &str| {
            let toml = format!(
                "[[views]]\nname = \"v\"\n[views.source]\ncommand = \"true\"\n[views.keybindings]\n{keys}\n"
            );
            format!("{:#}", Config::from_str(&toml).unwrap_err())
        };
        assert!(error(r#""x" = "nothing""#).contains("no action"));
        assert!(error(r#""<Nope>" = "quit""#).contains("not a key"));
    }

    #[test]
    fn view_files_cannot_change_global_settings() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("view.toml");
        std::fs::write(
            &file,
            "[[views]]\nname = \"v\"\n[views.source]\ncommand = \"true\"\n[keybindings]\n\"q\" = \"help\"\n",
        )
        .unwrap();

        let error = read_view_file(&file).unwrap_err();

        assert!(format!("{error:#}").contains("keybindings"), "{error:#}");
    }

    #[test]
    fn action_options_are_checked_against_the_view() {
        let config = |action: &str| {
            Config::from_str(&format!(
                r#"
[[views]]
name = "listed"

[views.source]
command = "true"

[views.table]
show_header = false

[views.actions]
act = {action}
"#
            ))
        };
        let error = |action| format!("{:#}", config(action).unwrap_err());

        assert!(config(r#"{ run = "x", mode = "background", all = true }"#).is_ok());
        assert!(error(r#"{ run = "x", all = true }"#).contains("requires background"));
        assert!(
            error(r#"{ run = "x", refresh = "details" }"#).contains("requires `[views.details]`")
        );
        assert!(error(r#"{ run = "x", refresh = "rows" }"#).contains("refresh"));
    }
}
