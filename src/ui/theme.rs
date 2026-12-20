/// Theme: the styles of the TUI's classes.
use std::collections::{BTreeMap, HashMap};
use std::str::FromStr;

use ratatui::style::{Color, Modifier, Style};

use crate::config::{DEFAULT_THEME, ThemeDef, builtin_themes};

// ── Theme ────────────────────────────────────────────────────────────

/// A theme with its styles resolved. Keyed by class (`"selected"`, `"error"`).
/// Unknown classes return a default [`Style`] rather than panicking.
#[derive(Debug)]
pub struct Theme {
    styles: HashMap<String, Style>,
}

impl Theme {
    /// The theme called `name`. A class it doesn't style falls back to the
    /// `default` theme, so a theme only has to say what it changes.
    pub fn resolve(themes: &BTreeMap<String, ThemeDef>, name: &str) -> Self {
        let mut styles = HashMap::new();
        for layer in [DEFAULT_THEME, name] {
            if let Some(theme) = themes.get(layer) {
                for (class, style) in &theme.classes {
                    styles.insert(class.clone(), parse_style(style, &theme.palette));
                }
            }
        }
        Self { styles }
    }

    /// The style of a class. Returns [`Style::default()`] for unknown classes
    /// so the renderer never panics.
    pub fn style(&self, class: &str) -> Style {
        self.styles.get(class).copied().unwrap_or_default()
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::resolve(&builtin_themes(), DEFAULT_THEME)
    }
}

// ── Style parser ─────────────────────────────────────────────────────

