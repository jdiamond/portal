/// Keybinding configuration: parse yazi-style key notation, build action maps.
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use indexmap::IndexMap;
use serde::de::value::MapAccessDeserializer;
use serde::de::{Error, MapAccess, Unexpected, Visitor};
use serde::{Deserialize, Deserializer};
use tokio::sync::Semaphore;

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
    /// The selected rows the filter leaves, or the row under the cursor when
    /// none are selected.
    Selected,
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

/// A user-facing action. Shell commands carry their config inline.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Action {
    NavigateDown,
    NavigateUp,
    JumpTop,
    JumpBottom,
    Quit,
    /// Clear the filter and any active search, or else the selection.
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
    /// Refresh the current item's details.
    RefreshCurrent,
    /// Refresh details for the filtered rows, or all items without a filter.
    Refresh,
    /// Run the list command again, then refresh details and sort scores.
    Reload,
    ShowErrors,
    NextSort,
    /// Choose a sort from the view's sorts.
    SelectSort,
    /// Clear the active sort.
    Unsort,
    /// Switch between filtering as you type and on `Enter`, for every view
    /// until Portal exits.
    ToggleFilterOn,
    SelectView,
    /// Choose a theme, seen as you move through them.
    SelectTheme,
    /// Run whatever the view names as its default.
    DefaultAction,
    /// List the actions for the current item.
    ActionMenu,
    /// Open another view of the file, with values from the current item.
    Goto {
        view: String,
        /// For each var of the view, what to set it to.
        with: BTreeMap<String, String>,
        /// The ID of the item of the view to put the cursor on.
        select: Option<String>,
        /// Label in the action picker; falls back to the view's name if absent.
        help: Option<String>,
    },
    /// Copy a literal or expression for the current item to the clipboard.
    Copy {
        /// The literal text or one expression in curlies.
        value: String,
        /// Label in the action picker; falls back to `Copy {value}` if absent.
        help: Option<String>,
    },
    Shell {
        command: String,
        mode: ShellMode,
        refresh: Refresh,
        run_on: RunOn,
        /// The question to ask first, as text or an expression.
        confirm: Option<String>,
        /// Whether to wait for `Enter` before leaving what it printed in the
        /// foreground.
        foreground_pause: bool,
        /// How many of its commands run at once in the background.
        background_limit: BackgroundLimit,
        /// What it makes stale in another view.
        invalidates: Option<Invalidates>,
        /// Label in the action picker; falls back to `command` if absent.
        help: Option<String>,
    },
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
    /// item the action ran on and the vars of the view it ran in. Without it,
    /// the whole view is listed again.
    #[serde(default)]
    pub item: Option<String>,
}

/// A shell action: a named command or an inline shell keybinding.
#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct CommandConfig {
    pub run: String,
    #[serde(default)]
    pub mode: ShellMode,
    /// What to reload after the command completes.
    #[serde(default)]
    pub refresh: Refresh,
    /// Which rows to run on; a handoff takes only the current one.
    #[serde(default)]
    pub run_on: RunOn,
    /// A question to answer before it runs, as text or an expression. `{count}`
    /// is how many items it will run on.
    #[serde(default)]
    pub confirm: Option<String>,
    /// Whether to wait for `Enter` once it has run, while what it printed is
    /// still on screen. No effect outside the foreground.
    #[serde(default)]
    pub foreground_pause: bool,
    /// How many of its commands run at once, however many times it is run. No
    /// effect outside the background.
    #[serde(default)]
    pub background_limit: BackgroundLimit,
    /// What it changes in another view of the file, which is to run its commands
    /// again for those rows the next time they're on screen.
    #[serde(default)]
    pub invalidates: Option<Invalidates>,
    /// Label in the action picker; falls back to `run` if absent.
    #[serde(default)]
    pub help: Option<String>,
}

/// Where an action takes you: another view of the same file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GotoConfig {
    pub view: String,
    /// The vars to set in the view, each with what to set it to: literal text,
    /// or an expression over the current item and this view's vars.
    pub with: BTreeMap<String, String>,
    /// The ID of the item of the view to put the cursor on, as text or an
    /// expression like a `with` value. Nothing happens if the view has no such
    /// item.
    pub select: Option<String>,
    /// Label in the action picker; falls back to the view's name.
    pub help: Option<String>,
}

