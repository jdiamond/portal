/// Entry point: parse args, load config, launch TUI.
use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use portal::app;
use portal::config;
use ratatui::DefaultTerminal;

#[derive(Parser)]
#[command(name = "portal", version, about = "TUI dashboard for local git repos")]
struct Args {
    /// File to write a shell script to on handoff (for shell `source` integration).
    #[arg(long)]
    handoff: Option<PathBuf>,

    /// Config file path (default: ~/.config/portal/config.toml).
    #[arg(short, long)]
    config: Option<PathBuf>,

    /// Pre-filter repos by this substring on startup.
    filter: Option<String>,
}

fn main() -> Result<()> {
    let args = Args::parse();

    let config = config::Config::load(args.config)?;
    let handoff_file = args.handoff;

    // Build tokio runtime and run the TUI.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    rt.block_on(async {
        let mut terminal = ratatui::init();
        let result = run_tui(&mut terminal, config, handoff_file, args.filter).await;
        ratatui::restore();
        result
    })
}

async fn run_tui(
    terminal: &mut DefaultTerminal,
    config: config::Config,
    handoff_file: Option<PathBuf>,
    initial_filter: Option<String>,
) -> Result<()> {
    let mut app = app::App::new(config, handoff_file, initial_filter);
    app.run(terminal).await
}
