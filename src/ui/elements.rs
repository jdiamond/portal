//! Style the text elements worked out.

use ratatui::style::Style;
use ratatui::text::Span;

use crate::expr::Rendered;
use crate::ui::theme::Theme;

/// An element's text in its class's style. Text that is empty compacts the
/// element away.
pub fn element_spans(rendered: &Rendered, theme: &Theme) -> Vec<Span<'static>> {
    if rendered.text.is_empty() {
        return Vec::new();
    }
    let style = if rendered.class.is_empty() {
        Style::default()
    } else {
        theme.style(&rendered.class)
    };
    vec![Span::styled(rendered.text.clone(), style)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr::Element;
    use crate::item::Item;
    use serde_json::Value;

    fn element(selector: &str, format: Option<&str>, class: Option<&str>) -> Element {
        Element::compile(selector, format, class, "test").unwrap()
    }

    fn text_of(spans: &[Span]) -> String {
        spans.iter().map(|span| span.content.as_ref()).collect()
    }

    fn render(element: &Element, item: &Item) -> Vec<Span<'static>> {
        let rendered = element.evaluate(item, &mut |_, _| {});
        element_spans(&rendered, &Theme::default())
    }

    #[test]
    fn renders_the_value_of_any_field() {
        let mut item = Item::new("item-1");
        item.set_value("owner", Value::String("jdiamond".into()));
        item.set_value("count", Value::from(12));
        assert_eq!(
            text_of(&render(&element("owner", None, None), &item)),
            "jdiamond"
        );
        assert_eq!(text_of(&render(&element("count", None, None), &item)), "12");
    }

    #[test]
    fn a_missing_field_renders_nothing() {
        let item = Item::new("item-1");
        assert!(render(&element("unknown", None, None), &item).is_empty());
    }

    #[test]
    fn an_empty_format_removes_the_element() {
        let mut item = Item::new("item-1");
        item.set_value("even", Value::Bool(false));
        let element = element("even", Some(r#"{value == true ? "—" : ""}"#), None);
        assert!(render(&element, &item).is_empty());
    }

    #[test]
    fn an_element_is_styled_by_its_class_and_by_nothing_else() {
        let mut item = Item::new("item-1");
        item.set_value("ahead", Value::from(3));
        let plain = render(&element("ahead", None, None), &item);
        assert_eq!(plain[0].style, ratatui::style::Style::default());

        let spans = render(&element("ahead", None, Some("warning")), &item);
        assert_eq!(spans[0].style.fg, Some(ratatui::style::Color::Yellow));

        let by_value = element("ahead", None, Some(r#"{value > 2 ? "warning" : ""}"#));
        let spans = render(&by_value, &item);
        assert_eq!(spans[0].style.fg, Some(ratatui::style::Color::Yellow));
    }

    #[test]
    fn a_failing_expression_renders_a_marker() {
        let item = Item::new("item-1");
        let spans = render(&element("{item.a + 1}", None, None), &item);
        assert_eq!(text_of(&spans), crate::expr::ERROR_MARKER);
    }
}
