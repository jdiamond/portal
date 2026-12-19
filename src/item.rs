/// Generic in-memory items and their field values.
use std::collections::HashMap;

use serde_json::Value;

/// A field is known to be absent or present. A field nothing has reported is
/// not in the item at all, and reads the same as an absent one.
#[derive(Debug, Clone, PartialEq)]
pub enum FieldValue {
    Empty,
    Value(Value),
}

/// A selectable item, identified independently of its displayed fields.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: String,
    fields: HashMap<String, FieldValue>,
}

impl Item {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            fields: HashMap::new(),
        }
    }

    pub fn field(&self, name: &str) -> Option<&FieldValue> {
        self.fields.get(name)
    }

    pub fn set_field(&mut self, name: impl Into<String>, value: FieldValue) {
        self.fields.insert(name.into(), value);
    }

    pub fn set_value(&mut self, name: impl Into<String>, value: Value) {
        self.set_field(name, FieldValue::Value(value));
    }

    pub fn set_empty(&mut self, name: impl Into<String>) {
        self.set_field(name, FieldValue::Empty);
    }

    /// Every field the item has, in no particular order.
    pub fn fields(&self) -> impl Iterator<Item = (&str, &FieldValue)> {
        self.fields
            .iter()
            .map(|(name, value)| (name.as_str(), value))
    }

    pub fn merge_fields_from(&mut self, patch: Item) {
        debug_assert_eq!(self.id, patch.id, "item patches must have the same id");
        self.fields.extend(patch.fields);
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        match self.field(name)? {
            FieldValue::Value(Value::String(value)) => Some(value),
            _ => None,
        }
    }

    /// The unabbreviated name, used wherever an item is named outside its row.
    pub fn display_name(&self) -> &str {
        self.text("name").unwrap_or(&self.id)
    }

    pub fn boolean(&self, name: &str) -> Option<bool> {
        match self.field(name)? {
            FieldValue::Value(Value::Bool(value)) => Some(*value),
            _ => None,
        }
    }

    pub fn search_text(&self, name: &str) -> Option<String> {
        match self.field(name)? {
            FieldValue::Value(Value::String(value)) => Some(value.clone()),
            FieldValue::Value(Value::Number(value)) => Some(value.to_string()),
            FieldValue::Value(Value::Bool(value)) => Some(value.to_string()),
            FieldValue::Value(value @ (Value::Array(_) | Value::Object(_))) => {
                Some(value.to_string())
            }
            FieldValue::Value(Value::Null) | FieldValue::Empty => None,
        }
    }
}
