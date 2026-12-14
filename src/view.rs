/// A named presentation backed by a view-local source and item store.
use std::collections::HashMap;
use std::collections::HashSet;
use std::time::SystemTime;

use anyhow::{Context, Result, bail};
use serde_json::Value;
use tokio::process::Command;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::config::{
    Config, SourceFormat, TableConfig, ViewConfig, ViewSourceConfig, ViewSourceKind,
};
use crate::discovery;
use crate::git::StatusUpdate;
use crate::item::Item;

#[derive(Debug, Clone)]
enum Source {
    Repositories,
    Command(ViewSourceConfig),
}

pub struct View {
    pub name: String,
    pub table: TableConfig,
    pub items: Vec<Item>,
    pub(crate) status_tx: Option<UnboundedSender<StatusUpdate>>,
    pub(crate) status_rx: Option<UnboundedReceiver<StatusUpdate>>,
    pub in_flight: HashSet<usize>,
    pub discovering: bool,
    pub discovery_count: usize,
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
        Self {
            name: config.name,
            table: config.table,
            items: Vec::new(),
            status_tx: None,
            status_rx: None,
            in_flight: HashSet::new(),
            discovering: false,
            discovery_count: 0,
            operations_done_at: None,
            source,
        }
    }

    pub async fn discover(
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
            Source::Command(source) => {
                let command = source
                    .command
                    .as_deref()
                    .expect("validated command source has a command");
                let output = Command::new("/bin/sh")
                    .arg("-c")
                    .arg(command)
                    .output()
                    .await
                    .with_context(|| format!("running view source command `{command}`"))?;
                if !output.status.success() {
                    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                    if stderr.is_empty() {
                        bail!("view source command exited with {}", output.status);
                    }
                    bail!(
                        "view source command exited with {}: {}",
                        output.status,
                        stderr
                    );
                }

                let stdout = String::from_utf8_lossy(&output.stdout);
                let items = parse_command_output(&stdout, source)?;
                for found in 1..=items.len() {
                    if let Some(tx) = progress {
                        let _ = tx.send(StatusUpdate::DiscoveryProgress { found });
                    }
                }
                Ok(items)
            }
        }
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
            let mut item = Item::new(id.clone());
            item.set_value("name", Value::String(id.clone()));
            let index = items.len();
            items.push(item);
            index
        });
        let item = &mut items[item_index];
        for (field, value) in object {
            match value {
                Value::Null | Value::Bool(false) => item.set_empty(field),
                value => item.set_value(field, value.clone()),
            }
        }
    }
    Ok(items)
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

    #[tokio::test]
    async fn in_process_repo_view_populates_generic_items() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("project");
        std::fs::create_dir(&repo).unwrap();

        let mut config = Config::default();
        config.dirs.includes = vec![repo.to_string_lossy().into_owned()];
        let view = View::from_config(config.active_view());

        let items = view.discover(&config, None).await.unwrap();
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
        let view = View::from_config(config.active_view());

        let items = view.discover(&config, None).await.unwrap();

        assert_eq!(items.len(), 2);
        assert_eq!(items[0].id, "alpha");
        assert_eq!(items[0].text("name"), Some("alpha"));
        assert_eq!(items[1].id, "beta");
        assert_eq!(items[1].text("name"), Some("beta"));
        assert_eq!(items[0].field("path"), None);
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
        let view = View::from_config(config.active_view());

        let error = view.discover(&config, None).await.unwrap_err();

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
        let view = View::from_config(config.active_view());

        let items = view.discover(&config, None).await.unwrap();

        assert_eq!(items.len(), 2);
        assert_eq!(items[0].id, "p1");
        assert_eq!(items[0].text("name"), Some("Portal"));
        assert_eq!(items[0].field("downloads"), Some(&FieldValue::Empty));
        assert_eq!(items[1].text("name"), Some("Other"));
        assert_eq!(
            items[1].text("downloads"),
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
command = '''printf '%s\n' '{"id":"a","name":"Alpha","downloads":12}' '{"id":"a","downloads":null}' '{"id":"b","name":"Beta"}' '''
format = "jsonl"
key_field = "id"
"#,
        )
        .unwrap();
        let view = View::from_config(config.active_view());

        let items = view.discover(&config, None).await.unwrap();

        assert_eq!(items.len(), 2);
        assert_eq!(items[0].text("name"), Some("Alpha"));
        assert_eq!(items[0].field("downloads"), Some(&FieldValue::Empty));
        assert_eq!(items[1].text("name"), Some("Beta"));
        assert_eq!(items[1].text("id"), Some("b"));
    }
}
