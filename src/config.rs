//! Config loading from `~/.config/portal/config.toml`.
//!
//! A view file is one view, named after the file, and Portal reads a view's file
//! when it's first gone to. The config's `[views.NAME]` table is laid over it: a
//! later definition of a view merges into the earlier one.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use anyhow::{Context, Result};
use indexmap::IndexMap;
use serde::Deserialize;

use ratatui::layout::Constraint;

use crate::expr::{Argument, Element, Scope, var_value};
use crate::keymap::{
    ActionConfig, ActionKind, KeyBindingConfig, Names, Refresh, check_keys, parse_action, parse_key,
};
use crate::ui::theme::{parse_color, parse_style};

#[derive(Debug, Default)]
pub struct Config {
    /// The view Portal starts on.
    pub view: Option<Arc<ViewConfig>>,
    pub keybindings: HashMap<String, KeyBindingConfig>,
    /// The theme to use; `default` when none is chosen.
    pub theme: Option<String>,
    /// Whether `--theme` set the theme to something the config doesn't say.
    pub theme_from_cli: bool,
    /// Where the config came from, so the theme can be written back to it.
    path: Option<PathBuf>,
    /// How tables are framed, unless a view's table says otherwise.
    pub border: Border,
    /// What opening a view leaves you doing.
    pub default_mode: DefaultMode,
    /// When a typed filter applies, unless a view says otherwise.
    pub filter_on: Option<FilterOn>,
    /// The milliseconds typing pauses before a filter applies, unless a view
    /// says otherwise.
    pub filter_debounce: Option<u64>,
    /// The milliseconds a notice shows. 0 shows none.
    pub notice_duration: Option<u64>,
    /// Whether views whose own `startup_single_match_action` is unset run
    /// `default_action` at startup. `None` and `Some(true)` mean yes; `false`
    /// means off by default.
    pub startup_single_match_action: Option<bool>,
    /// Ignore every view's `startup_single_match_action` at startup.
    pub disable_startup_single_match_action: bool,
    /// Every theme there is: the built-in ones, then those in theme files and
    /// the config, merged by name.
    pub themes: BTreeMap<String, ThemeDef>,
    library: Library,
    /// The directory a test's view files are in, kept for as long as they may
    /// be read.
    #[cfg(test)]
    view_dir: Option<Arc<tempfile::TempDir>>,
}

/// How a table is framed.
#[derive(Debug, Deserialize, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Border {
    /// A box around the table.
    #[default]
    Full,
    /// A box with rounded corners.
    Rounded,
    /// A line above the table, with the title on it.
    Top,
    /// No line; the title sits on its own row.
    None,
}

/// When what is typed at the filter prompt takes effect.
#[derive(Debug, Deserialize, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FilterOn {
    /// As it is typed.
    #[default]
    Change,
    /// On `Enter`.
    Enter,
}

/// What opening a view leaves you doing.
#[derive(Debug, Deserialize, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DefaultMode {
    /// Keys act on the list.
    #[default]
    Normal,
    /// Keys are typed at the filter prompt.
    Filter,
}

/// What a theme without a name is called.
pub const DEFAULT_THEME: &str = "default";

/// A view there is to open.
#[derive(Debug, Clone)]
pub struct ViewEntry {
    pub name: String,
    pub label: String,
    pub origin: ViewOrigin,
    pub hidden: bool,
}

/// Whether a view is one of yours or ships with Portal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ViewOrigin {
    #[default]
    Yours,
    Builtin,
}

impl ViewOrigin {
    /// What the picker calls this source.
    pub fn label(self) -> &'static str {
        match self {
            ViewOrigin::Yours => "yours",
            ViewOrigin::Builtin => "built-in",
        }
    }
}

/// A theme as written: a label for the picker, a style for each class under
/// `classes`, and maybe a palette of color names for those styles to use.
#[derive(Debug, Default, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ThemeDef {
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub palette: HashMap<String, String>,
    #[serde(default)]
    pub classes: HashMap<String, String>,
}

impl ThemeDef {
    /// The label to show in the picker; the theme's name when it has none or
    /// its label is blank.
    pub fn display_label<'a>(&'a self, name: &'a str) -> &'a str {
        label_or(self.label.as_deref(), name)
    }

    /// Lay another definition of the same theme over this one.
    fn merge(&mut self, other: ThemeDef) {
        let ThemeDef {
            label,
            palette,
            classes,
        } = other;
        if let Some(label) = label.filter(|label| !label.trim().is_empty()) {
            self.label = Some(label);
        }
        self.palette.extend(palette);
        self.classes.extend(classes);
    }
}

/// A theme file holds `[themes.NAME]` tables and nothing else.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeFile {
    themes: HashMap<String, ThemeDef>,
}

/// Theme files that ship with Portal.
const BUILTIN_THEME_FILES: [&str; 2] = [
    include_str!("../config/themes/default.toml"),
    include_str!("../config/themes/catppuccin.toml"),
];

/// Where theme files are, relative to the config file.
const THEME_FILES: &str = "themes/*.toml";

fn parse_theme_file(contents: &str, origin: &str) -> Result<HashMap<String, ThemeDef>> {
    let file: ThemeFile = parse_toml(contents).with_context(|| {
        format!("parsing theme file {origin}: define themes as `[themes.NAME]` tables")
    })?;
    Ok(file.themes)
}

/// Read a TOML file as a type, saying which setting a mistake is in.
fn parse_toml<T: serde::de::DeserializeOwned>(contents: &str) -> Result<T> {
    let deserializer = toml::de::Deserializer::parse(contents)?;
    serde_path_to_error::deserialize(deserializer).map_err(|error| {
        let path = error.path().to_string();
        let mut error = error.into_inner();
        error.set_input(Some(contents));
        match path.as_str() {
            "." => error.into(),
            _ => anyhow::Error::new(error).context(path),
        }
    })
}

/// The classes there are: the ones the built-in `default` theme styles.
static CLASSES: LazyLock<BTreeSet<String>> = LazyLock::new(|| {
    let mut themes = builtin_themes();
    let default = themes.remove(DEFAULT_THEME).expect("there is a default");
    default.classes.into_keys().collect()
});

/// A class written somewhere must be one of them. `path` says where.
fn check_class(class: &str, path: &str) -> Result<()> {
    if !CLASSES.contains(class) {
        anyhow::bail!(
            "{path}: there is no class `{class}`; the classes are {}",
            listed(CLASSES.iter())
        );
    }
    Ok(())
}

/// Every class, color, and style written in `themes`, which `origin` holds, must mean
/// something. A style may use the palette of the theme as `merged` from every
/// place that defines it.
fn check_styles(
    origin: &str,
    themes: &HashMap<String, ThemeDef>,
    merged: &BTreeMap<String, ThemeDef>,
) -> Result<()> {
    for (name, theme) in themes {
        for (entry, color) in &theme.palette {
            if parse_color(color, true).is_none() {
                anyhow::bail!(
                    "{origin}: themes.{name}.palette.{entry}: `{color}` is not a color; write a name such as `red`, `#rrggbb`, or 0 to 255"
                );
            }
        }
        for (class, style) in &theme.classes {
            check_class(class, &format!("{origin}: themes.{name}.classes.{class}"))?;
            parse_style(style, &merged[name].palette, true).map_err(|error| {
                anyhow::anyhow!("{origin}: themes.{name}.classes.{class}: {error}")
            })?;
        }
    }
    Ok(())
}

/// The themes that ship with Portal.
pub fn builtin_themes() -> BTreeMap<String, ThemeDef> {
    let mut themes = BTreeMap::new();
    for (index, contents) in BUILTIN_THEME_FILES.iter().enumerate() {
        let file = parse_theme_file(contents, &format!("builtin:{index}"))
            .expect("the built-in themes parse");
        merge_themes(&mut themes, file);
    }
    themes
}

fn merge_themes(
    themes: &mut BTreeMap<String, ThemeDef>,
    more: impl IntoIterator<Item = (String, ThemeDef)>,
) {
    for (name, theme) in more {
        themes.entry(name).or_default().merge(theme);
    }
}

/// Where view files are found, and what to lay over each.
#[derive(Debug, Default)]
struct Library {
    /// The folder of a view opened by its path, which is looked in first, so
    /// that related views work from there, and a name means one view.
    beside: Option<PathBuf>,
    /// Paths and globs, relative to `directory`.
    entries: Vec<String>,
    directory: PathBuf,
    /// The config file's `[views]`, and where they came from.
    tweaks: toml::Table,
    tweaks_origin: String,
    portal_env: Vec<(String, String)>,
}

/// `config.toml` as written.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ConfigFile {
    /// Where to find view files: paths or globs, relative to the config file.
    /// `None` means [`DEFAULT_VIEW_FILES`].
    #[serde(default)]
    view_files: Option<Vec<String>>,
    /// The view to start on. `None` means [`DEFAULT_VIEW`].
    #[serde(default)]
    default_view: Option<String>,
    /// Changes to views, by name.
    #[serde(default)]
    views: Option<toml::Value>,
    #[serde(default)]
    keybindings: IndexMap<String, KeyBindingConfig>,
    /// The theme to use, by name.
    #[serde(default)]
    theme: Option<String>,
    /// How tables are framed.
    #[serde(default)]
    border: Option<Border>,
    /// What opening a view leaves you doing.
    #[serde(default)]
    default_mode: Option<DefaultMode>,
    /// When a typed filter applies, for views that don't say.
    #[serde(default)]
    filter_on: Option<FilterOn>,
    /// How long typing pauses before a filter applies, for views that don't say.
    #[serde(default)]
    filter_debounce: Option<u64>,
    /// How long a notice shows.
    #[serde(default)]
    notice_duration: Option<u64>,
    /// The default for a view's `startup_single_match_action`: absent or true
    /// means run `default_action`, false means off by default.
    #[serde(default)]
    startup_single_match_action: Option<bool>,
    /// Ignore every view's `startup_single_match_action`.
    #[serde(default)]
    disable_startup_single_match_action: Option<bool>,
    /// Themes, and changes to the ones that ship with Portal.
    #[serde(default)]
    themes: HashMap<String, ThemeDef>,
}

/// Where view files are when the config doesn't say.
const DEFAULT_VIEW_FILES: [&str; 1] = ["views/*.toml"];
/// The view Portal starts on when the config doesn't say.
const DEFAULT_VIEW: &str = "dirs";

struct Builtin {
    name: &'static str,
    contents: &'static str,
}

/// Views that ship with Portal. A view file of the same name replaces one.
const BUILTIN_VIEWS: [Builtin; 9] = [
    Builtin {
        name: "dirs",
        contents: include_str!("../config/views/dirs.toml"),
    },
    Builtin {
        name: "file-system",
        contents: include_str!("../config/views/file-system.toml"),
    },
    Builtin {
        name: "git-repos",
        contents: include_str!("../config/views/git-repos.toml"),
    },
    Builtin {
        name: "git-worktrees",
        contents: include_str!("../config/views/git-worktrees.toml"),
    },
    Builtin {
        name: "git-branches",
        contents: include_str!("../config/views/git-branches.toml"),
    },
    Builtin {
        name: "git-commits",
        contents: include_str!("../config/views/git-commits.toml"),
    },
    Builtin {
        name: "npm-global",
        contents: include_str!("../config/views/npm-global.toml"),
    },
    Builtin {
        name: "brew",
        contents: include_str!("../config/views/brew.toml"),
    },
    Builtin {
        name: "ssh",
        contents: include_str!("../config/views/ssh.toml"),
    },
];

/// The view file behind a built-in view.
fn builtin_view(name: &str) -> Option<&'static str> {
    let view = BUILTIN_VIEWS.iter().find(|view| view.name == name)?;
    Some(view.contents)
}

/// A view's `startup_single_match_action`: an action name, or `false` to turn
/// the startup shortcut off for this view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewStartupAction {
    Action(String),
    Disabled,
}

impl<'de> Deserialize<'de> for ViewStartupAction {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct StartupActionVisitor;

        impl serde::de::Visitor<'_> for StartupActionVisitor {
            type Value = ViewStartupAction;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("an action name or false")
            }

            fn visit_bool<E>(self, value: bool) -> std::result::Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                if value {
                    Err(E::invalid_value(
                        serde::de::Unexpected::Bool(value),
                        &"an action name or false",
                    ))
                } else {
                    Ok(ViewStartupAction::Disabled)
                }
            }

            fn visit_str<E>(self, value: &str) -> std::result::Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(ViewStartupAction::Action(value.to_string()))
            }

            fn visit_string<E>(self, value: String) -> std::result::Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(ViewStartupAction::Action(value))
            }
        }

        deserializer.deserialize_any(StartupActionVisitor)
    }
}

/// One named presentation backed by a single list command.
#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct ViewConfig {
    /// The name of the view's file.
    pub name: String,
    /// The views it extends, the nearest first.
    #[serde(skip)]
    pub based_on: Vec<String>,
    /// What a person sees the view called, in lists and messages, and in the
    /// title bar without a `title`; its name when unset.
    #[serde(default)]
    pub label: Option<String>,
    /// What the title bar says, worked out from the vars in effect.
    #[serde(default, deserialize_with = "title")]
    pub title: Option<Argument>,
    /// What to say where the rows would be when there is nothing to list, in
    /// place of Portal's own words.
    #[serde(default)]
    pub empty: Option<String>,
    /// Whether the view is left out of the view picker and `--list-views`. It
    /// still opens by name.
    #[serde(default)]
    pub hidden: bool,
    /// Settings passed to the view's commands as environment variables.
    #[serde(default)]
    pub vars: toml::Table,
    pub list: ViewListConfig,
    #[serde(default = "default_table")]
    pub table: TableConfig,
    /// What a filter looks at; the name when unset.
    #[serde(default)]
    pub search_fields: Vec<String>,
    /// When a typed filter applies here.
    #[serde(default)]
    pub filter_on: Option<FilterOn>,
    /// The milliseconds typing pauses before a filter applies here.
    #[serde(default)]
    pub filter_debounce: Option<u64>,
    /// In the order written, which is the order the action picker lists them.
    #[serde(default)]
    pub actions: IndexMap<String, Arc<ActionConfig>>,
    /// The action that `<Enter>` runs, or the first of these that applies.
    #[serde(default)]
    pub default_action: Names,
    /// The action a single startup filter match runs; unset falls back to
    /// `default_action`, and `false` disables the startup shortcut here.
    #[serde(default)]
    pub startup_single_match_action: Option<ViewStartupAction>,
    /// Orderings to cycle through, in the order written. Without any, items
    /// keep the order listed.
    #[serde(default)]
    pub sorts: IndexMap<String, SortConfig>,
    /// The sort to start on; none if unset, so items keep the order listed.
    #[serde(default)]
    pub default_sort: Option<String>,
    /// Keys that apply only while this view is on screen.
    #[serde(default)]
    pub keybindings: HashMap<String, KeyBindingConfig>,
    /// Optional per-item command run after the list command has listed its items.
    #[serde(default)]
    pub details: Option<ViewDetailsConfig>,
    /// What Portal tells the view's commands about itself.
    #[serde(skip)]
    pub portal_env: Vec<(String, String)>,
    /// Whether its file is yours or built in.
    #[serde(skip)]
    pub origin: ViewOrigin,
}

fn title<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<Argument>, D::Error> {
    let source = String::deserialize(deserializer)?;
    let title = Argument::title(&source).map_err(serde::de::Error::custom)?;
    Ok(Some(title))
}

/// One ordering of a view's items.
#[derive(Debug, Deserialize, Clone, PartialEq, Eq)]
#[serde(try_from = "RawSort")]
pub struct SortConfig {
    /// What a person sees this sort called; its name when unset.
    pub label: Option<String>,
    pub by: SortBy,
}

/// What puts the rows of a sort in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SortBy {
    /// Portal, by an item field.
    Field { field: String, order: SortOrder },
    /// Portal, by a command that prints a score and an item ID per line.
    Score { command: String, order: SortOrder },
    /// The list command, given these values for some of the view's vars.
    Vars(BTreeMap<String, String>),
}

/// A sort as written, before it is known to be by one thing.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSort {
    label: Option<String>,
    field: Option<String>,
    score: Option<String>,
    vars: Option<BTreeMap<String, String>>,
    order: Option<SortOrder>,
}

impl TryFrom<RawSort> for SortConfig {
    type Error = String;

    fn try_from(raw: RawSort) -> Result<Self, Self::Error> {
        let RawSort {
            label,
            field,
            score,
            vars,
            order,
        } = raw;
        let by = match (field, score, vars) {
            (Some(field), None, None) if field.trim().is_empty() => {
                return Err("`field` cannot be empty".into());
            }
            (None, Some(command), None) if command.trim().is_empty() => {
                return Err("`score` cannot be empty".into());
            }
            (None, None, Some(vars)) if vars.is_empty() => {
                return Err("`vars` needs at least one var".into());
            }
            (None, None, Some(_)) if order.is_some() => {
                return Err("the list command decides the `order` of a sort with `vars`".into());
            }
            (Some(field), None, None) => SortBy::Field {
                field,
                order: order.unwrap_or_default(),
            },
            (None, Some(command), None) => SortBy::Score {
                command,
                order: order.unwrap_or_default(),
            },
            (None, None, Some(vars)) => SortBy::Vars(vars),
            (field, score, vars) => {
                let set = [
                    ("`field`", field.is_some()),
                    ("`score`", score.is_some()),
                    ("`vars`", vars.is_some()),
                ];
                let set: Vec<&str> = set
                    .into_iter()
                    .filter_map(|(source, set)| set.then_some(source))
                    .collect();
                let has = match set.is_empty() {
                    true => "none".to_string(),
                    false => set.join(" and "),
                };
                return Err(format!(
                    "needs exactly one of `field`, `score`, or `vars`, and has {has}"
                ));
            }
        };
        Ok(Self { label, by })
    }
}

impl SortConfig {
    /// The label to show for this sort; its name when it has none or its label
    /// is blank.
    pub fn display_label<'a>(&'a self, name: &'a str) -> &'a str {
        label_or(self.label.as_deref(), name)
    }

    /// Whether Portal puts the rows in order, and not the list command.
    pub fn is_local(&self) -> bool {
        !matches!(self.by, SortBy::Vars(_))
    }
}

/// A label as written, or the name that stands in for one that is missing or
/// blank.
fn label_or<'a>(label: Option<&'a str>, name: &'a str) -> &'a str {
    label
        .filter(|label| !label.trim().is_empty())
        .unwrap_or(name)
}

#[derive(Debug, Default, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SortOrder {
    #[default]
    Asc,
    Desc,
}

/// Inline shell command that prints one JSON object of extra fields for an item.
#[derive(Debug, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ViewDetailsConfig {
    pub command: String,
    #[serde(default)]
    pub load: DetailsLoad,
}

#[derive(Debug, Default, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DetailsLoad {
    /// Rows on screen.
    #[default]
    Visible,
    /// Rows on screen, of those whose details have been asked for.
    Manual,
    /// Every row.
    All,
}

/// The inline shell command that lists a view's items, and how to read it.
#[derive(Debug, Deserialize, Clone, PartialEq, Eq)]
#[serde(try_from = "RawList")]
pub struct ViewListConfig {
    pub command: String,
    pub format: ListFormat,
    /// The var the filter text is written to, for a list command that does the
    /// filtering itself.
    pub filter_var: Option<String>,
    /// Read only as far as the rows wanted, leaving the command waiting for the
    /// rest to be read.
    pub lazy: bool,
}

/// How a line the list command prints is read as an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListFormat {
    /// The line is the item's ID and name.
    Lines,
    /// The line holds a value for each of these fields.
    Tsv {
        fields: Vec<String>,
        /// Which of them holds the ID.
        key: usize,
        delimiter: String,
    },
    /// The line is a JSON object, with the ID in this field.
    Jsonl { key_field: String },
}

/// A list as written, before what goes with its format is checked.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawList {
    #[serde(default)]
    command: String,
    #[serde(default)]
    format: RawFormat,
    #[serde(default)]
    fields: Vec<String>,
    key_field: Option<String>,
    filter_var: Option<String>,
    #[serde(default)]
    lazy: bool,
    delimiter: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "snake_case")]
enum RawFormat {
    #[default]
    Lines,
    Tsv,
    Jsonl,
}

impl TryFrom<RawList> for ViewListConfig {
    type Error = String;

