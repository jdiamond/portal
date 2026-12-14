/// Keybinding configuration: parse yazi-style key notation, build action maps.
use std::collections::HashMap;

use crossterm::event::KeyCode;
use serde::Deserialize;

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
    /// `refresh = true`: rerun the view's whole source.
    View,
    /// `refresh = "details"`: rerun details for the items the command ran on.
    Details,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RefreshConfig {
    Flag(bool),
    Name(String),
}

impl TryFrom<RefreshConfig> for Refresh {
    type Error = String;

    fn try_from(config: RefreshConfig) -> Result<Self, Self::Error> {
        match config {
            RefreshConfig::Flag(false) => Ok(Refresh::None),
            RefreshConfig::Flag(true) => Ok(Refresh::View),
            RefreshConfig::Name(name) if name == "details" => Ok(Refresh::Details),
            RefreshConfig::Name(name) => Err(format!(
                "`refresh` must be true, false, or \"details\", not \"{name}\""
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
    Help,
    Filter,
    RefreshSelected,
    RefreshAll,
    ShowErrors,
    ToggleSort,
    NextView,
    SelectView,
    Shell {
        command: String,
        mode: ShellMode,
        refresh: Refresh,
        /// Run once for each visible item instead of the selected one.
        all: bool,
        /// Help text for the popup; falls back to `command` if absent.
        help: Option<String>,
    },
}

/// A named shell command defined in `[commands]`, referenced by keybindings.
#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct CommandConfig {
    pub run: String,
    #[serde(default)]
    pub mode: ShellMode,
    /// What to reload after the command completes.
    #[serde(default)]
    pub refresh: Refresh,
    /// Run a background command once for each visible item.
    #[serde(default)]
    pub all: bool,
    /// Help text shown in the help popup; falls back to `run` if absent.
    #[serde(default)]
    pub help: Option<String>,
}

/// Raw deserialized value from `[keybindings]`: either a string or a shell table.
#[derive(Debug, Deserialize, Clone)]
#[serde(untagged)]
pub enum KeyBindingConfig {
    Action(String),
    Shell {
        shell: String,
        #[serde(default)]
        mode: ShellMode,
        #[serde(default)]
        refresh: Refresh,
        #[serde(default)]
        all: bool,
    },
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
pub fn parse_action(
    raw: &KeyBindingConfig,
    commands: &HashMap<String, CommandConfig>,
) -> Option<Action> {
    match raw {
        KeyBindingConfig::Action(name) => match name.as_str() {
            "navigate_down" => Some(Action::NavigateDown),
            "navigate_up" => Some(Action::NavigateUp),
            "jump_top" => Some(Action::JumpTop),
            "jump_bottom" => Some(Action::JumpBottom),

            "quit" => Some(Action::Quit),
            "help" => Some(Action::Help),
            "filter" => Some(Action::Filter),
            "refresh_selected" => Some(Action::RefreshSelected),
            "refresh_all" => Some(Action::RefreshAll),
            "show_errors" => Some(Action::ShowErrors),
            "toggle_sort" => Some(Action::ToggleSort),
            "next_view" => Some(Action::NextView),
            "select_view" => Some(Action::SelectView),
            _ => commands.get(name).map(|c| Action::Shell {
                command: c.run.clone(),
                mode: c.mode,
                refresh: c.refresh,
                all: c.all,
                help: c.help.clone(),
            }),
        },
        KeyBindingConfig::Shell {
            shell,
            mode,
            refresh,
            all,
        } => Some(Action::Shell {
            command: shell.clone(),
            mode: *mode,
            refresh: *refresh,
            all: *all,
            help: None,
        }),
    }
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

            Action::Quit => "Quit (clears filter first)".into(),
            Action::Help => "Toggle help".into(),
            Action::Filter => "Filter items".into(),
            Action::RefreshSelected => "Refresh selected item".into(),
            Action::RefreshAll => "Refresh all items".into(),
            Action::ShowErrors => "Show error log".into(),
            Action::ToggleSort => "Toggle sort (alpha / frecency)".into(),
            Action::NextView => "Next view".into(),
            Action::SelectView => "Choose view".into(),
            Action::Shell {
                command,
                mode,
                refresh: _,
                all: _,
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

/// A labeled group of keybinding entries for the help popup.
pub struct HelpSection {
    pub label: String,
    pub entries: Vec<(String, String)>,
}

fn action_help_order(action: &Action) -> (u8, u8, u8, &str) {
    match action {
        Action::NavigateDown => (0, 0, 0, ""),
        Action::NavigateUp => (0, 1, 0, ""),
        Action::JumpTop => (0, 2, 0, ""),
        Action::JumpBottom => (0, 3, 0, ""),

        Action::RefreshSelected => (1, 4, 0, ""),
        Action::RefreshAll => (1, 5, 0, ""),
        Action::Shell {
            command,
            mode,
            refresh: _,
            all,
            help: _,
        } => {
            let mode_ord = match mode {
                ShellMode::Handoff => 0,
                ShellMode::Foreground => 1,
                ShellMode::Background => 2,
            };
            (1, 6, mode_ord * 2 + u8::from(*all), command.as_str())
        }

        Action::ToggleSort => (2, 0, 0, ""),
        Action::Filter => (2, 2, 0, ""),
        Action::NextView => (2, 3, 0, ""),
        Action::SelectView => (2, 4, 0, ""),

        Action::Help => (3, 0, 0, ""),
        Action::ShowErrors => (3, 1, 0, ""),

        Action::Quit => (4, 0, 0, ""),
    }
}

const SECTION_LABELS: &[&str] = &["Navigation", "Item", "View", "Help", "Quit"];

/// One line per action, its keys joined, in help order.
fn help_rows(keymap: &HashMap<KeyCode, Action>) -> Vec<(&Action, Vec<KeyCode>, String)> {
    let mut groups: HashMap<&Action, Vec<KeyCode>> = HashMap::new();
    for (key, action) in keymap {
        groups.entry(action).or_default().push(*key);
    }
    let mut rows: Vec<_> = groups
        .into_iter()
        .map(|(action, mut keys)| {
            // Simple chars first, then angle-bracket keys.
            keys.sort_by_key(|key| {
                let display = key_display(key);
                (display.starts_with('<'), display)
            });
            let label = keys.iter().map(key_display).collect::<Vec<_>>().join(" / ");
            (action, keys, label)
        })
        .collect();
    rows.sort_by(|a, b| {
        action_help_order(a.0)
            .cmp(&action_help_order(b.0))
            .then_with(|| a.2.cmp(&b.2))
    });
    rows
}

/// Build help sections: the view's own keys under its name, noting any that
/// replace a global key, followed by the global keys still in effect.
pub fn help_entries(
    view_name: &str,
    global: &HashMap<KeyCode, Action>,
    view: &HashMap<KeyCode, Action>,
) -> Vec<HelpSection> {
    let mut sections: Vec<HelpSection> = Vec::new();

    let own: Vec<(String, String)> = help_rows(view)
        .into_iter()
        .map(|(action, keys, label)| {
            let overridden: Vec<String> = keys
                .iter()
                .filter_map(|key| global.get(key))
                .filter(|replaced| *replaced != action)
                .map(Action::desc)
                .collect();
            let mut desc = action.desc();
            if !overridden.is_empty() {
                desc = format!("{desc} (overrides: {})", overridden.join(", "));
            }
            (label, desc)
        })
        .collect();
    if !own.is_empty() {
        sections.push(HelpSection {
            label: format!("{view_name} view"),
            entries: own,
        });
    }

    let remaining: HashMap<KeyCode, Action> = global
        .iter()
        .filter(|(key, _)| !view.contains_key(key))
        .map(|(key, action)| (*key, action.clone()))
        .collect();
    for (action, _, label) in help_rows(&remaining) {
        let group = action_help_order(action).0 as usize;
        let section = SECTION_LABELS.get(group).copied().unwrap_or("");
        let entry = (label, action.desc());
        match sections.last_mut() {
            Some(last) if last.label == section => last.entries.push(entry),
            _ => sections.push(HelpSection {
                label: section.to_string(),
                entries: vec![entry],
            }),
        }
    }

    sections
}

/// Merge user config overrides into the default keymap.
pub fn build_keymap(
    config_bindings: &HashMap<String, KeyBindingConfig>,
    commands: &HashMap<String, CommandConfig>,
) -> HashMap<KeyCode, Action> {
    let mut keymap = HashMap::new();

    for (key_str, binding) in config_bindings {
        if let Some(key) = parse_key(key_str)
            && let Some(action) = parse_action(binding, commands)
        {
            keymap.insert(key, action);
        }
    }

    keymap
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_commands() -> HashMap<String, CommandConfig> {
        HashMap::new()
    }

    /// Build a keymap from the embedded defaults.toml (what the app actually uses).
    fn default_keymap() -> HashMap<KeyCode, Action> {
        let config = crate::config::Config::from_str(include_str!("defaults.toml")).unwrap();
        build_keymap(&config.keybindings, &config.commands)
    }

    // ── parse_key ────────────────────────────────────────────────────

    #[test]
    fn parse_named_keys() {
        assert_eq!(parse_key("<Enter>"), Some(KeyCode::Enter));
        assert_eq!(parse_key("<Esc>"), Some(KeyCode::Esc));
        assert_eq!(parse_key("<Left>"), Some(KeyCode::Left));
        assert_eq!(parse_key("<Right>"), Some(KeyCode::Right));
        assert_eq!(parse_key("<Up>"), Some(KeyCode::Up));
        assert_eq!(parse_key("<Down>"), Some(KeyCode::Down));
        assert_eq!(parse_key("<Backspace>"), Some(KeyCode::Backspace));
        assert_eq!(parse_key("<Tab>"), Some(KeyCode::Tab));
    }

    #[test]
    fn parse_space_key() {
        assert_eq!(parse_key("<Space>"), Some(KeyCode::Char(' ')));
    }

    #[test]
    fn parse_lowercase_letter() {
        assert_eq!(parse_key("a"), Some(KeyCode::Char('a')));
        assert_eq!(parse_key("z"), Some(KeyCode::Char('z')));
    }

    #[test]
    fn parse_uppercase_letter() {
        assert_eq!(parse_key("A"), Some(KeyCode::Char('A')));
        assert_eq!(parse_key("G"), Some(KeyCode::Char('G')));
    }

    #[test]
    fn parse_digit() {
        assert_eq!(parse_key("0"), Some(KeyCode::Char('0')));
        assert_eq!(parse_key("7"), Some(KeyCode::Char('7')));
    }

    #[test]
    fn parse_punctuation() {
        assert_eq!(parse_key("!"), Some(KeyCode::Char('!')));
        assert_eq!(parse_key("?"), Some(KeyCode::Char('?')));
        assert_eq!(parse_key("/"), Some(KeyCode::Char('/')));
    }

    // NOTE: <C-r>, <M-x> return None because modifier keys aren't
    // implemented yet — not because they *shouldn't* be supported.
    // If modifier support is added, update these assertions.
    #[test]
    fn parse_unknown_named_key() {
        assert_eq!(parse_key("<F5>"), None);
        assert_eq!(parse_key("<C-r>"), None);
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
            ("toggle_sort", Action::ToggleSort),
            ("next_view", Action::NextView),
            ("select_view", Action::SelectView),
            ("refresh_selected", Action::RefreshSelected),
            ("refresh_all", Action::RefreshAll),
            ("show_errors", Action::ShowErrors),
        ];
        for (name, expected) in pairs {
            let cfg = KeyBindingConfig::Action(name.into());
            assert_eq!(
                parse_action(&cfg, &no_commands()),
                Some(expected),
                "mismatch for '{}'",
                name
            );
        }
    }

    #[test]
    fn parse_unknown_action() {
        let cfg = KeyBindingConfig::Action("nonexistent".into());
        assert_eq!(parse_action(&cfg, &no_commands()), None);
    }

    #[test]
    fn parse_shell_foreground() {
        let cfg = KeyBindingConfig::Shell {
            shell: "lazygit".into(),
            mode: ShellMode::Foreground,
            refresh: Refresh::None,
            all: false,
        };
        assert_eq!(
            parse_action(&cfg, &no_commands()),
            Some(Action::Shell {
                command: "lazygit".into(),
                mode: ShellMode::Foreground,
                refresh: Refresh::None,
                all: false,
                help: None,
            })
        );
    }

    #[test]
    fn parse_shell_background() {
        let cfg = KeyBindingConfig::Shell {
            shell: "code .".into(),
            mode: ShellMode::Background,
            refresh: Refresh::None,
            all: false,
        };
        assert_eq!(
            parse_action(&cfg, &no_commands()),
            Some(Action::Shell {
                command: "code .".into(),
                mode: ShellMode::Background,
                refresh: Refresh::None,
                all: false,
                help: None,
            })
        );
    }

    #[test]
    fn parse_shell_handoff() {
        let cfg = KeyBindingConfig::Shell {
            shell: "cd \"$REPO\"".into(),
            mode: ShellMode::Handoff,
            refresh: Refresh::None,
            all: false,
        };
        assert_eq!(
            parse_action(&cfg, &no_commands()),
            Some(Action::Shell {
                command: "cd \"$REPO\"".into(),
                mode: ShellMode::Handoff,
                refresh: Refresh::None,
                all: false,
                help: None,
            })
        );
    }

    #[test]
    fn parse_command_reference() {
        let mut commands = HashMap::new();
        commands.insert(
            "lazygit".into(),
            CommandConfig {
                run: "lazygit".into(),
                mode: ShellMode::Foreground,
                refresh: Refresh::None,
                all: false,
                help: None,
            },
        );
        let cfg = KeyBindingConfig::Action("lazygit".into());
        assert_eq!(
            parse_action(&cfg, &commands),
            Some(Action::Shell {
                command: "lazygit".into(),
                mode: ShellMode::Foreground,
                refresh: Refresh::None,
                all: false,
                help: None,
            })
        );
    }

    // ── key_display ──────────────────────────────────────────────────

    #[test]
    fn display_special_keys() {
        assert_eq!(key_display(&KeyCode::Enter), "<Enter>");
        assert_eq!(key_display(&KeyCode::Esc), "<Esc>");
        assert_eq!(key_display(&KeyCode::Backspace), "<Backspace>");
        assert_eq!(key_display(&KeyCode::Tab), "<Tab>");
        assert_eq!(key_display(&KeyCode::Left), "<Left>");
        assert_eq!(key_display(&KeyCode::Right), "<Right>");
        assert_eq!(key_display(&KeyCode::Up), "<Up>");
        assert_eq!(key_display(&KeyCode::Down), "<Down>");
    }

    #[test]
    fn display_space() {
        assert_eq!(key_display(&KeyCode::Char(' ')), "<Space>");
    }

    #[test]
    fn display_regular_char() {
        assert_eq!(key_display(&KeyCode::Char('j')), "j");
        assert_eq!(key_display(&KeyCode::Char('G')), "G");
        assert_eq!(key_display(&KeyCode::Char('/')), "/");
    }

    // ── help_entries ─────────────────────────────────────────────────

    #[test]
    fn help_entries_non_empty() {
        let map = default_keymap();
        let sections = help_entries("test", &map, &HashMap::new());
        assert!(!sections.is_empty());
        let total: usize = sections.iter().map(|s| s.entries.len()).sum();
        assert!(total > 5);
    }

    #[test]
    fn help_entries_contains_navigation() {
        let map = default_keymap();
        let sections = help_entries("test", &map, &HashMap::new());
        let descs: Vec<&str> = sections
            .iter()
            .flat_map(|s| s.entries.iter().map(|(_, d)| d.as_str()))
            .collect();
        assert!(descs.contains(&"Navigate down"));
        assert!(descs.contains(&"Navigate up"));
        assert!(descs.contains(&"Choose view"));
        assert!(
            descs.contains(&"Quit (clears filter first)")
                || descs.iter().any(|d| d.contains("Quit"))
        );
    }

    #[test]
    fn help_entries_grouped_logically() {
        let map = default_keymap();
        let sections = help_entries("test", &map, &HashMap::new());

        // First section should be Navigation.
        assert_eq!(sections[0].label, "Navigation");
        let nav_descs: Vec<&str> = sections[0]
            .entries
            .iter()
            .map(|(_, d)| d.as_str())
            .collect();
        assert_eq!(nav_descs[0], "Navigate down");
        assert_eq!(nav_descs[1], "Navigate up");

        // Quit should be in its own section at the end.
        let last = sections.last().unwrap();
        assert_eq!(last.label, "Quit");
        assert!(last.entries[0].1.contains("Quit"));
    }

    // ── build_keymap ─────────────────────────────────────────────────

    #[test]
    fn build_keymap_defaults_present() {
        let map = default_keymap();
        assert_eq!(map.get(&KeyCode::Char('j')), Some(&Action::NavigateDown));
        assert_eq!(map.get(&KeyCode::Char('k')), Some(&Action::NavigateUp));
        assert_eq!(map.get(&KeyCode::Char('q')), Some(&Action::Quit));
        assert_eq!(map.get(&KeyCode::Tab), Some(&Action::NextView));
        assert_eq!(map.get(&KeyCode::Char('v')), Some(&Action::SelectView));
    }

    #[test]
    fn build_keymap_user_override() {
        let mut bindings = default_config_keybindings();
        bindings.insert("x".into(), KeyBindingConfig::Action("quit".into()));
        let map = build_keymap(&bindings, &default_config_commands());
        assert_eq!(map.get(&KeyCode::Char('x')), Some(&Action::Quit));
        assert_eq!(map.get(&KeyCode::Char('q')), Some(&Action::Quit));
    }

    #[test]
    fn build_keymap_ignores_invalid_key() {
        let mut bindings = default_config_keybindings();
        bindings.insert("<F5>".into(), KeyBindingConfig::Action("quit".into()));
        let map = build_keymap(&bindings, &default_config_commands());
        assert_eq!(map.get(&KeyCode::Char('q')), Some(&Action::Quit));
    }

    #[test]
    fn build_keymap_ignores_invalid_action() {
        let mut bindings = default_config_keybindings();
        bindings.insert("x".into(), KeyBindingConfig::Action("bogus".into()));
        let map = build_keymap(&bindings, &default_config_commands());
        assert_eq!(map.get(&KeyCode::Char('x')), None);
    }

    fn default_config_keybindings() -> HashMap<String, KeyBindingConfig> {
        let config = crate::config::Config::from_str(include_str!("defaults.toml")).unwrap();
        config.keybindings
    }

    fn default_config_commands() -> HashMap<String, CommandConfig> {
        let config = crate::config::Config::from_str(include_str!("defaults.toml")).unwrap();
        config.commands
    }

    #[test]
    fn help_lists_view_keys_first_and_marks_overrides() {
        let bindings = |pairs: &[(KeyCode, Action)]| pairs.iter().cloned().collect();
        let global: HashMap<KeyCode, Action> = bindings(&[
            (KeyCode::Char('q'), Action::Quit),
            (KeyCode::Char('z'), Action::ToggleSort),
        ]);
        let view: HashMap<KeyCode, Action> = bindings(&[(KeyCode::Char('z'), Action::Help)]);

        let sections = help_entries("pkgs", &global, &view);

        assert_eq!(sections[0].label, "pkgs view");
        assert_eq!(
            sections[0].entries,
            [(
                "z".to_string(),
                "Toggle help (overrides: Toggle sort (alpha / frecency))".to_string()
            )]
        );
        let rest: Vec<_> = sections[1..].iter().flat_map(|s| &s.entries).collect();
        assert_eq!(rest.len(), 1, "the overridden global key is not repeated");
        assert_eq!(rest[0].0, "q");
    }
}
