//! Embedded rendering surface owned by Rover.
//!
//! The terminal draws navigation. The platform webview draws the page into
//! Rover's browsing area. Installed browser applications are not launched.

mod dock;
mod host;

pub use dock::{Cells, DockTarget, Reports, probe_reports};

use crate::error::RoverError;
use crate::storage;
use std::path::PathBuf;
use tao::event_loop::EventLoopProxy;
use tokio::sync::mpsc;

pub use host::launch;

/// A rendering engine Rover can embed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineInfo {
    /// Stable id stored in settings.
    pub id: &'static str,
    /// Short name shown in the interface.
    pub name: &'static str,
    /// Whether this build can initialize the engine.
    pub available: bool,
    /// What the engine is, and what it is not.
    pub requirement: &'static str,
}

/// The embedded engine for the system this binary was built for.
pub const fn platform_engine() -> EngineInfo {
    #[cfg(target_os = "macos")]
    {
        EngineInfo {
            id: "webkit",
            name: "WebKit",
            available: true,
            requirement: "WebKit draws the page in Rover's terminal. Safari is not launched.",
        }
    }
    #[cfg(target_os = "windows")]
    {
        EngineInfo {
            id: "webview2",
            name: "WebView2",
            available: true,
            requirement: "WebView2 draws the page in Rover's terminal. Microsoft Edge is not launched.",
        }
    }
    #[cfg(target_os = "linux")]
    {
        EngineInfo {
            id: "webkitgtk",
            name: "WebKitGTK",
            available: true,
            requirement: "WebKitGTK draws the page in Rover's terminal. Firefox is not launched.",
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        EngineInfo {
            id: "none",
            name: "Unavailable",
            available: false,
            requirement: "This platform has no embedded rendering engine Rover can host.",
        }
    }
}

/// Engines this build can actually embed.
pub fn engines() -> [EngineInfo; 1] {
    [platform_engine()]
}

/// Resolve a saved engine id to one this build can host.
pub fn select_engine(requested: &str) -> EngineInfo {
    engines()
        .iter()
        .copied()
        .find(|engine| engine.available && engine.id == requested)
        .unwrap_or_else(platform_engine)
}

/// Per-tab navigation stack owned by the surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavHistory {
    entries: Vec<String>,
    index: usize,
}

/// How a history change was requested.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavMove {
    /// The address bar or a new load replaced the forward list.
    Load,
    /// Back was requested.
    Back,
    /// Forward was requested.
    Forward,
    /// The same entry is loading again.
    Reload,
    /// The page followed a link or redirect Rover did not type.
    Follow,
}

impl NavHistory {
    /// A new stack positioned on `url`.
    pub fn start(url: impl Into<String>) -> Self {
        Self {
            entries: vec![url.into()],
            index: 0,
        }
    }

    /// The entry currently shown.
    pub fn current(&self) -> &str {
        self.entries
            .get(self.index)
            .map(String::as_str)
            .unwrap_or("")
    }

    /// Whether back has an entry.
    pub fn can_back(&self) -> bool {
        self.index > 0
    }

    /// Whether forward has an entry.
    pub fn can_forward(&self) -> bool {
        self.index + 1 < self.entries.len()
    }

    /// Record a requested move. `Follow` pushes only when the URL changed.
    pub fn note(&mut self, kind: NavMove, url: &str) {
        match kind {
            NavMove::Load => {
                self.entries.truncate(self.index + 1);
                self.entries.push(url.to_string());
                self.index = self.entries.len() - 1;
            }
            NavMove::Back => {
                if self.index > 0 {
                    self.index -= 1;
                }
            }
            NavMove::Forward => {
                if self.index + 1 < self.entries.len() {
                    self.index += 1;
                }
            }
            NavMove::Reload => {}
            NavMove::Follow => {
                if self.current() != url {
                    self.entries.truncate(self.index + 1);
                    self.entries.push(url.to_string());
                    self.index = self.entries.len() - 1;
                }
            }
        }
    }

    /// Replace the current entry with the URL the engine actually committed.
    pub fn commit(&mut self, url: &str) {
        if let Some(entry) = self.entries.get_mut(self.index) {
            if entry != url {
                *entry = url.to_string();
            }
        }
    }
}

/// Work for the window that hosts the webview.
#[derive(Debug)]
pub enum SurfaceCommand {
    /// Download directory and private-session flag.
    Configure {
        /// Where downloads are written.
        download_dir: PathBuf,
        /// Keep cookies and site data out of the saved profile.
        incognito: bool,
    },
    /// Create a webview for a tab.
    Open {
        /// Rover tab id.
        id: String,
        /// Initial URL.
        url: String,
    },
    /// Load a URL in an existing tab.
    Navigate {
        /// Rover tab id.
        id: String,
        /// Destination.
        url: String,
    },
    /// Show one tab's webview.
    Activate {
        /// Rover tab id.
        id: String,
    },
    /// Destroy a tab's webview.
    Close {
        /// Rover tab id.
        id: String,
    },
    /// Go back in one tab.
    Back {
        /// Rover tab id.
        id: String,
    },
    /// Go forward in one tab.
    Forward {
        /// Rover tab id.
        id: String,
    },
    /// Reload one tab.
    Reload {
        /// Rover tab id.
        id: String,
    },
    /// Stop one tab.
    Stop {
        /// Rover tab id.
        id: String,
    },
    /// Show or hide the page surface.
    SetVisible(bool),
    /// Move the page surface onto the terminal content area.
    Dock(DockTarget),
    /// Give the keyboard back to the terminal without hiding the page.
    ReturnKeyboard,
    /// Clear stored site data.
    ClearData,
    /// Internal: a document finished or started loading.
    Loaded {
        /// Rover tab id.
        id: String,
        /// Whether the load finished.
        finished: bool,
        /// URL reported by the engine.
        url: String,
    },
    /// Internal: the document title changed.
    Title {
        /// Rover tab id.
        id: String,
        /// Document title.
        title: String,
    },
    /// Internal: `window.open` was refused and should become a Rover tab.
    Popup {
        /// Tab that requested the window.
        id: String,
        /// URL that was requested.
        url: String,
    },
    /// Internal: a download finished or failed.
    DownloadFinished {
        /// Source URL.
        url: String,
        /// Destination, when the engine reported one.
        path: Option<PathBuf>,
        /// Whether the engine reported success.
        success: bool,
    },
    /// Close the window loop.
    Shutdown,
}