    fn try_from(raw: RawList) -> Result<Self, Self::Error> {
        let RawList {
            command,
            format,
            fields,
            key_field,
            filter_var,
            lazy,
            delimiter,
        } = raw;
        if command.trim().is_empty() {
            return Err("needs a non-empty `command`".into());
        }
        if delimiter.is_some() && !matches!(format, RawFormat::Tsv) {
            return Err("`delimiter` is only used by TSV lists".into());
        }
        let format = match format {
            RawFormat::Lines if !fields.is_empty() || key_field.is_some() => {
                return Err("`fields` and `key_field` are only used by structured lists".into());
            }
            RawFormat::Lines => ListFormat::Lines,
            RawFormat::Tsv => {
                let delimiter = delimiter.unwrap_or_else(|| "\t".into());
                if delimiter.is_empty() {
                    return Err("`delimiter` cannot be empty".into());
                }
                check_fields(&fields)?;
                let key_field = key_field.ok_or("TSV lists need a `key_field`")?;
                let key = fields
                    .iter()
                    .position(|field| *field == key_field)
                    .ok_or("`key_field` must be listed in `fields`")?;
                ListFormat::Tsv {
                    fields,
                    key,
                    delimiter,
                }
            }
            RawFormat::Jsonl if !fields.is_empty() => {
                return Err("`fields` is only used by TSV lists".into());
            }
            RawFormat::Jsonl => ListFormat::Jsonl {
                key_field: key_field
                    .filter(|field| !field.trim().is_empty())
                    .ok_or("JSONL lists need a `key_field`")?,
            },
        };
        Ok(Self {
            command,
            format,
            filter_var,
            lazy,
        })
    }
}

// ── Table / column config ────────────────────────────────────────────

/// Configurable table layout: header visibility + ordered column definitions.
#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct TableConfig {
    #[serde(default = "default_show_header")]
    pub show_header: bool,
    /// Blank cells between columns.
    #[serde(default = "default_column_spacing")]
    pub column_spacing: u16,
    /// How this table is framed; the config's `border` when unset.
    #[serde(default)]
    pub border: Option<Border>,
    #[serde(default)]
    pub columns: Vec<ColumnDef>,
}

fn default_show_header() -> bool {
    true
}

fn default_column_spacing() -> u16 {
    2
}

impl Default for TableConfig {
    fn default() -> Self {
        default_table()
    }
}

/// A view without a table of its own shows just the item names.
fn default_table() -> TableConfig {
    let mut table = TableConfig {
        show_header: false,
        column_spacing: default_column_spacing(),
        border: None,
        columns: vec![ColumnDef {
            selector: Some("name".into()),
            format: None,
            class: None,
            element_tables: None,
            elements: Vec::new(),
            header: None,
            width: Width::Fill,
            align: ColumnAlign::Left,
            joiner: None,
        }],
    };
    table
        .compile("the default table")
        .expect("the default table compiles");
    table
}

impl TableConfig {
    /// Compile every column's expressions. `path` says where the table is.
    pub(crate) fn compile(&mut self, path: &str) -> Result<()> {
        for (index, column) in self.columns.iter_mut().enumerate() {
            column.compile(&format!("{path}.columns[{index}]"))?;
        }
        Ok(())
    }
}

/// A single column definition in a view's table. It shows either one element,
/// written as the column's own `selector`, `format` and `class`, or several in
/// `elements`.
#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct ColumnDef {
    /// The one element's field: the field name, or an expression in curlies.
    selector: Option<String>,
    /// How the one element reads: text, or an expression in curlies.
    format: Option<String>,
    /// The one element's theme class: its name, or an expression in curlies.
    class: Option<String>,
    /// Several elements, each a table with its own `selector`.
    #[serde(rename = "elements")]
    element_tables: Option<Vec<ElementConfig>>,
    /// What the above compile to, once the config is loaded.
    #[serde(skip)]
    pub elements: Vec<Element>,
    /// Column header text. Required when `table.show_header` is true.
    pub header: Option<String>,
    /// Column width specifier.
    pub width: Width,
    /// Text alignment within the column.
    #[serde(default)]
    pub align: ColumnAlign,
    /// String joining adjacent elements of `elements` (default: a space).
    pub joiner: Option<String>,
}

/// One of a column's `elements`.
#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct ElementConfig {
    /// The raw value: a field name, or an expression in curlies.
    pub selector: String,
    /// What to show for the value: text, or an expression in curlies.
    /// By default the value itself.
    pub format: Option<String>,
    /// The theme class that styles it: a name, or an expression in curlies.
    pub class: Option<String>,
}

impl ColumnDef {
    fn compile(&mut self, path: &str) -> Result<()> {
        let direct = self.selector.is_some() || self.format.is_some() || self.class.is_some();
        self.elements = match (&self.element_tables, &self.selector) {
            (Some(_), _) if direct => anyhow::bail!(
                "{path}: give the column either its own `selector`, `format` and `class`, or `elements`, not both"
            ),
            (Some(tables), _) => {
                if tables.is_empty() {
                    anyhow::bail!("{path}.elements: needs at least one element");
                }
                tables
                    .iter()
                    .enumerate()
                    .map(|(index, table)| {
                        Element::compile(
                            &table.selector,
                            table.format.as_deref(),
                            table.class.as_deref(),
                            &format!("{path}.elements[{index}]"),
                        )
                    })
                    .collect::<Result<_>>()?
            }
            (None, Some(selector)) => {
                if self.joiner.is_some() {
                    anyhow::bail!("{path}.joiner: only joins `elements`");
                }
                vec![Element::compile(
                    selector,
                    self.format.as_deref(),
                    self.class.as_deref(),
                    path,
                )?]
            }
            (None, None) if direct => {
                anyhow::bail!("{path}: `format` and `class` need a `selector`")
            }
            (None, None) => anyhow::bail!("{path}: needs a `selector`, or `elements`"),
        };
        Ok(())
    }
}

/// A column's width, written as a number of characters or as a string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Width {
    /// `"fill"`: a share of what is left over.
    Fill,
    /// `"auto"`: as wide as the content.
    Auto,
    /// `"min:N"`
    Min(u16),
    /// `"max:N"`
    Max(u16),
    /// `"pct:N"`, of the table's width.
    Percent(u16),
    /// A number.
    Exact(u16),
}

impl Width {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "fill" => return Some(Width::Fill),
            "auto" => return Some(Width::Auto),
            _ => {}
        }
        let (kind, number) = text.split_once(':')?;
        let number = number.parse().ok()?;
        match kind {
            "min" => Some(Width::Min(number)),
            "max" => Some(Width::Max(number)),
            "pct" if number <= 100 => Some(Width::Percent(number)),
            _ => None,
        }
    }

    /// Convert to a ratatui layout [`Constraint`].
    /// For `"auto"` columns this returns a zero-length placeholder —
    /// real widths are resolved by [`crate::ui::resolve_widths`].
    pub fn to_constraint(self) -> Constraint {
        match self {
            Width::Fill => Constraint::Fill(1),
            Width::Auto => Constraint::Length(0),
            Width::Min(n) => Constraint::Min(n),
            Width::Max(n) => Constraint::Max(n),
            Width::Percent(n) => Constraint::Percentage(n),
            Width::Exact(n) => Constraint::Length(n),
        }
    }
}

impl<'de> Deserialize<'de> for Width {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let written = toml::Value::deserialize(deserializer)?;
        let width = match &written {
            toml::Value::Integer(n) => u16::try_from(*n).ok().map(Width::Exact),
            toml::Value::String(text) => Width::parse(text),
            _ => None,
        };
        width.ok_or_else(|| {
            serde::de::Error::custom(format!(
                "{written} is not a width; write a number of columns, \"fill\", \"auto\", \"min:N\", \"max:N\", or \"pct:N\" with N up to 100"
            ))
        })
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

impl Config {
    /// The view Portal starts on. Loading guarantees there is one.
    pub fn active_view(&self) -> Arc<ViewConfig> {
        self.view.clone().expect("a loaded config has a view")
    }

    #[cfg(test)]
    pub(crate) fn load(path_override: Option<PathBuf>) -> Result<Self> {
        Self::load_view(path_override, None)
    }

    /// Read the config, and open the view named here, or else the config's
    /// `default_view`.
    pub fn load_view(path_override: Option<PathBuf>, view: Option<&str>) -> Result<Self> {
        let mut config = Config::from_str(include_str!("../config/defaults.toml"))?;

        let explicit = path_override.is_some();
        let path = match path_override {
            Some(path) => path,
            None => config_path()?,
        };
        let mut user: ConfigFile = if path.exists() {
            let contents = std::fs::read_to_string(&path)
                .with_context(|| format!("reading config {}", path.display()))?;
            parse_toml(&contents).with_context(|| format!("parsing config {}", path.display()))?
        } else if explicit {
            anyhow::bail!("config {} does not exist", path.display());
        } else {
            ConfigFile::default()
        };
        let tweaks = match user.views.take() {
            Some(toml::Value::Table(views)) => views,
            Some(_) => anyhow::bail!("{}: define views as `[views.NAME]` tables", path.display()),
            None => toml::Table::new(),
        };
        // Tweaks are read only with their view, but one that isn't a table
        // can't be any view's.
        if let Some((name, _)) = tweaks.iter().find(|(_, view)| !view.is_table()) {
            anyhow::bail!("{}: `views.{name}` must be a table", path.display());
        }
        let entries = user.view_files.take();
        let default_view = user.default_view.take();
        let directory = path.parent().unwrap_or_else(|| Path::new("")).to_path_buf();
        let mut written = Vec::new();
        for file in expand_glob(&directory.join(THEME_FILES))? {
            let contents = std::fs::read_to_string(&file)
                .with_context(|| format!("reading theme file {}", file.display()))?;
            let origin = file.display().to_string();
            let themes = parse_theme_file(&contents, &origin)?;
            merge_themes(&mut config.themes, themes.clone());
            written.push((origin, themes));
        }
        written.push((path.display().to_string(), user.themes.clone()));
        config.path = Some(path.clone());
        config
            .apply(user)
            .with_context(|| format!("config {}", path.display()))?;
        for (origin, themes) in &written {
            check_styles(origin, themes, &config.themes)?;
        }

        // A path in the config is relative to it, wherever Portal is run from.
        let default_view = default_view.map(|name| {
            if is_path(&name) && !name.starts_with("~/") {
                directory.join(&name).display().to_string()
            } else {
                name
            }
        });
        config.library = Library {
            beside: None,
            entries: entries.unwrap_or_else(|| DEFAULT_VIEW_FILES.map(String::from).to_vec()),
            directory,
            tweaks,
            tweaks_origin: path.display().to_string(),
            portal_env: portal_env(&path)?,
        };
        config.check_theme()?;

        let view = view.or(default_view.as_deref()).unwrap_or(DEFAULT_VIEW);
        config.view = Some(match is_path(view) {
            true => config.open_path(view)?,
            false => config.open(view)?,
        });
        Ok(config)
    }

    /// The names that can be listed: every view found that isn't hidden.
    pub fn available(&self) -> Result<Vec<String>> {
        Ok(self
            .available_entries()?
            .into_iter()
            .filter(|entry| !entry.hidden)
            .map(|entry| entry.name)
            .collect())
    }

    /// Every view there is, sorted by name, hidden ones included. This reads
    /// them all, so it's only for listing them. A file of yours with a
    /// built-in's name replaces the built-in, so the name appears once and
    /// counts as yours.
    pub fn available_entries(&self) -> Result<Vec<ViewEntry>> {
        Ok(self
            .library
            .names()?
            .into_iter()
            .map(|name| match self.open(&name) {
                Ok(view) => ViewEntry {
                    label: view.display_label().to_string(),
                    origin: view.origin,
                    hidden: view.hidden,
                    name,
                },
                // Listed anyway, so that opening it says what's wrong.
                Err(_) => ViewEntry {
                    label: name.clone(),
                    origin: match self.library.path_of(&name) {
                        Ok(None) => ViewOrigin::Builtin,
                        _ => ViewOrigin::Yours,
                    },
                    hidden: false,
                    name,
                },
            })
            .collect())
    }

    /// Read a view, by its name.
    pub fn open(&self, name: &str) -> Result<Arc<ViewConfig>> {
        let (file, origin) = self.library.read(name)?;
        self.view_from(name, file, origin)
    }

    /// Read the view in the file at a path, and look beside it for the others
    /// from now on.
    fn open_path(&mut self, view: &str) -> Result<Arc<ViewConfig>> {
        let path = expand_home(view, Path::new(""))?;
        let name = file_name(&path).with_context(|| format!("{view} doesn't name a view file"))?;
        let layer = read_view_file(&path)?;
        self.library.beside = path.parent().map(Path::to_path_buf);
        self.view_from(name, layer, ViewOrigin::Yours)
    }

    /// A view from its file, ready to open.
    fn view_from(&self, name: &str, file: Layer, origin: ViewOrigin) -> Result<Arc<ViewConfig>> {
        let (mut view, _) = self.compose(name, file, &mut Vec::new())?;
        view.portal_env = self.library.portal_env.clone();
        view.origin = origin;
        check_view(&view)?;
        Ok(Arc::new(view))
    }

    /// A view's file, with the view it extends beneath it and the config's
    /// tweak of it on top: the view, and all of that merged, for a view that
    /// extends this one. `extending` is the views that led here.
    fn compose(
        &self,
        name: &str,
        mut file: Layer,
        extending: &mut Vec<String>,
    ) -> Result<(ViewConfig, Layer)> {
        extending.push(name.to_string());
        let mut layers = Vec::new();
        let mut based_on = Vec::new();
        if let Some(extends) = file.view.remove("extends") {
            let path = format!("{}: views.{name}.extends", file.origin);
            let base = match extends.as_str() {
                Some(base) if !base.trim().is_empty() => base,
                _ => anyhow::bail!("{path}: must be the name of a view"),
            };
            if let Some(start) = extending.iter().position(|view| view == base) {
                let around: Vec<_> = extending[start..]
                    .iter()
                    .map(String::as_str)
                    .chain([base])
                    .map(|view| format!("`{view}`"))
                    .collect();
                anyhow::bail!("{path}: views extend in a loop: {}", around.join(" -> "));
            }
            let (base_file, _) = self.library.read(base).with_context(|| path.clone())?;
            let (view, mut below) = self.compose(base, base_file, extending)?;
            // As it would open, so that what's wrong with it is told of it.
            check_view(&view).with_context(|| format!("view `{base}` (from {})", below.origin))?;
            // These are about the one view.
            below.view.remove("label");
            below.view.remove("hidden");
            layers.push(below);
            based_on.push(view.name);
            based_on.extend(view.based_on);
        }
        layers.push(file);
        if let Some(tweak) = self.library.tweaks.get(name) {
            let tweaks_origin = &self.library.tweaks_origin;
            let toml::Value::Table(view) = tweak else {
                anyhow::bail!("{tweaks_origin}: `views.{name}` must be a table");
            };
            if view.contains_key("extends") {
                anyhow::bail!("{tweaks_origin}: `views.{name}.extends` belongs in the view's file");
            }
            layers.push(Layer {
                view: view.clone(),
                origin: tweaks_origin.clone(),
                tweak: true,
            });
        }
        let (mut view, merged) = build_view(name, layers)?;
        view.based_on = based_on;
        Ok((view, merged))
    }

    /// Lay the config file's global settings over these.
    fn apply(&mut self, file: ConfigFile) -> Result<()> {
        check_keys(file.keybindings.keys(), "keybindings")?;
        for (key, binding) in file.keybindings {
            // The same key may have been written another way before.
            self.keybindings
                .retain(|other, _| parse_key(other) != parse_key(&key));
            self.keybindings.insert(key, binding);
        }
        if file.theme.is_some() {
            self.theme = file.theme;
        }
        if let Some(border) = file.border {
            self.border = border;
        }
        if let Some(mode) = file.default_mode {
            self.default_mode = mode;
        }
        if file.filter_on.is_some() {
            self.filter_on = file.filter_on;
        }
        if file.filter_debounce.is_some() {
            self.filter_debounce = file.filter_debounce;
        }
        if file.notice_duration.is_some() {
            self.notice_duration = file.notice_duration;
        }
        if file.startup_single_match_action.is_some() {
            self.startup_single_match_action = file.startup_single_match_action;
        }
        if let Some(disabled) = file.disable_startup_single_match_action {
            self.disable_startup_single_match_action = disabled;
        }
        merge_themes(&mut self.themes, file.themes);
        Ok(())
    }

    /// The name of the theme in use.
    pub fn theme_name(&self) -> &str {
        self.theme.as_deref().unwrap_or(DEFAULT_THEME)
    }

    /// Use another theme, which must exist.
    pub fn use_theme(&mut self, name: &str) -> Result<()> {
        self.theme_from_cli = self.theme.as_deref() != Some(name);
        self.theme = Some(name.to_string());
        self.check_theme()
    }

    /// Save the theme to the config file, replacing an existing value or adding
    /// a top-level `theme` key without disturbing comments or layout.
    pub fn save_theme(&mut self, name: &str) -> Result<()> {
        if !self.themes.contains_key(name) {
            let names = self.themes.keys().cloned().collect::<Vec<_>>().join(", ");
            anyhow::bail!("there is no theme `{name}`; the themes are {names}");
        }
        let path = self
            .path
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("no config file to save the theme to"))?;
        write_theme(path, name)?;
        self.theme = Some(name.to_string());
        self.theme_from_cli = false;
        Ok(())
    }

    fn check_theme(&self) -> Result<()> {
        let name = self.theme_name();
        if !self.themes.contains_key(name) {
            let names = self.themes.keys().cloned().collect::<Vec<_>>().join(", ");
            anyhow::bail!("there is no theme `{name}`; the themes are {names}");
        }
        Ok(())
    }

    /// A config on its own, with the built-in themes, but without the embedded
    /// defaults or view files.
    pub(crate) fn from_str(s: &str) -> Result<Self> {
        let file: ConfigFile = parse_toml(s)?;
        anyhow::ensure!(
            file.views.is_none(),
            "`views` are only tweaks of view files"
        );
        Config::from_file(file)
    }

    fn from_file(file: ConfigFile) -> Result<Self> {
        let themes = file.themes.clone();
        let mut config = Config {
            themes: builtin_themes(),
            ..Config::default()
        };
        config.apply(file)?;
        check_styles("config", &themes, &config.themes)?;
        config.check_theme()?;
        Ok(config)
    }

    /// The same, with view files of these names and contents, the first of
    /// which is opened.
    #[cfg(test)]
    pub(crate) fn with_views(config: &str, views: &[(&str, &str)]) -> Result<Self> {
        let mut file: ConfigFile = parse_toml(config)?;
        let tweaks = file.views.take();
        let mut config = Config::from_file(file)?;
        if let Some(toml::Value::Table(tweaks)) = tweaks {
            config.library.tweaks = tweaks;
            config.library.tweaks_origin = "config".to_string();
        }
        let directory = tempfile::tempdir()?;
        for (name, contents) in views {
            std::fs::write(directory.path().join(format!("{name}.toml")), contents)?;
        }
        config.library.beside = Some(directory.path().to_path_buf());
        config.view_dir = Some(Arc::new(directory));
        config.view = Some(config.open(views[0].0)?);
        Ok(config)
    }
}

/// Hard errors in a view: refuse it rather than render lies.
fn check_view(view: &ViewConfig) -> Result<()> {
    view.env()?;
    // All it reads is known, so what is wrong with it for the defaults is
    // told now.
    if let Some(title) = &view.title {
        let defaults = Scope {
            item: None,
            view: &view.name,
            vars: &view.vars,
            args: &[],
        };
        if let Err(message) = title.evaluate(&defaults) {
            anyhow::bail!("views.{}.title: {message}", view.name);
        }
    }
    for (name, sort) in &view.sorts {
        validate_sort(sort, view, &format!("views.{}.sorts.{name}", view.name))?;
    }
    if let Some(name) = &view.default_sort
        && !view.sorts.contains_key(name)
    {
        anyhow::bail!(
            "views.{}.default_sort: there is no sort named `{name}`",
            view.name
        );
    }
    validate_filter_var(view)?;
    validate_lazy(view)?;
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
        let path = format!("views.{}.actions.{name}", view.name);
        if name.trim().is_empty() {
            anyhow::bail!("view `{}`: actions need non-empty names", view.name);
        }
        check_action(action, view, &path)?;
    }
    validate_table(&view.table, &format!("views.{}.table", view.name))?;
    check_view_references(view)
}

/// The default action must exist, and every view key must be a real key that
/// leads to an action of the view or a built-in. Checked once all layers are
/// merged.
fn check_view_references(view: &ViewConfig) -> Result<()> {
    let mut defaults = view.default_action.0.iter();
    if let Some(name) = defaults.find(|name| !view.actions.contains_key(*name)) {
        anyhow::bail!(
            "views.{}.default_action: there is no action named `{name}`",
            view.name
        );
    }
    if let Some(ViewStartupAction::Action(name)) = &view.startup_single_match_action
        && !view.actions.contains_key(name)
    {
        anyhow::bail!(
            "views.{}.startup_single_match_action: there is no action named `{name}`",
            view.name
        );
    }
    for (key, binding) in &view.keybindings {
        let path = format!("views.{}.keybindings.{key}", view.name);
        match binding {
            KeyBindingConfig::Named(Names(names)) => {
                let missing = names.iter().find(|name| {
                    let one = KeyBindingConfig::Named(name.as_str().into());
                    parse_action(&one, &view.actions).is_none()
                });
                if let Some(name) = missing {
                    anyhow::bail!(
                        "{path}: there is no action named `{name}`; name a built-in action or one of the view's, which are {}",
                        listed(view.actions.keys())
                    );
                }
            }
            KeyBindingConfig::Inline(action) => check_action(action, view, &path)?,
            KeyBindingConfig::Off => {}
        }
    }
    Ok(())
}

