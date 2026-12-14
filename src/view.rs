/// A named presentation backed by a view-local source and item store.
use std::collections::HashMap;
use std::process::Stdio;
use std::time::SystemTime;

use anyhow::{Context, Result, bail};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::config::{
    Config, SourceFormat, TableConfig, ViewConfig, ViewSourceConfig, ViewSourceKind,
};
use crate::discovery;
use crate::git::StatusUpdate;
use crate::item::Item;
use crate::keymap::CommandConfig;

#[derive(Debug, Clone)]
enum Source {
    Repositories,
    Command(ViewSourceConfig),
}

pub struct View {
    pub name: String,
    pub table: TableConfig,
    pub search_fields: Vec<String>,
    pub actions: HashMap<String, CommandConfig>,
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
    pub discovering: bool,
    pub discovery_count: usize,
    pub source_complete: bool,
    pub(crate) operations_done_at: Option<SystemTime>,
    source: Source,
}

impl View {
    pub fn from_config(config: ViewConfig) -> Self {
        let source_config = config.source;
        let source = match (source_config.kind, source_config.command.is_some()) {
            (Some(ViewSourceKind::Repos), false) => Source::Repositories,
            (None, true) => Source::Command(source_config),
            _ => unreachable!("view source config is validated before runtime"),
        };
        let search_fields = if config.search_fields.is_empty() {
            match &source {
                Source::Repositories => vec!["search_name".into()],
                Source::Command(_) => vec!["name".into()],
            }
        } else {
            config.search_fields
        };
        Self {
            name: config.name,
            table: config.table,
            search_fields,
            actions: config.actions,
            details: config.details.map(|details| details.command),
            details_pending: false,
            items: Vec::new(),
            item_indices: HashMap::new(),
            status_tx: None,
            status_rx: None,
            in_flight: HashMap::new(),
            discovering: false,
            discovery_count: 0,
            source_complete: false,
            operations_done_at: None,
            source,
        }
    }

    pub fn is_repository_source(&self) -> bool {
        matches!(self.source, Source::Repositories)
    }

    pub fn is_command_source(&self) -> bool {
        matches!(self.source, Source::Command(_))
    }

    pub fn discover_repositories(
        &self,
        config: &Config,
        progress: Option<&UnboundedSender<StatusUpdate>>,
    ) -> Result<Vec<Item>> {
        match &self.source {
            Source::Repositories => {
                let prefixes = discovery::base_prefixes(&config.dirs);
                Ok(discovery::discover(config, progress)?
                    .into_iter()
                    .map(|repo| repo.into_item(config.dirs.strip_prefix, &prefixes))
                    .collect())
            }
            Source::Command(_) => bail!("command sources do not use in-process discovery"),
        }
    }

    pub fn start_command_source(&self, tx: UnboundedSender<StatusUpdate>) -> Result<()> {
        let Source::Command(source) = &self.source else {
            bail!("view `{}` does not use a command source", self.name);
        };
        let command = source
            .command
            .as_deref()
            .expect("validated command source has a command");
        let mut child = Command::new("/bin/sh")
            .arg("-c")
            .arg(command)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("starting view source command `{command}`"))?;
        let stdout = child.stdout.take().expect("piped source stdout");
        let stderr = child.stderr.take().expect("piped source stderr");
        let source = source.clone();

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

    pub fn replace_items(&mut self, items: Vec<Item>) {
        self.item_indices.clear();
        self.item_indices.reserve(items.len());
        for (index, item) in items.iter().enumerate() {
            self.item_indices.insert(item.id.clone(), index);
        }
        self.items = items;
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
        self.discovery_count = 0;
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
    use crate::item::FieldValue;

    async fn run_command_view(view: &mut View) -> Result<()> {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        view.start_command_source(tx)?;
        while let Some(update) = rx.recv().await {
            match update {
                StatusUpdate::SourceItem { item } => {
                    view.upsert_item(item);
                }
                StatusUpdate::SourceFinished { error } => {
                    return match error {
                        Some(error) => Err(anyhow::anyhow!(error)),
                        None => Ok(()),
                    };
                }
                _ => {}
            }
        }
        anyhow::bail!("source event channel closed before completion")
    }

    #[tokio::test]
    async fn in_process_repo_view_populates_generic_items() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("project");
        std::fs::create_dir(&repo).unwrap();

        let mut config = Config::default();
        config.dirs.includes = vec![repo.to_string_lossy().into_owned()];
        let view = View::from_config(config.active_view());

        let items = view.discover_repositories(&config, None).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].text("name"), Some("project"));
        assert_eq!(items[0].text("path"), Some(repo.to_string_lossy().as_ref()));
        assert_eq!(items[0].boolean("is_git"), Some(false));
    }

    #[tokio::test]
    async fn command_view_turns_output_lines_into_items() {
        let config = Config::from_str(
            r#"
[[views]]
name = "plain"
[views.source]
command = "printf 'alpha\\nbeta\\n'"
[views.table]
show_header = false
"#,
        )
        .unwrap();
        let mut view = View::from_config(config.active_view());

        run_command_view(&mut view).await.unwrap();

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
[[views]]
name = "broken"
[views.source]
command = "echo source-failed >&2; exit 1"
"#,
        )
        .unwrap();
        let mut view = View::from_config(config.active_view());

        let error = run_command_view(&mut view).await.unwrap_err();

        assert!(error.to_string().contains("source-failed"));
    }

    #[tokio::test]
    async fn tsv_view_uses_source_fields_and_upserts_complete_rows() {
        let config = Config::from_str(
            r#"
[[views]]
name = "packages"
[views.source]
command = "printf 'p1\\tPortal\\t7\\np1\\tPortal\\t\\np2\\tOther\\t3\\n'"
format = "tsv"
fields = ["id", "name", "downloads"]
key_field = "id"
"#,
        )
        .unwrap();
        let mut view = View::from_config(config.active_view());

        run_command_view(&mut view).await.unwrap();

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
[[views]]
name = "packages"
[views.source]
command = '''printf '%s\n' '{"id":"a","name":"Alpha","downloads":12,"ready":false}' '{"id":"a","downloads":null}' '{"id":"b","name":"Beta"}' '{"id":"c","downloads":4}' '''
format = "jsonl"
key_field = "id"
"#,
        )
        .unwrap();
        let mut view = View::from_config(config.active_view());

        run_command_view(&mut view).await.unwrap();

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
