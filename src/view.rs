/// A named presentation backed by a view-local source and item store.
use std::collections::HashMap;
use std::process::Stdio;
use std::time::SystemTime;

use anyhow::{Context, Result, bail};
use indexmap::IndexMap;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::config::{SortConfig, SourceFormat, TableConfig, ViewConfig, ViewSourceConfig};
use crate::item::Item;
use crate::keymap::{CommandConfig, KeyBindingConfig};
use crate::sort;

/// Something a view's background work reports.
#[derive(Debug, Clone)]
pub enum StatusUpdate {
    /// An item (or field patch) from the source or a details command.
    SourceItem { item: Item },
    /// The source exited; an error is present on failure.
    SourceFinished { error: Option<String> },
    /// A details or action command started on an item.
    OperationStarted { index: usize },
    /// A details or action command finished on an item.
    OperationFinished { index: usize },
    /// A details or action command failed on an item.
    OperationError { index: usize, message: String },
    /// An action changed an item, so its details are out of date.
    ItemStale { index: usize },
    /// A sort's score command finished.
    Scores {
        sort: usize,
        result: Result<HashMap<String, f64>, String>,
    },
}

pub struct View {
    pub name: String,
    pub table: TableConfig,
    pub search_fields: Vec<String>,
    /// Environment variables for the view's commands.
    pub env: Vec<(String, String)>,
    pub actions: IndexMap<String, CommandConfig>,
    pub default_action: Option<String>,
    /// Orderings by name, and which one is in effect.
    pub sorts: Vec<(String, SortConfig)>,
    pub(crate) active_sort: Option<usize>,
    /// What each sort's command last reported, by item ID.
    pub(crate) scores: HashMap<usize, HashMap<String, f64>>,
    /// Keys that apply only while this view is on screen.
    pub keybindings: HashMap<String, KeyBindingConfig>,
    /// Per-item command template that fills in fields the source didn't list.
    pub details: Option<String>,
    /// Details still need to run for the current source results.
    pub(crate) details_pending: bool,
    pub items: Vec<Item>,
    item_indices: HashMap<String, usize>,
    pub(crate) status_tx: Option<UnboundedSender<StatusUpdate>>,
    pub(crate) status_rx: Option<UnboundedReceiver<StatusUpdate>>,
    /// Running operations per item index.
    pub in_flight: HashMap<usize, usize>,
    pub loading: bool,
    pub loaded_count: usize,
    pub source_complete: bool,
    pub(crate) operations_done_at: Option<SystemTime>,
    source: ViewSourceConfig,
}

async fn run_scores(command: &str, env: Vec<(String, String)>) -> Result<HashMap<String, f64>> {
    let output = Command::new("/bin/sh")
        .arg("-c")
        .arg(command)
        .envs(env)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        bail!("command exited with {}: {stderr}", output.status);
    }
    sort::parse_scores(&String::from_utf8_lossy(&output.stdout))
}

impl View {
    pub fn from_config(config: ViewConfig) -> Self {
        let env = config.env().expect("vars are validated when loaded");
        let search_fields = if config.search_fields.is_empty() {
            vec!["name".into()]
        } else {
            config.search_fields
        };
        let active_sort = match &config.default_sort {
            Some(name) => config.sorts.get_index_of(name),
            None => (!config.sorts.is_empty()).then_some(0),
        };
        Self {
            active_sort,
            sorts: config.sorts.into_iter().collect(),
            scores: HashMap::new(),
            env,
            name: config.name,
            table: config.table,
            search_fields,
            actions: config.actions,
            default_action: config.default_action,
            keybindings: config.keybindings,
            details: config.details.map(|details| details.command),
            details_pending: false,
            items: Vec::new(),
            item_indices: HashMap::new(),
            status_tx: None,
            status_rx: None,
            in_flight: HashMap::new(),
            loading: false,
            loaded_count: 0,
            source_complete: false,
            operations_done_at: None,
            source: config.source,
        }
    }

    /// The name of the sort in effect.
    pub fn sort_name(&self) -> Option<&str> {
        let (name, _) = self.sorts.get(self.active_sort?)?;
        Some(name)
    }