/// A view as one place has it: its file, the config's tweak of it, or the view
/// it extends.
#[derive(Debug)]
struct Layer {
    view: toml::Table,
    /// The file or built-in it came from, for error messages.
    origin: String,
    /// Whether it is the config's, which can't add a var.
    tweak: bool,
}

impl Library {
    /// Your file for a view, if you have one.
    fn path_of(&self, name: &str) -> Result<Option<PathBuf>> {
        if let Some(beside) = &self.beside
            && !name.contains('/')
        {
            let path = beside.join(format!("{name}.toml"));
            if path.is_file() {
                return Ok(Some(path));
            }
        }
        let mut files = self.files()?.into_iter();
        Ok(files.find(|path| file_name(path) == Some(name)))
    }

    /// The file of a view, yours or else built in.
    fn read(&self, name: &str) -> Result<(Layer, ViewOrigin)> {
        if let Some(path) = self.path_of(name)? {
            return Ok((read_view_file(&path)?, ViewOrigin::Yours));
        }
        let Some(contents) = builtin_view(name) else {
            anyhow::bail!(
                "there is no view `{name}`; the views are {}",
                listed(&self.names()?)
            );
        };
        let file = parse_view_file(contents, &format!("builtin:{name}"))?;
        Ok((file, ViewOrigin::Builtin))
    }

    /// The names of the views in `view_files` and the built-in ones. A folder
    /// looked in beside a view isn't listed.
    fn names(&self) -> Result<BTreeSet<String>> {
        let files = self.files()?;
        let yours = files.iter().filter_map(|path| file_name(path));
        let builtin = BUILTIN_VIEWS.iter().map(|view| view.name);
        Ok(yours.chain(builtin).map(str::to_string).collect())
    }

    /// Every view file the entries match, in order.
    fn files(&self) -> Result<Vec<PathBuf>> {
        let mut files = Vec::new();
        for entry in &self.entries {
            if entry.starts_with("builtin:") {
                anyhow::bail!(
                    "view_files: built-in views are always available by name, so remove `{entry}`"
                );
            }
            let path = expand_home(entry, &self.directory)?;
            if entry.contains('*') {
                files.extend(expand_glob(&path)?);
            } else if path.is_file() {
                files.push(path);
            } else {
                anyhow::bail!("view_files: there is no file {}", path.display());
            }
        }
        Ok(files)
    }
}

/// Whether a view is named by a path to its file rather than by its name.
#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "only `.toml` files are looked for"
)]
fn is_path(view: &str) -> bool {
    view.contains('/') || view.ends_with(".toml")
}

/// The name a view file goes by.
fn file_name(path: &Path) -> Option<&str> {
    path.file_stem()?.to_str()
}

/// A path from the config or command line, with `~/` expanded.
fn expand_home(path: &str, relative_to: &Path) -> Result<PathBuf> {
    Ok(match path.strip_prefix("~/") {
        Some(rest) => dirs::home_dir()
            .ok_or_else(|| anyhow::anyhow!("no home dir found"))?
            .join(rest),
        None => relative_to.join(path),
    })
}

fn read_view_file(path: &std::path::Path) -> Result<Layer> {
    let contents = std::fs::read_to_string(path)
        .with_context(|| format!("reading view config {}", path.display()))?;
    parse_view_file(&contents, &path.display().to_string())
}

/// A view file is the tables of one view.
fn parse_view_file(contents: &str, origin: &str) -> Result<Layer> {
    let view = toml::from_str(contents).with_context(|| format!("parsing view config {origin}"))?;
    Ok(Layer {
        view,
        origin: origin.to_string(),
        tweak: false,
    })
}

/// Merge the layers into the view, and into one layer.
fn build_view(name: &str, layers: Vec<Layer>) -> Result<(ViewConfig, Layer)> {
    let mut merged: Option<toml::Table> = None;
    let mut origins = Vec::new();
    for Layer {
        view,
        origin,
        tweak,
    } in layers
    {
        if view.contains_key("name") {
            anyhow::bail!(
                "{origin}: `views.{name}` takes its name from its file, so remove `name`"
            );
        }
        if let Some(toml::Value::Table(keys)) = view.get("keybindings") {
            check_keys(keys.keys(), &format!("views.{name}.keybindings"))
                .with_context(|| origin.clone())?;
            // The same key may have been written another way before.
            if let Some(toml::Value::Table(bound)) =
                merged.as_mut().and_then(|view| view.get_mut("keybindings"))
            {
                let new: Vec<_> = keys.keys().map(|key| parse_key(key)).collect();
                bound.retain(|key, _| !new.contains(&parse_key(key)));
            }
        }
        let path = format!("{origin}: views.{name}");
        check_changes(merged.as_ref(), &view, tweak, &path)?;
        origins.push(origin);
        match &mut merged {
            Some(merged) => merge_tables(merged, view),
            None => merged = Some(view),
        }
    }

    let mut view = merged.unwrap_or_default();
    remove_disabled(&mut view);
    let from = origins.join(", ");
    if !view.contains_key("list") {
        anyhow::bail!("view `{name}` (from {from}) needs a `list.command`");
    }
    let merged = Layer {
        view: view.clone(),
        origin: from.clone(),
        tweak: false,
    };
    view.insert("name".into(), toml::Value::String(name.into()));
    let mut view: ViewConfig = serde_path_to_error::deserialize(toml::Value::Table(view))
        .map_err(|error| {
            let path = error.path();
            anyhow::anyhow!("views.{name}.{path}: {}", error.inner().message())
        })
        .with_context(|| format!("view `{name}` (from {from})"))?;
    if view.search_fields.is_empty() {
        view.search_fields = vec!["name".into()];
    }
    view.empty.take_if(|empty| empty.trim().is_empty());
    view.table
        .compile(&format!("views.{name}.table"))
        .with_context(|| format!("view `{name}` (from {from})"))?;
    Ok((view, merged))
}

/// A layer can't remove an action or a sort that isn't there, and a tweak can't
/// give a view a var it doesn't declare: either would do nothing. `existing` is
/// the view as the earlier layers have it.
fn check_changes(
    existing: Option<&toml::Table>,
    view: &toml::Table,
    tweak: bool,
    path: &str,
) -> Result<()> {
    let section = |view: Option<&toml::Table>, name: &str| {
        view.and_then(|view| view.get(name)?.as_table().cloned())
            .unwrap_or_default()
    };
    for (name, kind) in [("actions", "action"), ("sorts", "sort")] {
        let there = section(existing, name);
        for (entry, value) in section(Some(view), name) {
            if value == toml::Value::Boolean(false) && !there.contains_key(&entry) {
                anyhow::bail!(
                    "{path}.{name}.{entry}: there is no {kind} named `{entry}` to remove; the view's {name} are {}",
                    listed(there.keys())
                );
            }
        }
    }
    if tweak {
        let declared = section(existing, "vars");
        if let Some(var) = section(Some(view), "vars")
            .keys()
            .find(|var| !declared.contains_key(*var))
        {
            anyhow::bail!(
                "{path}.vars.{var}: there is no var `{var}`; its vars are {}",
                listed(declared.keys())
            );
        }
    }
    Ok(())
}

