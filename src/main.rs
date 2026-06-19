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
        let result = run_tui(&mut terminal, config, handoff_file).await;
        ratatui::restore();
        result
    })
}

async fn run_tui(
    terminal: &mut DefaultTerminal,
    config: config::Config,
    handoff_file: Option<PathBuf>,
) -> Result<()> {
    let mut app = app::App::new(config, handoff_file);
    app.run(terminal).await
}