    /// Order two items under the sort in effect, if there is one.
    pub(crate) fn compare(&self, a: usize, b: usize) -> std::cmp::Ordering {
        match self.active_sort {
            Some(active) => sort::compare(
                &self.sorts[active].1,
                self.scores.get(&active),
                &self.items[a],
                &self.items[b],
            ),
            None => std::cmp::Ordering::Equal,
        }
    }

    /// Run every sort's score command, so that changing sorts is immediate.
    pub fn start_scores(&self, tx: &UnboundedSender<StatusUpdate>) {
        for (index, (_, config)) in self.sorts.iter().enumerate() {
            let Some(command) = config.command.clone() else {
                continue;
            };
            let env = self.env.clone();
            let tx = tx.clone();
            tokio::spawn(async move {
                let result = tokio::select! {
                    _ = tx.closed() => return,
                    result = run_scores(&command, env) => result,
                };
                let result = result.map_err(|error| format!("{error:#}"));
                let _ = tx.send(StatusUpdate::Scores {
                    sort: index,
                    result,
                });
            });
        }
    }

    pub fn start_source(&self, tx: UnboundedSender<StatusUpdate>) -> Result<()> {
        let command = self.source.command.as_str();
        let mut child = Command::new("/bin/sh")
            .arg("-c")
            .arg(command)
            .envs(self.env.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("starting the view source command")?;
        let stdout = child.stdout.take().expect("piped source stdout");
        let stderr = child.stderr.take().expect("piped source stderr");
        let source = self.source.clone();

        tokio::spawn(async move {
            let stderr_reader = tokio::spawn(async move {
                let mut stderr = stderr;
                let mut bytes = Vec::new();
                stderr.read_to_end(&mut bytes).await.map(|_| bytes)
            });
            let mut reader = BufReader::new(stdout).lines();
            let mut line_number = 0;
            let mut source_error = None;
            let mut receiver_closed = false;
            loop {
                tokio::select! {
                    _ = tx.closed() => {
                        receiver_closed = true;
                        let _ = child.kill().await;
                        break;
                    }
                    line = reader.next_line() => {
                        match line {
                            Ok(Some(line)) => {
                                line_number += 1;
                                match parse_command_output(&line, &source)
                                    .with_context(|| format!("parsing source line {line_number}"))
                                {
                                    Ok(items) => {
                                        for item in items {
                                            if tx.send(StatusUpdate::SourceItem { item }).is_err() {
                                                source_error = Some("view stopped receiving source items".into());
                                                let _ = child.kill().await;
                                                break;
                                            }
                                        }
                                        if source_error.is_some() {
                                            break;
                                        }
                                    }
                                    Err(error) => {
                                        source_error = Some(error.to_string());
                                        let _ = child.kill().await;
                                        break;
                                    }
                                }
                            }
                            Ok(None) => break,
                            Err(error) => {
                                source_error = Some(format!("reading source output: {error}"));
                                let _ = child.kill().await;
                                break;
                            }
                        }
                    }
                }
            }

            let status = child.wait().await;
            let stderr = stderr_reader
                .await
                .ok()
                .and_then(Result::ok)
                .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_string())
                .unwrap_or_default();
            let error = source_error.or_else(|| match status {
                Ok(status) if !status.success() => Some(if stderr.is_empty() {
                    format!("source command exited with {status}")
                } else {
                    format!("source command exited with {status}: {stderr}")
                }),
                Err(error) => Some(format!("waiting for source command: {error}")),
                _ => None,
            });
            if !receiver_closed {
                let _ = tx.send(StatusUpdate::SourceFinished { error });
            }
        });
        Ok(())
    }

    /// Run the source to completion, for callers that need the whole list.
    pub async fn load_items(&mut self) -> Result<()> {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        self.start_source(tx)?;
        while let Some(update) = rx.recv().await {
            match update {
                StatusUpdate::SourceItem { item } => {
                    self.upsert_item(item);
                }
                StatusUpdate::SourceFinished { error: None } => return Ok(()),
                StatusUpdate::SourceFinished { error: Some(error) } => bail!(error),
                _ => {}
            }
        }
        bail!("source stopped before finishing")
    }

