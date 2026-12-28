//! Keybinding configuration: parse yazi-style key notation, build action maps.

use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use indexmap::IndexMap;
use serde::de::value::{MapAccessDeserializer, SeqAccessDeserializer};
use serde::de::{Error, MapAccess, SeqAccess, Unexpected, Visitor};
use serde::{Deserialize, Deserializer};
use tokio::sync::Semaphore;

use crate::expr::Argument;
use crate::menu::MenuGroup;

/// How portal handles a shell command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellMode {
    /// Suspend the TUI, run the command in the foreground, then return.
    #[default]
    Foreground,
    /// Fire and forget — TUI stays active, output may interleave.
    Background,
    /// Write a shell script to the handoff file and quit portal.
    /// The shell wrapper sources this file: variables are assigned, then
    /// the user's command runs.
    Handoff,
}

/// What a shell command makes stale once it finishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Deserialize)]
#[serde(try_from = "RefreshConfig")]
pub enum Refresh {
    #[default]
    None,
    /// `refresh = "list"`: list the view again.
    List,
    /// `refresh = "details"`: rerun details for the items the command ran on.
    Details,
}

/// Which rows an action runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunOn {
    /// The row under the cursor.
    #[default]
    Current,
    /// Every selected item, shown or hidden.
    Selected,
    /// The selected items, or the row under the cursor when none are selected.
    SelectedOrCurrent,
    /// Every row the filter leaves.
    Matching,
}

/// What `refresh` is written as: the name of what to refresh, or `false` to
/// refresh nothing, which is how a tweak in `config.toml` turns it off.
#[derive(Deserialize)]
#[serde(transparent)]
struct RefreshConfig(toml::Value);

impl TryFrom<RefreshConfig> for Refresh {
    type Error = String;

    fn try_from(RefreshConfig(value): RefreshConfig) -> Result<Self, Self::Error> {
        match (value.as_bool(), value.as_str()) {
            (Some(false), _) => Ok(Refresh::None),
            (_, Some("list")) => Ok(Refresh::List),
            (_, Some("details")) => Ok(Refresh::Details),
            _ => Err(format!(
                "`refresh` must be false, \"list\", or \"details\", not {value}"
            )),
        }
    }
}

/// Something a key or the action picker can do.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Action {
    /// What a key that is turned off does. It hides any other binding of the
    /// key, and no list of keys asks for it.
    Nothing,
    NavigateDown,
    NavigateUp,
    JumpTop,
    JumpBottom,
    Quit,
    /// Clear the filter and any active search.
    Clear,
    ClearFilter,
    ClearSearch,
    /// The view file opened before this one.
    Back,
    /// The one `Back` came from.
    Forward,
    Help,
    Filter,
    /// Start an incremental search forward from the cursor.
    Search,
    /// Start an incremental search backward from the cursor.
    SearchBackward,
    /// Move to the next match of the active search.
    SearchNext,
    /// Move to the previous match of the active search.
    SearchPrevious,
    /// Select the current row, or unselect it.
    ToggleSelect,
    /// Select every row from the last one toggled to the cursor.
    SelectRange,
    /// Clear the selection.
    ClearSelection,
    /// Show only the selected items, or leave showing only them.
    ShowSelected,
    /// Refresh the current item's details.
    RefreshCurrent,
    /// Refresh details for the filtered rows, or all items without a filter.
    Refresh,
    /// Run the list command again, then refresh details and sort scores.
    Reload,
    ShowErrors,
    NextSort,
    /// Choose a sort from the view's sorts.
    SortPicker,
    /// Clear the active sort.
    Unsort,
    /// Switch between filtering as you type and on `Enter`, for every view
    /// until Portal exits.
    ToggleFilterOn,
    ViewPicker,
    /// Choose a theme, seen as you move through them.
    ThemePicker,
    /// Run whatever the view names as its default.
    DefaultAction,
    /// List the actions for the current item.
    ActionPicker,
    /// What the config defines: an action of the view, or one written where its
    /// key is bound.
    Custom(Arc<ActionConfig>),
    /// What a key bound to a list does: the first of these that applies.
    FirstOf(Vec<Action>),
}

/// How many of an action's commands may run at once in the background, and the
/// turns they take to do it.
///
/// Unless more is asked for it is one, as with `xargs`, which is safe whatever
/// the command does.
///
/// Clones share the turns, and an action is cloned from the config to wherever
/// it is used, so it has one limit however often and from wherever it is run.
#[derive(Debug, Clone, Deserialize)]
#[serde(from = "usize")]
pub struct BackgroundLimit {
    limit: usize,
    turns: Arc<Semaphore>,
}

impl BackgroundLimit {
    pub fn limit(&self) -> usize {
        self.limit
    }

    /// What a command must hold a permit of while it runs.
    pub(crate) fn turns(&self) -> Arc<Semaphore> {
        self.turns.clone()
    }
}

impl From<usize> for BackgroundLimit {
    fn from(limit: usize) -> Self {
        Self {
            limit,
            turns: Arc::new(Semaphore::new(limit.min(Semaphore::MAX_PERMITS))),
        }
    }
}

impl Default for BackgroundLimit {
    fn default() -> Self {
        Self::from(1)
    }
}

// Which actions are the same is a matter of what they say, not of whose turn it
// is.
impl PartialEq for BackgroundLimit {
    fn eq(&self, other: &Self) -> bool {
        self.limit == other.limit
    }
}

impl Eq for BackgroundLimit {}

impl Hash for BackgroundLimit {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.limit.hash(state);
    }
}

/// What an action changes in a view of the same file: some of its rows, or all
/// of them.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invalidates {
    /// The view whose rows are made stale.
    pub view: String,
    /// The ID or IDs of the rows, as an expression like a `with` value, over the
    /// item the action ran on and the vars and name of the view it ran in.
    /// Without it, the whole view is listed again.
    #[serde(default)]
    pub item: Option<Argument>,
}

/// A shell command to run, and how.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CommandConfig {
    pub run: String,
    pub mode: ShellMode,
    /// What to reload after the command completes.
    pub refresh: Refresh,
    /// Which rows to run on; a handoff takes only the current one.
    pub run_on: RunOn,
    /// A question to answer before it runs, as text or an expression. `{count}`
    /// is how many items it will run on.
    pub confirm: Option<Argument>,
    /// Whether to unselect the items it runs on when it starts.
    pub unselect: bool,
    /// Whether to wait for `Enter` once it has run, while what it printed is
    /// still on screen. No effect outside the foreground.
    pub foreground_pause: bool,
    /// How many of its commands run at once, however many times it is run. No
    /// effect outside the background.
    pub background_limit: BackgroundLimit,
    /// What it changes in another view, which is to run its commands
    /// again for those rows the next time they're on screen.
    pub invalidates: Option<Invalidates>,
}

/// Where an action takes you: another view.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct GotoConfig {
    /// The name of the view, as text or an expression like a `with` value.
    pub view: Argument,
    /// The vars to set in the view, each with what to set it to: literal text,
    /// or an expression over the current item, this view's vars, and its name.
    pub with: BTreeMap<String, Argument>,
    /// The ID of the item of the view to put the cursor on, as text or an
    /// expression like a `with` value. Nothing happens if the view has no such
    /// item.
    pub cursor: Option<Argument>,
}

