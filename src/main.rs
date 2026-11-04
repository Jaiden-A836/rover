//! Rover terminal browser.

use clap::Parser;
use rover::app::{Startup, execute};
use rover::error::RoverError;
use rover::storage;
use rover::surface;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "rover",
    version,
    about = "Terminal browser with an embedded page window"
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
    /// Render a scripted page, then open a URL in Rover's window, and exit.
    #[arg(long)]
    check_surface: bool,
    /// URL opened by `--check-surface`.
    #[arg(long, default_value = "https://example.com/")]
    surface_url: String,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let startup = Startup {
        data_dir: cli.data_dir.clone(),
        browser: cli.browser,
        list_browsers: cli.list_browsers,
        check_browser: cli.check_browser,
    };
    let result = if cli.list_browsers || cli.check_browser {
        match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime.block_on(execute(startup)),
            Err(err) => Err(RoverError::Launch(err.to_string())),
        }
    } else if cli.check_surface {
        match storage::data_dir(cli.data_dir.as_deref()) {
            Ok(dir) => surface::probe(dir.join("surface-check"), &cli.surface_url),
            Err(err) => Err(err),
        }
    } else {
        surface::launch(startup)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("rover: {err}");
            ExitCode::FAILURE
        }
    }
}
