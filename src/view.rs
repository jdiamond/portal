/// A named presentation backed by a view-local source and item store.
use std::collections::HashSet;
use std::time::SystemTime;

use anyhow::{Context, Result, bail};
use serde_json::Value;
use tokio::process::Command;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::config::{Config, TableConfig, ViewConfig, ViewSourceKind};
use crate::discovery;
use crate::git::StatusUpdate;
use crate::item::Item;

#[derive(Debug, Clone)]
enum Source {
    Repositories,
    Command(String),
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
        let source = match (config.source.kind, config.source.command) {
            (Some(ViewSourceKind::Repos), None) => Source::Repositories,
            (None, Some(command)) => Source::Command(command),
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
            Source::Command(command) => {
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
                let mut items = Vec::new();
                for line in stdout.lines().filter(|line| !line.is_empty()) {
                    let mut item = Item::new(line);
                    item.set_value("name", Value::String(line.to_string()));
                    items.push(item);
                    if let Some(tx) = progress {
                        let _ = tx.send(StatusUpdate::DiscoveryProgress { found: items.len() });
                    }
                }
                Ok(items)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
