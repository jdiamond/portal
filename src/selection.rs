//! The selected items of one open view, as copies, in the order selected.

use std::collections::HashMap;

use indexmap::IndexMap;

use crate::item::Item;

/// The selected items, each a copy of the item as it was last listed or
/// detailed, in the order they were selected. An item stays selected until it
/// is unselected, whatever the filter, the list, or an action does.
#[derive(Default)]
pub(crate) struct Selection {
    items: IndexMap<String, Item>,
}

impl Selection {
    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub(crate) fn contains(&self, id: &str) -> bool {
        self.items.contains_key(id)
    }

    pub(crate) fn get(&self, id: &str) -> Option<&Item> {
        self.items.get(id)
    }

    /// The selected items, in the order they were selected.
    pub(crate) fn items(&self) -> impl Iterator<Item = &Item> {
        self.items.values()
    }

    /// Select an item, keeping its place if it is already selected.
    pub(crate) fn select(&mut self, item: &Item) {
        if !self.items.contains_key(&item.id) {
            self.items.insert(item.id.clone(), item.clone());
        }
    }

    /// Select an item, or unselect it, keeping its place among the others when
    /// it stays selected.
    pub(crate) fn toggle(&mut self, item: &Item) {
        if self.items.contains_key(&item.id) {
            self.remove(&item.id);
        } else {
            self.items.insert(item.id.clone(), item.clone());
        }
    }

    pub(crate) fn remove(&mut self, id: &str) -> Option<Item> {
        self.items.shift_remove(id)
    }

    pub(crate) fn clear(&mut self) {
        self.items.clear();
    }

    /// Update the copy of an item that has been listed or detailed again. Its
    /// listed fields change while fields the listing leaves out, such as
    /// previously loaded details, are kept; an explicit empty field clears it.
    /// An item not listed keeps the copy it has.
    pub(crate) fn update(&mut self, item: &Item) {
        if let Some(selected) = self.items.get_mut(&item.id) {
            selected.merge_fields_from(item.clone());
        }
    }

    /// Update every copy that is among the items, by ID, keeping fields the
    /// listing leaves out.
    pub(crate) fn update_all(&mut self, items: &[Item], indices: &HashMap<String, usize>) {
        for selected in self.items.values_mut() {
            if let Some(&index) = indices.get(&selected.id) {
                selected.merge_fields_from(items[index].clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn item(id: &str, name: &str) -> Item {
        let mut item = Item::new(id);
        item.set_value("name", Value::String(name.into()));
        item
    }

    fn names(selection: &Selection) -> Vec<&str> {
        selection.items().map(|item| item.display_name()).collect()
    }

    #[test]
    fn items_keep_the_order_they_were_selected_in() {
        let mut selection = Selection::default();
        let (a, b, c) = (item("a", "ant"), item("b", "bee"), item("c", "cat"));
        selection.select(&b);
        selection.select(&a);
        selection.select(&c);
        assert_eq!(names(&selection), ["bee", "ant", "cat"]);

        // Unselecting keeps the order of the rest, and selecting again puts it
        // at the end.
        selection.remove("b");
        assert_eq!(names(&selection), ["ant", "cat"]);
        selection.select(&b);
        assert_eq!(names(&selection), ["ant", "cat", "bee"]);
    }

    #[test]
    fn toggling_and_updating_keep_the_copy_in_step() {
        let mut selection = Selection::default();
        let a = item("a", "ant");
        selection.toggle(&a);
        assert!(selection.contains("a"));
        selection.update(&item("a", "ant updated"));
        assert_eq!(names(&selection), ["ant updated"]);

        // An item not selected is left alone.
        selection.update(&item("b", "bee"));
        assert!(!selection.contains("b"));

        selection.toggle(&a);
        assert!(selection.is_empty());
    }

    #[test]
    fn updating_all_replaces_only_the_items_listed() {
        let mut selection = Selection::default();
        selection.select(&item("a", "ant"));
        selection.select(&item("b", "bee"));
        let items = vec![item("a", "ant again"), item("c", "cat")];
        let indices = HashMap::from([("a".to_string(), 0), ("c".to_string(), 1)]);
        selection.update_all(&items, &indices);
        assert_eq!(names(&selection), ["ant again", "bee"]);
    }

    #[test]
    fn updating_keeps_fields_a_listing_leaves_out_and_clears_explicit_empties() {
        let mut selection = Selection::default();
        let mut detailed = item("a", "ant");
        detailed.set_value("branch", Value::String("main".into()));
        selection.select(&detailed);

        let mut listed = item("a", "ant again");
        selection.update(&listed);
        let selected = selection.get("a").unwrap();
        assert_eq!(selected.display_name(), "ant again");
        assert_eq!(selected.text("branch"), Some("main"));

        listed.set_empty("branch");
        selection.update(&listed);
        assert_eq!(
            selection.get("a").unwrap().field("branch"),
            Some(&crate::item::FieldValue::Empty)
        );

        let mut detailed = item("b", "bee");
        detailed.set_value("branch", Value::String("dev".into()));
        selection.select(&detailed);
        let items = vec![item("a", "ant again"), item("b", "bee again")];
        let indices = HashMap::from([("a".to_string(), 0), ("b".to_string(), 1)]);
        selection.update_all(&items, &indices);
        let selected = selection.get("b").unwrap();
        assert_eq!(selected.display_name(), "bee again");
        assert_eq!(selected.text("branch"), Some("dev"));

        let mut cleared = item("b", "bee again");
        cleared.set_empty("branch");
        selection.update_all(&[cleared], &HashMap::from([("b".to_string(), 0)]));
        assert_eq!(
            selection.get("b").unwrap().field("branch"),
            Some(&crate::item::FieldValue::Empty)
        );
    }
}