impl GotoConfig {
    /// Whether any value reads the current item, so that it can't go anywhere
    /// without one.
    pub fn needs_item(&self) -> bool {
        std::iter::once(&self.view)
            .chain(self.with.values())
            .chain(&self.cursor)
            .any(Argument::needs_item)
    }
}

/// An action the config defines.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "RawAction")]
pub struct ActionConfig {
    pub kind: ActionKind,
    /// Label in the action picker.
    pub help: Option<String>,
    /// Which rows it applies to, as an expression that says `true` or `false`.
    /// Without it, all of them.
    pub when: Option<Argument>,
}

/// What kind of action it is, by what it does. Each has a key of its own in the
/// config, and an action has exactly one of them.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ActionKind {
    /// `run`: run a shell command.
    Run(CommandConfig),
    /// `view`: go to another view.
    Goto(GotoConfig),
    /// `copy`: copy text to the clipboard, worked out from the current item.
    Copy(Argument),
    /// `set`: set vars of the view on screen, each to literal text, or an
    /// expression like a `with` value.
    Set(BTreeMap<String, Argument>),
}

impl ActionConfig {
    /// Whether it can do nothing without a current item.
    pub fn needs_item(&self) -> bool {
        if self.when.as_ref().is_some_and(Argument::needs_item) {
            return true;
        }
        match &self.kind {
            ActionKind::Run(_) | ActionKind::Copy(_) => true,
            ActionKind::Goto(goto) => goto.needs_item(),
            ActionKind::Set(set) => set.values().any(Argument::needs_item),
        }
    }

    /// What it does and where, whatever its `help` calls it.
    pub fn does(&self) -> (&ActionKind, &Option<Argument>) {
        (&self.kind, &self.when)
    }

    /// What the action picker calls it, where it has no name.
    pub fn desc(&self) -> String {
        let plain = match &self.kind {
            ActionKind::Run(command) => command.run.clone(),
            ActionKind::Goto(goto) => match goto.view.literal() {
                Some(view) => format!("Go to {view}"),
                None => "Go to another view".into(),
            },
            ActionKind::Copy(value) => format!("Copy {}", value.source()),
            ActionKind::Set(set) => {
                let vars: Vec<&str> = set.keys().map(String::as_str).collect();
                format!("Set {}", vars.join(", "))
            }
        };
        let label = self.help.clone().unwrap_or(plain);
        let mode = match &self.kind {
            ActionKind::Run(command) => command.mode,
            _ => ShellMode::Foreground,
        };
        match mode {
            ShellMode::Foreground => label,
            ShellMode::Background => label + " (bg)",
            ShellMode::Handoff => label + " ✦",
        }
    }

    /// Where it is listed among those bound straight to a key.
    fn order(&self) -> (u8, bool, &str) {
        let ActionKind::Run(command) = &self.kind else {
            return (3, false, "");
        };
        let mode = match command.mode {
            ShellMode::Handoff => 0,
            ShellMode::Foreground => 1,
            ShellMode::Background => 2,
        };
        (mode, command.run_on == RunOn::Matching, &command.run)
    }
}

/// What `confirm` is written as: the question, or `false` to ask none, which is
/// how a tweak in `config.toml` turns a built-in view's question off.
#[derive(Default)]
struct Question(Option<Argument>);

impl<'de> Deserialize<'de> for Question {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match toml::Value::deserialize(deserializer)? {
            toml::Value::String(text) if text.trim().is_empty() => Err(Error::custom(
                "it can't be empty; write the question, or `false` for none",
            )),
            toml::Value::String(text) => Argument::question(&text)
                .map(|question| Self(Some(question)))
                .map_err(Error::custom),
            toml::Value::Boolean(false) => Ok(Self(None)),
            toml::Value::Boolean(true) => Err(Error::custom(
                "`true` doesn't say what to ask; write the question",
            )),
            other => Err(Error::custom(format!(
                "it must be the question, or `false` for none, not {other}"
            ))),
        }
    }
}

/// An action as written, before it is known to be one kind or the other.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAction {
    run: Option<String>,
    mode: Option<ShellMode>,
    refresh: Option<Refresh>,
    run_on: Option<RunOn>,
    confirm: Option<Question>,
    unselect: Option<bool>,
    foreground_pause: Option<bool>,
    background_limit: Option<BackgroundLimit>,
    invalidates: Option<Invalidates>,
    help: Option<String>,
    when: Option<Argument>,
    view: Option<Argument>,
    with: Option<BTreeMap<String, Argument>>,
    cursor: Option<Argument>,
    copy: Option<Argument>,
    set: Option<BTreeMap<String, Argument>>,
}

impl TryFrom<RawAction> for ActionConfig {
    type Error = String;

    fn try_from(raw: RawAction) -> Result<Self, Self::Error> {
        let RawAction {
            run,
            mode,
            refresh,
            run_on,
            confirm,
            unselect,
            foreground_pause,
            background_limit,
            invalidates,
            help,
            when,
            view,
            with,
            cursor,
            copy,
            set,
        } = raw;
        let for_commands = [
            ("mode", mode.is_some()),
            ("refresh", refresh.is_some()),
            ("run_on", run_on.is_some()),
            ("confirm", confirm.is_some()),
            ("unselect", unselect.is_some()),
            ("foreground_pause", foreground_pause.is_some()),
            ("background_limit", background_limit.is_some()),
            ("invalidates", invalidates.is_some()),
        ];
        let for_views = [("with", with.is_some()), ("cursor", cursor.is_some())];
        let refuse =
            |settings: &[(&str, bool)], what: &str| match settings.iter().find(|(_, set)| *set) {
                Some((setting, _)) => Err(format!("`{setting}` is for an action that {what}")),
                None => Ok(()),
            };
        let kind = match (run, view, copy, set) {
            (Some(run), None, None, None) => {
                refuse(&for_views, "goes to a `view`")?;
                ActionKind::Run(
                    CommandConfig {
                        run,
                        mode: mode.unwrap_or_default(),
                        refresh: refresh.unwrap_or_default(),
                        run_on: run_on.unwrap_or_default(),
                        confirm: confirm.unwrap_or_default().0,
                        unselect: unselect.unwrap_or_default(),
                        foreground_pause: foreground_pause.unwrap_or_default(),
                        background_limit: background_limit.unwrap_or_default(),
                        invalidates,
                    }
                    .checked()?,
                )
            }
            (None, Some(view), None, None) => {
                refuse(&for_commands, "runs a command")?;
                ActionKind::Goto(GotoConfig {
                    view,
                    with: with.unwrap_or_default(),
                    cursor,
                })
            }
            (None, None, Some(copy), None) => {
                refuse(&for_commands, "runs a command")?;
                refuse(&for_views, "goes to a `view`")?;
                if copy.source().trim().is_empty() {
                    return Err("`copy` cannot be empty".into());
                }
                ActionKind::Copy(copy)
            }
            (None, None, None, Some(set)) => {
                refuse(&for_commands, "runs a command")?;
                refuse(&for_views, "goes to a `view`")?;
                if set.is_empty() {
                    return Err("`set` cannot be empty".into());
                }
                ActionKind::Set(set)
            }
            (None, None, None, None) => {
                return Err(
                    "an action needs `run`, a command to run, `view`, a view to go to, `copy`, a value to copy, or `set`, vars to set"
                        .into(),
                );
            }
            _ => {
                return Err(
                    "`run`, `view`, `copy`, and `set` are exclusive: an action runs a command, goes to a view, copies a value, or sets vars"
                        .into(),
                );
            }
        };
        if when.as_ref().is_some_and(|when| when.literal().is_some()) {
            return Err("`when` must be an expression in curlies".into());
        }
        Ok(Self { kind, help, when })
    }
}

