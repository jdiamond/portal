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
    ///
    /// See [`Theme::resolve_with`] for terminals without 24-bit color.
    pub fn resolve(themes: &BTreeMap<String, ThemeDef>, name: &str) -> Self {
        Self::resolve_with(themes, name, true_color())
    }

    /// Resolve a theme for a terminal that either does or doesn't advertise
    /// 24-bit color. Without it, hex colors are rounded to the nearest of the
    /// 256-color palette's fixed entries (16–255), since the first 16 are the
    /// terminal profile's own colors and vary.
    pub fn resolve_with(themes: &BTreeMap<String, ThemeDef>, name: &str, true_color: bool) -> Self {
        let mut styles = HashMap::new();
        for layer in [DEFAULT_THEME, name] {
            if let Some(theme) = themes.get(layer) {
                for (class, style) in &theme.classes {
                    styles.insert(
                        class.clone(),
                        parse_style(style, &theme.palette, true_color),
                    );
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

// ── Terminal color support ──────────────────────────────────────────

/// Whether the terminal advertises 24-bit color through `COLORTERM`.
/// Terminals that support it usually set `COLORTERM=truecolor` or `24bit`.
pub fn true_color() -> bool {
    supports_true_color(std::env::var("COLORTERM").ok().as_deref())
}

fn supports_true_color(colorterm: Option<&str>) -> bool {
    colorterm.is_some_and(|value| {
        value.eq_ignore_ascii_case("truecolor") || value.eq_ignore_ascii_case("24bit")
    })
}

/// The RGB values of a fixed 256-color palette entry, 16 through 255: the
/// 6×6×6 color cube and the grayscale ramp. Entries 0–15 are left to the
/// terminal's own profile.
fn indexed_rgb(index: u8) -> (u8, u8, u8) {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    match index {
        16..=231 => {
            let n = index - 16;
            (
                LEVELS[(n / 36) as usize],
                LEVELS[((n / 6) % 6) as usize],
                LEVELS[(n % 6) as usize],
            )
        }
        232..=255 => {
            let level = 8 + 10 * (index - 232);
            (level, level, level)
        }
        _ => unreachable!("indexed colors below 16 are terminal-defined"),
    }
}

fn nearest_indexed(r: u8, g: u8, b: u8) -> u8 {
    (16..=255)
        .min_by_key(|&index| {
            let (ir, ig, ib) = indexed_rgb(index);
            let dr = ir as i32 - r as i32;
            let dg = ig as i32 - g as i32;
            let db = ib as i32 - b as i32;
            dr * dr + dg * dg + db * db
        })
        .expect("the color palette is not empty")
}

// ── Style parser ─────────────────────────────────────────────────────

/// Parse a style string like `"black on cyan bold"` or `"red bold"`.
/// Colors and modifiers are whitespace-separated; background is prefixed
/// with `on`. A color is a name from the theme's palette, or else one of
/// ratatui's: named, hex, or indexed.
fn parse_style(s: &str, palette: &HashMap<String, String>, true_color: bool) -> Style {
    let color =
        |name: &str| parse_color(palette.get(name).map_or(name, String::as_str), true_color);
    let mut fg = None;
    let mut bg = None;
    let mut modifiers = Modifier::empty();

    let parts: Vec<&str> = s.split_whitespace().collect();
    let mut i = 0;
    while i < parts.len() {
        match parts[i] {
            "on" if i + 1 < parts.len() => {
                if let Some(color) = color(parts[i + 1]) {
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
                    && let Some(color) = color(other)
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

/// Parse a color token. Hex colors become indexed colors when the terminal
/// doesn't support 24-bit color; named and indexed colors are left alone.
fn parse_color(text: &str, true_color: bool) -> Option<Color> {
    let color = Color::from_str(text).ok()?;
    Some(match color {
        Color::Rgb(r, g, b) if !true_color => Color::Indexed(nearest_indexed(r, g, b)),
        other => other,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_fg_only() {
        let style = parse_style("red", &HashMap::new(), true);
        assert_eq!(style.fg, Some(Color::Red));
        assert!(style.bg.is_none());
        assert!(style.add_modifier.is_empty());
    }

    #[test]
    fn parse_fg_bold() {
        let style = parse_style("red bold", &HashMap::new(), true);
        assert_eq!(style.fg, Some(Color::Red));
        assert!(style.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn parse_fg_on_bg() {
        let style = parse_style("black on cyan", &HashMap::new(), true);
        assert_eq!(style.fg, Some(Color::Black));
        assert_eq!(style.bg, Some(Color::Cyan));
    }

    #[test]
    fn parse_fg_on_bg_bold() {
        let style = parse_style("black on cyan bold", &HashMap::new(), true);
        assert_eq!(style.fg, Some(Color::Black));
        assert_eq!(style.bg, Some(Color::Cyan));
        assert!(style.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn parse_dim() {
        let style = parse_style("darkgray dim", &HashMap::new(), true);
        assert_eq!(style.fg, Some(Color::DarkGray));
        assert!(style.add_modifier.contains(Modifier::DIM));
    }

    #[test]
    fn parse_italic() {
        let style = parse_style("white italic", &HashMap::new(), true);
        assert!(style.add_modifier.contains(Modifier::ITALIC));
    }

    #[test]
    fn parse_hex_color() {
        let style = parse_style("#ff0000", &HashMap::new(), true);
        assert_eq!(style.fg, Some(Color::Rgb(255, 0, 0)));
    }

    #[test]
    fn parse_indexed_color() {
        let style = parse_style("42", &HashMap::new(), true);
        assert_eq!(style.fg, Some(Color::Indexed(42)));
    }

    #[test]
    fn colorterm_advertises_true_color() {
        assert!(supports_true_color(Some("truecolor")));
        assert!(supports_true_color(Some("24bit")));
        assert!(supports_true_color(Some("TRUECOLOR")));
        assert!(supports_true_color(Some("24BIT")));
        assert!(!supports_true_color(Some("")));
        assert!(!supports_true_color(Some("yes")));
        assert!(!supports_true_color(None));
    }

    #[test]
    fn hex_colors_round_to_the_nearest_fixed_indexed_color() {
        // Pure primaries and black/white use the cube, not the terminal's own
        // first 16 entries.
        assert_eq!(nearest_indexed(0, 0, 0), 16);
        assert_eq!(nearest_indexed(255, 0, 0), 196);
        assert_eq!(nearest_indexed(0, 255, 0), 46);
        assert_eq!(nearest_indexed(0, 0, 255), 21);
        assert_eq!(nearest_indexed(255, 255, 255), 231);
        // Grays and near-grays use the grayscale ramp.
        assert_eq!(nearest_indexed(128, 128, 128), 244);
        assert_eq!(nearest_indexed(30, 30, 46), 235);
        assert_eq!(nearest_indexed(243, 139, 168), 211);
    }

    #[test]
    fn hex_colors_are_indexed_without_true_color() {
        let mut palette = HashMap::new();
        palette.insert("base".to_string(), "#1e1e2e".to_string());
        palette.insert("mauve".to_string(), "#cba6f7".to_string());
        let style = parse_style("base on mauve bold", &palette, false);
        assert_eq!(style.fg, Some(Color::Indexed(235)));
        assert_eq!(style.bg, Some(Color::Indexed(183)));
        assert!(style.add_modifier.contains(Modifier::BOLD));

        // Named and indexed colors are unaffected.
        let style = parse_style("red on 42", &HashMap::new(), false);
        assert_eq!(style.fg, Some(Color::Red));
        assert_eq!(style.bg, Some(Color::Indexed(42)));

        // A hex color written directly in a style, outside a palette.
        let style = parse_style("on #ff0000", &HashMap::new(), false);
        assert_eq!(style.bg, Some(Color::Indexed(196)));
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
        let theme = Theme::resolve_with(&themes, "mine", true);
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
        let default = Theme::resolve_with(&themes, DEFAULT_THEME, true);
        assert_eq!(default.style("selected").bg, Some(Color::Indexed(237)));
    }

    #[test]
    fn a_palette_color_can_shadow_a_named_one() {
        let themes = themes(
            "[themes.mine.classes]\nerror = \"red\"\n[themes.mine.palette]\nred = \"#f38ba8\"\n",
        );
        let theme = Theme::resolve_with(&themes, "mine", true);
        assert_eq!(theme.style("error").fg, Some(Color::Rgb(0xf3, 0x8b, 0xa8)));
    }

    #[test]
    fn without_true_color_a_resolved_theme_uses_indexed_colors() {
        let themes = themes(
            "[themes.mine.classes]\nselected = \"base on mauve bold\"\nerror = \"red\"\n\
             [themes.mine.palette]\nbase = \"#1e1e2e\"\nmauve = \"#cba6f7\"\n",
        );
        let theme = Theme::resolve_with(&themes, "mine", false);
        assert_eq!(theme.style("selected").fg, Some(Color::Indexed(235)));
        assert_eq!(theme.style("selected").bg, Some(Color::Indexed(183)));
        assert!(
            theme
                .style("selected")
                .add_modifier
                .contains(Modifier::BOLD)
        );
        assert_eq!(theme.style("error").fg, Some(Color::Red));
    }

    #[test]
    fn an_empty_style_leaves_a_class_unstyled() {
        let themes = themes("[themes.catppuccin-mocha.classes]\nbody = \"\"\n");
        let theme = Theme::resolve_with(&themes, "catppuccin-mocha", true);
        assert_eq!(theme.style("body"), Style::default());
        // The rest of the built-in theme is still there.
        assert_eq!(theme.style("error").fg, Some(Color::Rgb(0xf3, 0x8b, 0xa8)));
    }

    #[test]
    fn the_catppuccin_flavors_paint_the_screen() {
        let theme = Theme::resolve_with(&builtin_themes(), "catppuccin-mocha", true);
        let body = theme.style("body");
        assert_eq!(body.fg, Some(Color::Rgb(0xcd, 0xd6, 0xf4)));
        assert_eq!(body.bg, Some(Color::Rgb(0x1e, 0x1e, 0x2e)));

        let indexed = Theme::resolve_with(&builtin_themes(), "catppuccin-mocha", false);
        let body = indexed.style("body");
        assert_eq!(body.fg, Some(Color::Indexed(189)));
        assert_eq!(body.bg, Some(Color::Indexed(235)));
    }

    #[test]
    fn unknown_class_returns_default_style() {
        let theme = Theme::default();
        let s = theme.style("nonexistent");
        assert_eq!(s, Style::default());
    }
}
