//! Errors reported by Rover.
//!
//! Browser, storage, and input failures stay distinguishable so the interface
//! can explain what failed without treating every problem as a crash.

use std::path::PathBuf;

/// Recoverable failure.
#[derive(Debug, thiserror::Error)]
pub enum RoverError {
    /// A requested browser executable could not be found.
    #[error("browser not found: {0}")]
    BrowserNotFound(String),

    /// The browser exists but Rover has no adapter that can control it.
    #[error("unsupported browser {name}: {reason}")]
    UnsupportedBrowser { name: String, reason: String },

    /// The browser process could not be started.
    #[error("failed to launch the browser: {0}")]
    Launch(String),

    /// The local control connection could not be established or was lost.
    #[error("browser connection failed: {0}")]
    Connection(String),

    /// The browser returned a protocol-level error.
    #[error("browser protocol error: {0}")]
    Protocol(String),

    /// The active adapter does not implement this operation.
    #[error("this browser cannot {0}")]
    Unsupported(&'static str),

    /// Navigation was rejected or the page failed to load.
    #[error("navigation failed: {0}")]
    Navigation(String),

    /// User input failed validation.
    #[error("invalid input: {0}")]
    InvalidInput(String),

    /// Local data could not be read or written.
    #[error("storage error: {0}")]
    Storage(String),

    /// A backup file failed validation.
    #[error("invalid backup: {0}")]
    InvalidBackup(String),

    /// A profile path was refused because it is unsafe to take over.
    #[error("refusing browser profile {}: {reason}", path.display())]
    ProfileRejected { path: PathBuf, reason: String },

    /// Filesystem failure.
    #[error(transparent)]
    Io(#[from] std::io::Error),

    /// JSON or another structured payload could not be read.
    #[error("data format error: {0}")]
    Format(#[from] serde_json::Error),
}

impl RoverError {
    /// Whether the browser process or its control socket is no longer usable.
    pub fn is_disconnected(&self) -> bool {
        matches!(self, Self::Connection(_) | Self::Launch(_))
    }
}
