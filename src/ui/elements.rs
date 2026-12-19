/// Render row elements by looking up fields on generic items.
use ratatui::text::Span;
use serde_json::Value;

use crate::config::ElementDef;
use crate::item::{FieldValue, Item};
use crate::ui::theme::Theme;

/// Render one element to styled spans: look up → pick state text → wrap in
/// prefix/suffix → style. Empty state text compacts the element away.
pub fn render_element(def: &ElementDef, item: &Item, theme: &Theme) -> Vec<Span<'static>> {
    let Some(value) = item.field(def.selector()) else {
        return Vec::new();
    };
    let text = match value {
        FieldValue::Loading => def.loading_value().unwrap_or("").to_string(),
        FieldValue::Empty => def.empty_value().unwrap_or("").to_string(),
        FieldValue::Value(Value::Bool(false)) => def.empty_value().unwrap_or("").to_string(),
        FieldValue::Value(value) => def
            .value()
            .map(str::to_string)
            .unwrap_or_else(|| natural_text(value)),
    };
    if text.is_empty() {
        return Vec::new();
    }

    let style = def
        .class()
        .map(|class| theme.style(class))
        .unwrap_or_default();
    let mut spans = Vec::new();
    if let Some(prefix) = def.prefix().filter(|p| !p.is_empty()) {
        spans.push(Span::styled(prefix.to_string(), style));
    }
    spans.push(Span::styled(text, style));
    if let Some(suffix) = def.suffix().filter(|s| !s.is_empty()) {
        spans.push(Span::styled(suffix.to_string(), style));
    }
    spans
}

fn natural_text(value: &Value) -> String {
    match value {
        Value::String(value) => value.clone(),
        Value::Number(value) => value.to_string(),
        // Boolean fields are presence indicators. Configure `value` to show a
        // glyph; without one, a present boolean compacts away.
        Value::Bool(_) | Value::Null => String::new(),
        Value::Array(_) | Value::Object(_) => value.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ElementConfig;

    fn item_with(selector: &str, value: FieldValue) -> Item {
        let mut item = Item::new("item-1");
        item.set_field(selector, value);
        item
    }

    fn full(selector: &str) -> ElementDef {
        ElementDef::Full(Box::new(ElementConfig {
            selector: selector.into(),
            class: None,
            prefix: None,
            suffix: None,
            value: None,
            empty_value: None,
            loading_value: None,
        }))
    }

    fn text_of(spans: &[Span]) -> String {
        spans.iter().map(|span| span.content.as_ref()).collect()
    }

    #[test]
    fn renders_natural_value_from_any_field() {
        let item = item_with("owner", FieldValue::Value(Value::String("jdiamond".into())));
        let spans = render_element(&full("owner"), &item, &Theme::default());
        assert_eq!(text_of(&spans), "jdiamond");
    }

    #[test]
    fn renders_numeric_fields() {
        let item = item_with("count", FieldValue::Value(Value::from(12)));
        let spans = render_element(&full("count"), &item, &Theme::default());
        assert_eq!(text_of(&spans), "12");
    }

    #[test]
    fn prefix_suffix_wrap_value() {
        let mut def = full("ahead");
        let ElementDef::Full(config) = &mut def else {
            unreachable!()
        };
        config.prefix = Some("↑".into());
        config.suffix = Some(" commits".into());
        let item = item_with("ahead", FieldValue::Value(Value::from(4)));
        let spans = render_element(&def, &item, &Theme::default());
        assert_eq!(text_of(&spans), "↑4 commits");
    }

    #[test]
    fn loading_value_renders_while_loading() {
        let mut def = full("branch");
        let ElementDef::Full(config) = &mut def else {
            unreachable!()
        };
        config.loading_value = Some("...".into());
        let item = item_with("branch", FieldValue::Loading);
        let spans = render_element(&def, &item, &Theme::default());
        assert_eq!(text_of(&spans), "...");
    }

    #[test]
    fn empty_value_renders_for_known_empty_field() {
        let mut def = full("upstream");
        let ElementDef::Full(config) = &mut def else {
            unreachable!()
        };
        config.empty_value = Some("no upstream".into());
        let item = item_with("upstream", FieldValue::Empty);
        let spans = render_element(&def, &item, &Theme::default());
        assert_eq!(text_of(&spans), "no upstream");
    }

    #[test]
    fn empty_value_never_renders_while_field_is_loading() {
        let mut def = full("upstream");
        let ElementDef::Full(config) = &mut def else {
            unreachable!()
        };
        config.empty_value = Some("no upstream".into());
        let item = item_with("upstream", FieldValue::Loading);
        let spans = render_element(&def, &item, &Theme::default());
        assert!(spans.is_empty());
    }

    #[test]
    fn missing_field_renders_nothing() {
        let item = Item::new("item-1");
        let spans = render_element(&full("unknown"), &item, &Theme::default());
        assert!(spans.is_empty());
    }

    #[test]
    fn missing_field_does_not_render_empty_placeholder() {
        let mut def = full("unknown");
        let ElementDef::Full(config) = &mut def else {
            unreachable!()
        };
        config.empty_value = Some("missing".into());
        let item = Item::new("item-1");
        let spans = render_element(&def, &item, &Theme::default());
        assert!(spans.is_empty());
    }

    #[test]
    fn empty_string_value_compacts_away() {
        let mut def = full("upstream");
        let ElementDef::Full(config) = &mut def else {
            unreachable!()
        };
        config.value = Some(String::new());
        let item = item_with(
            "upstream",
            FieldValue::Value(Value::String("origin/main".into())),
        );
        let spans = render_element(&def, &item, &Theme::default());
        assert!(spans.is_empty());
    }

    #[test]
    fn boolean_glyph_comes_from_config() {
        let mut def = full("even");
        let ElementDef::Full(config) = &mut def else {
            unreachable!()
        };
        config.value = Some("—".into());
        config.empty_value = Some("no".into());
        let item = item_with("even", FieldValue::Value(Value::Bool(true)));
        let spans = render_element(&def, &item, &Theme::default());
        assert_eq!(text_of(&spans), "—");

        let spans = render_element(&full("even"), &item, &Theme::default());
        assert!(spans.is_empty());

        let absent = item_with("even", FieldValue::Value(Value::Bool(false)));
        let spans = render_element(&def, &absent, &Theme::default());
        assert_eq!(text_of(&spans), "no");
    }

    #[test]
    fn shorthand_selector_looks_up_same_named_field() {
        let def = ElementDef::Shorthand("stash".into());
        let item = item_with("stash", FieldValue::Value(Value::from(3)));
        let spans = render_element(&def, &item, &Theme::default());
        assert_eq!(text_of(&spans), "3");
    }

    #[test]
    fn an_element_is_styled_by_its_class_and_by_nothing_else() {
        let item = item_with("ahead", FieldValue::Value(Value::String("3".into())));
        let plain = render_element(&full("ahead"), &item, &Theme::default());
        assert_eq!(plain[0].style, ratatui::style::Style::default());

        let ElementDef::Full(mut config) = full("ahead") else {
            unreachable!()
        };
        config.class = Some("warning".into());
        let spans = render_element(&ElementDef::Full(config), &item, &Theme::default());
        assert_eq!(spans[0].style.fg, Some(ratatui::style::Color::Yellow));
    }
}