impl CommandConfig {
    /// Refuse settings that don't go together.
    fn checked(self) -> Result<Self, String> {
        let handoff = self.mode == ShellMode::Handoff;
        let mistake = if self.run.trim().is_empty() {
            "`run` cannot be empty"
        } else if self.background_limit.limit() == 0 {
            "`background_limit` can't be 0, or nothing would run"
        } else if handoff && self.refresh != Refresh::None {
            "a handoff quits Portal, so it cannot refresh"
        } else if handoff && self.run_on != RunOn::Current {
            "a handoff takes one row, so `run_on` must be \"current\""
        } else if handoff && self.invalidates.is_some() {
            "a handoff quits Portal, so it cannot invalidate"
        } else {
            return Ok(self);
        };
        Err(mistake.into())
    }
}

/// The names of actions, written as one name or a list of them, where the first
/// that applies is the one meant.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Names(pub Vec<String>);

impl From<&str> for Names {
    fn from(name: &str) -> Self {
        Self(vec![name.to_string()])
    }
}

impl Names {
    fn listed<'de, A: SeqAccess<'de>>(seq: A) -> Result<Self, A::Error> {
        let names = Vec::<String>::deserialize(SeqAccessDeserializer::new(seq))?;
        match names.is_empty() {
            true => Err(Error::custom("a list of actions can't be empty")),
            false => Ok(Self(names)),
        }
    }
}

struct NamesVisitor;

impl<'de> Visitor<'de> for NamesVisitor {
    type Value = Names;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("an action name or a list of them")
    }

    fn visit_str<E: Error>(self, value: &str) -> Result<Self::Value, E> {
        Ok(value.into())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
        Names::listed(seq)
    }
}

impl<'de> Deserialize<'de> for Names {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(NamesVisitor)
    }
}

/// What a key is bound to: an action's name or a list of names, an action
/// written in its place, or nothing, written `false`.
#[derive(Debug, Clone)]
pub enum KeyBindingConfig {
    Named(Names),
    Inline(Arc<ActionConfig>),
    Off,
}

/// Reads a binding by what it is written as, so that a mistake in a table is
/// told as one.
struct BindingVisitor;

impl<'de> Visitor<'de> for BindingVisitor {
    type Value = KeyBindingConfig;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(
            "an action name, a list of them, a table with `run`, or `false` to turn the key off",
        )
    }

    fn visit_bool<E: Error>(self, value: bool) -> Result<Self::Value, E> {
        match value {
            false => Ok(KeyBindingConfig::Off),
            true => Err(E::invalid_value(Unexpected::Bool(value), &self)),
        }
    }

    fn visit_str<E: Error>(self, value: &str) -> Result<Self::Value, E> {
        NamesVisitor.visit_str(value).map(KeyBindingConfig::Named)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
        Names::listed(seq).map(KeyBindingConfig::Named)
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
        let action = ActionConfig::deserialize(MapAccessDeserializer::new(map))?;
        Ok(KeyBindingConfig::Inline(Arc::new(action)))
    }
}

impl<'de> Deserialize<'de> for KeyBindingConfig {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(BindingVisitor)
    }
}

/// Every key of a keybindings table must be one, and only once. `path` says
/// where the table is.
pub fn check_keys<'a>(
    keys: impl IntoIterator<Item = &'a String>,
    path: &str,
) -> anyhow::Result<()> {
    let mut seen = HashMap::new();
    for written in keys {
        let Some(key) = parse_key(written) else {
            anyhow::bail!(
                "{path}.{written}: `{written}` is not a key; write a character, or a name such as `<Enter>`, `<C-c>`, or `<S-Tab>`"
            );
        };
        if let Some(other) = seen.insert(key, written) {
            anyhow::bail!("{path}.{written}: the same key as `{other}`");
        }
    }
    Ok(())
}

/// A key as bound in the config. Shift is tracked only for Space and for keys
/// that aren't characters, since any other shifted character is a different
/// character.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    pub code: KeyCode,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl From<KeyCode> for Key {
    fn from(code: KeyCode) -> Self {
        Self {
            code,
            shift: false,
            ctrl: false,
            alt: false,
        }
    }
}

impl From<KeyEvent> for Key {
    fn from(event: KeyEvent) -> Self {
        let ctrl = event.modifiers.contains(KeyModifiers::CONTROL);
        // A shifted character is a different character, except for a space.
        let shift = event.modifiers.contains(KeyModifiers::SHIFT)
            && !matches!(event.code, KeyCode::Char(c) if c != ' ');
        // Most terminals can't tell Ctrl+P from Ctrl+Shift+P.
        let code = match event.code {
            KeyCode::Char(c) if ctrl => KeyCode::Char(c.to_ascii_lowercase()),
            code => code,
        };
        Self {
            code,
            shift,
            ctrl,
            alt: event.modifiers.contains(KeyModifiers::ALT),
        }
    }
}

/// Parse a yazi-style key string.
///
/// A character stands for itself. Named keys are `<Enter>`, `<Esc>`, `<Left>`,
/// `<Right>`, `<Up>`, `<Down>`, `<Backspace>`, `<Tab>`, and `<Space>`. `C-` and
/// `A-` add Ctrl and Alt, as in `<C-c>`, and `S-` adds Shift to a named key,
/// though only some terminals can tell `<S-Enter>` from `<Enter>`.
pub fn parse_key(raw: &str) -> Option<Key> {
    let character = |name: &str| {
        let mut chars = name.chars();
        let c = chars.next()?;
        (chars.next().is_none() && (c.is_ascii_alphanumeric() || c.is_ascii_punctuation()))
            .then_some(c)
    };
    let Some(mut name) = raw
        .strip_prefix('<')
        .and_then(|rest| rest.strip_suffix('>'))
        .filter(|name| !name.is_empty())
    else {
        return character(raw).map(|c| KeyCode::Char(c).into());
    };

    let (mut ctrl, mut alt, mut shift) = (false, false, false);
    loop {
        if let Some(rest) = name.strip_prefix("C-") {
            (ctrl, name) = (true, rest);
        } else if let Some(rest) = name.strip_prefix("A-") {
            (alt, name) = (true, rest);
        } else if let Some(rest) = name.strip_prefix("S-") {
            (shift, name) = (true, rest);
        } else {
            break;
        }
    }
    let code = match name {
        "Enter" => KeyCode::Enter,
        "Esc" => KeyCode::Esc,
        "Left" => KeyCode::Left,
        "Right" => KeyCode::Right,
        "Up" => KeyCode::Up,
        "Down" => KeyCode::Down,
        "Backspace" => KeyCode::Backspace,
        // Terminals report Shift+Tab as a key of its own.
        "Tab" if shift => {
            shift = false;
            KeyCode::BackTab
        }
        "Tab" => KeyCode::Tab,
        "Space" => KeyCode::Char(' '),
        // In brackets, a character needs Ctrl or Alt; shifted, it's its capital.
        _ if (ctrl || alt) && !shift => {
            let c = character(name)?;
            KeyCode::Char(if ctrl { c.to_ascii_lowercase() } else { c })
        }
        _ => return None,
    };
    Some(Key {
        code,
        shift,
        ctrl,
        alt,
    })
}

