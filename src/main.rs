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

    /// Pre-filter items on startup; a single match runs Enter directly.
    filter: Option<String>,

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

    /// List the views that come with Portal, with what each one lists.
    #[arg(long)]
    list_examples: bool,

    /// Print the file of a view that comes with Portal.
    #[arg(long, value_name = "NAME")]
    print_example: Option<String>,
}

fn main() -> Result<()> {
    let args = Args::parse();

    // Early-exit paths — no TUI needed. These two don't read the config, so a
    // broken one doesn't get in their way.
    if args.list_examples {
        let lines: String = config::examples()
            .map(|(name, description)| format!("{name}\t{description}\n"))
            .collect();
        return print_all(&lines);
    }
    if let Some(name) = &args.print_example {
        return print_all(config::builtin_view(name)?);
    }
    if let Some(filter) = &args.list {
        let filter = if filter.is_empty() {
            None
        } else {
            Some(filter.as_str())
        };
        let config = config::Config::load_view(args.config, args.view.as_deref())?;
        let matches = run_list(&config, filter)?;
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

    // Build tokio runtime and run the TUI.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    rt.block_on(async {
        process::kill_on_signals()?;
        let mut app = app::App::new(config, handoff_file, args.filter);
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

fn run_list(config: &config::Config, filter: Option<&str>) -> Result<Vec<String>> {
    let mut view = View::from_config(config.active_view());
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            process::kill_on_signals()?;
            view.load_items().await
        })?;
    let Some(pattern) = filter else {
        return Ok(view
            .items
            .iter()
            .map(|item| view.filter_word(item))
            .collect());
    };
    let atom = Atom::new(
        pattern,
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
    // Stable, so equal matches stay in source order.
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

    fn listing(source: &str) -> config::Config {
        let tmp = TempDir::new().unwrap();
        let config_path = tmp.path().join("config.toml");
        fs::write(&config_path, "default_view = \"mine.toml\"\n").unwrap();
        fs::write(
            tmp.path().join("mine.toml"),
            format!("[views.mine.source]\ncommand = \"{source}\"\n"),
        )
        .unwrap();
        config::Config::load(Some(config_path)).unwrap()
    }

    #[test]
    fn list_all_items() {
        let config = listing("printf 'alpha\\\\nbeta\\\\n'");
        assert_eq!(run_list(&config, None).unwrap(), ["alpha", "beta"]);
    }

    #[test]
    fn list_fuzzy_filter() {
        let config = listing("printf 'ponytail\\\\nportal\\\\nalpha\\\\n'");
        let names = run_list(&config, Some("po")).unwrap();
        assert!(names.contains(&"ponytail".to_string()));
        assert!(names.contains(&"portal".to_string()));
        assert!(!names.contains(&"alpha".to_string()));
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
}
