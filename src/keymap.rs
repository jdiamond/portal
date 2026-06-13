/// Keybinding configuration: parse yazi-style key notation, build action maps.
use std::collections::HashMap;

use crossterm::event::KeyCode;
use serde::Deserialize;

/// A user-facing action. Shell commands carry their config inline.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Action {
    NavigateDown,
    NavigateUp,
    JumpTop,
    JumpBottom,
    EnterRepo,
    Quit,
    Help,
    Filter,
    ToggleView,
    FetchSelected,
    FetchAll,
    PullSelected,
    PullAll,
    RefreshSelected,
    RefreshAll,
    Shell {
        command: String,
        blocking: bool,
    },
}

/// Raw deserialized value from `[keybindings]`: either a string or a shell table.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum KeyBindingConfig {
    Action(String),
    Shell {
        shell: String,
        #[serde(default = "default_blocking")]
        blocking: bool,
    },
}

fn default_blocking() -> bool {
    true
}

/// Parse a yazi-style key string into a `KeyCode`.
///
/// Supported: `a`-`z`, `A`-`Z`, `0`-`9`, and named keys: `<Enter>`, `<Esc>`,
/// `<Left>`, `<Right>`, `<Up>`, `<Down>`, `<Backspace>`, `<Tab>`, `<Space>`.
pub fn parse_key(raw: &str) -> Option<KeyCode> {
    match raw {
        "<Enter>" => Some(KeyCode::Enter),
        "<Esc>" => Some(KeyCode::Esc),
        "<Left>" => Some(KeyCode::Left),
        "<Right>" => Some(KeyCode::Right),
        "<Up>" => Some(KeyCode::Up),
        "<Down>" => Some(KeyCode::Down),
        "<Backspace>" => Some(KeyCode::Backspace),
        "<Tab>" => Some(KeyCode::Tab),
        "<Space>" => Some(KeyCode::Char(' ')),
        s if s.len() == 1 => {
            let c = s.chars().next().unwrap();
            if c.is_ascii_alphanumeric() || c.is_ascii_punctuation() {
                Some(KeyCode::Char(c))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Convert a config keybinding value into an `Action`.
pub fn parse_action(raw: &KeyBindingConfig) -> Option<Action> {
    match raw {
        KeyBindingConfig::Action(name) => match name.as_str() {
            "navigate_down" => Some(Action::NavigateDown),
            "navigate_up" => Some(Action::NavigateUp),
            "jump_top" => Some(Action::JumpTop),
            "jump_bottom" => Some(Action::JumpBottom),
            "enter_repo" => Some(Action::EnterRepo),
            "quit" => Some(Action::Quit),
            "help" => Some(Action::Help),
            "filter" => Some(Action::Filter),
            "toggle_view" => Some(Action::ToggleView),
            "fetch_selected" => Some(Action::FetchSelected),
            "fetch_all" => Some(Action::FetchAll),
            "pull_selected" => Some(Action::PullSelected),
            "pull_all" => Some(Action::PullAll),
            "refresh_selected" => Some(Action::RefreshSelected),
            "refresh_all" => Some(Action::RefreshAll),
            _ => None,
        },
        KeyBindingConfig::Shell { shell, blocking } => Some(Action::Shell {
            command: shell.clone(),
            blocking: *blocking,
        }),
    }
}

/// Default keybindings (same as current hardcoded).
pub fn default_keymap() -> HashMap<KeyCode, Action> {
    let mut m = HashMap::new();
    m.insert(KeyCode::Char('j'), Action::NavigateDown);
    m.insert(KeyCode::Down, Action::NavigateDown);
    m.insert(KeyCode::Char('k'), Action::NavigateUp);
    m.insert(KeyCode::Up, Action::NavigateUp);
    m.insert(KeyCode::Char('g'), Action::JumpTop);
    m.insert(KeyCode::Char('G'), Action::JumpBottom);
    m.insert(KeyCode::Enter, Action::EnterRepo);
    m.insert(KeyCode::Char('q'), Action::Quit);
    m.insert(KeyCode::Esc, Action::Quit);
    m.insert(KeyCode::Char('?'), Action::Help);
    m.insert(KeyCode::Char('/'), Action::Filter);
    m.insert(KeyCode::Char('t'), Action::ToggleView);
    m.insert(KeyCode::Char('f'), Action::FetchSelected);
    m.insert(KeyCode::Char('F'), Action::FetchAll);
    m.insert(KeyCode::Char('p'), Action::PullSelected);
    m.insert(KeyCode::Char('P'), Action::PullAll);
    m.insert(KeyCode::Char('r'), Action::RefreshSelected);
    m.insert(KeyCode::Char('R'), Action::RefreshAll);
    m.insert(KeyCode::Char('l'), Action::Shell {
        command: "lazygit".into(),
        blocking: true,
    });
    m
}

/// Human-readable display string for a `KeyCode`, using config syntax.
pub fn key_display(code: &KeyCode) -> String {
    match code {
        KeyCode::Enter => "<Enter>".into(),
        KeyCode::Esc => "<Esc>".into(),
        KeyCode::Backspace => "<Backspace>".into(),
        KeyCode::Tab => "<Tab>".into(),
        KeyCode::Left => "<Left>".into(),
        KeyCode::Right => "<Right>".into(),
        KeyCode::Up => "<Up>".into(),
        KeyCode::Down => "<Down>".into(),
        KeyCode::Char(' ') => "<Space>".into(),
        KeyCode::Char(c) => c.to_string(),
        _ => format!("{code:?}"),
    }
}

impl Action {
    /// Human-readable description for help text.
    pub fn desc(&self) -> String {
        match self {
            Action::NavigateDown => "Navigate down".into(),
            Action::NavigateUp => "Navigate up".into(),
            Action::JumpTop => "Jump to top".into(),
            Action::JumpBottom => "Jump to bottom".into(),
            Action::EnterRepo => "Enter repo".into(),
            Action::Quit => "Quit (clears filter first)".into(),
            Action::Help => "Toggle help".into(),
            Action::Filter => "Filter repos".into(),
            Action::ToggleView => "Toggle tree/flat view".into(),
            Action::FetchSelected => "Fetch selected repo".into(),
            Action::FetchAll => "Fetch all repos".into(),
            Action::PullSelected => "Pull selected repo".into(),
            Action::PullAll => "Pull all repos".into(),
            Action::RefreshSelected => "Refresh selected repo".into(),
            Action::RefreshAll => "Refresh all repos".into(),
            Action::Shell { command, .. } => command.clone(),
        }
    }
}

/// Build help lines from a keymap: grouped and ordered logically.
pub fn help_entries(keymap: &HashMap<KeyCode, Action>) -> Vec<(String, String)> {
    // Group keys by action, sort keys within each group.
    let mut groups: HashMap<&Action, Vec<String>> = HashMap::new();
    for (key, action) in keymap {
        groups.entry(action).or_default().push(key_display(key));
    }
    for keys in groups.values_mut() {
        // Simple chars first, then angle-bracket keys.
        keys.sort_by(|a, b| {
            let a_bracket = a.starts_with('<');
            let b_bracket = b.starts_with('<');
            a_bracket.cmp(&b_bracket).then_with(|| a.cmp(b))
        });
    }

    // Merge grouped keys with " / " separator.
    let mut entries: Vec<_> = groups
        .into_iter()
        .map(|(action, keys)| (keys.join(" / "), action.desc()))
        .collect();

    // Sort entries case-insensitively so f/F, p/P, r/R are adjacent.
    entries.sort_by(|a, b| {
        a.0.to_lowercase().cmp(&b.0.to_lowercase())
            .then_with(|| a.0.cmp(&b.0))
    });
    entries
}

/// Merge user config overrides into the default keymap.
pub fn build_keymap(config_bindings: &HashMap<String, KeyBindingConfig>) -> HashMap<KeyCode, Action> {
    let mut keymap = default_keymap();

    for (key_str, binding) in config_bindings {
        if let Some(key) = parse_key(key_str) {
            if let Some(action) = parse_action(binding) {
                keymap.insert(key, action);
            }
        }
    }

    keymap
}
