/// Theme: colors and styling for the TUI.
use std::collections::HashMap;
use std::str::FromStr;

use ratatui::style::{Color, Modifier, Style};

// ── Theme ────────────────────────────────────────────────────────────

/// Resolved theme styles. Keyed by semantic name (e.g. `"behind"`, `"ahead"`).
/// Built from defaults, overlaid with user config. Unknown keys return a
/// default [`Style`] rather than panicking.
#[derive(Debug)]
pub struct Theme {
    styles: HashMap<String, Style>,
}

impl Theme {
    /// Build a theme from defaults, overlaying user-configured overrides.
    pub fn from_config(user: &HashMap<String, String>) -> Self {
        let mut styles = default_styles();
        for (key, val) in user {
            styles.insert(key.clone(), parse_style(val));
        }
        Self { styles }
    }

    /// Look up a style by semantic name. Returns [`Style::default()`] for
    /// unknown keys so the renderer never panics.
    pub fn style(&self, name: &str) -> Style {
        self.styles.get(name).copied().unwrap_or_default()
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            styles: default_styles(),
        }
    }
}

// ── Defaults ─────────────────────────────────────────────────────────

fn default_styles() -> HashMap<String, Style> {
    let mut m = HashMap::new();
    m.insert(
        "selected".into(),
        Style::default()
            .fg(Color::Black)
            .bg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    );
    m.insert(
        "header".into(),
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    );
    m.insert("border".into(), Style::default().fg(Color::DarkGray));
    m.insert("footer".into(), Style::default().fg(Color::White));
    m.insert("behind".into(), Style::default().fg(Color::Red));
    m.insert("ahead".into(), Style::default().fg(Color::Yellow));
    m.insert("even".into(), Style::default().fg(Color::DarkGray));
    m.insert(
        "conflict".into(),
        Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
    );
    m.insert("stash".into(), Style::default().fg(Color::Blue));
    m.insert("stale".into(), Style::default().add_modifier(Modifier::DIM));
    m.insert(
        "search".into(),
        Style::default()
            .fg(Color::Black)
            .bg(Color::Yellow)
            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
    );
    m
}

// ── Style parser ─────────────────────────────────────────────────────

/// Parse a style string like `"black on cyan bold"` or `"red bold"`.
/// Colors and modifiers are whitespace-separated; background is prefixed
/// with `on`. Uses ratatui's built-in `Color::from_str`.
fn parse_style(s: &str) -> Style {
    let mut fg = None;
    let mut bg = None;
    let mut modifiers = Modifier::empty();

    let parts: Vec<&str> = s.split_whitespace().collect();
    let mut i = 0;
    while i < parts.len() {
        match parts[i] {
            "on" if i + 1 < parts.len() => {
                if let Ok(color) = Color::from_str(parts[i + 1]) {
                    bg = Some(color);
                }
                i += 2;
            }
            "bold" => {
                modifiers |= Modifier::BOLD;
                i += 1;
            }
            "dim" => {
                modifiers |= Modifier::DIM;
                i += 1;
            }
            "italic" => {
                modifiers |= Modifier::ITALIC;
                i += 1;
            }
            "underline" => {
                modifiers |= Modifier::UNDERLINED;
                i += 1;
            }
            "slow_blink" => {
                modifiers |= Modifier::SLOW_BLINK;
                i += 1;
            }
            "rapid_blink" => {
                modifiers |= Modifier::RAPID_BLINK;
                i += 1;
            }
            "reversed" => {
                modifiers |= Modifier::REVERSED;
                i += 1;
            }
            "hidden" => {
                modifiers |= Modifier::HIDDEN;
                i += 1;
            }
            "crossed_out" => {
                modifiers |= Modifier::CROSSED_OUT;
                i += 1;
            }
            other => {
                if fg.is_none()
                    && let Ok(color) = Color::from_str(other)
                {
                    fg = Some(color);
                }
                i += 1;
            }
        }
    }

    let mut style = Style::default();
    if let Some(c) = fg {
        style = style.fg(c);
    }
    if let Some(c) = bg {
        style = style.bg(c);
    }
    style.add_modifier(modifiers)
}

// ── Legacy accessors (popups not yet using full theme) ───────────────

pub fn popup_border_style() -> Style {
    Style::default().fg(Color::Yellow)
}

pub fn error_border_style() -> Style {
    Style::default().fg(Color::Red)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_fg_only() {
        let style = parse_style("red");
        assert_eq!(style.fg, Some(Color::Red));
        assert!(style.bg.is_none());
        assert!(style.add_modifier.is_empty());
    }

    #[test]
    fn parse_fg_bold() {
        let style = parse_style("red bold");
        assert_eq!(style.fg, Some(Color::Red));
        assert!(style.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn parse_fg_on_bg() {
        let style = parse_style("black on cyan");
        assert_eq!(style.fg, Some(Color::Black));
        assert_eq!(style.bg, Some(Color::Cyan));
    }

    #[test]
    fn parse_fg_on_bg_bold() {
        let style = parse_style("black on cyan bold");
        assert_eq!(style.fg, Some(Color::Black));
        assert_eq!(style.bg, Some(Color::Cyan));
        assert!(style.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn parse_dim() {
        let style = parse_style("darkgray dim");
        assert_eq!(style.fg, Some(Color::DarkGray));
        assert!(style.add_modifier.contains(Modifier::DIM));
    }

    #[test]
    fn parse_italic() {
        let style = parse_style("white italic");
        assert!(style.add_modifier.contains(Modifier::ITALIC));
    }

    #[test]
    fn parse_hex_color() {
        let style = parse_style("#ff0000");
        assert_eq!(style.fg, Some(Color::Rgb(255, 0, 0)));
    }

    #[test]
    fn parse_indexed_color() {
        let style = parse_style("42");
        assert_eq!(style.fg, Some(Color::Indexed(42)));
    }

    #[test]
    fn theme_defaults() {
        let theme = Theme::default();
        assert_eq!(theme.style("selected").fg, Some(Color::Black));
        assert_eq!(theme.style("selected").bg, Some(Color::Cyan));
        assert!(
            theme
                .style("selected")
                .add_modifier
                .contains(Modifier::BOLD)
        );
    }

    #[test]
    fn theme_from_config_partial() {
        let mut user = HashMap::new();
        user.insert("behind".into(), "red bold".into());
        user.insert("ahead".into(), "yellow".into());
        let theme = Theme::from_config(&user);
        // User overrides
        assert_eq!(theme.style("behind").fg, Some(Color::Red));
        assert!(theme.style("behind").add_modifier.contains(Modifier::BOLD));
        assert_eq!(theme.style("ahead").fg, Some(Color::Yellow));
        // Defaults preserved
        assert_eq!(theme.style("header").fg, Some(Color::Cyan));
        assert!(theme.style("header").add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn unknown_key_returns_default_style() {
        let theme = Theme::default();
        let s = theme.style("nonexistent");
        assert_eq!(s, Style::default());
    }
}