    /// Merge a source update into its item, returning whether this introduced
    /// a new item.
    pub fn upsert_item(&mut self, mut patch: Item) -> bool {
        if let Some(&index) = self.item_indices.get(&patch.id) {
            self.items[index].merge_fields_from(patch);
            return false;
        }
        if patch.field("name").is_none() {
            patch.set_value("name", Value::String(patch.id.clone()));
        }
        let index = self.items.len();
        self.item_indices.insert(patch.id.clone(), index);
        self.items.push(patch);
        true
    }

    pub fn clear_items(&mut self) {
        self.items.clear();
        self.item_indices.clear();
        self.loaded_count = 0;
    }
}

fn parse_command_output(output: &str, source: &ViewSourceConfig) -> Result<Vec<Item>> {
    match source.format {
        SourceFormat::Lines => parse_lines(output),
        SourceFormat::Tsv => parse_tsv(output, source),
        SourceFormat::Jsonl => parse_jsonl(output, source),
    }
}

fn parse_lines(output: &str) -> Result<Vec<Item>> {
    let mut items = Vec::new();
    let mut indices = HashMap::new();
    for line in output.lines().filter(|line| !line.is_empty()) {
        if indices.contains_key(line) {
            continue;
        }
        let mut item = Item::new(line);
        item.set_value("name", Value::String(line.to_string()));
        indices.insert(line.to_string(), items.len());
        items.push(item);
    }
    Ok(items)
}

fn parse_tsv(output: &str, source: &ViewSourceConfig) -> Result<Vec<Item>> {
    let key_field = source
        .key_field
        .as_deref()
        .expect("validated TSV source has a key field");
    let key_index = source
        .fields
        .iter()
        .position(|field| field == key_field)
        .expect("validated TSV key field is declared");
    let mut items = Vec::new();
    let mut indices = HashMap::new();

    for (line_index, line) in output.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        let columns: Vec<&str> = line.split(source.delimiter.as_str()).collect();
        if columns.len() > source.fields.len() {
            bail!(
                "TSV source line {} has {} values but only {} fields are declared",
                line_index + 1,
                columns.len(),
                source.fields.len()
            );
        }
        let id = columns
            .get(key_index)
            .copied()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| anyhow::anyhow!("TSV source line {} has no item key", line_index + 1))?;
        let item_index = *indices.entry(id.to_string()).or_insert_with(|| {
            let mut item = Item::new(id);
            item.set_value("name", Value::String(id.to_string()));
            let index = items.len();
            items.push(item);
            index
        });
        let item = &mut items[item_index];
        for (index, field) in source.fields.iter().enumerate() {
            match columns
                .get(index)
                .copied()
                .filter(|value| !value.is_empty())
            {
                Some(value) => item.set_value(field, Value::String(value.to_string())),
                None => item.set_empty(field),
            }
        }
    }
    Ok(items)
}

fn parse_jsonl(output: &str, source: &ViewSourceConfig) -> Result<Vec<Item>> {
    let key_field = source
        .key_field
        .as_deref()
        .expect("validated JSONL source has a key field");
    let mut items = Vec::new();
    let mut indices = HashMap::new();

    for (line_index, line) in output.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(line)
            .with_context(|| format!("parsing JSONL source line {}", line_index + 1))?;
        let object = value.as_object().ok_or_else(|| {
            anyhow::anyhow!("JSONL source line {} is not an object", line_index + 1)
        })?;
        let id = object
            .get(key_field)
            .and_then(json_identity)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "JSONL source line {} has no usable `{key_field}`",
                    line_index + 1
                )
            })?;
        let item_index = *indices.entry(id.clone()).or_insert_with(|| {
            let item = Item::new(id.clone());
            let index = items.len();
            items.push(item);
            index
        });
        let item = &mut items[item_index];
        for (field, value) in object {
            match value {
                Value::Null => item.set_empty(field),
                value => item.set_value(field, value.clone()),
            }
        }
    }
    Ok(items)
}

