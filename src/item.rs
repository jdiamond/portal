/// Generic in-memory items and their field values.
use std::collections::HashMap;

use serde_json::Value;

/// A field can be waiting on a source, known to be absent, or present.
#[derive(Debug, Clone, PartialEq)]
pub enum FieldValue {
    Loading,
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

    pub fn set_loading(&mut self, name: impl Into<String>) {
        self.set_field(name, FieldValue::Loading);
    }

    /// Treat every field still waiting on a source as absent.
    pub fn settle_loading(&mut self) {
        for value in self.fields.values_mut() {
            if *value == FieldValue::Loading {
                *value = FieldValue::Empty;
            }
        }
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
        self.text("search_name")
            .or_else(|| self.text("name"))
            .unwrap_or(&self.id)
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
            FieldValue::Value(Value::Null) | FieldValue::Loading | FieldValue::Empty => None,
        }
    }
}
