/// Render row elements: evaluate each one against its item and style the text.
use std::cell::RefCell;
use std::collections::HashSet;

use ratatui::text::Span;

use crate::expr::Element;
use crate::item::Item;
use crate::ui::theme::Theme;

/// Mistakes found in element expressions while rows are prepared, each told
/// once: a row is prepared again for every redraw and search.
#[derive(Debug, Default)]
pub struct Reports {
    told: RefCell<HashSet<String>>,
    fresh: RefCell<Vec<String>>,
}

impl Reports {
    /// Note a mistake in the field written at `path`, unless it's been noted.
    pub fn report(&self, path: &str, message: &str) {
        if self.told.borrow_mut().insert(path.to_string()) {
            self.fresh.borrow_mut().push(format!("{path}: {message}"));
        }
    }

    /// The mistakes noted since the last call.
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.fresh.borrow_mut())
    }
}

/// Render one element to styled spans. Text that works out empty compacts the
/// element away.
pub fn render_element(
    element: &Element,
    item: &Item,
    theme: &Theme,
    reports: &Reports,
) -> Vec<Span<'static>> {
    let rendered = element.evaluate(item, &mut |path, message| reports.report(path, message));
    if rendered.text.is_empty() {
        return Vec::new();
    }
    let style = if rendered.class.is_empty() {
        Default::default()
    } else {
        theme.style(&rendered.class)
    };
    vec![Span::styled(rendered.text, style)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn element(selector: &str, format: Option<&str>, class: Option<&str>) -> Element {
        Element::compile(selector, format, class, "test").unwrap()
    }

    fn text_of(spans: &[Span]) -> String {
        spans.iter().map(|span| span.content.as_ref()).collect()
    }

    fn render(element: &Element, item: &Item) -> Vec<Span<'static>> {
        render_element(element, item, &Theme::default(), &Reports::default())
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
    fn a_failing_expression_renders_a_marker_and_is_reported_once() {
        let item = Item::new("item-1");
        let reports = Reports::default();
        let element = element("{item.a + 1}", None, None);
        for _ in 0..3 {
            let spans = render_element(&element, &item, &Theme::default(), &reports);
            assert_eq!(text_of(&spans), crate::expr::ERROR_MARKER);
        }
        let told = reports.take();
        assert_eq!(told.len(), 1, "got: {told:?}");
        assert!(told[0].starts_with("test.selector: "), "got: {told:?}");
        assert!(reports.take().is_empty());
    }
}