const VIEW: Option<MenuGroup> = Some(MenuGroup::View);
const GLOBAL: Option<MenuGroup> = Some(MenuGroup::Global);

/// Every built-in action: the name a keybinding gives it, and the action
/// picker's tab that lists it, in the order listed there. A name is the only
/// way to bind one, so a new built-in goes here.
pub const BUILTINS: &[(&str, Action, Option<MenuGroup>)] = &[
    ("reload", Action::Reload, VIEW),
    ("refresh", Action::Refresh, VIEW),
    ("refresh_current", Action::RefreshCurrent, VIEW),
    ("next_sort", Action::NextSort, VIEW),
    ("sort_picker", Action::SortPicker, VIEW),
    ("unsort", Action::Unsort, VIEW),
    ("toggle_select", Action::ToggleSelect, VIEW),
    ("select_range", Action::SelectRange, VIEW),
    ("show_selected", Action::ShowSelected, VIEW),
    ("clear_selection", Action::ClearSelection, VIEW),
    ("search", Action::Search, VIEW),
    ("search_backward", Action::SearchBackward, VIEW),
    ("search_next", Action::SearchNext, VIEW),
    ("search_previous", Action::SearchPrevious, VIEW),
    ("clear_search", Action::ClearSearch, VIEW),
    ("filter", Action::Filter, VIEW),
    ("clear_filter", Action::ClearFilter, VIEW),
    ("clear", Action::Clear, VIEW),
    ("navigate_down", Action::NavigateDown, VIEW),
    ("navigate_up", Action::NavigateUp, VIEW),
    ("jump_top", Action::JumpTop, VIEW),
    ("jump_bottom", Action::JumpBottom, VIEW),
    ("view_picker", Action::ViewPicker, GLOBAL),
    ("back", Action::Back, GLOBAL),
    ("forward", Action::Forward, GLOBAL),
    ("theme_picker", Action::ThemePicker, GLOBAL),
    ("toggle_filter_on", Action::ToggleFilterOn, GLOBAL),
    ("help", Action::Help, GLOBAL),
    ("show_errors", Action::ShowErrors, GLOBAL),
    ("quit", Action::Quit, GLOBAL),
    // The default action's keys show on the view's own action, and the picker
    // is what `action_picker` opens.
    ("default_action", Action::DefaultAction, None),
    ("action_picker", Action::ActionPicker, None),
];

/// The built-in action of this name, or else the one of the view's `actions`.
fn named_action(name: &str, actions: &IndexMap<String, Arc<ActionConfig>>) -> Option<Action> {
    BUILTINS
        .iter()
        .find(|(builtin, ..)| *builtin == name)
        .map(|(_, action, _)| action.clone())
        .or_else(|| actions.get(name).cloned().map(Action::Custom))
}

/// Convert a config keybinding value into an `Action`. A named action is a
/// built-in one, or one of the view's actions in `actions`. A list leaves out
/// the names there is nothing for.
pub fn parse_action(
    raw: &KeyBindingConfig,
    actions: &IndexMap<String, Arc<ActionConfig>>,
) -> Option<Action> {
    match raw {
        KeyBindingConfig::Off => Some(Action::Nothing),
        KeyBindingConfig::Named(Names(names)) => {
            let mut found: Vec<Action> = names
                .iter()
                .filter_map(|name| named_action(name, actions))
                .collect();
            match found.len() {
                0 | 1 => found.pop(),
                _ => Some(Action::FirstOf(found)),
            }
        }
        KeyBindingConfig::Inline(action) => Some(Action::Custom(action.clone())),
    }
}

/// Human-readable display string for a key, using config syntax.
pub fn key_display(key: &Key) -> String {
    let (name, shift) = match &key.code {
        KeyCode::BackTab => ("Tab".to_string(), true),
        KeyCode::Char(' ') => ("Space".to_string(), key.shift),
        KeyCode::Char(c) if !key.ctrl && !key.alt => return c.to_string(),
        KeyCode::Char(c) => (c.to_string(), false),
        code => (format!("{code:?}"), key.shift),
    };
    let ctrl = if key.ctrl { "C-" } else { "" };
    let alt = if key.alt { "A-" } else { "" };
    let shift = if shift { "S-" } else { "" };
    format!("<{ctrl}{alt}{shift}{name}>")
}

impl Action {
    /// What the action picker calls it.
    pub fn desc(&self) -> String {
        match self {
            Action::Nothing => "Nothing".into(),
            Action::NavigateDown => "Navigate down".into(),
            Action::NavigateUp => "Navigate up".into(),
            Action::JumpTop => "Jump to top".into(),
            Action::JumpBottom => "Jump to bottom".into(),

            Action::Quit => "Quit".into(),
            Action::Clear => "Clear filter and search".into(),
            Action::ClearFilter => "Clear the filter".into(),
            Action::ClearSearch => "Clear the search".into(),
            Action::Back => "Back to the last view".into(),
            Action::Forward => "Forward again".into(),
            Action::Help => "Toggle help".into(),
            Action::Filter => "Filter items".into(),
            Action::ToggleFilterOn => "Toggle filtering on Enter".into(),
            Action::Search => "Search forward".into(),
            Action::SearchBackward => "Search backward".into(),
            Action::SearchNext => "Next match".into(),
            Action::SearchPrevious => "Previous match".into(),
            Action::ToggleSelect => "Toggle selection".into(),
            Action::SelectRange => "Select a range".into(),
            Action::ClearSelection => "Clear the selection".into(),
            Action::ShowSelected => "Show selected only".into(),
            Action::RefreshCurrent => "Refresh this item".into(),
            Action::Refresh => "Refresh details".into(),
            Action::Reload => "Reload everything".into(),
            Action::ShowErrors => "Show error log".into(),
            Action::NextSort => "Next sort".into(),
            Action::SortPicker => "Choose sort".into(),
            Action::Unsort => "Clear the sort".into(),
            Action::ViewPicker => "Choose view".into(),
            Action::ThemePicker => "Choose theme".into(),
            Action::DefaultAction => "Run the default action".into(),
            Action::ActionPicker => "Choose an action".into(),
            Action::Custom(action) => action.desc(),
            Action::FirstOf(_) => "Run the first that applies".into(),
        }
    }
}

