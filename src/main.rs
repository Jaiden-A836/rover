//! Rover terminal browser.

use clap::Parser;
use rover::app::{Startup, execute};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "rover",
    version,
    about = "Lightweight terminal browser that drives a browser you already trust"
)]
struct Cli {
    /// Browser id or name to select.
    #[arg(long)]
    browser: Option<String>,
    /// Use this directory for Rover's local data.
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// Print discovered browsers and exit.
    #[arg(long)]
    list_browsers: bool,
    /// Launch the selected browser, open a test page, and exit.
    #[arg(long)]
    check_browser: bool,
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let startup = Startup {
        data_dir: cli.data_dir,
        browser: cli.browser,
        list_browsers: cli.list_browsers,
        check_browser: cli.check_browser,
    };
    match execute(startup).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("rover: {err}");
            ExitCode::FAILURE
        }
    }
}
