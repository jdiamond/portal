/// Entry point: parse args, load config, launch TUI.
use std::io::{ErrorKind, Write};
use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use nucleo_matcher::Matcher as FuzzyMatcher;
use nucleo_matcher::pattern::{Atom, AtomKind, CaseMatching, Normalization};
use portal::app;
use portal::config;
use portal::item::Item;
use portal::process;
use portal::view::View;

#[derive(Parser)]
#[command(
    name = "portal",
    version,
    about = "A terminal UI for views defined by shell commands"
)]
struct Args {
    /// File to write a shell script to on handoff (for shell `source` integration).
    #[arg(long)]
    handoff: Option<PathBuf>,

    /// Config file path (default: ~/.config/portal/config.toml).
    #[arg(short, long)]
    config: Option<PathBuf>,

    /// Open a view: the name of a view file, or a path to one. Defaults to the
    /// config's `default_view`, or else `dirs`.
    #[arg(short, long, value_name = "VIEW")]
    view: Option<String>,

    /// Use a theme: one that comes with Portal, or one of yours.
    /// Defaults to the config's `theme`, or else `default`.
    #[arg(short, long, value_name = "THEME")]
    theme: Option<String>,

    /// Pre-filter items on startup; a single match runs the startup action
    /// directly unless it is disabled or needs confirmation.
    filter: Option<String>,

    /// Never run an action automatically when the startup filter matches one
    /// item; still apply the filter.
    #[arg(long)]
    no_startup_actions: bool,

    /// List the starting view's items, by their first search field.
    /// With a query, only fuzzy matches, best first; an empty query lists all.
    #[arg(long, value_name = "QUERY")]
    list: Option<String>,

    /// List the views there are to open.
    #[arg(long)]
    list_views: bool,

    /// Print shell init snippet (zsh) for eval.
    #[arg(long, value_name = "SHELL")]
    init: Option<String>,
}

fn main() -> Result<()> {
    let args = Args::parse();

    if let Some(query) = &args.list {
        let config = config::Config::load_view(args.config, args.view.as_deref())?;
        let matches = run_list(&config, query)?;
        let lines: String = matches.iter().map(|name| format!("{name}\n")).collect();
        return print_all(&lines);
    }

    if args.list_views {
        let config = config::Config::load_view(args.config, args.view.as_deref())?;
        let lines: String = config
            .available()?
            .iter()
            .map(|name| format!("{name}\n"))
            .collect();
        return print_all(&lines);
    }

    if let Some(shell) = &args.init {
        println!("{}", run_init(shell)?);
        return Ok(());
    }

    let mut config = config::Config::load_view(args.config, args.view.as_deref())?;
    if let Some(theme) = &args.theme {
        config.use_theme(theme)?;
    }
    let handoff_file = args.handoff;
    let no_startup_actions = args.no_startup_actions;

    // Build tokio runtime and run the TUI.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    rt.block_on(async {
        process::kill_on_signals()?;
        let mut app = app::App::new(config, handoff_file, args.filter);
        if no_startup_actions {
            app = app.without_startup_actions();
        }
        app.run().await
    })
}

/// Write to stdout, not minding a reader that stops early.
fn print_all(text: &str) -> Result<()> {
    match std::io::stdout().write_all(text.as_bytes()) {
        Err(error) if error.kind() != ErrorKind::BrokenPipe => Err(error.into()),
        _ => Ok(()),
    }
}

// ── --list ────────────────────────────────────────────────────────────

fn run_list(config: &config::Config, query: &str) -> Result<Vec<String>> {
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
    if view.filter_var().is_some() || query.is_empty() {
        return Ok(view
            .items
            .iter()
            .map(|item| view.filter_word(item))
            .collect());
    }
    let atom = Atom::new(
        query,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
        false,
    );
    let mut matcher = FuzzyMatcher::new(nucleo_matcher::Config::DEFAULT.match_paths());
    let mut buffer = Vec::new();
    let mut matches: Vec<(u16, &Item)> = view
        .items
        .iter()
        .filter_map(|item| {
            let score = view.match_score(item, &atom, &mut matcher, &mut buffer)?;
            Some((score, item))
        })
        .collect();
    // Stable, so equal matches stay in the order listed.
    matches.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    Ok(matches
        .into_iter()
        .map(|(_, item)| view.filter_word(item))
        .collect())
}

// ── --init ───────────────────────────────────────────────────────────

fn run_init(shell: &str) -> Result<&'static str> {
    match shell {
        "zsh" => Ok(ZSH_INIT),
        other => anyhow::bail!("unsupported shell: {}. Supported: zsh", other),
    }
}

const ZSH_INIT: &str = r##"
# Portal shell integration — generated by `portal --init zsh`

p() {
    local handoff_file="$(mktemp)"
    portal --handoff "$handoff_file" "$@"
    if [ -s "$handoff_file" ]; then
        source "$handoff_file"
    fi
    rm -f "$handoff_file"
}

_portal_complete() {
    # Pass on the options that change which config and view are listed.
    local -a opts
    local i value
    for (( i = 2; i < CURRENT - 1; i++ )); do
        case $words[i] in
            -c|--config|-v|--view)
                value=${(Q)words[i+1]}
                opts+=($words[i] ${value/#\~/$HOME})
                (( i++ ))
                ;;
        esac
    done

    case $words[CURRENT-1] in
        -v|--view)
            # A view's name, unless what's typed looks like a path to one.
            if [[ $PREFIX != (*/*|\~*|.*) ]]; then
                local -a views
                views=(${(f)"$(portal $opts --list-views 2>/dev/null)"})
                compadd -a views && return
            fi
            _files -g '*.toml'
            return
            ;;
        -c|--config)
            _files -g '*.toml'
            return
            ;;
    esac

    local -a items
    items=(${(f)"$(portal $opts --list="$PREFIX" 2>/dev/null)"})
    compstate[insert]='menu'
    compadd -U -V portal -a items
}

compdef _portal_complete portal
compdef _portal_complete p
"##;

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;

    fn listing(command: &str) -> config::Config {
        let tmp = TempDir::new().unwrap();
        let config_path = tmp.path().join("config.toml");
        fs::write(&config_path, "default_view = \"mine.toml\"\n").unwrap();
        fs::write(
            tmp.path().join("mine.toml"),
            format!("[views.mine.list]\ncommand = \"{command}\"\n"),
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
            "seq 1000 | grep \\\"$q\\\"\"\nlazy = true\nfilter_var = \"q\"\n[views.mine.vars]\nq = \"\" #\"",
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

    #[test]
    fn a_list_command_that_filters_is_given_the_query_and_runs_once() {
        let tmp = TempDir::new().unwrap();
        let config_path = tmp.path().join("config.toml");
        fs::write(&config_path, "default_view = \"mine.toml\"\n").unwrap();
        let log = tmp.path().join("log");
        fs::write(
            tmp.path().join("mine.toml"),
            format!(
                "[views.mine.vars]\nq = \"start\"\n[views.mine.list]\nfilter_var = \"q\"\n\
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
                "[views.mine]\ndefault_sort = \"oldest\"\n[views.mine.vars]\norder = \"\"\n\
                 [views.mine.sorts.oldest]\nvars = {{ order = \"-r\" }}\n\
                 [views.mine.list]\n\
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
