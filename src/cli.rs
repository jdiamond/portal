//! The command line: its arguments, and what prints and exits instead of
//! starting the TUI.

use std::io::{ErrorKind, Write};
use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;

use crate::config;
use crate::process;
use crate::view::{FilterMatcher, View};

#[derive(Parser)]
#[command(
    name = "portal",
    version,
    about = "A terminal UI for views defined by shell commands"
)]
pub struct Args {
    /// File to write a shell script to on handoff (for shell `source` integration).
    #[arg(long)]
    pub handoff: Option<PathBuf>,

    /// Config file path (default: ~/.config/portal/config.toml).
    #[arg(short, long)]
    pub config: Option<PathBuf>,

    /// Open a view: the name of a view file, or a path to one. Defaults to the
    /// config's `default_view`, or else `dirs`.
    #[arg(short, long, value_name = "VIEW")]
    pub view: Option<String>,

    /// Use a theme: one that comes with Portal, or one of yours.
    /// Defaults to the config's `theme`, or else `default`.
    #[arg(short, long, value_name = "THEME")]
    pub theme: Option<String>,

    /// Pre-filter items on startup; a single match runs the startup action
    /// directly unless it is disabled or needs confirmation.
    pub filter: Option<String>,

    /// Never run an action automatically when the startup filter matches one
    /// item; still apply the filter.
    #[arg(long)]
    pub no_startup_actions: bool,

    /// List the starting view's items, by their first search field.
    /// With a query, only fuzzy matches, best first; an empty query lists all.
    #[arg(long, value_name = "QUERY")]
    pub list: Option<String>,

    /// List the views there are to open.
    #[arg(long)]
    pub list_views: bool,

    /// Print shell init snippet (zsh) for eval.
    #[arg(long, value_name = "SHELL")]
    pub init: Option<String>,
}

/// Write to stdout, not minding a reader that stops early.
pub fn print_all(text: &str) -> Result<()> {
    match std::io::stdout().write_all(text.as_bytes()) {
        Err(error) if error.kind() != ErrorKind::BrokenPipe => Err(error.into()),
        _ => Ok(()),
    }
}

// ── --list ────────────────────────────────────────────────────────────

pub fn run_list(config: &config::Config, query: &str) -> Result<Vec<String>> {
    let mut view = View::from_config(config.active_view());
    // A list command that filters is told the query before it runs.
    view.set_filter(query);
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            process::kill_on_signals()?;
            view.load_items().await
        })?;
    let mut matcher = FilterMatcher::default();
    let mut score = matcher.scores(&view);
    let mut matches: Vec<(u16, usize)> = (0..view.items.len())
        .filter_map(|index| Some((score(index)?, index)))
        .collect();
    // Stable, so equal matches stay in the order listed.
    matches.sort_by_key(|&(score, _)| std::cmp::Reverse(score));
    Ok(matches
        .into_iter()
        .map(|(_, index)| view.filter_word(&view.items[index]))
        .collect())
}

// ── --init ───────────────────────────────────────────────────────────

pub fn run_init(shell: &str) -> Result<&'static str> {
    match shell {
        "zsh" => Ok(ZSH_INIT),
        other => anyhow::bail!("unsupported shell: {}. Supported: zsh", other),
    }
}