/// Where an action copies a value from: a literal string or one expression over
/// the current item and this view's vars.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyConfig {
    pub copy: String,
    /// Label in the action picker.
    pub help: Option<String>,
}

/// A named action: a shell command to run, a view to go to, or a value to copy.
#[derive(Debug, Clone, Deserialize)]
#[serde(try_from = "RawAction")]
pub enum ActionConfig {
    Shell(CommandConfig),
    Goto(GotoConfig),
    Copy(CopyConfig),
}

impl ActionConfig {
    /// The shell command the action runs, if it runs one.
    pub fn run(&self) -> Option<&str> {
        match self {
            ActionConfig::Shell(command) => Some(&command.run),
            ActionConfig::Goto(_) | ActionConfig::Copy(_) => None,
        }
    }

    pub fn help(&self) -> Option<&str> {
        match self {
            ActionConfig::Shell(command) => command.help.as_deref(),
            ActionConfig::Goto(goto) => goto.help.as_deref(),
            ActionConfig::Copy(copy) => copy.help.as_deref(),
        }
    }
}

/// What `confirm` is written as: the question, or `false` to ask none, which is
/// how a tweak in `config.toml` turns a built-in view's question off.
#[derive(Deserialize)]
#[serde(transparent)]
struct Question(toml::Value);

impl Question {
    fn text(self) -> Result<Option<String>, String> {
        match self.0 {
            toml::Value::String(text) if text.trim().is_empty() => {
                Err("`confirm` can't be empty; write the question, or `false` for none".into())
            }
            toml::Value::String(text) => Ok(Some(text)),
            toml::Value::Boolean(false) => Ok(None),
            toml::Value::Boolean(true) => {
                Err("`confirm = true` doesn't say what to ask; write the question".into())
            }
            other => Err(format!(
                "`confirm` must be the question, or `false` for none, not {other}"
            )),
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
    foreground_pause: Option<bool>,
    background_limit: Option<BackgroundLimit>,
    invalidates: Option<Invalidates>,
    help: Option<String>,
    view: Option<String>,
    with: Option<BTreeMap<String, String>>,
    select: Option<String>,
    copy: Option<String>,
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
            foreground_pause,
            background_limit,
            invalidates,
            help,
            view,
            with,
            select,
            copy,
        } = raw;
        let kinds =
            usize::from(run.is_some()) + usize::from(view.is_some()) + usize::from(copy.is_some());
        if kinds > 1 {
            return Err(
                "`run`, `view`, and `copy` are exclusive: an action runs a command, goes to a view, or copies a value"
                    .into(),
            );
        }
        match (run, view, copy) {
            (None, None, None) => Err(
                "an action needs `run`, a command to run, `view`, a view to go to, or `copy`, a value to copy"
                    .into(),
            ),
            (Some(run), None, None) => {
                if with.is_some() || select.is_some() {
                    return Err(
                        "`with` and `select` are for an action that goes to a `view`".into(),
                    );
                }
                Ok(ActionConfig::Shell(CommandConfig {
                    run,
                    mode: mode.unwrap_or_default(),
                    refresh: refresh.unwrap_or_default(),
                    run_on: run_on.unwrap_or_default(),
                    confirm: confirm.map(Question::text).transpose()?.flatten(),
                    foreground_pause: foreground_pause.unwrap_or_default(),
                    background_limit: background_limit.unwrap_or_default(),
                    invalidates,
                    help,
                }))
            }
            (None, Some(view), None) => {
                if mode.is_some()
                    || refresh.is_some()
                    || run_on.is_some()
                    || confirm.is_some()
                    || foreground_pause.is_some()
                    || background_limit.is_some()
                    || invalidates.is_some()
                {
                    return Err(
                        "`mode`, `refresh`, `run_on`, `confirm`, `foreground_pause`, `background_limit`, and `invalidates` are for an action that runs a command"
                            .into(),
                    );
                }
                Ok(ActionConfig::Goto(GotoConfig {
                    view,
                    with: with.unwrap_or_default(),
                    select,
                    help,
                }))
            }
            (None, None, Some(copy)) => {
                if mode.is_some()
                    || refresh.is_some()
                    || run_on.is_some()
                    || confirm.is_some()
                    || foreground_pause.is_some()
                    || background_limit.is_some()
                    || invalidates.is_some()
                    || with.is_some()
                    || select.is_some()
                {
                    return Err(
                        "`mode`, `refresh`, `run_on`, `confirm`, `foreground_pause`, `background_limit`, `invalidates`, `with`, and `select` are not for an action that copies a value"
                            .into(),
                    );
                }
                Ok(ActionConfig::Copy(CopyConfig { copy, help }))
            }
            _ => unreachable!("the kinds check excludes more than one"),
        }
    }
}

