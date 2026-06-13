/// Entry point: parse args, load config, launch TUI.
use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use ratatui::DefaultTerminal;

mod app;
mod cache;
mod config;
mod discovery;
mod git;
mod repo;
mod ui;

#[derive(Parser)]
#[command(name = "workspace-browser", version, about = "TUI dashboard for local git repos")]
struct Args {
    /// File to write the selected repo path to on "enter" (for shell cd integration).
    #[arg(short, long)]
    outfile: Option<PathBuf>,

    /// Config file path (default: ~/.config/workspace-browser/config.toml).
    #[arg(short, long)]
    config: Option<PathBuf>,
}

fn main() -> Result<()> {
    let args = Args::parse();

    let config = config::Config::load()?;
    let outfile = args.outfile;

    // Build tokio runtime and run the TUI.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    rt.block_on(async {
        let mut terminal = ratatui::init();
        let result = run_tui(&mut terminal, config, outfile).await;
        ratatui::restore();
        result
    })
}

async fn run_tui(
    terminal: &mut DefaultTerminal,
    config: config::Config,
    outfile: Option<PathBuf>,
) -> Result<()> {
    let mut app = app::App::new(config, outfile);
    app.run(terminal).await
}
