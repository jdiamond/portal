/// A rendered collection of items backed by the current in-process source.
use anyhow::Result;
use tokio::sync::mpsc::UnboundedSender;

use crate::config::{Config, TableConfig};
use crate::discovery;
use crate::git::StatusUpdate;
use crate::item::Item;

#[derive(Debug, Clone, Copy)]
enum InProcessSource {
    Repositories,
}

pub struct View {
    pub name: String,
    pub table: TableConfig,
    pub items: Vec<Item>,
    source: InProcessSource,
}

impl View {
    pub fn repositories(table: TableConfig) -> Self {
        Self {
            name: "repos".into(),
            table,
            items: Vec::new(),
            source: InProcessSource::Repositories,
        }
    }

    pub fn discover(
        &self,
        config: &Config,
        progress: Option<&UnboundedSender<StatusUpdate>>,
    ) -> Result<Vec<Item>> {
        match self.source {
            InProcessSource::Repositories => {
                let prefixes = discovery::base_prefixes(&config.dirs);
                Ok(discovery::discover(config, progress)?
                    .into_iter()
                    .map(|repo| repo.into_item(config.dirs.strip_prefix, &prefixes))
                    .collect())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_process_repo_view_populates_generic_items() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("project");
        std::fs::create_dir(&repo).unwrap();

        let mut config = Config::default();
        config.dirs.includes = vec![repo.to_string_lossy().into_owned()];
        let view = View::repositories(config.table.clone());

        let items = view.discover(&config, None).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].text("name"), Some("project"));
        assert_eq!(items[0].text("path"), Some(repo.to_string_lossy().as_ref()));
        assert_eq!(items[0].boolean("is_git"), Some(false));
    }
}