/// A shortcut handled by Rover while the page is focused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortcut {
    /// Open the address bar.
    Address,
    /// Open a tab.
    NewTab,
    /// Close the current tab.
    CloseTab,
    /// Reload the page.
    Reload,
    /// Quit Rover.
    Quit,
    /// Open help.
    Help,
    /// Cycle presentation.
    Presentation,
    /// Leave the page keyboard and cancel the current overlay.
    Cancel,
}

/// What the terminal needs to know about the surface.
#[derive(Debug)]
pub enum SurfaceEvent {
    /// The window and engine are ready.
    Ready {
        /// Engine name.
        name: String,
        /// Engine id.
        id: String,
        /// Requirement text.
        detail: String,
    },
    /// A webview or command failed.
    Failed {
        /// User-facing message.
        message: String,
    },
    /// A tab's webview exists.
    Opened {
        /// Rover tab id.
        id: String,
        /// URL.
        url: String,
    },
    /// The visible URL or loading state changed.
    Navigated {
        /// Rover tab id.
        id: String,
        /// Committed URL.
        url: String,
        /// Document title, when one is known.
        title: String,
        /// Back is available.
        can_back: bool,
        /// Forward is available.
        can_forward: bool,
        /// A load is in progress.
        loading: bool,
    },
    /// The document title changed.
    Title {
        /// Rover tab id.
        id: String,
        /// Document title.
        title: String,
    },
    /// A tab's webview was destroyed.
    Closed {
        /// Rover tab id.
        id: String,
    },
    /// The page asked for a new window.
    Popup {
        /// URL to open as a Rover tab.
        url: String,
    },
    /// The page surface was placed, or placement failed.
    Placement {
        /// The page covers the terminal content area.
        placed: bool,
        /// Why it is hidden, when `placed` is false.
        detail: String,
    },
    /// A Rover shortcut pressed while the page had the keyboard.
    Shortcut(Shortcut),
    /// A download ended.
    Download {
        /// Source URL.
        url: String,
        /// File name.
        filename: String,
        /// Destination path.
        path: Option<PathBuf>,
        /// Whether it succeeded.
        success: bool,
    },
}

/// Terminal-side handle for the surface running on the main thread.
pub struct SurfaceHandle {
    proxy: EventLoopProxy<SurfaceCommand>,
    events: mpsc::UnboundedReceiver<SurfaceEvent>,
}

impl SurfaceHandle {
    /// Queue a command for the window thread.
    pub fn send(&self, command: SurfaceCommand) {
        let _ = self.proxy.send_event(command);
    }

    /// Wait for the next surface event.
    pub async fn recv(&mut self) -> Option<SurfaceEvent> {
        self.events.recv().await
    }
}

pub(crate) fn attach(
    proxy: EventLoopProxy<SurfaceCommand>,
    incoming: std::sync::mpsc::Receiver<SurfaceEvent>,
) -> SurfaceHandle {
    let (tx, events) = mpsc::unbounded_channel();
    std::thread::Builder::new()
        .name("rover-surface-events".into())
        .spawn(move || {
            while let Ok(event) = incoming.recv() {
                if tx.send(event).is_err() {
                    break;
                }
            }
        })
        .ok();
    SurfaceHandle { proxy, events }
}

/// Load a JavaScript page, then a real URL, and print both titles.
///
/// The event loop exits the process when the check finishes.
pub fn probe(data_dir: PathBuf, url: &str) -> Result<(), RoverError> {
    let _ = std::fs::create_dir_all(&data_dir);
    host::probe(data_dir, url)
}

/// Data directory used by [`crate::app::execute`] and the surface.
pub fn prepare(startup_dir: Option<&std::path::Path>) -> Result<PathBuf, RoverError> {
    storage::data_dir(startup_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_tracks_load_back_and_follow() {
        let mut history = NavHistory::start("https://example.com/");
        history.note(NavMove::Load, "https://example.com/next");
        history.commit("https://example.com/next");
        assert!(history.can_back());
        assert!(!history.can_forward());
        history.note(NavMove::Back, "");
        assert_eq!(history.current(), "https://example.com/");
        assert!(history.can_forward());
        history.note(NavMove::Follow, "https://example.com/clicked");
        assert_eq!(history.current(), "https://example.com/clicked");
        assert!(!history.can_forward());
    }

    #[test]
    fn only_embeddable_engines_are_offered() {
        let engines = engines();
        assert!(engines.iter().any(|engine| engine.available));
        assert!(
            engines
                .iter()
                .all(|engine| { !matches!(engine.id, "chrome" | "firefox" | "brave" | "edge") })
        );
        let selected = select_engine("chrome");
        assert_eq!(selected.id, platform_engine().id);
    }
}