const ZSH_INIT: &str = include_str!("cli/init.zsh");

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::fs;

    use tempfile::TempDir;

    use super::*;
    use crate::item::Item;
    use crate::list::List;

    fn listing(command: &str) -> config::Config {
        let tmp = TempDir::new().unwrap();
        let config_path = tmp.path().join("config.toml");
        fs::write(&config_path, "default_view = \"mine.toml\"\n").unwrap();
        fs::write(
            tmp.path().join("mine.toml"),
            format!("[list]\ncommand = \"{command}\"\n"),
        )
        .unwrap();
        config::Config::load(Some(config_path)).unwrap()
    }

    #[test]
    fn list_all_items() {
        let config = listing("printf 'alpha\\\\nbeta\\\\n'");
        assert_eq!(run_list(&config, "").unwrap(), ["alpha", "beta"]);
    }

    #[test]
    fn listing_a_lazy_view_reads_all_of_it() {
        let config = listing(
            "seq 1000 | grep \\\"$q\\\"\"\nlazy = true\nfilter_var = \"q\"\n[vars]\nq = \"\" #\"",
        );
        assert_eq!(run_list(&config, "").unwrap().len(), 1000);
        assert_eq!(run_list(&config, "1000").unwrap(), ["1000"]);
    }

    #[test]
    fn list_fuzzy_filter() {
        let config = listing("printf 'ponytail\\\\nportal\\\\nalpha\\\\n'");
        let names = run_list(&config, "po").unwrap();
        assert!(names.contains(&"ponytail".to_string()));
        assert!(names.contains(&"portal".to_string()));
        assert!(!names.contains(&"alpha".to_string()));
    }

    /// `--list` stands in for the list in shell completion, so the two have to
    /// match and rank alike.
    #[test]
    fn a_query_lists_what_the_list_shows_for_it() {
        let names = ["xport", "a/port", "Port", "pórt", "port a", "p-o-r-t", "no"];
        let config = listing("printf '%s\\\\n' xport a/port Port pórt 'port a' p-o-r-t no");
        for query in ["", "port", "PORT", "pórt", "port a"] {
            let mut view = View::from_config(config.active_view());
            for name in names {
                view.list_item(Item::new(name));
            }
            let mut list = List::new(view, HashMap::new());
            list.apply_filter(query);
            let view = list.view();
            let shown: Vec<String> = list
                .filtered_indices()
                .iter()
                .map(|&index| view.filter_word(&view.items[index]))
                .collect();
            assert_eq!(run_list(&config, query).unwrap(), shown, "{query:?}");
        }
    }

    #[test]
    fn a_list_command_that_filters_is_given_the_query_and_runs_once() {
        let tmp = TempDir::new().unwrap();
        let config_path = tmp.path().join("config.toml");
        fs::write(&config_path, "default_view = \"mine.toml\"\n").unwrap();
        let log = tmp.path().join("log");
        fs::write(
            tmp.path().join("mine.toml"),
            format!(
                "[vars]\nq = \"start\"\n[list]\nfilter_var = \"q\"\n\
                 command = '''echo \"[$q]\" >> \"{}\"; printf 'alpha\\nbeta\\n''''\n",
                log.display()
            ),
        )
        .unwrap();
        let config = config::Config::load(Some(config_path)).unwrap();

        // Nothing listed is matched again, or ranked.
        assert_eq!(run_list(&config, "bet a").unwrap(), ["alpha", "beta"]);
        // An empty query lists all, whatever the var starts as.
        assert_eq!(run_list(&config, "").unwrap(), ["alpha", "beta"]);
        assert_eq!(fs::read_to_string(log).unwrap(), "[bet a]\n[]\n");
    }

    #[test]
    fn a_default_sort_with_vars_orders_what_is_listed_in_one_run() {
        let tmp = TempDir::new().unwrap();
        let config_path = tmp.path().join("config.toml");
        fs::write(&config_path, "default_view = \"mine.toml\"\n").unwrap();
        let log = tmp.path().join("log");
        fs::write(
            tmp.path().join("mine.toml"),
            format!(
                "default_sort = \"oldest\"\n[vars]\norder = \"\"\n\
                 [sorts.oldest]\nvars = {{ order = \"-r\" }}\n\
                 [list]\n\
                 command = '''echo \"[$order]\" >> \"{}\"; printf 'alpha\\nbeta\\n' | sort $order'''\n",
                log.display()
            ),
        )
        .unwrap();
        let config = config::Config::load(Some(config_path)).unwrap();

        assert_eq!(run_list(&config, "").unwrap(), ["beta", "alpha"]);
        assert_eq!(fs::read_to_string(log).unwrap(), "[-r]\n");
    }

    #[test]
    fn init_zsh_returns_snippet() {
        let snippet = run_init("zsh").unwrap();
        assert!(snippet.contains("_portal_complete"));
        assert!(snippet.contains("compdef _portal_complete p"));
    }

    #[test]
    fn init_unsupported_shell_fails() {
        let err = run_init("bash").unwrap_err().to_string();
        assert!(err.contains("unsupported shell"));
    }

    #[test]
    fn no_startup_actions_flag_parses_alongside_the_filter() {
        let args = Args::try_parse_from(["portal", "--no-startup-actions", "beta"]).unwrap();
        assert!(args.no_startup_actions);
        assert_eq!(args.filter.as_deref(), Some("beta"));
    }
}