/// Put keys in the order they're listed, plain characters before those in
/// angle brackets, and join them.
fn key_list(keys: &mut [Key]) -> String {
    keys.sort_by_cached_key(|key| {
        let display = key_display(key);
        (display.starts_with('<'), display)
    });
    keys.iter().map(key_display).collect::<Vec<_>>().join(" / ")
}

/// The keys bound to the actions `wanted` picks, listed as one label, which is
/// empty when there are none.
pub fn keys_for(keymap: &HashMap<Key, Action>, wanted: impl Fn(&Action) -> bool) -> String {
    let mut keys: Vec<Key> = keymap
        .iter()
        .filter(|(_, action)| wanted(action))
        .map(|(key, _)| *key)
        .collect();
    key_list(&mut keys)
}

/// The actions of the config that have a key, one of each with its keys joined,
/// in the order to list them: handoffs, then what runs in the foreground, then
/// what runs in the background, then the rest.
pub fn bound_actions(keymap: &HashMap<Key, Action>) -> Vec<(&Arc<ActionConfig>, String)> {
    let mut groups: HashMap<&Arc<ActionConfig>, Vec<Key>> = HashMap::new();
    for (key, action) in keymap {
        if let Action::Custom(action) = action {
            groups.entry(action).or_default().push(*key);
        }
    }
    let mut rows: Vec<_> = groups
        .into_iter()
        .map(|(action, mut keys)| (action, key_list(&mut keys)))
        .collect();
    rows.sort_by(|(a, a_keys), (b, b_keys)| (a.order(), a_keys).cmp(&(b.order(), b_keys)));
    rows
}

/// The keys worth showing along the bottom, read from the keymap in effect so a
/// rebound key is never wrong: each as its key and what it does. An action
/// with no key is left out. Those at the end are the first to go where there's
/// no room, so `help`, which leads to the rest, is first.
pub fn hints(keymap: &HashMap<Key, Action>) -> Vec<(String, &'static str)> {
    hints_where(keymap, |_| true)
}

/// The same, for only the actions `shown` accepts.
pub fn hints_where(
    keymap: &HashMap<Key, Action>,
    shown: impl Fn(&Action) -> bool,
) -> Vec<(String, &'static str)> {
    let hints: [(Action, &str); 7] = [
        (Action::Help, "help"),
        (Action::Search, "search"),
        (Action::Filter, "filter"),
        (Action::ActionPicker, "actions"),
        (Action::ViewPicker, "views"),
        (Action::ThemePicker, "themes"),
        (Action::Quit, "quit"),
    ];
    hints
        .into_iter()
        .filter(|(action, _)| shown(action))
        .filter_map(|(action, label)| Some((key_for(keymap, &action)?, label)))
        .collect()
}

/// The key to show for an action: a plain key before one in angle brackets, and
/// none when the action has no key.
pub fn key_for(keymap: &HashMap<Key, Action>, action: &Action) -> Option<String> {
    keymap
        .iter()
        .filter(|(_, bound)| *bound == action)
        .map(|(key, _)| key_display(key))
        .min_by_key(|key| (key.starts_with('<'), key.clone()))
}

