//! Entry point: parse args, load config, launch TUI.

use anyhow::Result;
use clap::Parser;
use portal::app;
use portal::cli::{Args, print_all, run_init, run_list};
use portal::config;
use portal::panics;
use portal::process;

fn main() -> Result<()> {
    let args = Args::parse();
    // So that a panic Portal catches prints nothing.
    panics::on_panic(|| {});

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
