//! Rover terminal browser.

use clap::Parser;
use rover::app::{Startup, execute};
use rover::error::RoverError;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "rover",
    version,
    about = "Terminal browser rendered entirely in the terminal"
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
    /// Draw a test card with the terminal graphics Rover detects, then exit.
    #[arg(long)]
    check_graphics: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if cli.check_graphics {
        return match rover::ui::graphics::check_card() {
            Ok(label) => {
                println!("graphics: {label}");
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("rover: {err}");
                ExitCode::FAILURE
            }
        };
    }
    let startup = Startup {
        data_dir: cli.data_dir.clone(),
        browser: cli.browser,
        list_browsers: cli.list_browsers,
        check_browser: cli.check_browser,
    };
    let result = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime.block_on(execute(startup)),
        Err(err) => Err(RoverError::Launch(err.to_string())),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("rover: {err}");
            ExitCode::FAILURE
        }
    }
}
