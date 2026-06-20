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
    ToggleView,
    FetchSelected,
    FetchAll,
    PullSelected,
    PullAll,
    RefreshSelected,
    RefreshAll,
    ShowErrors,
    TreeExpand,
    TreeCollapse,
    ToggleSort,
    Shell {
        command: String,
        mode: ShellMode,
        /// Help text for the popup; falls back to `command` if absent.
        help: Option<String>,
    },
}

/// A named shell command defined in `[commands]`, referenced by keybindings.
#[derive(Debug, Deserialize)]
pub struct CommandConfig {
    pub run: String,
    #[serde(default)]
    pub mode: ShellMode,
    /// Help text shown in the help popup; falls back to `run` if absent.
    #[serde(default)]
    pub help: Option<String>,
}

/// Raw deserialized value from `[keybindings]`: either a string or a shell table.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum KeyBindingConfig {
    Action(String),
    Shell {
        shell: String,
        #[serde(default)]
        mode: ShellMode,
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
            "toggle_view" => Some(Action::ToggleView),
            "fetch_selected" => Some(Action::FetchSelected),
            "fetch_all" => Some(Action::FetchAll),
            "pull_selected" => Some(Action::PullSelected),
            "pull_all" => Some(Action::PullAll),
            "refresh_selected" => Some(Action::RefreshSelected),
            "refresh_all" => Some(Action::RefreshAll),
            "show_errors" => Some(Action::ShowErrors),
            "tree_expand" => Some(Action::TreeExpand),
            "tree_collapse" => Some(Action::TreeCollapse),
            "toggle_sort" => Some(Action::ToggleSort),
            _ => commands.get(name).map(|c| Action::Shell {
                command: c.run.clone(),
                mode: c.mode,
                help: c.help.clone(),
            }),
        },
        KeyBindingConfig::Shell { shell, mode } => Some(Action::Shell {
            command: shell.clone(),
            mode: *mode,
            help: None,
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
    m.insert(
        KeyCode::Enter,
        Action::Shell {
            command: "z \"$REPO\"".into(),
            mode: ShellMode::Handoff,
            help: Some("Enter repo".into()),
        },
    );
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
    m.insert(KeyCode::Char('e'), Action::ShowErrors);
    m.insert(KeyCode::Char('+'), Action::TreeExpand);
    m.insert(KeyCode::Char('='), Action::TreeExpand);
    m.insert(KeyCode::Char('-'), Action::TreeCollapse);
    m.insert(KeyCode::Char('z'), Action::ToggleSort);
    m.insert(
        KeyCode::Char('l'),
        Action::Shell {
            command: "lazygit".into(),
            mode: ShellMode::Foreground,
            help: Some("Open Lazygit".into()),
        },
    );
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

            Action::Quit => "Quit (clears filter first)".into(),
            Action::Help => "Toggle help".into(),
            Action::Filter => "Filter repos".into(),
            Action::ToggleView => "Toggle tree/list view".into(),
            Action::FetchSelected => "Fetch selected repo".into(),
            Action::FetchAll => "Fetch all repos".into(),
            Action::PullSelected => "Pull selected repo".into(),
            Action::PullAll => "Pull all repos".into(),
            Action::RefreshSelected => "Refresh selected repo".into(),
            Action::RefreshAll => "Refresh all repos".into(),
            Action::ShowErrors => "Show error log".into(),
            Action::TreeExpand => "Expand tree dir / select child".into(),
            Action::TreeCollapse => "Collapse tree dir / parent".into(),
            Action::ToggleSort => "Toggle sort (alpha / frecency)".into(),
            Action::Shell {
                command,
                mode,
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
    pub label: &'static str,
    pub entries: Vec<(String, String)>,
}

fn action_help_order(action: &Action) -> (u8, u8, u8, &str) {
    match action {
        Action::NavigateDown => (0, 0, 0, ""),
        Action::NavigateUp => (0, 1, 0, ""),
        Action::JumpTop => (0, 2, 0, ""),
        Action::JumpBottom => (0, 3, 0, ""),

        Action::FetchSelected => (1, 0, 0, ""),
        Action::FetchAll => (1, 1, 0, ""),
        Action::PullSelected => (1, 2, 0, ""),
        Action::PullAll => (1, 3, 0, ""),
        Action::RefreshSelected => (1, 4, 0, ""),
        Action::RefreshAll => (1, 5, 0, ""),
        Action::Shell {
            command,
            mode,
            help: _,
        } => {
            let mode_ord = match mode {
                ShellMode::Handoff => 0,
                ShellMode::Foreground => 1,
                ShellMode::Background => 2,
            };
            (1, 6, mode_ord, command.as_str())
        }

        Action::ToggleView => (2, 0, 0, ""),
        Action::ToggleSort => (2, 1, 0, ""),
        Action::Filter => (2, 2, 0, ""),
        Action::TreeExpand => (2, 3, 0, ""),
        Action::TreeCollapse => (2, 4, 0, ""),

        Action::Help => (3, 0, 0, ""),
        Action::ShowErrors => (3, 1, 0, ""),

        Action::Quit => (4, 0, 0, ""),
    }
}

const SECTION_LABELS: &[&str] = &["Navigation", "Repository", "View", "Help", "Quit"];

/// Build help lines from a keymap: grouped into labeled sections, ordered logically.
pub fn help_entries(keymap: &HashMap<KeyCode, Action>) -> Vec<HelpSection> {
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

    let mut entries: Vec<_> = groups
        .into_iter()
        .map(|(action, keys)| (action, keys.join(" / "), action.desc()))
        .collect();

    entries.sort_by_key(|a| action_help_order(a.0));

    // Partition into sections.
    let mut sections: Vec<HelpSection> = Vec::new();
    let mut current_label = "";
    let mut current_entries: Vec<(String, String)> = Vec::new();

    for (action, keys, desc) in entries {
        let group = action_help_order(action).0 as usize;
        let label = SECTION_LABELS.get(group).copied().unwrap_or("");
        if label != current_label {
            if !current_entries.is_empty() {
                sections.push(HelpSection {
                    label: current_label,
                    entries: std::mem::take(&mut current_entries),
                });
            }
            current_label = label;
        }
        current_entries.push((keys, desc));
    }
    if !current_entries.is_empty() {
        sections.push(HelpSection {
            label: current_label,
            entries: current_entries,
        });
    }

    sections
}

/// Merge user config overrides into the default keymap.
pub fn build_keymap(
    config_bindings: &HashMap<String, KeyBindingConfig>,
    commands: &HashMap<String, CommandConfig>,
) -> HashMap<KeyCode, Action> {
    let mut keymap = default_keymap();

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
            ("toggle_view", Action::ToggleView),
            ("toggle_sort", Action::ToggleSort),
            ("fetch_selected", Action::FetchSelected),
            ("fetch_all", Action::FetchAll),
            ("pull_selected", Action::PullSelected),
            ("pull_all", Action::PullAll),
            ("refresh_selected", Action::RefreshSelected),
            ("refresh_all", Action::RefreshAll),
            ("show_errors", Action::ShowErrors),
            ("tree_expand", Action::TreeExpand),
            ("tree_collapse", Action::TreeCollapse),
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
        };
        assert_eq!(
            parse_action(&cfg, &no_commands()),
            Some(Action::Shell {
                command: "lazygit".into(),
                mode: ShellMode::Foreground,
                help: None,
            })
        );
    }

    #[test]
    fn parse_shell_background() {
        let cfg = KeyBindingConfig::Shell {
            shell: "code .".into(),
            mode: ShellMode::Background,
        };
        assert_eq!(
            parse_action(&cfg, &no_commands()),
            Some(Action::Shell {
                command: "code .".into(),
                mode: ShellMode::Background,
                help: None,
            })
        );
    }

    #[test]
    fn parse_shell_handoff() {
        let cfg = KeyBindingConfig::Shell {
            shell: "cd \"$REPO\"".into(),
            mode: ShellMode::Handoff,
        };
        assert_eq!(
            parse_action(&cfg, &no_commands()),
            Some(Action::Shell {
                command: "cd \"$REPO\"".into(),
                mode: ShellMode::Handoff,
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
                help: None,
            },
        );
        let cfg = KeyBindingConfig::Action("lazygit".into());
        assert_eq!(
            parse_action(&cfg, &commands),
            Some(Action::Shell {
                command: "lazygit".into(),
                mode: ShellMode::Foreground,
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
        let sections = help_entries(&map);
        assert!(!sections.is_empty());
        let total: usize = sections.iter().map(|s| s.entries.len()).sum();
        assert!(total > 5);
    }

    #[test]
    fn help_entries_contains_navigation() {
        let map = default_keymap();
        let sections = help_entries(&map);
        let descs: Vec<&str> = sections
            .iter()
            .flat_map(|s| s.entries.iter().map(|(_, d)| d.as_str()))
            .collect();
        assert!(descs.contains(&"Navigate down"));
        assert!(descs.contains(&"Navigate up"));
        assert!(
            descs.contains(&"Quit (clears filter first)")
                || descs.iter().any(|d| d.contains("Quit"))
        );
    }

    #[test]
    fn help_entries_grouped_logically() {
        let map = default_keymap();
        let sections = help_entries(&map);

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
        let map = build_keymap(&HashMap::new(), &no_commands());
        assert_eq!(map.get(&KeyCode::Char('j')), Some(&Action::NavigateDown));
        assert_eq!(map.get(&KeyCode::Char('k')), Some(&Action::NavigateUp));
        assert_eq!(map.get(&KeyCode::Char('q')), Some(&Action::Quit));
    }

    #[test]
    fn build_keymap_user_override() {
        let mut overrides = HashMap::new();
        overrides.insert("x".into(), KeyBindingConfig::Action("quit".into()));
        let map = build_keymap(&overrides, &no_commands());
        // User binding added
        assert_eq!(map.get(&KeyCode::Char('x')), Some(&Action::Quit));
        // Default still present
        assert_eq!(map.get(&KeyCode::Char('q')), Some(&Action::Quit));
    }

    #[test]
    fn build_keymap_ignores_invalid_key() {
        let mut overrides = HashMap::new();
        overrides.insert("<F5>".into(), KeyBindingConfig::Action("quit".into()));
        let map = build_keymap(&overrides, &no_commands());
        // Unknown key is silently skipped; defaults remain.
        assert_eq!(map.get(&KeyCode::Char('q')), Some(&Action::Quit));
    }

    #[test]
    fn build_keymap_ignores_invalid_action() {
        let mut overrides = HashMap::new();
        overrides.insert("x".into(), KeyBindingConfig::Action("bogus".into()));
        let map = build_keymap(&overrides, &no_commands());
        // Invalid action name is silently skipped.
        assert_eq!(map.get(&KeyCode::Char('x')), None);
    }
}