impl From<&ActionConfig> for Action {
    fn from(config: &ActionConfig) -> Self {
        match config {
            ActionConfig::Shell(command) => Action::Shell {
                command: command.run.clone(),
                mode: command.mode,
                refresh: command.refresh,
                run_on: command.run_on,
                confirm: command.confirm.clone(),
                foreground_pause: command.foreground_pause,
                background_limit: command.background_limit.clone(),
                invalidates: command.invalidates.clone(),
                help: command.help.clone(),
            },
            ActionConfig::Goto(goto) => Action::Goto {
                view: goto.view.clone(),
                with: goto.with.clone(),
                select: goto.select.clone(),
                help: goto.help.clone(),
            },
            ActionConfig::Copy(copy) => Action::Copy {
                value: copy.copy.clone(),
                help: copy.help.clone(),
            },
        }
    }
}

/// What a key is bound to: an action's name, or a shell command of its own.
#[derive(Debug, Clone)]
pub enum KeyBindingConfig {
    Action(String),
    Shell(InlineShell),
}

/// A command written where its key is bound.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InlineShell {
    pub shell: String,
    #[serde(default)]
    pub mode: ShellMode,
    #[serde(default)]
    pub refresh: Refresh,
    #[serde(default)]
    pub run_on: RunOn,
    #[serde(default)]
    pub foreground_pause: bool,
    #[serde(default)]
    pub background_limit: BackgroundLimit,
}

/// Reads a binding by what it is written as, so that a mistake in a table is
/// told as one. `false`, which unbinds a key, is `None`.
struct BindingVisitor {
    may_unbind: bool,
}

impl<'de> Visitor<'de> for BindingVisitor {
    type Value = Option<KeyBindingConfig>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("an action name, or a table with `shell`")?;
        if self.may_unbind {
            formatter.write_str(", or `false` to unbind the key")?;
        }
        Ok(())
    }

    fn visit_bool<E: Error>(self, value: bool) -> Result<Self::Value, E> {
        if self.may_unbind && !value {
            return Ok(None);
        }
        Err(E::invalid_value(Unexpected::Bool(value), &self))
    }

    fn visit_str<E: Error>(self, value: &str) -> Result<Self::Value, E> {
        Ok(Some(KeyBindingConfig::Action(value.to_string())))
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
        let shell = InlineShell::deserialize(MapAccessDeserializer::new(map))?;
        Ok(Some(KeyBindingConfig::Shell(shell)))
    }
}

impl<'de> Deserialize<'de> for KeyBindingConfig {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let binding = deserializer.deserialize_any(BindingVisitor { may_unbind: false })?;
        Ok(binding.expect("only unbinding gives no binding"))
    }
}

/// A global key can be bound, or unbound with `false`.
#[derive(Debug)]
pub struct GlobalBinding(pub Option<KeyBindingConfig>);