/// Build a keymap from keybindings and the actions they may name.
pub fn build_keymap(
    config_bindings: &HashMap<String, KeyBindingConfig>,
    actions: &IndexMap<String, Arc<ActionConfig>>,
) -> HashMap<Key, Action> {
    let mut keymap = HashMap::new();

    for (key_str, binding) in config_bindings {
        if let Some(key) = parse_key(key_str)
            && let Some(action) = parse_action(binding, actions)
        {
            keymap.insert(key, action);
        }
    }

    keymap
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_actions() -> IndexMap<String, Arc<ActionConfig>> {
        IndexMap::new()
    }

    /// Build a keymap from the embedded defaults.toml (what the app actually uses).
    fn default_keymap() -> HashMap<Key, Action> {
        let config =
            crate::config::Config::from_str(include_str!("../config/defaults.toml")).unwrap();
        build_keymap(&config.keybindings, &no_actions())
    }

    // ── parse_key ────────────────────────────────────────────────────

    #[test]
    fn parse_named_keys() {
        assert_eq!(parse_key("<Enter>"), Some(KeyCode::Enter.into()));
        assert_eq!(parse_key("<Esc>"), Some(KeyCode::Esc.into()));
        assert_eq!(parse_key("<Left>"), Some(KeyCode::Left.into()));
        assert_eq!(parse_key("<Right>"), Some(KeyCode::Right.into()));
        assert_eq!(parse_key("<Up>"), Some(KeyCode::Up.into()));
        assert_eq!(parse_key("<Down>"), Some(KeyCode::Down.into()));
        assert_eq!(parse_key("<Backspace>"), Some(KeyCode::Backspace.into()));
        assert_eq!(parse_key("<Tab>"), Some(KeyCode::Tab.into()));
    }

    #[test]
    fn parse_space_key() {
        assert_eq!(parse_key("<Space>"), Some(KeyCode::Char(' ').into()));
    }

    #[test]
    fn parse_lowercase_letter() {
        assert_eq!(parse_key("a"), Some(KeyCode::Char('a').into()));
        assert_eq!(parse_key("z"), Some(KeyCode::Char('z').into()));
    }

    #[test]
    fn parse_uppercase_letter() {
        assert_eq!(parse_key("A"), Some(KeyCode::Char('A').into()));
        assert_eq!(parse_key("G"), Some(KeyCode::Char('G').into()));
    }

    #[test]
    fn parse_digit() {
        assert_eq!(parse_key("0"), Some(KeyCode::Char('0').into()));
        assert_eq!(parse_key("7"), Some(KeyCode::Char('7').into()));
    }

    #[test]
    fn parse_punctuation() {
        assert_eq!(parse_key("!"), Some(KeyCode::Char('!').into()));
        assert_eq!(parse_key("?"), Some(KeyCode::Char('?').into()));
        assert_eq!(parse_key("/"), Some(KeyCode::Char('/').into()));
    }

    // NOTE: <C-r>, <M-x> return None because modifier keys aren't
    // implemented yet — not because they *shouldn't* be supported.
    // If modifier support is added, update these assertions.
    #[test]
    fn parse_unknown_named_key() {
        assert_eq!(parse_key("<F5>"), None);
        assert_eq!(parse_key("<M-x>"), None);
    }

    #[test]
    fn parse_multi_char_string() {
        assert_eq!(parse_key("ab"), None);
        assert_eq!(parse_key("jk"), None);
    }

    #[test]
    fn parse_empty_string() {
        assert_eq!(parse_key(""), None);
    }

    // ── parse_action ─────────────────────────────────────────────────

    #[test]
    fn parse_all_builtin_actions() {
        let pairs = [
            ("navigate_down", Action::NavigateDown),
            ("navigate_up", Action::NavigateUp),
            ("jump_top", Action::JumpTop),
            ("jump_bottom", Action::JumpBottom),
            ("quit", Action::Quit),
            ("help", Action::Help),
            ("filter", Action::Filter),
            ("clear", Action::Clear),
            ("clear_filter", Action::ClearFilter),
            ("clear_search", Action::ClearSearch),
            ("search", Action::Search),
            ("search_backward", Action::SearchBackward),
            ("search_next", Action::SearchNext),
            ("search_previous", Action::SearchPrevious),
            ("next_sort", Action::NextSort),
            ("sort_picker", Action::SortPicker),
            ("unsort", Action::Unsort),
            ("view_picker", Action::ViewPicker),
            ("theme_picker", Action::ThemePicker),
            ("toggle_select", Action::ToggleSelect),
            ("select_range", Action::SelectRange),
            ("show_selected", Action::ShowSelected),
            ("clear_selection", Action::ClearSelection),
            ("refresh_current", Action::RefreshCurrent),
            ("refresh", Action::Refresh),
            ("reload", Action::Reload),
            ("show_errors", Action::ShowErrors),
        ];
        for (name, expected) in pairs {
            let cfg = KeyBindingConfig::Named(name.into());
            assert_eq!(
                parse_action(&cfg, &no_actions()),
                Some(expected),
                "mismatch for '{name}'"
            );
        }
    }

    #[test]
    fn parse_unknown_action() {
        let cfg = KeyBindingConfig::Named("nonexistent".into());
        assert_eq!(parse_action(&cfg, &no_actions()), None);
    }

    #[test]
    fn an_action_written_at_its_key_is_read_like_any_other() {
        for (written, called) in [
            ("run = \"lazygit\"", "lazygit"),
            ("run = \"code .\"\nmode = \"background\"", "code . (bg)"),
            ("run = \"cd\"\nmode = \"handoff\"\nhelp = \"Go\"", "Go ✦"),
            ("copy = \"{item.sha}\"", "Copy {item.sha}"),
        ] {
            let written = Arc::new(action(written).unwrap());
            let bound = parse_action(&KeyBindingConfig::Inline(written.clone()), &no_actions());
            assert_eq!(bound, Some(Action::Custom(written)));
            assert_eq!(bound.unwrap().desc(), called);
        }
    }

    #[test]
    fn a_name_that_is_no_built_in_is_an_action_of_the_view() {
        let lazygit = Arc::new(action("run = \"lazygit\"").unwrap());
        let actions = IndexMap::from([("lazygit".to_string(), lazygit.clone())]);
        assert_eq!(
            parse_action(&KeyBindingConfig::Named("lazygit".into()), &actions),
            Some(Action::Custom(lazygit))
        );
    }

    // ── key_display ──────────────────────────────────────────────────

    #[test]
    fn display_special_keys() {
        assert_eq!(key_display(&KeyCode::Enter.into()), "<Enter>");
        assert_eq!(key_display(&KeyCode::Esc.into()), "<Esc>");
        assert_eq!(key_display(&KeyCode::Backspace.into()), "<Backspace>");
        assert_eq!(key_display(&KeyCode::Tab.into()), "<Tab>");
        assert_eq!(key_display(&KeyCode::Left.into()), "<Left>");
        assert_eq!(key_display(&KeyCode::Right.into()), "<Right>");
        assert_eq!(key_display(&KeyCode::Up.into()), "<Up>");
        assert_eq!(key_display(&KeyCode::Down.into()), "<Down>");
    }

    #[test]
    fn display_space() {
        assert_eq!(key_display(&KeyCode::Char(' ').into()), "<Space>");
    }

    #[test]
    fn display_regular_char() {
        assert_eq!(key_display(&KeyCode::Char('j').into()), "j");
        assert_eq!(key_display(&KeyCode::Char('G').into()), "G");
        assert_eq!(key_display(&KeyCode::Char('/').into()), "/");
    }

    #[test]
    fn modifiers_are_part_of_a_key() {
        for name in [
            "<C-c>",
            "<A-f>",
            "<C-A-x>",
            "<S-Up>",
            "<C-Space>",
            "<C-[>",
            "<",
            ">",
        ] {
            assert_eq!(key_display(&parse_key(name).unwrap()), name);
        }
        let ctrl_shift = KeyEvent::new(
            KeyCode::Char('P'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        );
        assert_eq!(Some(Key::from(ctrl_shift)), parse_key("<C-p>"));
        assert_ne!(parse_key("<C-p>"), parse_key("p"));
        for wrong in ["<a>", "<S-a>", "<C->", "<C-pp>", "<>"] {
            assert_eq!(parse_key(wrong), None, "{wrong}");
        }
    }

    // ── build_keymap ─────────────────────────────────────────────────

    #[test]
    fn defaults_bind_search_filter_and_help() {
        let map = default_keymap();
        let action = |c| map.get(&Key::from(KeyCode::Char(c))).cloned();
        assert_eq!(action('/'), Some(Action::Search));
        assert_eq!(action('?'), Some(Action::Help));
        assert_eq!(
            map.values()
                .filter(|a| matches!(a, Action::SearchBackward))
                .count(),
            0,
            "searching backward is an action to bind, with no key by default"
        );
        assert_eq!(action('n'), Some(Action::SearchNext));
        assert_eq!(action('N'), Some(Action::SearchPrevious));
        assert_eq!(action('='), Some(Action::Filter));
        assert_eq!(action('h'), None, "views bind `h` to go up");
        assert_eq!(map.get(&Key::from(KeyCode::Esc)), Some(&Action::Clear));
        assert_eq!(
            map.values()
                .filter(|a| matches!(a, Action::ClearFilter | Action::ClearSearch))
                .count(),
            0,
            "single-purpose clear actions stay unbound by default"
        );
    }

    #[test]
    fn defaults_bind_both_sort_keys_and_leave_unsort_unbound() {
        let map = default_keymap();
        assert_eq!(
            map.get(&Key::from(KeyCode::Char('s'))),
            Some(&Action::NextSort)
        );
        assert_eq!(
            map.get(&Key::from(KeyCode::Char('S'))),
            Some(&Action::SortPicker)
        );
        assert_eq!(
            map.values()
                .filter(|action| matches!(action, Action::Unsort))
                .count(),
            0,
            "unsort is an action to bind, with no key by default"
        );
    }

    #[test]
    fn defaults_bind_refresh_to_details_and_leave_reload_unbound() {
        let map = default_keymap();
        assert_eq!(
            map.get(&Key::from(KeyCode::Char('r'))),
            Some(&Action::RefreshCurrent)
        );
        assert_eq!(
            map.get(&Key::from(KeyCode::Char('R'))),
            Some(&Action::Refresh)
        );
        assert_eq!(
            map.values()
                .filter(|action| matches!(action, Action::Reload))
                .count(),
            0,
            "reload is an action to bind, with no key by default"
        );
    }

    #[test]
    fn refresh_actions_describe_refreshing_details() {
        assert_eq!(Action::RefreshCurrent.desc(), "Refresh this item");
        assert_eq!(Action::Refresh.desc(), "Refresh details");
        assert_eq!(Action::Reload.desc(), "Reload everything");
    }

    #[test]
    fn build_keymap_defaults_present() {
        let map = default_keymap();
        assert_eq!(
            map.get(&KeyCode::Char('j').into()),
            Some(&Action::NavigateDown)
        );
        assert_eq!(
            map.get(&KeyCode::Char('k').into()),
            Some(&Action::NavigateUp)
        );
        assert_eq!(map.get(&KeyCode::Char('q').into()), Some(&Action::Quit));
        assert_eq!(
            map.get(&KeyCode::Char('v').into()),
            Some(&Action::ViewPicker)
        );
    }

    #[test]
    fn build_keymap_user_override() {
        let mut bindings = default_config_keybindings();
        bindings.insert("x".into(), KeyBindingConfig::Named("quit".into()));
        let map = build_keymap(&bindings, &no_actions());
        assert_eq!(map.get(&KeyCode::Char('x').into()), Some(&Action::Quit));
        assert_eq!(map.get(&KeyCode::Char('q').into()), Some(&Action::Quit));
    }

    #[test]
    fn build_keymap_ignores_invalid_key() {
        let mut bindings = default_config_keybindings();
        bindings.insert("<F5>".into(), KeyBindingConfig::Named("quit".into()));
        let map = build_keymap(&bindings, &no_actions());
        assert_eq!(map.get(&KeyCode::Char('q').into()), Some(&Action::Quit));
    }

    #[test]
    fn build_keymap_ignores_invalid_action() {
        let mut bindings = default_config_keybindings();
        bindings.insert("x".into(), KeyBindingConfig::Named("bogus".into()));
        let map = build_keymap(&bindings, &no_actions());
        assert_eq!(map.get(&KeyCode::Char('x').into()), None);
    }

    fn default_config_keybindings() -> HashMap<String, KeyBindingConfig> {
        let config =
            crate::config::Config::from_str(include_str!("../config/defaults.toml")).unwrap();
        config.keybindings
    }

    #[test]
    fn shift_enter_is_its_own_key() {
        let shifted = Key {
            shift: true,
            ..KeyCode::Enter.into()
        };
        assert_eq!(parse_key("<S-Enter>"), Some(shifted));
        assert_eq!(key_display(&shifted), "<S-Enter>");
        let event = KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT);
        assert_eq!(Key::from(event), shifted);
        // A shifted letter is just the uppercase letter.
        let letter = KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT);
        assert_eq!(Key::from(letter), KeyCode::Char('G').into());
    }

    // ── hints ────────────────────────────────────────────────────────

    #[test]
    fn hints_follow_the_keys_in_effect() {
        let mut keymap = default_keymap();
        let shown = |keymap: &HashMap<Key, Action>| {
            hints(keymap)
                .into_iter()
                .map(|(key, what)| format!("{key} {what}"))
                .collect::<Vec<_>>()
        };
        assert!(shown(&keymap).contains(&"/ search".to_string()));
        assert!(shown(&keymap).contains(&"q quit".to_string()));

        // Rebind search, and unbind quit.
        keymap.remove(&parse_key("/").unwrap());
        keymap.insert(parse_key("<C-f>").unwrap(), Action::Search);
        keymap.retain(|_, action| *action != Action::Quit);
        let now = shown(&keymap);
        assert!(now.contains(&"<C-f> search".to_string()), "got: {now:?}");
        assert!(!now.iter().any(|hint| hint.ends_with(" quit")));
    }

    #[test]
    fn the_views_hint_names_the_key_that_picks_a_view() {
        let keymap = default_keymap();
        assert!(
            hints(&keymap)
                .iter()
                .any(|(key, what)| *what == "views" && key == "v")
        );
    }

    // ── actions that go to a view ────────────────────────────────────

    fn action(toml: &str) -> Result<ActionConfig, toml::de::Error> {
        toml::from_str(toml)
    }

    #[test]
    fn an_action_with_a_view_goes_there() {
        let action = action(
            "view = \"branches\"\nwith = { repo = \"{item.path}\" }\nhelp = \"Its branches\"\n",
        )
        .unwrap();
        assert_eq!(action.desc(), "Its branches");
        assert!(action.needs_item());
        let ActionKind::Goto(goto) = action.kind else {
            panic!("it goes to a view");
        };
        assert_eq!(goto.view.literal(), Some("branches"));
        assert_eq!(goto.with["repo"].source(), "{item.path}");
        assert_eq!(goto.cursor, None);
    }

    #[test]
    fn a_goto_without_help_says_where_it_goes() {
        let action = action("view = \"branches\"").unwrap();
        assert_eq!(action.desc(), "Go to branches");
        assert!(!action.needs_item());
    }

    #[test]
    fn a_goto_that_works_out_its_view_doesnt_show_how() {
        for (view, needs_item) in [("{view.name}", false), ("{item.viewer}", true)] {
            let action = action(&format!("view = \"{view}\"")).unwrap();
            assert_eq!(action.desc(), "Go to another view", "{view}");
            assert_eq!(action.needs_item(), needs_item, "{view}");
        }
    }

    /// The command an action written as this runs.
    fn command(toml: &str) -> CommandConfig {
        match action(toml).unwrap().kind {
            ActionKind::Run(command) => command,
            kind => panic!("it runs no command: {kind:?}"),
        }
    }

    #[test]
    fn an_action_can_ask_a_question_first() {
        let asked = command("run = \"rm\"\nconfirm = \"Sure?\"\n");
        assert_eq!(asked.confirm.as_ref().map(Argument::source), Some("Sure?"));
    }

    #[test]
    fn confirm_false_asks_nothing_and_true_or_empty_is_a_mistake() {
        assert_eq!(command("run = \"rm\"\nconfirm = false\n").confirm, None);

        let truth = action("run = \"rm\"\nconfirm = true\n").unwrap_err();
        assert!(truth.to_string().contains("write the question"), "{truth}");
        let empty = action("run = \"rm\"\nconfirm = \" \"\n").unwrap_err();
        assert!(empty.to_string().contains("can't be empty"), "{empty}");
        let goto = action("view = \"a\"\nconfirm = \"Sure?\"\n").unwrap_err();
        assert!(goto.to_string().contains("`confirm`"), "{goto}");
    }

    #[test]
    fn a_command_says_what_it_makes_stale_in_another_view() {
        let invalidates = |text: &str| command(&format!("run = \"rm\"\n{text}\n")).invalidates;
        assert_eq!(invalidates(""), None);
        assert_eq!(
            invalidates("invalidates = { view = \"repos\", item = \"{vars.repo}\" }"),
            Some(Invalidates {
                view: "repos".into(),
                item: Some(Argument::compile("{vars.repo}").unwrap()),
            })
        );
        assert_eq!(
            invalidates("invalidates = { view = \"repos\" }"),
            Some(Invalidates {
                view: "repos".into(),
                item: None,
            })
        );
        let unknown = action("run = \"rm\"\ninvalidates = { view = \"a\", row = \"b\" }\n");
        assert!(unknown.is_err(), "unknown fields are mistakes");
        let goto = action("view = \"a\"\ninvalidates = { view = \"b\" }\n").unwrap_err();
        assert!(goto.to_string().contains("`invalidates`"), "{goto}");
    }

    #[test]
    fn an_action_is_a_command_or_a_view_and_never_both() {
        let shell = action("run = \"ls\"\nmode = \"background\"\n").unwrap();
        assert!(matches!(shell.kind, ActionKind::Run(_)));

        let both = action("run = \"ls\"\nview = \"x\"\n").unwrap_err();
        assert!(both.to_string().contains("exclusive"), "{both}");
        let neither = action("help = \"x\"\n").unwrap_err();
        assert!(neither.to_string().contains("needs `run`"), "{neither}");
        let cursor = action("run = \"ls\"\ncursor = \"b\"\n").unwrap_err();
        assert!(cursor.to_string().contains("`cursor`"), "{cursor}");
        let with = action("run = \"ls\"\nwith = { a = \"b\" }\n").unwrap_err();
        assert!(with.to_string().contains("`with`"), "{with}");
        let mode = action("view = \"x\"\nmode = \"background\"\n").unwrap_err();
        assert!(mode.to_string().contains("`mode`"), "{mode}");
        let unknown = action("view = \"x\"\nvew = \"y\"\n").unwrap_err();
        assert!(unknown.to_string().contains("unknown field"), "{unknown}");
    }

    #[test]
    fn an_action_that_sets_vars_takes_none_of_another_kinds_options() {
        let set = action("set = { a = \"{vars.a}\" }\n").unwrap();
        assert!(!set.needs_item());
        assert_eq!(set.desc(), "Set a");
        let reads = action("set = { a = \"b\", c = \"{item.id}\" }\n").unwrap();
        assert!(reads.needs_item());
        assert_eq!(reads.desc(), "Set a, c");

        for other in ["run = \"ls\"", "view = \"x\"", "copy = \"x\""] {
            let both = action(&format!("set = {{ a = \"b\" }}\n{other}\n")).unwrap_err();
            assert!(both.to_string().contains("exclusive"), "{other}: {both}");
        }
        for (option, setting) in [
            ("mode = \"background\"", "`mode`"),
            ("refresh = \"list\"", "`refresh`"),
            ("run_on = \"matching\"", "`run_on`"),
            ("confirm = \"Sure?\"", "`confirm`"),
            ("unselect = true", "`unselect`"),
            ("foreground_pause = true", "`foreground_pause`"),
            ("background_limit = 2", "`background_limit`"),
            ("invalidates = { view = \"a\" }", "`invalidates`"),
            ("with = { a = \"b\" }", "`with`"),
            ("cursor = \"b\"", "`cursor`"),
        ] {
            let text = format!("set = {{ a = \"b\" }}\n{option}\n");
            let error = action(&text).unwrap_err().to_string();
            assert!(error.contains(setting), "{option}: {error}");
        }
        let empty = action("set = {}\n").unwrap_err();
        assert!(empty.to_string().contains("cannot be empty"), "{empty}");
    }

    #[test]
    fn shift_space_is_told_from_space_and_shifted_characters_are_not() {
        let shifted = |c| Key::from(KeyEvent::new(KeyCode::Char(c), KeyModifiers::SHIFT));
        assert_eq!(Some(shifted(' ')), parse_key("<S-Space>"));
        assert_ne!(parse_key("<S-Space>"), parse_key("<Space>"));
        assert_eq!(Some(shifted('X')), parse_key("X"));

        let keys = default_keymap();
        assert_eq!(keys[&parse_key("x").unwrap()], Action::ToggleSelect);
        assert_eq!(keys[&parse_key("<Space>").unwrap()], Action::ToggleSelect);
        assert_eq!(keys[&parse_key("X").unwrap()], Action::SelectRange);
        assert_eq!(keys[&parse_key("<S-Space>").unwrap()], Action::SelectRange);
        assert_eq!(keys[&parse_key("<C-x>").unwrap()], Action::ClearSelection);
        assert_eq!(keys[&parse_key("*").unwrap()], Action::ShowSelected);
        assert_eq!(key_for(&keys, &Action::SelectRange).as_deref(), Some("X"));
        assert_eq!(key_for(&keys, &Action::ShowSelected).as_deref(), Some("*"));
    }

    #[test]
    fn selected_or_current_and_unselect_are_read_for_commands() {
        let parsed = command("run = \"x\"\nrun_on = \"selected_or_current\"\nunselect = true\n");
        assert_eq!(parsed.run_on, RunOn::SelectedOrCurrent);
        assert!(parsed.unselect);
        assert!(!command("run = \"x\"\n").unselect);

        for (kind, text) in [
            ("view", "view = \"a\"\nunselect = true"),
            ("copy", "copy = \"x\"\nunselect = true"),
            ("set", "set = { a = \"b\" }\nunselect = true"),
        ] {
            let error = action(text).unwrap_err().to_string();
            assert!(error.contains("`unselect`"), "{kind}: {error}");
        }
    }

    // ── lists of actions and `when` ──────────────────────────────────

    fn bound(toml: &str) -> Result<HashMap<String, KeyBindingConfig>, toml::de::Error> {
        toml::from_str(toml)
    }

    #[test]
    fn a_list_takes_the_first_and_one_name_is_just_that() {
        let parsed = |binding: &str| {
            let keys = bound(&format!("k = {binding}")).unwrap();
            parse_action(&keys["k"], &no_actions())
        };
        assert_eq!(parsed("[\"quit\"]"), Some(Action::Quit));
        assert_eq!(parsed("[\"gone\", \"quit\"]"), Some(Action::Quit));
        assert_eq!(parsed("[\"gone\"]"), None);
        assert_eq!(
            parsed("[\"help\", \"quit\"]"),
            Some(Action::FirstOf(vec![Action::Help, Action::Quit]))
        );
    }

    #[test]
    fn a_list_must_hold_names_and_not_be_empty() {
        for (binding, why) in [
            ("[]", "can't be empty"),
            ("[1]", "expected a string"),
            ("[\"quit\", false]", "expected a string"),
            ("[{ run = \"x\" }]", "expected a string"),
        ] {
            let error = bound(&format!("k = {binding}")).unwrap_err().to_string();
            assert!(error.contains(why), "{binding}: {error}");
        }
    }

    #[test]
    fn when_must_be_one_expression_over_what_a_value_sees() {
        let action =
            |when: &str| toml::from_str::<ActionConfig>(&format!("copy = \"x\"\nwhen = {when}"));
        assert!(action("'{item.a == view.name && vars.b}'").is_ok());
        for (when, why) in [
            ("'true'", "must be an expression in curlies"),
            ("'item.a'", "must be an expression in curlies"),
            ("true", "expected a string"),
            ("'{count > 1}'", "there is no variable `count`"),
            ("'{item.}'", "when"),
        ] {
            let error = action(when).unwrap_err().to_string();
            assert!(error.contains(why), "{when}: {error}");
        }
    }
}