/// Parse a style string like `"black on cyan bold"` or `"red bold"`.
/// Colors and modifiers are whitespace-separated; background is prefixed
/// with `on`. A color is a name from the theme's palette, or else one of
/// ratatui's: named, hex, or indexed.
fn parse_style(s: &str, palette: &HashMap<String, String>) -> Style {
    let color = |name: &str| Color::from_str(palette.get(name).map_or(name, String::as_str));
    let mut fg = None;
    let mut bg = None;
    let mut modifiers = Modifier::empty();

    let parts: Vec<&str> = s.split_whitespace().collect();
    let mut i = 0;
    while i < parts.len() {
        match parts[i] {
            "on" if i + 1 < parts.len() => {
                if let Ok(color) = color(parts[i + 1]) {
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
                    && let Ok(color) = color(other)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_fg_only() {
        let style = parse_style("red", &HashMap::new());
        assert_eq!(style.fg, Some(Color::Red));
        assert!(style.bg.is_none());
        assert!(style.add_modifier.is_empty());
    }

    #[test]
    fn parse_fg_bold() {
        let style = parse_style("red bold", &HashMap::new());
        assert_eq!(style.fg, Some(Color::Red));
        assert!(style.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn parse_fg_on_bg() {
        let style = parse_style("black on cyan", &HashMap::new());
        assert_eq!(style.fg, Some(Color::Black));
        assert_eq!(style.bg, Some(Color::Cyan));
    }

    #[test]
    fn parse_fg_on_bg_bold() {
        let style = parse_style("black on cyan bold", &HashMap::new());
        assert_eq!(style.fg, Some(Color::Black));
        assert_eq!(style.bg, Some(Color::Cyan));
        assert!(style.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn parse_dim() {
        let style = parse_style("darkgray dim", &HashMap::new());
        assert_eq!(style.fg, Some(Color::DarkGray));
        assert!(style.add_modifier.contains(Modifier::DIM));
    }

    #[test]
    fn parse_italic() {
        let style = parse_style("white italic", &HashMap::new());
        assert!(style.add_modifier.contains(Modifier::ITALIC));
    }

    #[test]
    fn parse_hex_color() {
        let style = parse_style("#ff0000", &HashMap::new());
        assert_eq!(style.fg, Some(Color::Rgb(255, 0, 0)));
    }

    #[test]
    fn parse_indexed_color() {
        let style = parse_style("42", &HashMap::new());
        assert_eq!(style.fg, Some(Color::Indexed(42)));
    }

    fn themes(source: &str) -> BTreeMap<String, ThemeDef> {
        let mut themes = builtin_themes();
        let file: HashMap<String, ThemeDef> =
            toml::from_str::<toml::Table>(source).unwrap()["themes"]
                .clone()
                .try_into()
                .unwrap();
        for (name, theme) in file {
            let entry: &mut ThemeDef = themes.entry(name).or_default();
            entry.palette.extend(theme.palette);
            entry.classes.extend(theme.classes);
        }
        themes
    }

    #[test]
    fn theme_defaults() {
        let theme = Theme::default();
        // A background alone, so each cell keeps its own color.
        assert_eq!(theme.style("selected").fg, None);
        assert_eq!(theme.style("selected").bg, Some(Color::Indexed(237)));
        assert!(
            theme
                .style("header")
                .add_modifier
                .contains(Modifier::BOLD | Modifier::DIM)
        );
        assert_eq!(theme.style("body"), Style::default());
    }

    #[test]
    fn every_built_in_theme_styles_every_class_of_the_default() {
        let themes = builtin_themes();
        let classes: Vec<&String> = themes[DEFAULT_THEME]
            .classes
            .keys()
            .filter(|class| *class != "body")
            .collect();
        for (name, theme) in &themes {
            for class in &classes {
                assert!(
                    theme.classes.contains_key(*class),
                    "{name} doesn't style {class}"
                );
            }
        }
    }

    #[test]
    fn a_theme_falls_back_to_the_default_for_what_it_leaves_out() {
        let themes = themes("[themes.mine.classes]\nerror = \"magenta bold\"\n");
        let theme = Theme::resolve(&themes, "mine");
        assert_eq!(theme.style("error").fg, Some(Color::Magenta));
        assert!(theme.style("error").add_modifier.contains(Modifier::BOLD));
        assert!(theme.style("header").add_modifier.contains(Modifier::DIM));
    }

    #[test]
    fn a_palette_names_colors_for_the_styles_of_its_theme() {
        let themes = themes(
            "[themes.mine.classes]\nselected = \"base on mauve bold\"\nwarning = \"yellow\"\n\
             [themes.mine.palette]\nbase = \"#1e1e2e\"\nmauve = \"#cba6f7\"\n",
        );
        let theme = Theme::resolve(&themes, "mine");
        assert_eq!(
            theme.style("selected").fg,
            Some(Color::Rgb(0x1e, 0x1e, 0x2e))
        );
        assert_eq!(
            theme.style("selected").bg,
            Some(Color::Rgb(0xcb, 0xa6, 0xf7))
        );
        // Not in the palette, so ratatui's yellow.
        assert_eq!(theme.style("warning").fg, Some(Color::Yellow));
        // The default theme's own styles don't see another theme's palette.
        let default = Theme::resolve(&themes, DEFAULT_THEME);
        assert_eq!(default.style("selected").bg, Some(Color::Indexed(237)));
    }

    #[test]
    fn a_palette_color_can_shadow_a_named_one() {
        let themes = themes(
            "[themes.mine.classes]\nerror = \"red\"\n[themes.mine.palette]\nred = \"#f38ba8\"\n",
        );
        let theme = Theme::resolve(&themes, "mine");
        assert_eq!(theme.style("error").fg, Some(Color::Rgb(0xf3, 0x8b, 0xa8)));
    }

    #[test]
    fn an_empty_style_leaves_a_class_unstyled() {
        let themes = themes("[themes.catppuccin-mocha.classes]\nbody = \"\"\n");
        let theme = Theme::resolve(&themes, "catppuccin-mocha");
        assert_eq!(theme.style("body"), Style::default());
        // The rest of the built-in theme is still there.
        assert_eq!(theme.style("error").fg, Some(Color::Rgb(0xf3, 0x8b, 0xa8)));
    }

    #[test]
    fn the_catppuccin_flavors_paint_the_screen() {
        let theme = Theme::resolve(&builtin_themes(), "catppuccin-mocha");
        let body = theme.style("body");
        assert_eq!(body.fg, Some(Color::Rgb(0xcd, 0xd6, 0xf4)));
        assert_eq!(body.bg, Some(Color::Rgb(0x1e, 0x1e, 0x2e)));
    }

    #[test]
    fn unknown_class_returns_default_style() {
        let theme = Theme::default();
        let s = theme.style("nonexistent");
        assert_eq!(s, Style::default());
    }
}