impl<'de> Deserialize<'de> for GlobalBinding {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer
            .deserialize_any(BindingVisitor { may_unbind: true })
            .map(GlobalBinding)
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
    ("select_sort", Action::SelectSort, VIEW),
    ("unsort", Action::Unsort, VIEW),
    ("toggle_select", Action::ToggleSelect, VIEW),
    ("select_range", Action::SelectRange, VIEW),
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
    ("select_view", Action::SelectView, GLOBAL),
    ("back", Action::Back, GLOBAL),
    ("forward", Action::Forward, GLOBAL),
    ("select_theme", Action::SelectTheme, GLOBAL),
    ("toggle_filter_on", Action::ToggleFilterOn, GLOBAL),
    ("help", Action::Help, GLOBAL),
    ("show_errors", Action::ShowErrors, GLOBAL),
    ("quit", Action::Quit, GLOBAL),
    // The default action's keys show on the view's own action, and the picker
    // is what `action_menu` opens.
    ("default_action", Action::DefaultAction, None),
    ("action_menu", Action::ActionMenu, None),
];

/// Convert a config keybinding value into an `Action`. A named action is a
/// built-in one, or one of the view's actions in `actions`.
pub fn parse_action(
    raw: &KeyBindingConfig,
    actions: &IndexMap<String, ActionConfig>,
) -> Option<Action> {
    match raw {
        KeyBindingConfig::Action(name) => {
            let name = match name.as_str() {
                "search_forward" => "search",
                "next_match" => "search_next",
                "previous_match" => "search_previous",
                name => name,
            };
            BUILTINS
                .iter()
                .find(|(builtin, ..)| *builtin == name)
                .map(|(_, action, _)| action.clone())
                .or_else(|| actions.get(name).map(Action::from))
        }
        KeyBindingConfig::Shell(InlineShell {
            shell,
            mode,
            refresh,
            run_on,
            foreground_pause,
            background_limit,
        }) => Some(Action::Shell {
            command: shell.clone(),
            mode: *mode,
            refresh: *refresh,
            run_on: *run_on,
            confirm: None,
            foreground_pause: *foreground_pause,
            background_limit: background_limit.clone(),
            invalidates: None,
            help: None,
        }),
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
    /// What the action does, without what its `help` calls it.
    pub fn unlabelled(mut self) -> Self {
        if let Action::Goto { help, .. } | Action::Copy { help, .. } | Action::Shell { help, .. } =
            &mut self
        {
            *help = None;
        }
        self
    }

    /// What the action picker calls it.
    pub fn desc(&self) -> String {
        match self {
            Action::NavigateDown => "Navigate down".into(),
            Action::NavigateUp => "Navigate up".into(),
            Action::JumpTop => "Jump to top".into(),
            Action::JumpBottom => "Jump to bottom".into(),

            Action::Quit => "Quit".into(),
            Action::Clear => "Clear filter, search, selection".into(),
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
            Action::RefreshCurrent => "Refresh this item".into(),
            Action::Refresh => "Refresh details".into(),
            Action::Reload => "Reload everything".into(),
            Action::ShowErrors => "Show error log".into(),
            Action::NextSort => "Next sort".into(),
            Action::SelectSort => "Choose sort".into(),
            Action::Unsort => "Clear the sort".into(),
            Action::SelectView => "Choose view".into(),
            Action::SelectTheme => "Choose theme".into(),
            Action::DefaultAction => "Run the default action".into(),
            Action::ActionMenu => "Choose an action".into(),
            Action::Goto { view, help, .. } => match help {
                Some(help) => help.clone(),
                None => format!("Go to {view}"),
            },
            Action::Copy { value, help } => match help {
                Some(help) => help.clone(),
                None => format!("Copy {value}"),
            },
            Action::Shell {
                command,
                mode,
                refresh: _,
                run_on: _,
                confirm: _,
                foreground_pause: _,
                background_limit: _,
                invalidates: _,
                help,
            } => {
                let label = match mode {
                    ShellMode::Foreground => "",
                    ShellMode::Background => " (bg)",
                    ShellMode::Handoff => " ✦",
                };
                let text = help.as_deref().unwrap_or(command);
                format!("{text}{label}")
            }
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

/// The commands bound straight to a key, one of each with its keys joined, in
/// the order to list them: handoffs, then those in the foreground, then those in
/// the background.
pub fn bound_commands(keymap: &HashMap<Key, Action>) -> Vec<(&Action, String)> {
    let mut groups: HashMap<&Action, Vec<Key>> = HashMap::new();
    for (key, action) in keymap {
        if matches!(action, Action::Shell { .. }) {
            groups.entry(action).or_default().push(*key);
        }
    }
    let mut rows: Vec<_> = groups
        .into_iter()
        .map(|(action, mut keys)| (action, key_list(&mut keys)))
        .collect();
    rows.sort_by(|a, b| {
        command_order(a.0)
            .cmp(&command_order(b.0))
            .then_with(|| a.1.cmp(&b.1))
    });
    rows
}

fn command_order(action: &Action) -> (u8, bool, &str) {
    match action {
        Action::Shell {
            command,
            mode,
            run_on,
            ..
        } => {
            let mode = match mode {
                ShellMode::Handoff => 0,
                ShellMode::Foreground => 1,
                ShellMode::Background => 2,
            };
            (mode, *run_on == RunOn::Matching, command)
        }
        _ => (3, false, ""),
    }
}

/// The keys worth showing along the bottom, read from the keymap in effect so a
/// rebound key is never wrong: each as its key and what it does. An action
/// with no key is left out. Those at the end are the first to go where there's
/// no room, so `help`, which leads to the rest, is first.
pub fn hints(keymap: &HashMap<Key, Action>) -> Vec<(String, &'static str)> {
    let shown: [(Action, &str); 7] = [
        (Action::Help, "help"),
        (Action::Search, "search"),
        (Action::Filter, "filter"),
        (Action::ActionMenu, "actions"),
        (Action::SelectView, "views"),
        (Action::SelectTheme, "themes"),
        (Action::Quit, "quit"),
    ];
    shown
        .into_iter()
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
    actions: &IndexMap<String, ActionConfig>,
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

    fn no_actions() -> IndexMap<String, ActionConfig> {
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
            ("select_sort", Action::SelectSort),
            ("unsort", Action::Unsort),
            ("select_view", Action::SelectView),
            ("select_theme", Action::SelectTheme),
            ("toggle_select", Action::ToggleSelect),
            ("select_range", Action::SelectRange),
            ("refresh_current", Action::RefreshCurrent),
            ("refresh", Action::Refresh),
            ("reload", Action::Reload),
            ("show_errors", Action::ShowErrors),
        ];
        for (name, expected) in pairs {
            let cfg = KeyBindingConfig::Action(name.into());
            assert_eq!(
                parse_action(&cfg, &no_actions()),
                Some(expected),
                "mismatch for '{}'",
                name
            );
        }
    }

    #[test]
    fn parse_unknown_action() {
        let cfg = KeyBindingConfig::Action("nonexistent".into());
        assert_eq!(parse_action(&cfg, &no_actions()), None);
    }

    #[test]
    fn parse_shell_foreground() {
        let cfg = KeyBindingConfig::Shell(InlineShell {
            shell: "lazygit".into(),
            mode: ShellMode::Foreground,
            refresh: Refresh::None,
            run_on: RunOn::Current,
            foreground_pause: false,
            background_limit: BackgroundLimit::default(),
        });
        assert_eq!(
            parse_action(&cfg, &no_actions()),
            Some(Action::Shell {
                command: "lazygit".into(),
                mode: ShellMode::Foreground,
                refresh: Refresh::None,
                run_on: RunOn::Current,
                confirm: None,
                foreground_pause: false,
                background_limit: BackgroundLimit::default(),
                invalidates: None,
                help: None,
            })
        );
    }

    #[test]
    fn parse_shell_background() {
        let cfg = KeyBindingConfig::Shell(InlineShell {
            shell: "code .".into(),
            mode: ShellMode::Background,
            refresh: Refresh::None,
            run_on: RunOn::Current,
            foreground_pause: false,
            background_limit: BackgroundLimit::default(),
        });
        assert_eq!(
            parse_action(&cfg, &no_actions()),
            Some(Action::Shell {
                command: "code .".into(),
                mode: ShellMode::Background,
                refresh: Refresh::None,
                run_on: RunOn::Current,
                confirm: None,
                foreground_pause: false,
                background_limit: BackgroundLimit::default(),
                invalidates: None,
                help: None,
            })
        );
    }

    #[test]
    fn parse_shell_handoff() {
        let cfg = KeyBindingConfig::Shell(InlineShell {
            shell: "cd \"$ITEM\"".into(),
            mode: ShellMode::Handoff,
            refresh: Refresh::None,
            run_on: RunOn::Current,
            foreground_pause: false,
            background_limit: BackgroundLimit::default(),
        });
        assert_eq!(
            parse_action(&cfg, &no_actions()),
            Some(Action::Shell {
                command: "cd \"$ITEM\"".into(),
                mode: ShellMode::Handoff,
                refresh: Refresh::None,
                run_on: RunOn::Current,
                confirm: None,
                foreground_pause: false,
                background_limit: BackgroundLimit::default(),
                invalidates: None,
                help: None,
            })
        );
    }

    #[test]
    fn parse_view_action_reference() {
        let mut actions = IndexMap::new();
        actions.insert(
            "lazygit".into(),
            ActionConfig::Shell(CommandConfig {
                run: "lazygit".into(),
                mode: ShellMode::Foreground,
                refresh: Refresh::None,
                run_on: RunOn::Current,
                confirm: None,
                foreground_pause: false,
                background_limit: BackgroundLimit::default(),
                invalidates: None,
                help: None,
            }),
        );
        let cfg = KeyBindingConfig::Action("lazygit".into());
        assert_eq!(
            parse_action(&cfg, &actions),
            Some(Action::Shell {
                command: "lazygit".into(),
                mode: ShellMode::Foreground,
                refresh: Refresh::None,
                run_on: RunOn::Current,
                confirm: None,
                foreground_pause: false,
                background_limit: BackgroundLimit::default(),
                invalidates: None,
                help: None,
            })
        );
    }

    #[test]
    fn parse_copy_action_reference_and_describe_it() {
        let mut actions = IndexMap::new();
        actions.insert(
            "copy_branch".into(),
            ActionConfig::Copy(CopyConfig {
                copy: "{item.branch}".into(),
                help: Some("Copy branch".into()),
            }),
        );
        let cfg = KeyBindingConfig::Action("copy_branch".into());
        let action = parse_action(&cfg, &actions).unwrap();
        assert_eq!(
            action,
            Action::Copy {
                value: "{item.branch}".into(),
                help: Some("Copy branch".into()),
            }
        );
        assert_eq!(action.desc(), "Copy branch");

        let plain = Action::Copy {
            value: "{item.sha}".into(),
            help: None,
        };
        assert_eq!(plain.desc(), "Copy {item.sha}");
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
            Some(&Action::SelectSort)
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
            Some(&Action::SelectView)
        );
    }

    #[test]
    fn build_keymap_user_override() {
        let mut bindings = default_config_keybindings();
        bindings.insert("x".into(), KeyBindingConfig::Action("quit".into()));
        let map = build_keymap(&bindings, &no_actions());
        assert_eq!(map.get(&KeyCode::Char('x').into()), Some(&Action::Quit));
        assert_eq!(map.get(&KeyCode::Char('q').into()), Some(&Action::Quit));
    }

    #[test]
    fn build_keymap_ignores_invalid_key() {
        let mut bindings = default_config_keybindings();
        bindings.insert("<F5>".into(), KeyBindingConfig::Action("quit".into()));
        let map = build_keymap(&bindings, &no_actions());
        assert_eq!(map.get(&KeyCode::Char('q').into()), Some(&Action::Quit));
    }

    #[test]
    fn build_keymap_ignores_invalid_action() {
        let mut bindings = default_config_keybindings();
        bindings.insert("x".into(), KeyBindingConfig::Action("bogus".into()));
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
        let goto =
            action("view = \"branches\"\nwith = { repo = \"path\" }\nhelp = \"Its branches\"\n")
                .unwrap();
        let actions = IndexMap::from([("branches".to_string(), goto)]);
        assert_eq!(
            parse_action(&KeyBindingConfig::Action("branches".into()), &actions),
            Some(Action::Goto {
                view: "branches".into(),
                with: BTreeMap::from([("repo".to_string(), "path".to_string())]),
                select: None,

                help: Some("Its branches".into()),
            })
        );
    }

    #[test]
    fn a_goto_without_help_says_where_it_goes() {
        let goto = Action::Goto {
            view: "branches".into(),
            with: BTreeMap::new(),
            select: None,

            help: None,
        };
        assert_eq!(goto.desc(), "Go to branches");
    }

    #[test]
    fn an_action_can_ask_a_question_first() {
        let asked = action("run = \"rm\"\nconfirm = \"Sure?\"\n").unwrap();
        let ActionConfig::Shell(command) = &asked else {
            panic!("a command");
        };
        assert_eq!(command.confirm.as_deref(), Some("Sure?"));
        let Action::Shell { confirm, .. } = Action::from(&asked) else {
            panic!("a shell action");
        };
        assert_eq!(confirm.as_deref(), Some("Sure?"));
    }

    #[test]
    fn confirm_false_asks_nothing_and_true_or_empty_is_a_mistake() {
        let ActionConfig::Shell(command) = action("run = \"rm\"\nconfirm = false\n").unwrap()
        else {
            panic!("a command");
        };
        assert_eq!(command.confirm, None);

        let truth = action("run = \"rm\"\nconfirm = true\n").unwrap_err();
        assert!(truth.to_string().contains("write the question"), "{truth}");
        let empty = action("run = \"rm\"\nconfirm = \" \"\n").unwrap_err();
        assert!(empty.to_string().contains("can't be empty"), "{empty}");
        let goto = action("view = \"a\"\nconfirm = \"Sure?\"\n").unwrap_err();
        assert!(goto.to_string().contains("`confirm`"), "{goto}");
    }

    #[test]
    fn a_command_says_what_it_makes_stale_in_another_view() {
        let invalidates = |text: &str| match action(&format!("run = \"rm\"\n{text}\n")).unwrap() {
            ActionConfig::Shell(command) => command.invalidates,
            _ => panic!("a command"),
        };
        assert_eq!(invalidates(""), None);
        assert_eq!(
            invalidates("invalidates = { view = \"repos\", item = \"{vars.repo}\" }"),
            Some(Invalidates {
                view: "repos".into(),
                item: Some("{vars.repo}".into()),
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
        assert!(matches!(shell, ActionConfig::Shell(_)));

        let both = action("run = \"ls\"\nview = \"x\"\n").unwrap_err();
        assert!(both.to_string().contains("exclusive"), "{both}");
        let neither = action("help = \"x\"\n").unwrap_err();
        assert!(neither.to_string().contains("needs `run`"), "{neither}");
        let select = action("run = \"ls\"\nselect = \"b\"\n").unwrap_err();
        assert!(select.to_string().contains("`select`"), "{select}");
        let with = action("run = \"ls\"\nwith = { a = \"b\" }\n").unwrap_err();
        assert!(with.to_string().contains("`with`"), "{with}");
        let mode = action("view = \"x\"\nmode = \"background\"\n").unwrap_err();
        assert!(mode.to_string().contains("`mode`"), "{mode}");
        let unknown = action("view = \"x\"\nvew = \"y\"\n").unwrap_err();
        assert!(unknown.to_string().contains("unknown field"), "{unknown}");
    }

    #[test]
    fn shift_space_is_told_from_space_and_shifted_characters_are_not() {
        let shifted = |c| Key::from(KeyEvent::new(KeyCode::Char(c), KeyModifiers::SHIFT));
        assert_eq!(Some(shifted(' ')), parse_key("<S-Space>"));
        assert_ne!(parse_key("<S-Space>"), parse_key("<Space>"));
        assert_eq!(Some(shifted('X')), parse_key("X"));

        let keys = default_keymap();
        assert_eq!(keys[&parse_key("<Space>").unwrap()], Action::ToggleSelect);
        assert_eq!(keys[&parse_key("X").unwrap()], Action::SelectRange);
        assert_eq!(keys[&parse_key("<S-Space>").unwrap()], Action::SelectRange);
        assert_eq!(key_for(&keys, &Action::SelectRange).as_deref(), Some("X"));
    }
}