/// Tables merge key by key; any other value replaces what was there.
fn merge_tables(base: &mut toml::Table, patch: toml::Table) {
    for (key, value) in patch {
        match (base.get_mut(&key), value) {
            (Some(toml::Value::Table(base)), toml::Value::Table(patch)) => {
                merge_tables(base, patch);
            }
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

/// Drop whatever a later layer switched off with `false`, along with anything
/// that referred to it.
fn remove_disabled(view: &mut toml::Table) {
    let disabled = toml::Value::Boolean(false);
    let actions = remove_entries(view, "actions");
    let sorts = remove_entries(view, "sorts");
    for (key, removed) in [("default_action", &actions), ("default_sort", &sorts)] {
        let gone = view
            .get_mut(key)
            .is_some_and(|value| *value == disabled || drop_names(value, removed));
        if gone {
            view.remove(key);
        }
    }
    // Unlike `default_action`, `startup_single_match_action = false` disables
    // the shortcut for the view, so only a named action that was removed goes.
    if let Some(toml::Value::String(name)) = view.get("startup_single_match_action")
        && actions.contains(name)
    {
        view.remove("startup_single_match_action");
    }
    // A removed action takes its keys with it, leaving them to the global
    // bindings. A key that is itself `false` stays, to turn the key off.
    if let Some(toml::Value::Table(keys)) = view.get_mut("keybindings") {
        keys.retain(|_, target| !drop_names(target, &actions));
    }
    if view.get("details") == Some(&disabled) {
        view.remove("details");
    }
}

/// Take the removed names out of a name or a list of them, and say whether that
/// leaves nothing. A list written empty stays, to be refused.
fn drop_names(value: &mut toml::Value, removed: &[String]) -> bool {
    let gone = |value: &toml::Value| {
        value
            .as_str()
            .is_some_and(|name| removed.iter().any(|removed| removed == name))
    };
    match value {
        toml::Value::Array(names) if !names.is_empty() => {
            names.retain(|name| !gone(name));
            names.is_empty()
        }
        value => gone(value),
    }
}

/// Remove a section's `false` entries, returning their names.
fn remove_entries(view: &mut toml::Table, section: &str) -> Vec<String> {
    let disabled = toml::Value::Boolean(false);
    let Some(toml::Value::Table(entries)) = view.get_mut(section) else {
        return Vec::new();
    };
    let removed = entries
        .iter()
        .filter(|(_, entry)| **entry == disabled)
        .map(|(name, _)| name.clone())
        .collect();
    entries.retain(|_, entry| *entry != disabled);
    removed
}

impl ViewConfig {
    /// What a person sees the view called; its name when it has no label or a
    /// blank one.
    pub fn display_label(&self) -> &str {
        label_or(self.label.as_deref(), &self.name)
    }

    /// Which items get their details without being asked.
    pub fn details_load(&self) -> DetailsLoad {
        self.details
            .as_ref()
            .map(|details| details.load)
            .unwrap_or_default()
    }

    /// The view's `vars` as environment variables. A list becomes one entry per
    /// line, since the environment holds only text.
    pub fn env(&self) -> Result<Vec<(String, String)>> {
        self.env_with(&[])
    }

    /// The same, for a view opened with values for some of its vars.
    pub fn env_with(&self, args: &[(String, String)]) -> Result<Vec<(String, String)>> {
        let mut vars = self
            .vars
            .iter()
            .map(|(name, value)| {
                let path = format!("views.{}.vars.{name}", self.name);
                if !is_variable_name(name) {
                    anyhow::bail!("{path}: not usable as an environment variable name");
                }
                let value = match value {
                    toml::Value::Array(items) => items
                        .iter()
                        .map(|item| scalar_text(item, &path))
                        .collect::<Result<Vec<_>>>()?
                        .join("\n"),
                    value => scalar_text(value, &path)?,
                };
                Ok((name.clone(), value))
            })
            .collect::<Result<Vec<_>>>()?;
        for (name, value) in args {
            set_var(&mut vars, name, value);
        }
        Ok([self.portal_env.clone(), vars].concat())
    }
}

/// Give a var a value, among vars and their values.
pub(crate) fn set_var(vars: &mut Vec<(String, String)>, name: &str, value: &str) {
    match vars.iter_mut().find(|(var, _)| var == name) {
        Some((_, old)) => *old = value.to_string(),
        None => vars.push((name.to_string(), value.to_string())),
    }
}

/// Where this Portal and its config are, for commands that manage views.
fn portal_env(config_path: &std::path::Path) -> Result<Vec<(String, String)>> {
    let executable = std::env::current_exe().context("finding the portal executable")?;
    let config_path = std::path::absolute(config_path)
        .with_context(|| format!("resolving {}", config_path.display()))?;
    let directory = config_path.parent().unwrap_or(&config_path);
    Ok(vec![
        ("PORTAL".into(), executable.display().to_string()),
        ("PORTAL_CONFIG_DIR".into(), directory.display().to_string()),
    ])
}

/// A shell identifier that commands don't already depend on.
fn is_variable_name(name: &str) -> bool {
    let taken = [
        "PATH",
        "HOME",
        "IFS",
        "ITEM",
        "ITEM_NAME",
        "PORTAL",
        "PORTAL_CONFIG_DIR",
    ];
    !taken.contains(&name)
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn scalar_text(value: &toml::Value, path: &str) -> Result<String> {
    match value {
        toml::Value::String(value) if !value.contains(['\n', '\0']) => Ok(value.clone()),
        toml::Value::Integer(value) => Ok(value.to_string()),
        toml::Value::Float(value) => Ok(value.to_string()),
        toml::Value::Boolean(value) => Ok(value.to_string()),
        _ => anyhow::bail!("{path}: must be a single-line value or a list of them"),
    }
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
    pieces.iter().all(|piece| match rest.split_once(piece) {
        Some((_, after)) => {
            rest = after;
            true
        }
        None => false,
    })
}

/// What an action needs of its own view. Another view it names is checked when
/// the action is used, since only reading that view's file would tell.
fn check_action(action: &ActionConfig, view: &ViewConfig, path: &str) -> Result<()> {
    if let ActionKind::Run(command) = &action.kind
        && command.refresh == Refresh::Details
        && view.details.is_none()
    {
        anyhow::bail!("{path}: `refresh = \"details\"` requires `details`");
    }
    if let ActionKind::Set(set) = &action.kind
        && let Err(message) = check_set(set, view)
    {
        anyhow::bail!("{path}.set.{message}");
    }
    Ok(())
}

/// The vars an action sets must be the view's to set, and none that one of its
/// sorts sets, which would cover what was set. An error starts with the var.
pub(crate) fn check_set(set: &BTreeMap<String, Argument>, view: &ViewConfig) -> Result<(), String> {
    for var in set.keys() {
        let sorted_by = view.sorts.iter().find(
            |(_, sort)| matches!(&sort.by, SortBy::Vars(vars) if vars.contains_key(var.as_str())),
        );
        let checked = check_settable(var, view).and_then(|()| match sorted_by {
            Some((sort, _)) => Err(format!("`{var}` is set by the sort `{sort}`")),
            None => Ok(()),
        });
        checked.map_err(|message| format!("{var}: {message}"))?;
    }
    Ok(())
}

/// Whether a var is one the view declares, and not the one for its filter.
fn check_settable(var: &str, view: &ViewConfig) -> Result<(), String> {
    if view.list.filter_var.as_deref() == Some(var) {
        Err(format!(
            "`{var}` is the view's `filter_var`, which holds the filter"
        ))
    } else if !view.vars.contains_key(var) {
        Err(format!(
            "there is no var `{var}`; its vars are {}",
            declared_vars(view)
        ))
    } else {
        Ok(())
    }
}

/// The filter is written to a var of the view, as text.
fn validate_filter_var(view: &ViewConfig) -> Result<()> {
    let Some(var) = &view.list.filter_var else {
        return Ok(());
    };
    let path = format!("views.{}.list.filter_var", view.name);
    match view.vars.get(var) {
        Some(toml::Value::String(_)) => Ok(()),
        Some(_) => anyhow::bail!("{path}: var `{var}` must have a string as its default"),
        None => anyhow::bail!(
            "{path}: there is no var `{var}`; its vars are {}",
            declared_vars(view)
        ),
    }
}

/// A lazy view reads only as far as the cursor has gone, so what goes by every
/// row has to come from its list command.
fn validate_lazy(view: &ViewConfig) -> Result<()> {
    if !view.list.lazy {
        return Ok(());
    }
    let name = &view.name;
    if view.list.filter_var.is_none() {
        anyhow::bail!(
            "views.{name}.list.lazy: a lazy view's list command has to do the filtering; set `filter_var`, or turn `lazy` off"
        );
    }
    if let Some((sort, _)) = view.sorts.iter().find(|(_, sort)| sort.is_local()) {
        anyhow::bail!(
            "views.{name}.sorts.{sort}: a lazy view can't sort by `field` or `score`, which take every row; use `vars`, remove the sort, or turn `lazy` off"
        );
    }
    Ok(())
}

/// The vars a sort sets must be the view's to set.
fn validate_sort(sort: &SortConfig, view: &ViewConfig, path: &str) -> Result<()> {
    let SortBy::Vars(vars) = &sort.by else {
        return Ok(());
    };
    for (var, value) in vars {
        let path = format!("{path}.vars.{var}");
        if let Err(message) = check_settable(var, view) {
            anyhow::bail!("{path}: {message}");
        }
        let default = &view.vars[var];
        if value.contains(['\n', '\0']) {
            anyhow::bail!("{path}: must be a single-line value");
        }
        if let Err(message) = var_value(default, value) {
            anyhow::bail!("{path}: {message}");
        }
    }
    Ok(())
}

/// The names of a view's vars, to say in an error.
pub(crate) fn declared_vars(view: &ViewConfig) -> String {
    listed(view.vars.keys())
}

/// Names to say in an error: what there is to choose from.
fn listed<'a>(names: impl IntoIterator<Item = &'a String>) -> String {
    let names: Vec<&str> = names.into_iter().map(String::as_str).collect();
    match names.is_empty() {
        true => "none".to_string(),
        false => names.join(", "),
    }
}

fn check_fields(fields: &[String]) -> Result<(), &'static str> {
    if fields.is_empty() {
        return Err("TSV lists need a non-empty `fields` list");
    }
    let mut names = HashSet::new();
    if fields
        .iter()
        .any(|field| field.trim().is_empty() || !names.insert(field))
    {
        return Err("TSV field names must be non-empty and unique");
    }
    Ok(())
}

fn validate_table(table: &TableConfig, name: &str) -> Result<()> {
    for (index, column) in table.columns.iter().enumerate() {
        for (number, element) in column.elements.iter().enumerate() {
            // An expression's class isn't known until it runs, and `""` is none.
            let Some(class) = element.literal_class().filter(|class| !class.is_empty()) else {
                continue;
            };
            let mut path = format!("{name}.columns[{index}]");
            if column.element_tables.is_some() {
                path += &format!(".elements[{number}]");
            }
            check_class(class, &format!("{path}.class"))?;
        }
    }
    if table.show_header {
        for column in &table.columns {
            if column.header.as_deref().unwrap_or("").is_empty() {
                anyhow::bail!("{name}.show_header is true: every column entry needs a `header`");
            }
        }
    }
    Ok(())
}

/// Set `theme` in the config file at `path`, refusing to touch a file that
/// doesn't parse. Writes in place so a symlinked dotfile stays a symlink.
fn write_theme(path: &Path, theme: &str) -> Result<()> {
    let contents = match std::fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => {
            return Err(error).with_context(|| format!("reading config {}", path.display()));
        }
    };
    let mut document: toml_edit::DocumentMut = contents
        .parse()
        .with_context(|| format!("parsing config {}", path.display()))?;
    match document.get_mut("theme") {
        Some(item) => {
            let decor = item.as_value().map(|value| value.decor().clone());
            let mut value = toml_edit::Value::from(theme);
            if let Some(decor) = decor {
                *value.decor_mut() = decor;
            }
            *item = toml_edit::Item::Value(value);
        }
        None => {
            document.insert("theme", toml_edit::value(theme));
        }
    }
    std::fs::write(path, document.to_string())
        .with_context(|| format!("writing config {}", path.display()))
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
    use crate::keymap::{CommandConfig, RunOn, ShellMode};

    /// What each view is called.
    fn labels(config: &Config) -> BTreeMap<String, String> {
        let entries = config.available_entries().unwrap().into_iter();
        entries.map(|entry| (entry.name, entry.label)).collect()
    }

    fn jsonl_by(key_field: &str) -> ListFormat {
        ListFormat::Jsonl {
            key_field: key_field.into(),
        }
    }

    /// The command an action runs.
    fn shell(action: &ActionConfig) -> &CommandConfig {
        match &action.kind {
            ActionKind::Run(command) => command,
            kind => panic!("it runs no command: {kind:?}"),
        }
    }

    #[test]
    fn parse_empty_config() {
        let cfg = Config::from_str("").unwrap();
        assert!(cfg.keybindings.is_empty());
    }

    #[test]
    fn parse_keybindings() {
        let toml = r#"
[keybindings]
q = "quit"
"/" = "filter"
"#;
        let cfg = Config::from_str(toml).unwrap();
        assert_eq!(cfg.keybindings.len(), 2);
        match &cfg.keybindings["q"] {
            KeyBindingConfig::Named(names) => assert_eq!(names.0, ["quit"]),
            _ => panic!("expected Action"),
        }
    }

    #[test]
    fn parse_keybindings_shell() {
        let toml = r#"
[keybindings.l]
run = "lazygit"
mode = "background"
"#;
        let cfg = Config::from_str(toml).unwrap();
        match &cfg.keybindings["l"] {
            KeyBindingConfig::Inline(action) => {
                let command = shell(action);
                assert_eq!(command.run, "lazygit");
                assert_eq!(command.mode, ShellMode::Background);
            }
            _ => panic!("expected Shell"),
        }
    }

    #[test]
    fn parse_invalid_toml() {
        let result = Config::from_str("[settings\nmax_depth = 1");
        assert!(result.is_err());
    }

    /// A view with one column, written as `column`.
    fn column_config(column: &str) -> Result<Config> {
        Config::with_views(
            "",
            &[(
                "repos",
                &format!(
                    r#"
[list]
command = "true"

[table]
show_header = false

[[table.columns]]
width = "fill"
{column}
"#
                ),
            )],
        )
    }

    /// What a column's elements show for an item.
    fn cell(column: &ColumnDef, item: &crate::item::Item) -> Vec<String> {
        column
            .elements
            .iter()
            .map(|element| element.evaluate(item, &mut |_, _| {}).text)
            .collect()
    }

    #[test]
    fn a_column_is_one_element_written_directly() {
        let config = column_config(
            r#"selector = "ahead"
format = '{value != null ? "↑" + string(value) : ""}'
class = "warning""#,
        )
        .unwrap();
        let view = config.active_view();
        let column = &view.table.columns[0];
        let mut item = crate::item::Item::new("a");
        item.set_value("ahead", serde_json::Value::from(2));
        assert_eq!(cell(column, &item), ["↑2"]);
    }

    #[test]
    fn a_column_is_several_elements_with_a_joiner() {
        let config = column_config(
            r#"joiner = ""
elements = [
  { selector = "name" },
  { selector = "branch", format = '{"@" + value}', class = "warning" },
]"#,
        )
        .unwrap();
        let view = config.active_view();
        let column = &view.table.columns[0];
        assert_eq!(column.joiner.as_deref(), Some(""));
        let mut item = crate::item::Item::new("a");
        item.set_value("name", serde_json::Value::from("repo"));
        item.set_value("branch", serde_json::Value::from("main"));
        assert_eq!(cell(column, &item), ["repo", "@main"]);
    }

    #[test]
    fn a_column_cannot_be_both_one_element_and_several() {
        let error = column_config(
            r#"selector = "name"
elements = [{ selector = "branch" }]"#,
        )
        .unwrap_err();
        assert!(
            format!("{error:#}").contains("views.repos.table.columns[0]"),
            "got: {error:#}"
        );
        assert!(format!("{error:#}").contains("not both"), "got: {error:#}");
    }

    #[test]
    fn a_column_needs_a_selector_or_elements() {
        let error = column_config(r#"class = "info""#).unwrap_err();
        assert!(
            format!("{error:#}").contains("need a `selector`"),
            "got: {error:#}"
        );
        let error = column_config("align = \"left\"").unwrap_err();
        assert!(
            format!("{error:#}").contains("needs a `selector`"),
            "got: {error:#}"
        );
        let error = column_config("elements = []").unwrap_err();
        assert!(
            format!("{error:#}").contains("at least one element"),
            "got: {error:#}"
        );
    }

    #[test]
    fn a_joiner_only_joins_elements() {
        let error = column_config("selector = \"name\"\njoiner = \" \"").unwrap_err();
        assert!(
            format!("{error:#}").contains("columns[0].joiner"),
            "got: {error:#}"
        );
    }

    #[test]
    fn every_element_needs_a_selector_and_nothing_old_is_accepted() {
        for column in [
            r#"elements = ["name"]"#,
            r#"elements = [{ format = "x" }]"#,
            r#"elements = [{ selector = "a", value = "x" }]"#,
            r#"elements = [{ selector = "a", prefix = "x" }]"#,
            r#"elements = [{ selector = "a", empty_value = "x" }]"#,
            r#"elements = [{ selector = "a", loading_value = "x" }]"#,
            r#"selector = "a"
value = "x""#,
        ] {
            assert!(column_config(column).is_err(), "accepted: {column}");
        }
    }

    #[test]
    fn expression_errors_name_the_view_column_and_element() {
        let error = column_config(
            r#"elements = [
  { selector = "name" },
  { selector = "branch", format = '{value +}' },
]"#,
        )
        .unwrap_err();
        let message = format!("{error:#}");
        assert!(
            message.contains("views.repos.table.columns[0].elements[1].format"),
            "got: {message}"
        );

        let error = column_config(r#"selector = "{item.a.nope(1)}""#).unwrap_err();
        assert!(
            format!("{error:#}")
                .contains("views.repos.table.columns[0].selector: there is no function `nope`"),
            "got: {error:#}"
        );
        let error = column_config(r#"selector = "{value}""#).unwrap_err();
        assert!(
            format!("{error:#}").contains("no variable `value`"),
            "got: {error:#}"
        );
    }

    #[test]
    fn a_list_is_lazy_only_if_it_says_so() {
        let lazy = |list: &str| {
            let config = Config::with_views(
                "",
                &[(
                    "v",
                    &format!(
                        "[vars]\nq = \"\"\n[list]\ncommand = \"true\"\nfilter_var = \"q\"\n{list}\n"
                    ),
                )],
            );
            config.unwrap().active_view().list.lazy
        };
        assert!(!lazy(""));
        assert!(lazy("lazy = true"));
    }

    #[test]
    fn a_lazy_view_leaves_filtering_and_sorting_to_its_list_command() {
        // The file as written is checked only with the config's tweaks on it.
        let load = |view: &str, tweak: &str| {
            let base = format!("[vars]\nq = \"\"\no = \"\"\n[list]\ncommand = \"true\"\n{view}");
            let (_temp, path) = config_with(
                &format!("view_files = [\"v.toml\"]\ndefault_view = \"v\"\n{tweak}"),
                &[("v.toml", base)],
            );
            Config::load(Some(path)).map(|_| ())
        };
        let error = |view: &str, tweak: &str| format!("{:#}", load(view, tweak).unwrap_err());
        let lazy = "lazy = true\nfilter_var = \"q\"\n";

        assert!(load(lazy, "").is_ok());
        assert!(load(lazy, "[views.v.sorts.s]\nvars = { o = \"x\" }\n").is_ok());

        // No filter of its own, written so or made lazy by a tweak.
        for (view, tweak) in [("lazy = true\n", ""), ("", "[views.v.list]\nlazy = true\n")] {
            let error = error(view, tweak);
            assert!(error.contains("views.v.list.lazy: "), "{error}");
            assert!(
                error.contains("set `filter_var`, or turn `lazy` off"),
                "{error}"
            );
        }
        assert!(load("lazy = true\n", "[views.v.list]\nfilter_var = \"q\"\n").is_ok());
        assert!(load("lazy = true\n", "[views.v.list]\nlazy = false\n").is_ok());

        // A sort that takes every row.
        for source in ["field = \"name\"", "score = \"true\""] {
            let sort = format!("[views.v.sorts.big]\n{source}\n");
            let written = format!("{lazy}[sorts.big]\n{source}\n");
            for (view, tweak) in [(written.clone(), ""), (lazy.to_string(), &sort)] {
                let error = error(&view, tweak);
                assert!(error.contains("views.v.sorts.big: "), "{error}");
                assert!(error.contains("use `vars`, remove the sort"), "{error}");
            }
            let view = written;
            assert!(load(&view, "[views.v.sorts]\nbig = false\n").is_ok());
            assert!(load(&view, "[views.v.list]\nlazy = false\n").is_ok());
        }
    }

    #[test]
    fn a_filter_var_must_be_a_var_of_the_view_that_holds_a_string() {
        let load = |vars: &str| {
            Config::with_views(
                "",
                &[(
                    "v",
                    &format!("[vars]\n{vars}\n[list]\nfilter_var = \"grep\"\ncommand = \"true\"\n"),
                )],
            )
        };
        assert!(load("grep = \"\"").is_ok());
        assert!(load("grep = \"x\"").is_ok());
        for (vars, what) in [
            ("", "there is no var `grep`; its vars are none"),
            ("greps = \"\"", "there is no var `grep`; its vars are greps"),
            ("grep = 1", "must have a string as its default"),
            ("grep = true", "must have a string as its default"),
            ("grep = [\"a\"]", "must have a string as its default"),
        ] {
            let error = format!("{:#}", load(vars).unwrap_err());
            assert!(error.contains("views.v.list.filter_var: "), "{error}");
            assert!(error.contains(what), "{error}");
        }
    }

    #[test]
    fn validate_requires_header_when_show_header_on() {
        let toml = r#"
[list]
command = "true"

[[table.columns]]
selector = "name"
width = "fill"
"#;
        let result = Config::with_views("", &[("repos", toml)]);
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("header"));
    }

    #[test]
    fn validate_allows_missing_header_when_show_header_off() {
        let toml = r#"
[list]
command = "true"

[table]
show_header = false

[[table.columns]]
selector = "name"
width = "fill"
"#;
        assert!(Config::with_views("", &[("repos", toml)]).is_ok());
    }

    /// Write `contents` as `config.toml` in a new directory.
    fn config_dir(contents: &str) -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config.toml");
        std::fs::write(&path, contents).unwrap();
        (temp, path)
    }

    /// A view file that only lists.
    fn view_toml() -> String {
        "[list]\ncommand = \"true\"\n".into()
    }

    fn shipped(name: &str) -> ViewConfig {
        let layer = parse_view_file(super::builtin_view(name).unwrap(), name).unwrap();
        build_view(name, vec![layer]).unwrap().0
    }

    #[test]
    fn every_shipped_view_compiles() {
        let (_temp, path) = config_dir("");
        let config = Config::load(Some(path)).unwrap();
        // Opened, so that a view which extends another has it beneath.
        for view in BUILTIN_VIEWS {
            let table = config.open(view.name).unwrap().table.clone();
            assert!(!table.columns.is_empty(), "{} has no columns", view.name);
            assert!(
                table
                    .columns
                    .iter()
                    .all(|column| !column.elements.is_empty())
            );
        }
    }

    #[test]
    fn repos_columns_show_details_as_they_arrive() {
        use serde_json::Value;
        let columns = shipped("git-repos").table.columns;
        let row = |item: &crate::item::Item| -> Vec<String> {
            columns
                .iter()
                .map(|column| {
                    cell(column, item)
                        .into_iter()
                        .filter(|text| !text.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect()
        };

        let mut item = crate::item::Item::new("r");
        item.set_value("name", Value::from("portal"));
        assert_eq!(row(&item), ["portal", "...", "", "", "", ""]);

        item.set_value("branch", Value::from("main"));
        item.set_value("ahead", Value::from(2));
        item.set_empty("behind");
        item.set_value("even", Value::Bool(false));
        item.set_value("staged", Value::Bool(true));
        item.set_value("modified", Value::Bool(false));
        item.set_value("stash", Value::from(3));
        assert_eq!(row(&item), ["portal", "main", "↑2", "S", "3", ""]);

        item.set_value("worktrees", Value::from(2));
        assert_eq!(row(&item)[5], "2");

        item.set_empty("ahead");
        item.set_value("even", Value::Bool(true));
        assert_eq!(row(&item)[2], "—");
    }

    /// A config directory holding `config.toml` and these other files.
    fn config_with(config: &str, files: &[(&str, String)]) -> (tempfile::TempDir, PathBuf) {
        let (temp, path) = config_dir(config);
        for (file, contents) in files {
            let file = temp.path().join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, contents).unwrap();
        }
        (temp, path)
    }

    const BASE: &str = r#"
[list]
command = "true"

[details]
command = "true"

[vars]
roots = ["a", "b"]
depth = 2

[actions]
pull = { run = "old", mode = "background", help = "Pull" }
drop = { run = "drop" }

[keybindings]
"p" = "pull"
"x" = "drop"
"#;

    #[test]
    fn a_later_definition_merges_into_the_view_of_the_same_name() {
        let (_temp, path) = config_with(
            r#"
view_files = ["base.toml"]
default_view = "base"

[views.base.vars]
roots = ["c"]

[views.base.actions.pull]
run = "new"
"#,
            &[("base.toml", BASE.to_string())],
        );

        let config = Config::load(Some(path)).unwrap();

        let view = config.active_view();
        let pull = shell(&view.actions["pull"]);
        assert_eq!(
            (pull.run.as_str(), view.actions["pull"].help.as_deref()),
            ("new", Some("Pull"))
        );
        assert_eq!(pull.mode, ShellMode::Background);
        assert_eq!(shell(&view.actions["drop"]).run, "drop");
        assert_eq!(
            view.env().unwrap()[view.portal_env.len()..],
            [("roots".into(), "c".into()), ("depth".into(), "2".into())]
        );
    }

    #[test]
    fn false_removes_keys_actions_and_details() {
        let (_temp, path) = config_with(
            r#"
view_files = ["base.toml"]
default_view = "base"

[keybindings]
"q" = false

[views.base]
details = false

[views.base.actions]
drop = false

[views.base.keybindings]
"x" = false
"#,
            &[("base.toml", BASE.to_string())],
        );

        let config = Config::load(Some(path)).unwrap();

        let view = config.active_view();
        assert!(view.details.is_none());
        assert_eq!(view.actions.keys().collect::<Vec<_>>(), ["pull"]);
        let mut keys: Vec<_> = view.keybindings.keys().collect();
        keys.sort();
        assert_eq!(keys, ["p", "x"]);
        assert!(matches!(view.keybindings["x"], KeyBindingConfig::Off));
        assert!(matches!(config.keybindings["q"], KeyBindingConfig::Off));
        assert!(config.keybindings.contains_key("?"));
    }

    #[test]
    fn removing_an_action_removes_its_keys() {
        let (_temp, path) = config_with(
            "view_files = [\"base.toml\"]\ndefault_view = \"base\"\n[views.base.actions]\ndrop = false\n",
            &[("base.toml", BASE.to_string())],
        );

        let config = Config::load(Some(path)).unwrap();

        let view = config.active_view();
        let keys = view.keybindings.keys().collect::<Vec<_>>();
        assert_eq!(keys, ["p"]);
    }

    #[test]
    fn a_default_action_must_exist_and_goes_with_its_action() {
        let base = format!("default_action = \"drop\"\n{BASE}");
        let load = |patch: &str| {
            let (_temp, path) = config_with(
                &format!("view_files = [\"base.toml\"]\ndefault_view = \"base\"\n{patch}"),
                &[("base.toml", base.clone())],
            );
            Config::load(Some(path))
        };
        let default = |patch: &str| load(patch).unwrap().active_view().default_action.clone();

        assert_eq!(default("").0, ["drop"]);
        assert_eq!(
            default("[views.base.actions]\ndrop = false\n"),
            Names::default()
        );
        assert_eq!(
            default("[views.base]\ndefault_action = false\n"),
            Names::default()
        );
        let error = load("[views.base]\ndefault_action = \"nope\"\n").unwrap_err();
        assert!(error.to_string().contains("default_action"), "{error}");
    }

    #[test]
    fn removing_an_action_takes_it_out_of_lists() {
        let base = format!(
            "default_action = [\"pull\", \"drop\"]\n{BASE}\"e\" = [\"drop\", \"quit\", \"pull\"]\n"
        );
        let load = |patch: &str| {
            let (_temp, path) = config_with(
                &format!("view_files = [\"base.toml\"]\ndefault_view = \"base\"\n{patch}"),
                &[("base.toml", base.clone())],
            );
            Config::load(Some(path)).map(|config| config.active_view())
        };
        let names = |view: &ViewConfig, key: &str| match view.keybindings.get(key) {
            Some(KeyBindingConfig::Named(names)) => names.0.clone(),
            _ => Vec::new(),
        };

        let view = load("[views.base.actions]\ndrop = false\n").unwrap();
        assert_eq!(view.default_action.0, ["pull"]);
        assert_eq!(names(&view, "e"), ["quit", "pull"]);

        // Left empty, the default and the key go.
        let view = load(
            "[views.base]\ndefault_action = [\"drop\"]\n\
             [views.base.keybindings]\ne = [\"drop\"]\n[views.base.actions]\ndrop = false\n",
        )
        .unwrap();
        assert_eq!(view.default_action, Names::default());
        assert!(!view.keybindings.contains_key("e"));

        // A tweak's list replaces the view's whole.
        let view = load(
            "[views.base]\ndefault_action = [\"drop\"]\n\
             [views.base.keybindings]\ne = [\"quit\", \"help\"]\n",
        )
        .unwrap();
        assert_eq!(view.default_action.0, ["drop"]);
        assert_eq!(names(&view, "e"), ["quit", "help"]);

        for (patch, why) in [
            ("default_action = []", "can't be empty"),
            ("default_action = [1]", "expected a string"),
            (
                "default_action = [\"pull\", \"quit\"]",
                "no action named `quit`",
            ),
            ("keybindings = { e = [] }", "can't be empty"),
            (
                "keybindings = { e = [\"pull\", \"nope\"] }",
                "no action named `nope`",
            ),
        ] {
            let error = format!(
                "{:#}",
                load(&format!("[views.base]\n{patch}\n")).unwrap_err()
            );
            assert!(error.contains(why), "{patch}: {error}");
        }
    }

    #[test]
    fn a_sort_needs_one_source_of_order_and_can_be_removed() {
        let base = format!(
            "default_sort = \"used\"\n{BASE}\
             [sorts.used]\nscore = \"scores\"\norder = \"desc\"\n\
             [sorts.name]\nfield = \"name\"\n"
        );
        let load = |patch: &str| {
            let (_temp, path) = config_with(
                &format!("view_files = [\"base.toml\"]\ndefault_view = \"base\"\n{patch}"),
                &[("base.toml", base.clone())],
            );
            Config::load(Some(path))
        };
        let error = |patch: &str| format!("{:#}", load(patch).unwrap_err());

        let config = load("[views.base.sorts]\nused = false\n").unwrap();
        assert_eq!(
            config.active_view().sorts.keys().collect::<Vec<_>>(),
            ["name"]
        );
        assert_eq!(config.active_view().default_sort, None);

        let both = error("[views.base.sorts.name]\nscore = \"x\"\n");
        assert!(both.contains("sorts.name"), "{both}");
        let neither = error("[views.base.sorts.size]\norder = \"desc\"\n");
        assert!(neither.contains("sorts.size"), "{neither}");
        let unknown = error("[views.base]\ndefault_sort = \"nope\"\n");
        assert!(unknown.contains("default_sort"), "{unknown}");
    }

    #[test]
    fn a_sort_with_vars_sets_vars_the_view_declares_and_nothing_else() {
        let load = |sort: &str| {
            Config::with_views(
                "",
                &[(
                    "v",
                    &format!(
                        "[vars]\ndirection = \"\"\ngrep = \"\"\nlimit = 5\n[list]\ncommand = \"true\"\nfilter_var = \"grep\"\n[sorts.oldest]\n{sort}\n"
                    ),
                )],
            )
        };
        let config = load("vars = { direction = \"--reverse\" }").unwrap();
        let SortBy::Vars(vars) = &config.active_view().sorts["oldest"].by else {
            panic!("sorts by vars");
        };
        assert_eq!(vars["direction"], "--reverse");

        for (sort, path, what) in [
            (
                "vars = { direction = \"x\" }\nfield = \"name\"",
                "views.v.sorts.oldest: ",
                "needs exactly one of `field`, `score`, or `vars`, and has `field` and `vars`",
            ),
            (
                "vars = { direction = \"x\" }\nscore = \"true\"",
                "views.v.sorts.oldest: ",
                "has `score` and `vars`",
            ),
            (
                "vars = { direction = \"x\" }\norder = \"asc\"",
                "views.v.sorts.oldest: ",
                "the list command decides",
            ),
            ("order = \"asc\"", "views.v.sorts.oldest: ", "and has none"),
            (
                "score = \" \"",
                "views.v.sorts.oldest: `score`",
                "cannot be empty",
            ),
            (
                "vars = {}",
                "views.v.sorts.oldest: `vars`",
                "at least one var",
            ),
            (
                "vars = { way = \"x\" }",
                "views.v.sorts.oldest.vars.way: ",
                "there is no var `way`; its vars are direction, grep",
            ),
            (
                "vars = { grep = \"x\" }",
                "views.v.sorts.oldest.vars.grep: ",
                "`filter_var`",
            ),
            (
                "vars = { direction = \"a\\nb\" }",
                "views.v.sorts.oldest.vars.direction: ",
                "single-line",
            ),
            (
                "vars = { direction = 1 }",
                "sorts.oldest.vars.direction",
                "expected a string",
            ),
            (
                "vars = { limit = \"all\" }",
                "views.v.sorts.oldest.vars.limit: ",
                "isn't a whole number",
            ),
        ] {
            let error = format!("{:#}", load(sort).unwrap_err());
            assert!(error.contains(path), "{path}: {error}");
            assert!(error.contains(what), "{what}: {error}");
        }
    }

    #[test]
    fn a_sort_with_vars_merges_and_is_removed_like_any_other() {
        let base = format!(
            "default_sort = \"old\"\n{BASE}\
             [sorts.old]\nvars = {{ depth = \"1\" }}\n\
             [sorts.name]\nfield = \"name\"\n\
             [sorts.used]\nscore = \"scores\"\n"
        );
        let load = |patch: &str| {
            let (_temp, path) = config_with(
                &format!("view_files = [\"base.toml\"]\ndefault_view = \"base\"\n{patch}"),
                &[("base.toml", base.clone())],
            );
            Config::load(Some(path))
        };

        let config = load("[views.base.sorts.old.vars]\nroots = \"c\"\n").unwrap();
        let SortBy::Vars(vars) = &config.active_view().sorts["old"].by else {
            panic!("sorts by vars");
        };
        assert_eq!(vars.len(), 2, "vars merge key by key: {vars:?}");

        let config = load("[views.base.sorts]\nold = false\n").unwrap();
        assert_eq!(
            config.active_view().sorts.keys().collect::<Vec<_>>(),
            ["name", "used"]
        );
        assert_eq!(config.active_view().default_sort, None);

        // Merged, a sort has both, whichever two they are.
        for (sort, own) in [("name", "`field`"), ("used", "`score`")] {
            let patch = format!("[views.base.sorts.{sort}]\nvars = {{ depth = \"1\" }}\n");
            let error = format!("{:#}", load(&patch).unwrap_err());
            assert!(
                error.contains(&format!("views.base.sorts.{sort}: ")),
                "{error}"
            );
            assert!(error.contains(&format!("has {own} and `vars`")), "{error}");
        }
    }

    #[test]
    fn details_load_visible_rows_unless_a_view_says_otherwise() {
        let load = |patch: &str| {
            let (_temp, path) = config_with(
                &format!("view_files = [\"base.toml\"]\ndefault_view = \"base\"\n{patch}"),
                &[("base.toml", BASE.to_string())],
            );
            Config::load(Some(path))
                .map(|config| config.active_view().details.clone().unwrap().load)
        };

        assert_eq!(load("").unwrap(), DetailsLoad::Visible);
        assert_eq!(
            load("[views.base.details]\nload = \"manual\"\n").unwrap(),
            DetailsLoad::Manual
        );
        for unknown in ["current", "some"] {
            let patch = format!("[views.base.details]\nload = \"{unknown}\"\n");
            assert!(load(&patch).is_err(), "{unknown}");
        }
    }

    /// A view file that runs `command`.
    fn running(command: &str) -> String {
        format!("[list]\ncommand = \"{command}\"\n")
    }

    fn open(path: &Path, view: &str) -> Result<Config> {
        Config::load_view(Some(path.to_path_buf()), Some(view))
    }

    /// A config directory with these view files, and `view` of it opened.
    fn opened(config: &str, views: &[(&str, &str)], view: &str) -> Result<Arc<ViewConfig>> {
        let files: Vec<_> = views
            .iter()
            .map(|(name, contents)| (format!("views/{name}.toml"), contents.to_string()))
            .collect();
        let files: Vec<_> = files
            .iter()
            .map(|(file, contents)| (file.as_str(), contents.clone()))
            .collect();
        let (_temp, path) = config_with(config, &files);
        Ok(open(&path, view)?.active_view())
    }

    #[test]
    fn a_view_and_its_tweak_go_over_the_base_and_its_tweak() {
        let base = "[list]\ncommand = \"true\"\n\
                    [vars]\na = 1\nb = 1\nc = 1\nd = 1\n";
        let view = "extends = \"base\"\n[vars]\nb = 3\nc = 3\nd = 3\n";
        let tweaks = "[views.base.vars]\nb = 2\nc = 2\nd = 2\n\
                      [views.base]\nempty = \"base\"\n\
                      [views.mine.vars]\nd = 4\n";

        let mine = opened(tweaks, &[("base", base), ("mine", view)], "mine").unwrap();

        let values: Vec<_> = mine.vars.values().filter_map(|v| v.as_integer()).collect();
        assert_eq!(values, [1, 3, 3, 4]);
        assert_eq!(mine.empty.as_deref(), Some("base"));
        assert_eq!(mine.name, "mine");
        assert_eq!(mine.based_on, ["base"]);
        assert_eq!(mine.origin, ViewOrigin::Yours);

        // The base's tweak is over the base's file, and under this view's.
        let view = "extends = \"base\"\n[vars]\nc = 3\n";
        let mine = opened(tweaks, &[("base", base), ("mine", view)], "mine").unwrap();
        let values: Vec<_> = mine.vars.values().filter_map(|v| v.as_integer()).collect();
        assert_eq!(values, [1, 2, 3, 4]);
    }

    #[test]
    fn views_extend_in_a_chain_and_a_built_in_can_be_extended() {
        let views = [
            ("one", "extends = \"git-repos\"\n[vars]\nmax_depth = 1\n"),
            ("two", "extends = \"one\"\n"),
        ];

        let two = opened("", &views, "two").unwrap();

        assert_eq!(two.based_on, ["one", "git-repos"]);
        assert_eq!(two.vars["max_depth"].as_integer(), Some(1));
        assert!(two.actions.contains_key("worktrees"));
        assert_eq!(two.origin, ViewOrigin::Yours);
    }

    #[test]
    fn extending_in_a_loop_shows_the_loop() {
        for (views, around) in [
            (&[("a", "extends = \"a\"\n")][..], "`a` -> `a`"),
            (
                &[("a", "extends = \"b\"\n"), ("b", "extends = \"a\"\n")],
                "`a` -> `b` -> `a`",
            ),
            (
                &[
                    ("a", "extends = \"b\"\n"),
                    ("b", "extends = \"c\"\n"),
                    ("c", "extends = \"b\"\n"),
                ],
                ": `b` -> `c` -> `b`",
            ),
        ] {
            let error = format!("{:#}", opened("", views, "a").unwrap_err());
            assert!(error.contains(around), "{around}: {error}");
        }
    }

    #[test]
    fn extends_must_name_a_view_there_is() {
        let error =
            |view: &str| format!("{:#}", opened("", &[("mine", view)], "mine").unwrap_err());

        let missing = error("extends = \"nope\"\n");
        assert!(
            missing.contains("mine.toml: views.mine.extends: there is no view `nope`")
                && missing.contains("git-repos"),
            "{missing}"
        );
        for wrong in ["1", "\"\"", "\"  \"", "[\"dirs\"]", "false"] {
            let error = error(&format!("extends = {wrong}\n"));
            assert!(
                error.contains("views.mine.extends: must be the name of a view"),
                "{wrong}: {error}"
            );
        }
        let tweaked = opened(
            "[views.mine]\nextends = \"dirs\"\n",
            &[("mine", &view_toml())],
            "mine",
        );
        let error = format!("{:#}", tweaked.unwrap_err());
        assert!(
            error.contains("config.toml: `views.mine.extends` belongs in the view's file"),
            "{error}"
        );
    }

    #[test]
    fn what_is_wrong_with_a_base_is_told_of_its_file() {
        for base in [
            "not toml [",
            "[list]\ncomand = \"true\"\n",
            "default_action = \"nope\"\n[list]\ncommand = \"true\"\n",
            "[actions]\nx = false\n[list]\ncommand = \"true\"\n",
            "",
        ] {
            let views = [("base", base), ("mine", "extends = \"base\"\n")];
            let error = format!("{:#}", opened("", &views, "mine").unwrap_err());
            assert!(error.contains("base.toml"), "{base}: {error}");
        }
    }

    #[test]
    fn a_label_and_hiding_are_not_inherited() {
        let base = "label = \"Base\"\nhidden = true\ntitle = \"Both\"\n\
                    [list]\ncommand = \"true\"\n";
        let views = [("base", base), ("mine", "extends = \"base\"\n")];

        for tweaks in ["", "[views.base]\nlabel = \"Tweaked\"\nhidden = true\n"] {
            let mine = opened(tweaks, &views, "mine").unwrap();
            assert_eq!(mine.display_label(), "mine", "{tweaks}");
            assert!(!mine.hidden, "{tweaks}");
            assert!(mine.title.is_some(), "{tweaks}");
        }
        let mine = opened(
            "[views.mine]\nlabel = \"Own\"\nhidden = true\n",
            &views,
            "mine",
        )
        .unwrap();
        assert_eq!((mine.display_label(), mine.hidden), ("Own", true));
    }

    #[test]
    fn a_view_that_extends_can_add_a_var_and_its_tweak_cannot() {
        let views = [
            ("base", "[vars]\nold = 1\n[list]\ncommand = \"true\"\n"),
            ("mine", "extends = \"base\"\n[vars]\nnew = 2\n"),
        ];

        let mine = opened("[views.mine.vars]\nold = 3\nnew = 4\n", &views, "mine").unwrap();
        assert_eq!(mine.vars.len(), 2);

        let error = opened("[views.mine.vars]\nother = 1\n", &views, "mine").unwrap_err();
        let error = format!("{error:#}");
        assert!(
            error.contains("there is no var `other`; its vars are old, new"),
            "{error}"
        );
        let error = opened("[views.base.vars]\nnew = 1\n", &views, "mine").unwrap_err();
        let error = format!("{error:#}");
        assert!(error.contains("there is no var `new`"), "{error}");
    }

    #[test]
    fn a_view_that_extends_can_remove_and_rebind_what_it_inherits() {
        let views = |own: &str| {
            let own = format!("extends = \"base\"\n{own}");
            opened("", &[("base", BASE), ("mine", &own)], "mine")
        };

        let mine =
            views("[actions]\ndrop = false\n[keybindings]\n\"<Enter>\" = \"pull\"\n").unwrap();
        assert_eq!(mine.actions.keys().collect::<Vec<_>>(), ["pull"]);
        let mut keys: Vec<_> = mine.keybindings.keys().collect();
        keys.sort();
        assert_eq!(keys, ["<Enter>", "p"]);

        let base = format!("{BASE}\"<C-a>\" = \"drop\"\n");
        let own = "extends = \"base\"\n[keybindings]\n\"<C-A>\" = \"pull\"\n";
        let mine = opened("", &[("base", &base), ("mine", own)], "mine").unwrap();
        assert!(mine.keybindings.contains_key("<C-A>"));
        assert!(!mine.keybindings.contains_key("<C-a>"));

        let error = format!("{:#}", views("[actions]\nnope = false\n").unwrap_err());
        assert!(
            error.contains("mine.toml: views.mine.actions.nope: there is no action named `nope`"),
            "{error}"
        );
        // Removed by the base, it isn't there to remove again.
        let base_tweak = "[views.base.actions]\ndrop = false\n";
        let own = "extends = \"base\"\n[actions]\ndrop = false\n";
        let error = opened(base_tweak, &[("base", BASE), ("mine", own)], "mine").unwrap_err();
        assert!(format!("{error:#}").contains("to remove"), "{error:#}");
    }

    #[test]
    fn a_view_opened_by_path_finds_what_it_extends_beside_it() {
        let (temp, path) = config_with(
            "",
            &[
                ("elsewhere/adhoc.toml", "extends = \"base\"\n".into()),
                ("elsewhere/base.toml", running("beside")),
                ("views/base.toml", running("listed")),
            ],
        );
        let file = temp.path().join("elsewhere/adhoc.toml");

        let config = open(&path, file.to_str().unwrap()).unwrap();

        assert_eq!(config.active_view().list.command, "beside");
    }

    #[test]
    fn a_tweak_can_turn_off_the_question_of_a_built_in_action() {
        let (_temp, path) = config_dir("[views.git-worktrees.actions.remove]\nconfirm = false\n");

        let config = Config::load(Some(path)).unwrap();
        let view = config.open("git-worktrees").unwrap();

        assert_eq!(shell(&view.actions["remove"]).confirm, None);
        assert!(shell(&view.actions["remove_branch"]).confirm.is_some());
    }

    #[test]
    fn mistakes_in_a_view_are_errors() {
        let error = |toml: &str| {
            let (_temp, path) = config_dir(&format!("default_view = \"git-repos\"\n{toml}"));
            format!("{:#}", Config::load(Some(path)).unwrap_err())
        };

        let setting = error("[views.git-repos.keybinding]\n\"g\" = \"quit\"\n");
        assert!(setting.contains("keybinding"), "{setting}");
        assert!(error("[[views]]\nname = \"old\"\n").contains("[views.NAME]"));
        assert!(error("[views.git-repos]\nname = \"other\"\n").contains("takes its name"));
        assert!(error("[views.git-repos.vars]\nPATH = \"x\"\n").contains("vars.PATH"));
        assert!(error("[views.git-repos.vars]\ndirs = { a = 1 }\n").contains("vars.dirs"));
    }

    #[test]
    fn changes_in_the_config_apply_to_the_view_of_that_name() {
        let (_temp, path) = config_with(
            "[views.mine.list]\ncommand = \"changed\"\n",
            &[("views/mine.toml", running("written"))],
        );

        assert_eq!(
            open(&path, "mine").unwrap().active_view().list.command,
            "changed"
        );
        // It isn't added to other views, or an error there.
        let dirs = open(&path, "dirs").unwrap().active_view();
        assert_eq!(dirs.name, "dirs");
        assert_ne!(dirs.list.command, "changed");
    }

    #[test]
    fn the_built_in_themes_are_there_without_any_config() {
        let (_temp, path) = config_with("", &[]);
        let config = Config::load(Some(path)).unwrap();

        assert_eq!(config.theme_name(), "default");
        let names: Vec<&String> = config.themes.keys().collect();
        assert_eq!(
            names,
            [
                "catppuccin-frappe",
                "catppuccin-latte",
                "catppuccin-macchiato",
                "catppuccin-mocha",
                "default"
            ]
        );
        assert_eq!(config.themes["default"].label.as_deref(), Some("Default"));
        assert_eq!(
            config.themes["catppuccin-mocha"].label.as_deref(),
            Some("Catppuccin Mocha")
        );
    }

    #[test]
    fn theme_files_add_themes_and_the_config_changes_them() {
        let (_temp, path) = config_with(
            "theme = \"mine\"\n[themes.mine.classes]\nwarning = \"magenta\"\n",
            &[
                (
                    "themes/mine.toml",
                    "[themes.mine]\nlabel = \"Mine\"\n\
                     [themes.mine.classes]\nerror = \"green\"\nwarning = \"blue\"\n\
                     [themes.other.classes]\nerror = \"cyan\"\n"
                        .into(),
                ),
                (
                    "themes/catppuccin.toml",
                    "[themes.catppuccin-mocha.classes]\nerror = \"white\"\n".into(),
                ),
            ],
        );
        let config = Config::load(Some(path)).unwrap();

        assert_eq!(config.theme_name(), "mine");
        // The config is laid over the file, which is laid over the built-in.
        assert_eq!(config.themes["mine"].label.as_deref(), Some("Mine"));
        assert_eq!(config.themes["mine"].classes["error"], "green");
        assert_eq!(config.themes["mine"].classes["warning"], "magenta");
        assert!(config.themes.contains_key("other"));
        let mocha = &config.themes["catppuccin-mocha"];
        assert_eq!(mocha.classes["error"], "white");
        assert_eq!(mocha.classes["warning"], "yellow");
        assert_eq!(mocha.palette["base"], "#1e1e2e");
        assert_eq!(mocha.label.as_deref(), Some("Catppuccin Mocha"));
    }

    #[test]
    fn a_theme_label_can_be_overridden_in_the_config() {
        let (_temp, path) = config_with("[themes.catppuccin-mocha]\nlabel = \"Mocha Dark\"\n", &[]);
        let config = Config::load(Some(path)).unwrap();
        let mocha = &config.themes["catppuccin-mocha"];
        assert_eq!(mocha.label.as_deref(), Some("Mocha Dark"));
        assert_eq!(mocha.display_label("catppuccin-mocha"), "Mocha Dark");
    }

    #[test]
    fn a_blank_theme_label_behaves_as_unset() {
        let (_temp, path) = config_with(
            "[themes.blank]\nlabel = \"   \"\n[themes.blank.classes]\nerror = \"red\"\n\
             [themes.catppuccin-mocha]\nlabel = \"\"\n",
            &[],
        );
        let config = Config::load(Some(path)).unwrap();

        let blank = &config.themes["blank"];
        assert_eq!(blank.label, None);
        assert_eq!(blank.display_label("blank"), "blank");
        // A blank tweak doesn't erase the built-in theme's own label.
        let mocha = &config.themes["catppuccin-mocha"];
        assert_eq!(mocha.display_label("catppuccin-mocha"), "Catppuccin Mocha");
    }

    #[test]
    fn a_blank_sort_label_behaves_as_unset() {
        let config = Config::with_views("", &[("v", "[list]\ncommand = \"true\"\n[sorts.empty]\nfield = \"name\"\nlabel = \"\"\n[sorts.spaces]\nfield = \"name\"\nlabel = \"   \"\n[sorts.named]\nfield = \"name\"\nlabel = \"A to Z\"\n")])
        .unwrap();
        let view = config.active_view();
        let sorts = &view.sorts;
        assert_eq!(sorts["empty"].display_label("empty"), "empty");
        assert_eq!(sorts["spaces"].display_label("spaces"), "spaces");
        assert_eq!(sorts["named"].display_label("named"), "A to Z");
    }

    #[test]
    fn a_theme_has_a_label_its_classes_and_a_palette_and_nothing_else() {
        let (_temp, path) = config_with(
            "[themes.mine]\nlabel = \"Mine\"\n[themes.mine.classes]\nerror = \"red\"\n\
             [themes.mine.palette]\nred = \"#ff0000\"\n",
            &[],
        );
        let config = Config::load(Some(path)).unwrap();
        assert_eq!(config.themes["mine"].label.as_deref(), Some("Mine"));
        assert_eq!(config.themes["mine"].classes["error"], "red");
        assert_eq!(config.themes["mine"].palette["red"], "#ff0000");

        // A class left directly on the theme, or any other key, is refused.
        for bad in [
            "[themes.bad]\ncurrent = \"red\"\n",
            "[themes.bad]\nunknown = \"red\"\n",
            "[themes.bad.classes]\ncurrent = \"red\"\n[themes.bad.extra]\nx = \"y\"\n",
        ] {
            let (_temp, path) = config_with(bad, &[]);
            assert!(Config::load(Some(path)).is_err(), "accepted: {bad}");
        }
    }

    #[test]
    fn a_theme_that_does_not_exist_is_an_error() {
        let (_temp, path) = config_with("theme = \"nope\"\n", &[]);
        let error = format!("{:#}", Config::load(Some(path)).unwrap_err());
        assert!(error.contains("there is no theme `nope`"), "{error}");
        assert!(error.contains("catppuccin-mocha"), "{error}");

        let (_temp, path) = config_with("", &[]);
        let mut config = Config::load(Some(path)).unwrap();
        assert!(config.use_theme("nope").is_err());
        config.use_theme("catppuccin-latte").unwrap();
        assert_eq!(config.theme_name(), "catppuccin-latte");
    }

    #[test]
    fn saving_the_theme_replaces_the_value_and_keeps_comments_and_layout() {
        let before = "# My Portal config\n\
                      border = \"rounded\" # keep this comment\n\
                      theme = \"catppuccin-latte\" # old choice\n\
                      \n\
                      # Keys below.\n\
                      [keybindings]\n\
                      \"q\" = \"quit\"\n";
        let (_temp, path) = config_dir(before);
        let mut config = Config::load(Some(path.clone())).unwrap();

        config.save_theme("catppuccin-mocha").unwrap();

        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            before.replace("catppuccin-latte", "catppuccin-mocha")
        );
        assert_eq!(config.theme_name(), "catppuccin-mocha");
    }

    #[test]
    fn saving_the_theme_adds_the_key_before_the_first_table() {
        let before = "# My Portal config\n\
                      border = \"rounded\"\n\
                      \n\
                      # Keys below.\n\
                      [keybindings]\n\
                      \"q\" = \"quit\"\n";
        let (_temp, path) = config_dir(before);
        let mut config = Config::load(Some(path.clone())).unwrap();

        config.save_theme("catppuccin-mocha").unwrap();

        let after = std::fs::read_to_string(&path).unwrap();
        let theme_at = after
            .find("theme = \"catppuccin-mocha\"")
            .unwrap_or_else(|| panic!("missing theme in:\n{after}"));
        let table_at = after.find("[keybindings]").unwrap();
        assert!(
            theme_at < table_at,
            "theme should be before the table:\n{after}"
        );
        assert!(after.contains("# My Portal config\nborder = \"rounded\"\n"));
        assert!(after.contains("# Keys below.\n[keybindings]"));
    }

    #[test]
    fn saving_the_theme_creates_a_missing_config() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config.toml");

        write_theme(&path, "catppuccin-mocha").unwrap();

        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "theme = \"catppuccin-mocha\"\n"
        );
    }

    #[test]
    fn saving_the_theme_refuses_a_config_that_does_not_parse() {
        let (_temp, path) = config_dir("");
        let mut config = Config::load(Some(path.clone())).unwrap();
        let broken = "theme = \"unclosed\n";
        std::fs::write(&path, broken).unwrap();

        let error = config.save_theme("catppuccin-mocha").unwrap_err();

        assert!(format!("{error:#}").contains("parsing config"), "{error:#}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
        assert_eq!(config.theme_name(), "default");
    }

    #[cfg(unix)]
    #[test]
    fn saving_the_theme_writes_through_a_symlink() {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir().unwrap();
        let real_dir = temp.path().join("dotfiles");
        std::fs::create_dir(&real_dir).unwrap();
        let real = real_dir.join("config.toml");
        std::fs::write(&real, "border = \"top\"\n").unwrap();
        let link = temp.path().join("config.toml");
        symlink(&real, &link).unwrap();
        let mut config = Config::load(Some(link.clone())).unwrap();

        config.save_theme("catppuccin-mocha").unwrap();

        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            std::fs::read_to_string(&real).unwrap(),
            "border = \"top\"\ntheme = \"catppuccin-mocha\"\n"
        );
    }

    #[test]
    fn a_cli_theme_is_marked_only_when_the_config_does_not_say_it() {
        let (_temp, path) = config_dir("theme = \"catppuccin-latte\"\n");
        let mut config = Config::load(Some(path)).unwrap();
        assert!(!config.theme_from_cli);

        config.use_theme("catppuccin-mocha").unwrap();
        assert!(config.theme_from_cli);

        let (_temp, path) = config_dir("theme = \"catppuccin-mocha\"\n");
        let mut config = Config::load(Some(path)).unwrap();
        config.use_theme("catppuccin-mocha").unwrap();
        assert!(!config.theme_from_cli);
    }

    #[test]
    fn a_theme_file_holds_themes_and_nothing_else() {
        let (_temp, path) = config_with(
            "",
            &[("themes/odd.toml", "[views.x]\nname = \"x\"\n".into())],
        );
        let error = format!("{:#}", Config::load(Some(path)).unwrap_err());
        assert!(error.contains("odd.toml"), "{error}");
    }

    #[test]
    fn an_empty_config_starts_on_dirs_whatever_is_installed() {
        let (_temp, path) = config_with(
            "[themes.default.classes]\nheader = \"red\"\n",
            &[("views/aaa.toml", view_toml())],
        );

        let config = Config::load(Some(path)).unwrap();

        assert_eq!(config.active_view().name, "dirs");
        let default = &config.themes["default"].classes;
        assert_eq!(default["header"], "red");
        // The rest of the built-in theme is still there.
        assert_eq!(default["current"], "on 237");
        assert_eq!(
            config.available().unwrap(),
            [
                "aaa",
                "brew",
                "dirs",
                "file-system",
                "git-repos",
                "npm-global",
                "ssh"
            ]
        );
    }

    #[test]
    fn a_view_file_replaces_the_built_in_of_the_same_name() {
        let (_temp, path) = config_with("", &[("views/dirs.toml", running("mine"))]);

        let config = Config::load(Some(path)).unwrap();

        assert_eq!(config.active_view().list.command, "mine");
        assert!(
            config.active_view().sorts.is_empty(),
            "nothing is merged in"
        );
    }

    #[test]
    fn available_entries_say_which_views_are_yours_and_which_are_built_in() {
        let (_temp, path) = config_with(
            "",
            &[
                ("views/mine.toml", running("here")),
                ("views/dirs.toml", running("mine")),
            ],
        );
        let config = Config::load(Some(path)).unwrap();

        let entries: BTreeMap<String, ViewOrigin> = config
            .available_entries()
            .unwrap()
            .into_iter()
            .map(|entry| (entry.name, entry.origin))
            .collect();
        assert_eq!(entries["mine"], ViewOrigin::Yours);
        assert_eq!(
            entries["dirs"],
            ViewOrigin::Yours,
            "your file replaces the built-in"
        );
        assert_eq!(entries["git-repos"], ViewOrigin::Builtin);
        assert_eq!(entries.len(), 10, "a shadowed built-in appears once");
    }

    #[test]
    fn only_the_opened_file_is_read() {
        let (_temp, path) = config_with("", &[("views/broken.toml", "not toml [".into())]);

        let config = Config::load(Some(path)).unwrap();

        let error = format!("{:#}", config.open("broken").unwrap_err());
        assert!(error.contains("broken.toml"), "{error}");
    }

    #[test]
    fn what_an_empty_view_says_can_be_overridden_or_blanked_in_the_config() {
        let said = |tweak: &str| {
            let (_temp, path) = config_with(tweak, &[]);
            let view = Config::load(Some(path)).unwrap().open("brew").unwrap();
            view.empty.clone()
        };
        assert_eq!(said("").as_deref(), Some("Everything is up to date"));
        assert_eq!(
            said("[views.brew]\nempty = \"Nothing to do\"\n").as_deref(),
            Some("Nothing to do")
        );
        assert_eq!(said("[views.brew]\nempty = \"  \"\n"), None);
    }

    #[test]
    fn a_view_is_listed_by_its_label_else_its_name() {
        let (_temp, path) = config_with(
            "",
            &[
                (
                    "views/labelled.toml",
                    "label = \"Labelled\"\n".to_string() + &view_toml(),
                ),
                ("views/plain.toml", view_toml()),
                ("views/broken.toml", "not toml [".into()),
            ],
        );
        let config = Config::load(Some(path)).unwrap();

        let labels = labels(&config);
        assert_eq!(labels["labelled"], "Labelled");
        assert_eq!(labels["plain"], "plain");
        assert_eq!(labels["broken"], "broken", "a broken file keeps its name");
        assert_eq!(labels["dirs"], "Directories", "built-ins are read too");
        assert_eq!(labels["git-repos"], "Repositories");
    }

    #[test]
    fn a_blank_view_label_behaves_as_unset() {
        let (_temp, path) = config_with(
            "",
            &[
                (
                    "views/empty.toml",
                    "label = \"\"\n".to_string() + &view_toml(),
                ),
                (
                    "views/spaces.toml",
                    "label = \"   \"\n".to_string() + &view_toml(),
                ),
            ],
        );
        let config = Config::load(Some(path)).unwrap();

        let labels = labels(&config);
        assert_eq!(labels["empty"], "empty");
        assert_eq!(labels["spaces"], "spaces");
    }

    #[test]
    fn a_title_that_is_wrong_for_the_defaults_is_refused_when_the_view_is_read() {
        let load = |title: &str| {
            let view = format!(
                "title = '{title}'\n[vars]\nroot = \".\"\nskip = [\"a\"]\n[list]\ncommand = \"true\"\n"
            );
            Config::with_views("", &[("v", &view)])
        };
        for title in ["Text with {curlies} in it", "{vars.root}", "{null == null}"] {
            assert!(load(title).is_ok(), "{title}");
        }
        for (title, what) in [
            ("{item.name}", "there is no variable `item`; use `vars`"),
            ("{view.name}", "there is no variable `view`; use `vars`"),
            ("{vars.root +}", "Syntax error"),
            ("{nope(vars.root)}", "there is no function `nope`"),
            ("{vars.rot}", "No such key: rot"),
            ("{null}", "gave no value (`null`)"),
            ("{vars.skip}", "must give text or a number"),
            ("{vars}", "must give text or a number"),
        ] {
            let error = format!("{:#}", load(title).unwrap_err());
            assert!(error.contains("views.v.title: "), "{title}: {error}");
            assert!(error.contains(what), "{title}: {error}");
        }
    }

    #[test]
    fn a_config_overlay_title_is_the_views_title() {
        let (_temp, path) = config_with(
            "default_view = \"mine\"\n[views.mine]\ntitle = \"Overlaid\"\n",
            &[(
                "views/mine.toml",
                "title = \"Its own\"\n".to_string() + &view_toml(),
            )],
        );
        let config = Config::load(Some(path)).unwrap();

        let title = config.active_view().title.clone().unwrap();
        assert_eq!(title.source(), "Overlaid");
    }

    #[test]
    fn a_config_overlay_label_is_the_views_label() {
        let (_temp, path) = config_with(
            "[views.mine]\nlabel = \"Overlaid\"\n",
            &[("views/mine.toml", view_toml())],
        );
        let config = Config::load(Some(path)).unwrap();

        let labels = labels(&config);
        assert_eq!(labels["mine"], "Overlaid");
        assert_eq!(config.open("mine").unwrap().display_label(), "Overlaid");
    }

    #[test]
    fn a_label_must_be_text_and_unknown_keys_are_refused() {
        let error = |line: &str| {
            let (_temp, path) = config_with(
                "default_view = \"mine\"\n",
                &[("views/mine.toml", format!("{line}\n{}", view_toml()))],
            );
            format!("{:#}", Config::load(Some(path)).unwrap_err())
        };

        let label = error("label = 3");
        assert!(label.contains("views.mine.label"), "{label}");
        let other = error("other = \"x\"");
        assert!(other.contains("unknown field `other`"), "{other}");
    }

    #[test]
    fn an_unknown_view_names_the_ones_there_are() {
        let (_temp, path) = config_with("", &[("views/mine.toml", view_toml())]);

        let error = format!("{:#}", open(&path, "nope").unwrap_err());

        assert!(
            error.contains("`nope`") && error.contains("mine"),
            "{error}"
        );
    }

    #[test]
    fn a_view_opens_by_path() {
        let (temp, path) = config_with("", &[("elsewhere/adhoc.toml", running("written"))]);
        let file = temp.path().join("elsewhere/adhoc.toml");

        let config = open(&path, file.to_str().unwrap()).unwrap();

        assert_eq!(config.active_view().name, "adhoc");
        assert_eq!(config.active_view().list.command, "written");
    }

    #[test]
    fn a_view_opened_by_path_finds_its_neighbors_before_any_other() {
        let (temp, path) = config_with(
            "",
            &[
                ("elsewhere/adhoc.toml", view_toml()),
                ("elsewhere/git-branches.toml", running("beside")),
                ("elsewhere/mine.toml", running("beside")),
                ("views/mine.toml", running("listed")),
                ("views/other.toml", running("listed")),
            ],
        );
        let file = temp.path().join("elsewhere/adhoc.toml");

        let config = open(&path, file.to_str().unwrap()).unwrap();

        for (name, command) in [
            ("git-branches", "beside"),
            ("mine", "beside"),
            ("other", "listed"),
        ] {
            assert_eq!(config.open(name).unwrap().list.command, command, "{name}");
        }
        // The folder isn't listed, so its other views don't turn up in lists.
        let names = config.available().unwrap();
        assert!(!names.contains(&"adhoc".to_string()), "{names:?}");
    }

    #[test]
    fn a_default_view_path_is_relative_to_the_config() {
        let (_temp, path) = config_with(
            "default_view = \"elsewhere/adhoc.toml\"\n",
            &[("elsewhere/adhoc.toml", view_toml())],
        );

        let config = Config::load(Some(path)).unwrap();
        assert_eq!(config.active_view().name, "adhoc");
    }

    #[test]
    fn view_files_says_where_to_look_and_the_first_match_wins() {
        let (_temp, path) = config_with(
            "view_files = [\"mine/*.toml\", \"team/*.toml\", \"one.toml\"]\n",
            &[
                ("mine/shared.toml", running("mine")),
                ("team/shared.toml", running("team")),
                ("team/deploys.toml", view_toml()),
                ("views/unlisted.toml", view_toml()),
                ("one.toml", view_toml()),
            ],
        );

        let config = open(&path, "shared").unwrap();

        assert_eq!(config.active_view().list.command, "mine");
        assert_eq!(
            config.available().unwrap(),
            [
                "brew",
                "deploys",
                "dirs",
                "file-system",
                "git-repos",
                "npm-global",
                "one",
                "shared",
                "ssh"
            ]
        );
    }

    #[test]
    fn view_files_entries_that_cannot_be_searched_are_errors() {
        let error = |view_files: &str| {
            let (_temp, path) = config_dir(&format!("view_files = {view_files}\n"));
            format!("{:#}", Config::load(Some(path)).unwrap_err())
        };

        assert!(error("[\"builtin:repos\"]").contains("remove `builtin:repos`"));
        assert!(error("[\"missing.toml\"]").contains("missing.toml"));
    }

    #[test]
    fn a_named_config_file_must_exist() {
        let temp = tempfile::tempdir().unwrap();

        let error = Config::load(Some(temp.path().join("nope.toml"))).unwrap_err();

        assert!(error.to_string().contains("does not exist"));
    }

    #[test]
    fn a_view_without_a_table_shows_names() {
        let config = Config::with_views("", &[("plain", &view_toml())]).unwrap();

        let view = config.active_view();
        let table = &view.table;
        assert!(!table.show_header);
        let mut item = crate::item::Item::new("a");
        item.set_value("name", serde_json::Value::from("alpha"));
        assert_eq!(cell(&table.columns[0], &item), ["alpha"]);
    }

    #[test]
    fn wildcards_match_within_a_name() {
        assert!(wildcard_match("*.toml", "a.toml"));
        assert!(wildcard_match("a-*-z*", "a-mid-zed"));
        assert!(!wildcard_match("*.toml", "a.toml.bak"));
        assert!(!wildcard_match("a*a", "a"));
    }

    #[test]
    fn views_need_a_list_command() {
        let error = Config::with_views("", &[("empty", "")]).unwrap_err();
        assert!(error.to_string().contains("list.command"));
    }

    #[test]
    fn delimited_lists_require_a_schema_and_key() {
        let error = |more: &str| {
            let view = format!("[list]\ncommand = \"printf item\"\nformat = \"tsv\"\n{more}\n");
            format!(
                "{:#}",
                Config::with_views("", &[("packages", &view)]).unwrap_err()
            )
        };

        assert!(error("key_field = \"id\"").contains("fields"));
        assert!(error("fields = [\"id\", \"name\"]").contains("key_field"));
    }

    #[test]
    fn jsonl_lists_require_a_key_field() {
        let view = "[list]\ncommand = \"printf item\"\nformat = \"jsonl\"\n";
        let error = Config::with_views("", &[("packages", view)]).unwrap_err();
        assert!(format!("{error:#}").contains("key_field"));
    }

    #[test]
    fn defaults_toml_passes_validation() {
        assert!(Config::from_str(include_str!("../config/defaults.toml")).is_ok());
    }

    #[test]
    fn npm_global_outdated_example_passes_validation() {
        let view = shipped("npm-global");
        assert_eq!(view.name, "npm-global");
        assert_eq!(view.list.format, jsonl_by("id"));
        assert_eq!(shell(&view.actions["upgrade"]).refresh, Refresh::List);
    }

    #[test]
    fn brew_view_upgrades_and_opens_release_notes() {
        let view = shipped("brew");
        assert_eq!(view.name, "brew");
        assert_eq!(view.list.format, jsonl_by("id"));
        for name in ["upgrade", "upgrade_all"] {
            assert_eq!(shell(&view.actions[name]).refresh, Refresh::List, "{name}");
        }
        assert_eq!(view.default_action.0, ["release_notes"]);
    }

    #[test]
    fn ssh_view_connects_by_default_and_hides_the_usual_port() {
        let view = shipped("ssh");
        assert_eq!(view.label.as_deref(), Some("SSH hosts"));
        assert_eq!(view.default_action.0, ["connect"]);
        assert_eq!(view.search_fields, ["name"]);
        assert!(view.details.is_some());

        let port = view.table.columns.last().unwrap();
        let mut item = crate::item::Item::new("web");
        assert_eq!(cell(port, &item), [""]);
        item.set_value("port", serde_json::Value::from("22"));
        assert_eq!(cell(port, &item), [""]);
        item.set_value("port", serde_json::Value::from("2222"));
        assert_eq!(cell(port, &item), ["2222"]);
    }

    #[test]
    fn embedded_repo_view_defines_its_details_and_actions() {
        let view = shipped("git-repos");
        assert_eq!(view.name, "git-repos");
        assert_eq!(view.list.format, jsonl_by("id"));
        assert_eq!(view.table.columns.len(), 6);
        assert!(view.details.is_some());
        for name in ["fetch", "fetch_all", "pull", "pull_all", "lazygit", "yazi"] {
            assert_eq!(
                shell(&view.actions[name]).refresh,
                Refresh::Details,
                "{name}"
            );
        }
    }

    #[test]
    fn view_keys_can_name_a_view_action_or_a_built_in() {
        let config = |keys: &str| {
            Config::with_views(
                "",
                &[(
                    "v",
                    &format!(
                        "[list]\ncommand = \"true\"\n[actions]\nact = {{ run = \"x\" }}\n[keybindings]\n{keys}\n"
                    ),
                )],
            )
        };
        assert!(config(r#""a" = "act""#).is_ok());
        assert!(config(r#""q" = "quit""#).is_ok());
        let error = |keys: &str| format!("{:#}", config(keys).unwrap_err());
        assert!(error(r#""x" = "nothing""#).contains("no action"));
        assert!(error(r#""<Nope>" = "quit""#).contains("not a key"));
    }

    #[test]
    fn view_files_cannot_change_global_settings() {
        for setting in ["border = \"full\"", "[themes.mine]\nlabel = \"x\""] {
            let view = format!("{setting}\n{}", view_toml());
            let error = Config::with_views("", &[("v", &view)]).unwrap_err();
            let name = setting.trim_start_matches('[').split([' ', '.']).next();
            assert!(
                format!("{error:#}").contains(&format!("unknown field `{}`", name.unwrap())),
                "{error:#}"
            );
        }
    }

    #[test]
    fn action_options_are_checked_against_the_view() {
        let config = |action: &str| {
            Config::with_views(
                "",
                &[(
                    "listed",
                    &format!(
                        r#"
[list]
command = "true"

[table]
show_header = false

[actions]
act = {action}
"#
                    ),
                )],
            )
        };
        let error = |action| format!("{:#}", config(action).unwrap_err());

        for run_on in ["current", "selected", "selected_or_current", "matching"] {
            for mode in ["foreground", "background"] {
                let action = format!(r#"{{ run = "x", mode = "{mode}", run_on = "{run_on}" }}"#);
                assert!(config(&action).is_ok(), "{action}");
            }
        }
        assert!(config(r#"{ run = "x", mode = "handoff", run_on = "current" }"#).is_ok());
        assert!(config(r#"{ run = "x", unselect = true }"#).is_ok());
        assert!(error(r#"{ run = "x", unselect = "yes" }"#).contains("unselect"));
        for run_on in ["selected", "selected_or_current", "matching"] {
            let action = format!(r#"{{ run = "x", mode = "handoff", run_on = "{run_on}" }}"#);
            let error = format!("{:#}", config(&action).unwrap_err());
            assert!(error.contains("takes one row"), "{error}");
        }
        assert!(error(r#"{ run = "x", refresh = "details" }"#).contains("requires `details`"));
        assert!(error(r#"{ run = "x", refresh = "rows" }"#).contains("refresh"));
    }

    #[test]
    fn a_command_in_any_mode_takes_the_settings_of_every_mode() {
        let load = |config: &str, settings: &str| {
            Config::with_views(
                config,
                &[("v", &format!("[list]\ncommand = \"true\"\n{settings}\n"))],
            )
            .map(|_| ())
            .map_err(|error| format!("{error:#}"))
        };
        for mode in ["foreground", "background", "handoff"] {
            let settings =
                format!("mode = \"{mode}\", foreground_pause = true, background_limit = 4");
            let action = format!("[actions]\nact = {{ run = \"x\", {settings} }}");
            let key = format!("[keybindings]\nz = {{ run = \"x\", {settings} }}");
            for (config, view) in [("", &action), ("", &key), (key.as_str(), &String::new())] {
                assert_eq!(load(config, view), Ok(()), "{config}{view}");
            }
        }
        // More than there can be turns for is as good as no limit.
        let huge = "[actions]\n\
                    act = { run = \"x\", mode = \"background\", background_limit = 9223372036854775807 }";
        assert_eq!(load("", huge), Ok(()));
    }

    #[test]
    fn no_command_takes_a_background_limit_of_0() {
        let load = |config: &str, settings: &str| {
            Config::with_views(
                config,
                &[("v", &format!("[list]\ncommand = \"true\"\n{settings}\n"))],
            )
            .map(|_| ())
            .map_err(|error| format!("{error:#}"))
        };
        for mode in ["foreground", "background", "handoff"] {
            let settings = format!("mode = \"{mode}\", background_limit = 0");
            let action = format!("[actions]\nact = {{ run = \"x\", {settings} }}");
            let key = format!("[keybindings]\nz = {{ run = \"x\", {settings} }}");
            for (config, view, path) in [
                ("", action.as_str(), "views.v.actions.act"),
                ("", key.as_str(), "views.v.keybindings.z"),
                (key.as_str(), "", "keybindings.z"),
            ] {
                let error = load(config, view).unwrap_err();
                assert!(
                    error.contains(path) && error.contains("`background_limit`"),
                    "{error}"
                );
            }
        }
    }

    #[test]
    fn an_action_that_runs_no_command_takes_neither_setting() {
        for other in ["view = \"v\"", "copy = \"x\""] {
            for setting in ["foreground_pause = false", "background_limit = 1"] {
                let error = Config::with_views("", &[("v", &format!("[list]\ncommand = \"true\"\n[actions]\nact = {{ {other}, {setting} }}\n"))])
                .map(|_| ())
                .unwrap_err();
                let name = setting.split(' ').next().unwrap();
                assert!(
                    format!("{error:#}").contains(&format!("`{name}`")),
                    "{error:#}"
                );
            }
        }
    }

    #[test]
    fn a_tweak_of_the_mode_alone_moves_a_built_in_action() {
        for (view, action, mode, moved) in [
            ("git-repos", "fetch", "foreground", ShellMode::Foreground),
            ("brew", "upgrade", "background", ShellMode::Background),
        ] {
            let (_temp, path) = config_dir(&format!(
                "default_view = \"{view}\"\n[views.{view}.actions]\n\
                 {action} = {{ mode = \"{mode}\" }}\n"
            ));
            let config = Config::load(Some(path)).unwrap();
            assert_eq!(shell(&config.active_view().actions[action]).mode, moved);
        }
    }

    #[test]
    fn the_names_view_files_used_to_use_are_refused() {
        let load = |settings: &str| {
            Config::with_views(
                "",
                &[("v", &format!("[list]\ncommand = \"true\"\n{settings}\n"))],
            )
            .map(|_| ())
            .map_err(|error| format!("{error:#}"))
        };
        let action = |setting: &str| {
            load(&format!(
                "[actions]\nact = {{ run = \"x\", mode = \"background\", {setting} }}"
            ))
        };

        let refused = |result: std::result::Result<(), String>, why: &str| {
            let error = result.unwrap_err();
            assert!(error.contains(why), "{why}: {error}");
        };

        refused(
            load("[source]\ncommand = \"true\""),
            "unknown field `source`",
        );
        refused(
            load("[sorts.used]\ncommand = \"scores\""),
            "unknown field `command`",
        );
        refused(
            load("[details]\ncommand = \"x\"\nload = \"selected\""),
            "unknown variant `selected`",
        );
        refused(action("all = true"), "unknown field `all`");
        refused(action("parallel = 2"), "unknown field `parallel`");
        refused(action("pause = true"), "unknown field `pause`");
        refused(action("refresh = true"), "not true");
    }

    #[test]
    fn the_config_can_turn_off_what_an_action_inherits() {
        let file = "[list]\ncommand = \"true\"\n\
                    [actions]\n\
                    act = { run = \"x\", mode = \"background\", run_on = \"matching\", refresh = \"list\" }\n";
        let (_temp, path) = config_with(
            "view_files = [\"base.toml\"]\ndefault_view = \"base\"\n\
             [views.base.actions.act]\nrun_on = \"current\"\nrefresh = false\n",
            &[("base.toml", file.to_string())],
        );
        let config = Config::load(Some(path)).unwrap();
        let view = config.active_view();
        let act = shell(&view.actions["act"]);
        assert_eq!((act.run_on, act.refresh), (RunOn::Current, Refresh::None));
    }

    // ── copy actions ────────────────────────────────────────────────

    const COPY: &str = r#"
[list]
command = "true"

[vars]
prefix = "refs/heads/"

[actions]
copy_branch = { copy = '{item.branch}', help = "Copy branch" }
copy_literal = { copy = "main" }
copy_with_vars = { copy = '{vars.prefix + item.id}' }
"#;

    #[test]
    fn an_action_can_copy_a_literal_or_an_expression_with_optional_help() {
        let config = Config::with_views("", &[("listed", COPY)]).unwrap();
        let view = config.active_view();
        let ActionKind::Copy(branch) = &view.actions["copy_branch"].kind else {
            panic!("`copy_branch` copies a value");
        };
        assert_eq!(branch.source(), "{item.branch}");

        let ActionKind::Copy(literal) = &view.actions["copy_literal"].kind else {
            panic!("`copy_literal` copies a value");
        };
        assert_eq!(literal.source(), "main");
        assert_eq!(view.actions["copy_literal"].help, None);

        assert!(matches!(
            &view.actions["copy_with_vars"].kind,
            ActionKind::Copy(copy) if copy.source() == "{vars.prefix + item.id}"
        ));
        assert_eq!(
            view.actions["copy_branch"].help.as_deref(),
            Some("Copy branch")
        );
    }

    #[test]
    fn a_copy_expression_must_compile_and_names_the_action() {
        let error = |action: &str| {
            Config::with_views(
                "",
                &[(
                    "v",
                    &format!("[list]\ncommand = \"true\"\n[actions]\ncopy_branch = {action}\n"),
                )],
            )
            .map(|_| ())
            .map_err(|error| format!("{error:#}"))
        };

        assert!(error(r"{ copy = '{item.branch}' }").is_ok());
        assert!(error(r#"{ copy = "a literal" }"#).is_ok());

        let broken = error(r"{ copy = '{item.branch +}' }").unwrap_err();
        assert!(
            broken.contains("views.v.actions.copy_branch.copy"),
            "{broken}"
        );

        let unknown = error(r"{ copy = '{row.branch}' }").unwrap_err();
        assert!(
            unknown.contains("views.v.actions.copy_branch.copy"),
            "{unknown}"
        );
        assert!(
            unknown.contains("no variable `row`; use `item`, `vars` and `view`"),
            "{unknown}"
        );

        let empty = error(r#"{ copy = "  " }"#).unwrap_err();
        assert!(empty.contains("views.v.actions.copy_branch"), "{empty}");
        assert!(empty.contains("cannot be empty"), "{empty}");
    }

    #[test]
    fn copy_is_exclusive_with_run_and_view_and_rejects_their_options() {
        let error = |action: &str| {
            Config::with_views(
                "",
                &[(
                    "v",
                    &format!("[list]\ncommand = \"true\"\n[actions]\nact = {action}\n"),
                )],
            )
            .map(|_| ())
            .map_err(|error| format!("{error:#}"))
        };

        let with_run = error(r#"{ run = "x", copy = "y" }"#).unwrap_err();
        assert!(with_run.contains("exclusive"), "{with_run}");
        let with_view = error(r#"{ view = "v", copy = "y" }"#).unwrap_err();
        assert!(with_view.contains("exclusive"), "{with_view}");
        let none = error("{}").unwrap_err();
        assert!(none.contains("copy"), "{none}");

        for option in [
            r#"mode = "foreground""#,
            r#"refresh = "list""#,
            r#"run_on = "current""#,
            r#"confirm = "Sure?""#,
            "unselect = true",
            r#"invalidates = { view = "v" }"#,
            r#"with = { x = "y" }"#,
            r#"cursor = "x""#,
        ] {
            let message = error(&format!(r#"{{ copy = "x", {option} }}"#)).unwrap_err();
            let setting = option.split(' ').next().unwrap();
            let expected = format!("`{setting}` is for an action that");
            assert!(message.contains(&expected), "{option}: {message}");
        }
    }

    #[test]
    fn a_copy_action_can_be_the_default_action_and_have_a_key() {
        let view = format!(
            "default_action = \"copy_branch\"\n{COPY}\n[keybindings]\n\"y\" = \"copy_branch\"\n"
        );
        let config = Config::with_views("", &[("listed", &view)]).unwrap();
        let view = config.active_view();
        assert_eq!(view.default_action.0, ["copy_branch"]);
        assert!(matches!(
            view.keybindings.get("y"),
            Some(KeyBindingConfig::Named(names)) if names.0 == ["copy_branch"]
        ));
    }

    // ── actions that set vars ────────────────────────────────────────

    #[test]
    fn what_an_action_sets_is_checked_against_its_view_wherever_it_is_written() {
        const VIEW: &str = r#"
[vars]
hidden = false
q = ""
order = ""

[list]
command = "true"
filter_var = "q"

[sorts.down]
vars = { order = "down" }
"#;
        for (set, message) in [
            (
                "{ nope = 'x' }",
                "set.nope: there is no var `nope`; its vars are ",
            ),
            (
                "{ q = 'x' }",
                "set.q: `q` is the view's `filter_var`, which holds the filter",
            ),
            (
                "{ order = 'x' }",
                "set.order: `order` is set by the sort `down`",
            ),
            ("{}", "`set` cannot be empty"),
        ] {
            for (written, path) in [
                (
                    format!("[actions]\nbad = {{ set = {set} }}\n"),
                    "actions.bad",
                ),
                (
                    format!("[keybindings]\n\"z\" = {{ set = {set} }}\n"),
                    "keybindings.z",
                ),
            ] {
                let view = format!("{VIEW}{written}");
                let error = Config::with_views("", &[("v", &view)]).unwrap_err();
                let error = format!("{error:#}");
                assert!(error.contains(message), "{set}: {error}");
                assert!(error.contains(path), "{set}: {error}");
            }
        }
    }

    // ── actions that go to a view ────────────────────────────────────

    const GOTO: &str = r#"
[list]
command = "true"
[actions]
branches = { view = "branches", with = { repo = '{item.path}' } }
"#;

    #[test]
    fn an_action_can_go_to_another_view() {
        let config = Config::with_views("", &[("repos", GOTO)]).unwrap();
        let ActionKind::Goto(goto) = &config.active_view().actions["branches"].kind else {
            panic!("a view and no command");
        };
        assert_eq!(goto.view.literal(), Some("branches"));
        assert_eq!(goto.with["repo"].source(), "{item.path}");
    }

    #[test]
    fn a_view_can_go_to_itself() {
        let config = Config::with_views(
            "",
            &[(
                "dirs",
                r#"
[list]
command = "true"
[vars]
root = "."
[actions]
into = { view = "dirs", with = { root = '{item.id}' } }
"#,
            )],
        )
        .unwrap();
        assert!(matches!(
            config.active_view().actions["into"].kind,
            ActionKind::Goto(_)
        ));
    }

    #[test]
    fn what_a_goto_passes_and_puts_the_cursor_on_must_compile() {
        let error = |view: &str| {
            format!(
                "{:#}",
                Config::with_views("", &[("repos", view)]).unwrap_err()
            )
        };

        let empty = error(&GOTO.replace("'{item.path}'", "'{ }'"));
        assert!(
            empty.contains("views.repos.actions.branches.with.repo"),
            "{empty}"
        );
        assert!(empty.contains("is empty"), "{empty}");

        let unknown = error(&GOTO.replace("{item.path}", "{row.path}"));
        assert!(unknown.contains("with.repo"), "{unknown}");
        assert!(
            unknown.contains("no variable `row`; use `item`, `vars` and `view`"),
            "{unknown}"
        );

        let broken = error(&GOTO.replace("{item.path}", "{item.path +}"));
        assert!(broken.contains("with.repo"), "{broken}");

        let cursor = error(&GOTO.replace("with = {", "cursor = '{row.name}', with = {"));
        assert!(
            cursor.contains("views.repos.actions.branches.cursor"),
            "{cursor}"
        );
        assert!(cursor.contains("no variable `row`"), "{cursor}");
    }

    #[test]
    fn a_question_must_compile_and_sees_item_vars_and_count() {
        let error = |question: &str| {
            let toml = format!(
                "[list]\ncommand = \"true\"\n[actions]\ndrop = {{ run = \"rm\", confirm = '{question}' }}\n"
            );
            Config::with_views("", &[("v", &toml)])
                .map(|_| ())
                .map_err(|error| format!("{error:#}"))
        };

        assert!(error("{\"Drop \" + item.name + \" of \" + string(count) + \"?\"}").is_ok());
        assert!(error("{vars.root}").is_ok());
        assert!(error("Sure?").is_ok());

        let unknown = error("{value}").unwrap_err();
        assert!(
            unknown.contains("views.v.actions.drop.confirm"),
            "{unknown}"
        );
        assert!(
            unknown.contains("use `item`, `vars`, `view`, `count` and `items`"),
            "{unknown}"
        );
        assert!(error("{item.name +}").unwrap_err().contains("confirm"));
    }

    #[test]
    fn an_action_can_reload_the_view_in_the_foreground_or_the_background_but_not_by_handoff() {
        let config = |mode: &str| {
            Config::with_views(
                "",
                &[(
                    "v",
                    &format!(
                        "[list]\ncommand = \"true\"\n[actions]\nrm = {{ run = \"rm\", mode = \"{mode}\", refresh = \"list\" }}\n"
                    ),
                )],
            )
        };

        assert!(config("foreground").is_ok());
        assert!(config("background").is_ok());
        let handoff = format!("{:#}", config("handoff").unwrap_err());
        assert!(handoff.contains("a handoff quits Portal"), "{handoff}");
    }

    #[test]
    fn the_rows_an_action_invalidates_must_compile() {
        let load = |invalidates: &str, mode: &str| {
            let view = format!(
                "[list]\ncommand = \"true\"\n[actions]\nrm = {{ run = \"rm\", mode = \"{mode}\", invalidates = {invalidates} }}\n"
            );
            Config::with_views("", &[("a", &view)])
                .map(|_| ())
                .map_err(|error| format!("{error:#}"))
        };

        assert!(load("{ view = \"b\" }", "background").is_ok());
        assert!(load("{ view = \"b\", item = '{item.id}' }", "foreground").is_ok());
        assert!(load("{ view = \"b\", item = '{[vars.x, \"y\"]}' }", "background").is_ok());

        let broken = load("{ view = \"b\", item = '{row.id}' }", "background").unwrap_err();
        assert!(broken.contains("invalidates.item"), "{broken}");
        assert!(broken.contains("no variable `row`"), "{broken}");

        let handoff = load("{ view = \"b\" }", "handoff").unwrap_err();
        assert!(handoff.contains("a handoff quits Portal"), "{handoff}");
    }

    #[test]
    fn a_goto_can_be_the_default_action_and_have_a_key() {
        let view =
            format!("default_action = \"branches\"\n{GOTO}[keybindings]\n\"b\" = \"branches\"\n");
        let config = Config::with_views("", &[("repos", &view)]).unwrap();
        let repos = config.active_view();
        assert_eq!(repos.default_action.0, ["branches"]);
    }

    #[test]
    fn values_replace_the_defaults_of_the_vars_they_name() {
        let view = "[list]\ncommand = \"true\"\n[vars]\nrepo = \".\"\n";
        let config = Config::with_views("", &[("branches", view)]).unwrap();
        let branches = config.active_view();
        let env = |args: &[(String, String)]| {
            let env = branches.env_with(args).unwrap();
            env[branches.portal_env.len()..].to_vec()
        };
        assert_eq!(env(&[]), [("repo".to_string(), ".".to_string())]);
        assert_eq!(
            env(&[("repo".into(), "/code/one".into())]),
            [("repo".to_string(), "/code/one".to_string())]
        );
    }

    /// The view a goto of `view` leads to, with the vars at their defaults.
    fn view_of(goto: &crate::keymap::GotoConfig, view: &ViewConfig) -> String {
        let defaults = Scope {
            item: None,
            view: &view.name,
            vars: &view.vars,
            args: &[],
        };
        goto.view.evaluate(&defaults).unwrap()
    }

    #[test]
    fn every_built_in_view_goes_to_and_invalidates_views_that_exist() {
        let (_temp, path) = config_dir("");
        let config = Config::load(Some(path)).unwrap();

        // Loading doesn't check these, since it would read the other views.
        for builtin in BUILTIN_VIEWS {
            let view = config.open(builtin.name).unwrap();
            let inline = view.keybindings.values().filter_map(|key| match key {
                KeyBindingConfig::Inline(action) => Some(action.as_ref()),
                _ => None,
            });
            for action in view.actions.values().map(Arc::as_ref).chain(inline) {
                match &action.kind {
                    ActionKind::Goto(goto) => {
                        let name = view_of(goto, &view);
                        let target = config.open(&name).unwrap();
                        for var in goto.with.keys() {
                            assert!(
                                target.vars.contains_key(var),
                                "{}: {name} has no var `{var}`",
                                view.name
                            );
                        }
                    }
                    ActionKind::Run(command) => {
                        if let Some(invalidates) = &command.invalidates {
                            config.open(&invalidates.view).unwrap();
                        }
                    }
                    // A view's own is checked with the view, when it's opened.
                    ActionKind::Copy(_) | ActionKind::Set(_) => {}
                }
            }
        }
    }

    #[test]
    fn a_repository_goes_to_its_worktrees() {
        let (_temp, path) = config_dir("");
        let config = Config::load(Some(path)).unwrap();
        let repos = config.open("git-repos").unwrap();

        let ActionKind::Goto(goto) = &repos.actions["worktrees"].kind else {
            panic!("`worktrees` goes to a view");
        };
        assert_eq!(view_of(goto, &repos), "git-worktrees");
        assert_eq!(goto.with["repos_view"].source(), "{view.name}");
        assert_eq!(goto.with["repo"].source(), "{item.path}");
    }

    #[test]
    fn the_worktrees_view_reads_from_a_repository_and_removes_with_a_question() {
        let (_temp, path) = config_dir("");
        let config = Config::load(Some(path)).unwrap();
        let view = config.open("git-worktrees").unwrap();

        assert_eq!(view.list.format, jsonl_by("id"));
        assert!(view.details.is_some());
        assert_eq!(view.default_sort.as_deref(), Some("oldest"));
        let ActionKind::Goto(up) = &view.actions["up"].kind else {
            panic!("`up` goes to a view");
        };
        assert_eq!(up.view.source(), "{vars.repos_view}");
        assert_eq!(view_of(up, &view), "git-repos");
        assert!(up.with.is_empty(), "repos has vars of its own");
        assert!(up.cursor.is_some(), "it lands on the repository it left");
        assert!(matches!(
            view.keybindings.get("h"),
            Some(KeyBindingConfig::Named(names)) if names.0 == ["up"]
        ));
        for name in ["remove", "remove_branch"] {
            let invalidates = shell(&view.actions[name]).invalidates.as_ref().unwrap();
            assert_eq!(invalidates.view, "git-repos", "{name}");
            assert!(
                invalidates.item.is_some(),
                "{name}: only that repository's row"
            );
        }
        assert!(shell(&view.actions["fetch"]).invalidates.is_none());
        for name in ["remove", "remove_branch", "fetch"] {
            let command = shell(&view.actions[name]);
            assert_eq!(command.mode, ShellMode::Background, "{name}");
            assert_eq!(command.refresh, Refresh::List, "{name}");
        }
    }

    #[test]
    fn the_branches_view_is_reached_from_two_views_and_deletes_with_a_question() {
        let (_temp, path) = config_dir("");
        let config = Config::load(Some(path)).unwrap();
        let named = |name: &str| config.open(name).unwrap();
        let view = named("git-branches");

        // A worktree's `path` is empty when its directory is missing; its ID isn't.
        for (from, repo) in [("git-repos", "{item.path}"), ("git-worktrees", "{item.id}")] {
            let from_view = named(from);
            let ActionKind::Goto(goto) = &from_view.actions["branches"].kind else {
                panic!("`branches` goes to a view");
            };
            assert_eq!(view_of(goto, &from_view), "git-branches", "{from}");
            assert_eq!(goto.with["repo"].source(), repo, "{from}");
            assert!(matches!(
                from_view.keybindings.get("b"),
                Some(KeyBindingConfig::Named(names)) if names.0 == ["branches"]
            ));
        }
        assert_eq!(view.default_action.0, ["switch"]);
        assert_eq!(view.default_sort.as_deref(), Some("newest"));
        assert_eq!(
            view.sorts.keys().collect::<Vec<_>>(),
            ["newest", "name", "oldest"]
        );
        let ActionKind::Goto(commits) = &view.actions["commits"].kind else {
            panic!("`commits` goes to a view");
        };
        assert_eq!(commits.with["rev"].source(), "{item.id}");
        assert_eq!(commits.with["rev_name"].source(), "{item.name}");
        assert_eq!(named("git-commits").vars["rev"].as_str(), Some("HEAD"));
        for name in ["switch", "delete", "fetch"] {
            let command = shell(&view.actions[name]);
            assert_eq!(command.mode, ShellMode::Background, "{name}");
            assert_eq!(command.refresh, Refresh::List, "{name}");
            let run_on = match name {
                "delete" => RunOn::SelectedOrCurrent,
                _ => RunOn::Current,
            };
            assert_eq!(command.run_on, run_on, "{name}");
        }
        assert!(shell(&view.actions["delete"]).confirm.is_some());
        let invalidates = shell(&view.actions["switch"]).invalidates.as_ref();
        assert_eq!(invalidates.unwrap().view, "git-repos");
    }

    #[test]
    fn the_commits_view_reads_history_lazily_and_changes_nothing() {
        use serde_json::Value;
        let (_temp, path) = config_dir("");
        let config = Config::load(Some(path)).unwrap();
        let named = |name: &str| config.open(name).unwrap();
        let view = named("git-commits");

        assert!(view.list.lazy);
        assert_eq!(view.list.filter_var.as_deref(), Some("grep"));
        // `s` can't go back to unsorted, so both ends of the history are sorts.
        assert_eq!(view.default_sort.as_deref(), Some("newest"));
        assert_eq!(view.sorts.keys().collect::<Vec<_>>(), ["newest", "oldest"]);
        // A worktree's `path` is empty when its directory is missing; its ID isn't.
        for (from, repo) in [("git-repos", "{item.path}"), ("git-worktrees", "{item.id}")] {
            let from_view = named(from);
            let ActionKind::Goto(goto) = &from_view.actions["commits"].kind else {
                panic!("`commits` goes to a view");
            };
            assert_eq!(view_of(goto, &from_view), "git-commits", "{from}");
            assert_eq!(goto.with["repo"].source(), repo, "{from}");
            assert!(matches!(
                from_view.keybindings.get("c"),
                Some(KeyBindingConfig::Named(names)) if names.0 == ["commits"]
            ));
        }
        let ActionKind::Goto(up) = &view.actions["up"].kind else {
            panic!("`up` goes to a view");
        };
        assert_eq!(view_of(up, &view), "git-repos");
        assert!(up.cursor.is_some(), "it lands on the repository it left");
        assert_eq!(view.default_action.0, ["show"]);
        assert_eq!(shell(&view.actions["show"]).mode, ShellMode::Foreground);
        assert_eq!(shell(&view.actions["show"]).refresh, Refresh::None);
        assert_eq!(
            view.actions.keys().collect::<Vec<_>>(),
            ["up", "show", "copy"]
        );

        // Refs go before the subject, and take no room where there are none.
        let subject = &view.table.columns[1];
        let mut item = crate::item::Item::new("c");
        item.set_value("subject", Value::from("Fix it"));
        item.set_empty("refs");
        assert_eq!(cell(subject, &item), ["", "Fix it"]);
        item.set_value("refs", Value::from("main, tag: v1.0"));
        assert_eq!(cell(subject, &item), ["(main, tag: v1.0)", "Fix it"]);
    }

    #[test]
    fn a_startup_single_match_action_is_an_action_name_or_false() {
        let config = |setting: &str| {
            Config::with_views(
                "",
                &[(
                    "v",
                    &format!(
                        r#"
startup_single_match_action = {setting}

[list]
command = "true"

[actions]
open = {{ run = "true", mode = "handoff" }}
"#
                    ),
                )],
            )
        };

        assert_eq!(
            config("\"open\"")
                .unwrap()
                .active_view()
                .startup_single_match_action,
            Some(ViewStartupAction::Action("open".into()))
        );
        assert_eq!(
            config("false")
                .unwrap()
                .active_view()
                .startup_single_match_action,
            Some(ViewStartupAction::Disabled)
        );
        let missing = format!("{:#}", config("\"nope\"").unwrap_err());
        assert!(
            missing.contains("views.v.startup_single_match_action"),
            "{missing}"
        );
        assert!(missing.contains("no action named `nope`"), "{missing}");
        let truthy = format!("{:#}", config("true").unwrap_err());
        assert!(truthy.contains("action name or false"), "{truthy}");
        let number = format!("{:#}", config("1").unwrap_err());
        assert!(number.contains("action name or false"), "{number}");
        assert!(!number.contains("untagged"), "{number}");
    }

    #[test]
    fn default_and_startup_actions_must_name_view_actions_not_built_ins() {
        let config = |setting: &str| {
            Config::with_views(
                "",
                &[("v", &format!("{setting}\n[list]\ncommand = \"true\"\n"))],
            )
        };
        let default = format!("{:#}", config("default_action = \"quit\"").unwrap_err());
        assert!(default.contains("default_action"), "{default}");
        assert!(default.contains("no action named `quit`"), "{default}");
        let startup = format!(
            "{:#}",
            config("startup_single_match_action = \"action_picker\"").unwrap_err()
        );
        assert!(startup.contains("startup_single_match_action"), "{startup}");
        assert!(
            startup.contains("no action named `action_picker`"),
            "{startup}"
        );
    }

    #[test]
    fn the_startup_single_match_default_and_veto_are_top_level_booleans() {
        assert_eq!(
            Config::from_str("").unwrap().startup_single_match_action,
            None
        );
        assert_eq!(
            Config::from_str("startup_single_match_action = false\n")
                .unwrap()
                .startup_single_match_action,
            Some(false)
        );
        assert_eq!(
            Config::from_str("startup_single_match_action = true\n")
                .unwrap()
                .startup_single_match_action,
            Some(true)
        );
        assert!(
            Config::from_str("disable_startup_single_match_action = true\n")
                .unwrap()
                .disable_startup_single_match_action
        );
        let error = format!(
            "{:#}",
            Config::from_str("startup_single_match_action = \"open\"\n").unwrap_err()
        );
        assert!(error.contains("boolean"), "{error}");
        let error = format!(
            "{:#}",
            Config::from_str("disable_startup_single_match_action = \"yes\"\n").unwrap_err()
        );
        assert!(error.contains("boolean"), "{error}");
    }

    #[test]
    fn the_startup_veto_is_global_only() {
        let error = Config::with_views(
            "",
            &[(
                "v",
                "disable_startup_single_match_action = true\n[list]\ncommand = \"true\"\n",
            )],
        )
        .unwrap_err();
        assert!(
            format!("{error:#}").contains("disable_startup_single_match_action"),
            "{error:#}"
        );
        let error = Config::with_views(
            "startup_single_match_action = false\n",
            &[(
                "v",
                "startup_single_match_action = true\n[list]\ncommand = \"true\"\n",
            )],
        )
        .unwrap_err();
        assert!(
            format!("{error:#}").contains("startup_single_match_action"),
            "{error:#}"
        );
    }

    #[test]
    fn startup_single_match_action_follows_view_overlays_and_action_removal() {
        let base = format!("startup_single_match_action = \"pull\"\n{BASE}");
        let load = |file: &str, patch: &str| {
            let (_temp, path) = config_with(
                &format!("view_files = [\"base.toml\"]\ndefault_view = \"base\"\n{patch}"),
                &[("base.toml", file.to_string())],
            );
            Config::load(Some(path))
                .unwrap()
                .active_view()
                .startup_single_match_action
                .clone()
        };

        assert_eq!(
            load(&base, ""),
            Some(ViewStartupAction::Action("pull".into()))
        );
        assert_eq!(
            load(&base, "[views.base]\nstartup_single_match_action = false\n"),
            Some(ViewStartupAction::Disabled)
        );
        assert_eq!(
            load(
                &base,
                "[views.base]\nstartup_single_match_action = \"drop\"\n"
            ),
            Some(ViewStartupAction::Action("drop".into()))
        );

        // Naming an action over a view's own `false` opts back in.
        let disabled = format!("startup_single_match_action = false\n{BASE}");
        assert_eq!(
            load(
                &disabled,
                "[views.base]\nstartup_single_match_action = \"drop\"\n"
            ),
            Some(ViewStartupAction::Action("drop".into()))
        );

        // Removing the named action drops the reference, leaving it unset so
        // the global default and `default_action` can apply, rather than
        // disabling it the way `false` does.
        let named = format!("startup_single_match_action = \"drop\"\n{BASE}");
        assert_eq!(load(&named, "[views.base.actions]\ndrop = false\n"), None);
        // `false` itself survives the usual removal pass.
        assert_eq!(
            load(&disabled, "[views.base.actions]\ndrop = false\n"),
            Some(ViewStartupAction::Disabled)
        );
    }

    #[test]
    fn hidden_defaults_false_and_must_be_a_bool() {
        let config = Config::with_views("", &[("plain", &view_toml())]).unwrap();
        assert!(!config.active_view().hidden);

        let config = Config::with_views(
            "",
            &[("plain", "hidden = true\n[list]\ncommand = \"true\"\n")],
        )
        .unwrap();
        assert!(config.active_view().hidden);

        for value in ["\"yes\"", "1"] {
            let error = format!(
                "{:#}",
                Config::with_views(
                    "",
                    &[(
                        "plain",
                        &format!("hidden = {value}\n[list]\ncommand = \"true\"\n")
                    )]
                )
                .unwrap_err()
            );
            assert!(error.contains("hidden"), "{error}");
        }
    }

    #[test]
    fn hidden_false_unhides_through_an_overlay_and_is_not_dropped() {
        let file = format!("hidden = true\n{BASE}");
        let (_temp, path) = config_with(
            "view_files = [\"base.toml\"]\ndefault_view = \"base\"\n[views.base]\nhidden = false\n",
            &[("base.toml", file)],
        );

        let config = Config::load(Some(path)).unwrap();
        assert!(
            !config.active_view().hidden,
            "a config overlay's `hidden = false` unhides the view"
        );
        assert_eq!(shell(&config.active_view().actions["pull"]).run, "old");

        // `hidden = false` in a view file itself also survives removal.
        let config = Config::with_views(
            "",
            &[("plain", "hidden = false\n[list]\ncommand = \"true\"\n")],
        )
        .unwrap();
        assert!(!config.active_view().hidden);
    }

    #[test]
    fn hidden_views_are_left_out_of_lists_and_still_open_by_name_or_path() {
        let (temp, path) = config_with(
            "",
            &[(
                "views/secret.toml",
                "label = \"Secret\"\nhidden = true\n".to_string() + &view_toml(),
            )],
        );
        let config = Config::load(Some(path.clone())).unwrap();

        assert_eq!(
            config.available().unwrap(),
            [
                "brew",
                "dirs",
                "file-system",
                "git-repos",
                "npm-global",
                "ssh"
            ]
        );
        let entries = config.available_entries().unwrap();
        let entry = entries
            .iter()
            .find(|entry| entry.name == "secret")
            .expect("the hidden view is there for the picker's toggle");
        assert_eq!(entry.label, "Secret");
        assert_eq!(entry.origin, ViewOrigin::Yours);
        assert!(entry.hidden);

        let file = temp.path().join("views/secret.toml");
        for view in ["secret", file.to_str().unwrap(), "git-branches"] {
            let config = open(&path, view).unwrap();
            assert!(config.active_view().hidden, "{view}");
        }

        let (_temp, path) = config_dir("default_view = \"git-commits\"\n");
        let config = Config::load(Some(path)).unwrap();
        assert_eq!(config.active_view().name, "git-commits");
    }

    #[test]
    fn a_config_overlay_can_hide_a_built_in_view_or_show_a_hidden_one() {
        let (_temp, path) = config_with(
            "[views.npm-global]\nhidden = true\n[views.git-branches]\nhidden = false\n",
            &[],
        );
        let config = Config::load(Some(path.clone())).unwrap();

        let available = config.available().unwrap();
        assert!(!available.contains(&"npm-global".to_string()));
        assert!(available.contains(&"git-branches".to_string()));
        let entries = config.available_entries().unwrap();
        let npm = entries.iter().find(|entry| entry.name == "npm-global");
        let npm = npm.unwrap();
        assert_eq!(npm.label, "Outdated global npm packages");
        assert_eq!(npm.origin, ViewOrigin::Builtin);
        assert!(npm.hidden);

        let npm = open(&path, "npm-global").unwrap();
        assert!(npm.active_view().hidden);
    }

    #[test]
    fn default_mode_is_normal_until_the_config_says_filter() {
        let mode = |global: &str| Config::from_str(global).unwrap().default_mode;
        assert_eq!(mode(""), DefaultMode::Normal);
        assert_eq!(mode("default_mode = \"filter\""), DefaultMode::Filter);
    }

    /// Loading stops at each of these, and says where the mistake is.
    #[test]
    fn a_setting_portal_does_not_understand_stops_it_from_starting() {
        let view = |more: &str| format!("[list]\ncommand = \"true\"\n{more}");
        // More of `config.toml`, and what the error says.
        let in_config: &[(&str, &[&str])] = &[
            ("thmee = 'x'", &["thmee", "unknown field"]),
            (
                "default_mode = 'insert'",
                &[
                    "default_mode",
                    "unknown variant `insert`",
                    "`normal` or `filter`",
                ],
            ),
            (
                "[views.v]\ndefault_mode = 'filter'\n[views.v.list]\ncommand = 'true'",
                &["views.v.default_mode", "unknown field `default_mode`"],
            ),
            ("[commands.open]\nrun = 'x'", &["commands", "unknown field"]),
            ("[views]\nother = 1", &["`views.other` must be a table"]),
            (
                "[keybindings]\nx = { shell = 'a' }",
                &["keybindings.x", "unknown field `shell`", "`run`"],
            ),
            (
                "[keybindings]\nx = { run = 'a', mode = 'back' }",
                &["keybindings.x.mode", "background"],
            ),
            (
                "[keybindings]\nx = 5",
                &[
                    "keybindings.x",
                    "an action name, a list of them, a table with `run`, or `false`",
                ],
            ),
            ("[keybindings]\nx = true", &["keybindings.x", "`false`"]),
            (
                "[keybindings]\nx = { run = ' ' }",
                &["keybindings.x: ", "`run` cannot be empty"],
            ),
            (
                "[keybindings]\n'<Entr>' = 'quit'",
                &["keybindings.<Entr>", "is not a key"],
            ),
            (
                "[keybindings]\n'<Entr>' = false",
                &["keybindings.<Entr>", "is not a key"],
            ),
            (
                "[keybindings]\n'<C-c>' = 'quit'\n'<C-C>' = 'help'",
                &["keybindings.<C-C>: the same key as `<C-c>`"],
            ),
            (
                "[themes.mine.classes]\nerror = 'redd'",
                &["config.toml: themes.mine.classes.error: `redd`"],
            ),
            (
                "[themes.mine.classes]\nerror = 'red on'",
                &["themes.mine.classes.error", "`on` needs a color"],
            ),
            (
                "[themes.mine.classes]\nerror = 'red blue'",
                &["themes.mine.classes.error", "more than one foreground"],
            ),
            (
                "[themes.mine.classes]\nerror = 'on red on blue'",
                &["themes.mine.classes.error", "more than one background"],
            ),
            (
                "[themes.mine.classes]\neror = 'red'",
                &[
                    "config.toml: themes.mine.classes.eror: there is no class `eror`",
                    "the classes are accent, body, border, critical, current, error, header, info, muted, popup, search, status, success, title, warning",
                ],
            ),
            (
                "[views.v.actions]\nlazygti = false",
                &[
                    "config.toml: views.v.actions.lazygti: there is no action named `lazygti` to remove",
                    "the view's actions are none",
                ],
            ),
            (
                "[views.v.sorts]\nsiez = false",
                &["views.v.sorts.siez: there is no sort named `siez` to remove"],
            ),
            (
                "[views.v.vars]\nrootz = 'x'",
                &[
                    "config.toml: views.v.vars.rootz: there is no var `rootz`",
                    "its vars are none",
                ],
            ),
            (
                "[themes.mine.palette]\nbase = '#zz'",
                &["themes.mine.palette.base: `#zz` is not a color"],
            ),
        ];
        // More of the view file, and what the error says.
        let column = |more: &str| {
            format!(
                "[table]\nshow_header = false\n[[table.columns]]\nselector = 'name'\nwidth = 'fill'\n[[table.columns]]\n{more}"
            )
        };
        let mut in_view: Vec<(String, &[&str])> = vec![
            (
                column("selector = 'name'\nwidth = 1\nwidht = 2"),
                &["views.v.table.columns[1].widht", "unknown field"],
            ),
            (
                column("width = 1\nelements = [{ selector = 'name', clas = 'x' }]"),
                &["views.v.table.columns[1].elements[0].clas", "unknown field"],
            ),
            (
                column("selector = 'name'\nwidth = 1\nclass = 'eror'"),
                &["views.v.table.columns[1].class: there is no class `eror`"],
            ),
            (
                column(
                    "width = 1\nelements = [{ selector = 'name' }, { selector = 'name', class = 'eror' }]",
                ),
                &["views.v.table.columns[1].elements[1].class: there is no class `eror`"],
            ),
            (
                "[sorts]\ns = { field = '' }".into(),
                &["views.v.sorts.s: `field` cannot be empty"],
            ),
            (
                "delimiter = ','".into(),
                &["views.v.list: `delimiter` is only used by TSV lists"],
            ),
            (
                "[actions]\na = { run = 'x', refresh = 5 }".into(),
                &["views.v.actions.a.refresh", "\"details\", not 5"],
            ),
            (
                "[actions]\na = { run = 'x', confirm = 5 }".into(),
                &["views.v.actions.a.confirm: ", "not 5"],
            ),
            (
                "[keybindings]\nx = { run = 'a', helpp = '?' }".into(),
                &["views.v.keybindings.x", "unknown field `helpp`"],
            ),
            (
                "[keybindings]\nx = { run = '' }".into(),
                &["views.v.keybindings.x: `run` cannot be empty"],
            ),
            (
                "[keybindings]\nx = { run = 'a', refresh = 'details' }".into(),
                &["views.v.keybindings.x", "requires `details`"],
            ),
            (
                "[keybindings]\nx = { view = 'v', with = { q = '{nope}' } }".into(),
                &["views.v.keybindings.x.with.q: there is no variable `nope`"],
            ),
            (
                "[keybindings]\nx = 'next_match'".into(),
                &["views.v.keybindings.x", "no action named `next_match`"],
            ),
            (
                "[keybindings]\nx = 'quti'".into(),
                &["views.v.keybindings.x", "no action named `quti`"],
            ),
            (
                "[keybindings]\n'<Entr>' = false".into(),
                &["views.v.keybindings.<Entr>", "is not a key"],
            ),
            (
                "[keybindings]\n'<A-C-x>' = 'quit'\n'<C-A-x>' = 'help'".into(),
                &["views.v.keybindings.<C-A-x>: the same key as `<A-C-x>`"],
            ),
        ];
        for width in [
            "'minn:5'",
            "'min:abc'",
            "'fill:2'",
            "'12'",
            "'pct:101'",
            "-1",
            "70000",
            "true",
        ] {
            in_view.push((
                column(&format!("selector = 'name'\nwidth = {width}")),
                &[
                    "views.v.table.columns[1].width",
                    "is not a width",
                    "\"max:N\"",
                ],
            ));
        }

        let cases = in_config
            .iter()
            .map(|(config, expected)| (config.to_string(), String::new(), *expected))
            .chain(
                in_view
                    .into_iter()
                    .map(|(more, expected)| (String::new(), more, expected)),
            );
        for (config, more, expected) in cases {
            let (_temp, path) = config_with(&config, &[("views/v.toml", view(&more))]);
            let error = match Config::load_view(Some(path), Some("v")) {
                Ok(_) => panic!("loaded with:\n{config}{more}"),
                Err(error) => format!("{error:#}"),
            };
            for part in expected {
                assert!(error.contains(part), "no {part:?} in: {error}");
            }
        }
    }

    #[test]
    fn a_mistake_in_a_theme_file_names_the_file() {
        let theme = "[themes.mine.classes]\nerror = 'redd'\n".to_string();
        let (_temp, path) = config_with("", &[("themes/mine.toml", theme)]);
        let error = format!("{:#}", Config::load(Some(path)).unwrap_err());
        assert!(
            error.contains("mine.toml: themes.mine.classes.error"),
            "{error}"
        );
    }

    #[test]
    fn a_mistake_in_another_view_file_is_told_when_it_is_opened() {
        let files = [
            ("views/v.toml", view_toml()),
            ("views/w.toml", view_toml() + "delimiter = ','\n"),
        ];
        let (_temp, path) = config_with("", &files);
        let config = Config::load_view(Some(path), Some("v")).unwrap();
        let error = format!("{:#}", config.open("w").unwrap_err());
        assert!(error.contains("views.w.list: `delimiter`"), "{error}");
    }

    #[test]
    fn a_key_written_another_way_still_replaces_the_binding() {
        let view = view_toml() + "[keybindings]\n'<C-A-x>' = 'help'\n";
        let (_temp, path) = config_with(
            "[keybindings]\n'<C-C>' = 'quit'\n[views.v.keybindings]\n'<A-C-x>' = false\n",
            &[("views/v.toml", view)],
        );
        let config = Config::load_view(Some(path), Some("v")).unwrap();
        assert!(config.keybindings.contains_key("<C-C>"));
        assert!(!config.keybindings.contains_key("<C-c>"));
        let view = config.active_view();
        let keys: Vec<_> = view.keybindings.keys().collect();
        assert_eq!(keys, ["<A-C-x>"]);
    }

    #[test]
    fn every_shipped_theme_is_understood() {
        let themes = builtin_themes();
        let written = themes.clone().into_iter().collect();
        check_styles("built-in", &written, &themes).unwrap();
    }
}
