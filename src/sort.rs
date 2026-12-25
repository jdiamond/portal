/// Orderings a view declares: by an item field, or by scores from a command. A
/// sort that sets vars has neither, so it leaves items in the order listed.
use std::cmp::Ordering;
use std::collections::HashMap;

use anyhow::{Context, Result};
use serde_json::Value;

use crate::config::{SortConfig, SortOrder};
use crate::item::{FieldValue, Item};

/// What an item is ordered by. Numbers sort before text.
#[derive(PartialEq, PartialOrd)]
pub enum SortKey<'a> {
    Number(f64),
    /// Ignoring case first, so capitals don't form a group of their own.
    Text(String, &'a str),
}

/// What an item is ordered by under a sort, if it has anything to go by.
pub fn key<'a>(
    sort: &SortConfig,
    scores: Option<&HashMap<String, f64>>,
    item: &'a Item,
) -> Option<SortKey<'a>> {
    match &sort.field {
        Some(field) => field_key(item, field),
        None => scores
            .and_then(|scores| scores.get(&item.id))
            .map(|score| SortKey::Number(*score)),
    }
}

/// Compare two items under a sort by their keys. Items with nothing to sort by
/// go last, whichever the order.
pub fn compare(sort: &SortConfig, a: &Option<SortKey>, b: &Option<SortKey>) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => {
            let order = a.partial_cmp(b).unwrap_or(Ordering::Equal);
            match sort.order.unwrap_or_default() {
                SortOrder::Asc => order,
                SortOrder::Desc => order.reverse(),
            }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn field_key<'a>(item: &'a Item, field: &str) -> Option<SortKey<'a>> {
    let FieldValue::Value(value) = item.field(field)? else {
        return None;
    };
    match value {
        Value::Number(number) => number.as_f64().map(SortKey::Number),
        Value::Bool(flag) => Some(SortKey::Number(f64::from(u8::from(*flag)))),
        Value::String(text) => Some(SortKey::Text(text.to_lowercase(), text)),
        Value::Null | Value::Array(_) | Value::Object(_) => None,
    }
}

/// Read one line of a score command's output: a number, whitespace, then an
/// item ID, the shape `zoxide query --list --score` and `du` print.
pub fn parse_score_line(
    line: &str,
    number: usize,
    scores: &mut HashMap<String, f64>,
) -> Result<()> {
    let line = line.trim_start();
    if line.is_empty() {
        return Ok(());
    }
    let (score, id) = line
        .split_once(char::is_whitespace)
        .with_context(|| format!("line {number}: expected a score and an ID"))?;
    let score = score
        .parse()
        .with_context(|| format!("line {number}: `{score}` is not a number"))?;
    scores.insert(id.trim_start().to_string(), score);
    Ok(())
}

/// Read a score command's output: a number, whitespace, then an item ID on each
/// line, the shape `zoxide query --list --score` and `du` print.
pub fn parse_scores(output: &str) -> Result<HashMap<String, f64>> {
    let mut scores = HashMap::new();
    for (number, line) in output.lines().enumerate() {
        parse_score_line(line, number + 1, &mut scores)?;
    }
    Ok(scores)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, size: Value) -> Item {
        let mut item = Item::new(id);
        item.set_value("size", size);
        item
    }

    fn ordered(sort: &SortConfig, scores: &str, items: &[Item]) -> Vec<String> {
        let scores = parse_scores(scores).unwrap();
        let mut items = items.to_vec();
        items.sort_by(|a, b| {
            let (a, b) = (key(sort, Some(&scores), a), key(sort, Some(&scores), b));
            compare(sort, &a, &b)
        });
        items.into_iter().map(|item| item.id).collect()
    }

    #[test]
    fn a_field_sorts_by_number_or_text_with_missing_values_last() {
        let items = [
            item("none", Value::Null),
            item("ten", Value::from(10)),
            item("two", Value::from(2)),
        ];
        let mut sort = SortConfig {
            label: None,
            field: Some("size".into()),
            score: None,
            vars: None,
            order: None,
        };
        assert_eq!(ordered(&sort, "", &items), ["two", "ten", "none"]);
        sort.order = Some(SortOrder::Desc);
        assert_eq!(ordered(&sort, "", &items), ["ten", "two", "none"]);

        let words = [item("b", "beta".into()), item("a", "Alpha".into())];
        sort.order = Some(SortOrder::Asc);
        assert_eq!(ordered(&sort, "", &words), ["a", "b"]);
    }

    #[test]
    fn scores_order_the_items_they_name() {
        let items = [
            item("/unscored", Value::Null),
            item("/low", Value::Null),
            item("/a dir/high", Value::Null),
        ];
        let sort = SortConfig {
            label: None,
            field: None,
            score: Some("scores".into()),
            vars: None,
            order: Some(SortOrder::Desc),
        };

        let sorted = ordered(&sort, "   4.0 /low\n 120\t/a dir/high\n\n", &items);

        assert_eq!(sorted, ["/a dir/high", "/low", "/unscored"]);
        assert!(parse_scores("/low 4").is_err());
    }
}