/// Parse a details command's output into a field patch for the item `id`.
pub(crate) fn parse_details(id: &str, output: &str) -> Result<Option<Item>> {
    let output = output.trim();
    if output.is_empty() {
        return Ok(None);
    }
    let object: serde_json::Map<String, Value> =
        serde_json::from_str(output).context("details output must be one JSON object")?;
    let mut item = Item::new(id);
    for (field, value) in object {
        match value {
            Value::Null => item.set_empty(field),
            value => item.set_value(field, value),
        }
    }
    Ok(Some(item))
}

fn json_identity(value: &Value) -> Option<String> {
    match value {
        Value::String(value) if !value.is_empty() => Some(value.clone()),
        Value::Number(value) => Some(value.to_string()),
        Value::Bool(value) => Some(value.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::item::FieldValue;

    #[tokio::test]
    async fn command_view_turns_output_lines_into_items() {
        let config = Config::from_str(
            r#"
[views.plain]
[views.plain.source]
command = "printf 'alpha\\nbeta\\n'"
[views.plain.table]
show_header = false
"#,
        )
        .unwrap();
        let mut view = View::from_config(config.active_view());

        view.load_items().await.unwrap();

        assert_eq!(view.items.len(), 2);
        assert_eq!(view.items[0].id, "alpha");
        assert_eq!(view.items[0].text("name"), Some("alpha"));
        assert_eq!(view.items[1].id, "beta");
        assert_eq!(view.items[1].text("name"), Some("beta"));
        assert_eq!(view.items[0].field("path"), None);
    }

    #[tokio::test]
    async fn command_view_reports_nonzero_exit_and_stderr() {
        let config = Config::from_str(
            r#"
[views.broken]
[views.broken.source]
command = "echo source-failed >&2; exit 1"
"#,
        )
        .unwrap();
        let mut view = View::from_config(config.active_view());

        let error = view.load_items().await.unwrap_err();

        assert!(error.to_string().contains("source-failed"));
    }

    #[tokio::test]
    async fn tsv_view_uses_source_fields_and_upserts_complete_rows() {
        let config = Config::from_str(
            r#"
[views.packages]
[views.packages.source]
command = "printf 'p1\\tPortal\\t7\\np1\\tPortal\\t\\np2\\tOther\\t3\\n'"
format = "tsv"
fields = ["id", "name", "downloads"]
key_field = "id"
"#,
        )
        .unwrap();
        let mut view = View::from_config(config.active_view());

        view.load_items().await.unwrap();

        assert_eq!(view.items.len(), 2);
        assert_eq!(view.items[0].id, "p1");
        assert_eq!(view.items[0].text("name"), Some("Portal"));
        assert_eq!(view.items[0].field("downloads"), Some(&FieldValue::Empty));
        assert_eq!(view.items[1].text("name"), Some("Other"));
        assert_eq!(
            view.items[1].text("downloads"),
            Some("3"),
            "TSV values remain strings"
        );
    }

    #[tokio::test]
    async fn jsonl_view_merges_patches_by_key_and_clears_null_fields() {
        let config = Config::from_str(
            r#"
[views.packages]
[views.packages.source]
command = '''printf '%s\n' '{"id":"a","name":"Alpha","downloads":12,"ready":false}' '{"id":"a","downloads":null}' '{"id":"b","name":"Beta"}' '{"id":"c","downloads":4}' '''
format = "jsonl"
key_field = "id"
"#,
        )
        .unwrap();
        let mut view = View::from_config(config.active_view());

        view.load_items().await.unwrap();

        assert_eq!(view.items.len(), 3);
        assert_eq!(view.items[0].text("name"), Some("Alpha"));
        assert_eq!(view.items[0].field("downloads"), Some(&FieldValue::Empty));
        assert_eq!(
            view.items[0].field("ready"),
            Some(&FieldValue::Value(Value::Bool(false)))
        );
        assert_eq!(view.items[0].search_text("ready").as_deref(), Some("false"));
        assert_eq!(view.items[1].text("name"), Some("Beta"));
        assert_eq!(view.items[1].text("id"), Some("b"));
        assert_eq!(view.items[2].text("name"), Some("c"));
    }
}
