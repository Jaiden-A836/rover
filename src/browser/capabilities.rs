//! Explicit adapter capabilities.
//!
//! A `false` value means Rover will not offer the feature for that browser.
//! Adapters must not report a capability they do not implement.

use serde::{Deserialize, Serialize};

/// Operations an adapter can actually perform.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    /// Start a browser process.
    pub launch: bool,
    /// Open a URL.
    pub navigation: bool,
    /// Back and forward.
    pub back_forward: bool,
    /// Reload.
    pub reload: bool,
    /// Stop loading.
    pub stop: bool,
    /// Create, close, and switch tabs.
    pub tabs: bool,
    /// Read the title and URL.
    pub page_state: bool,
    /// Read a terminal representation of the page.
    pub content: bool,
    /// Click, type, and submit through the browser.
    pub interaction: bool,
    /// Scroll the page.
    pub scroll: bool,
    /// Capture a screenshot.
    pub screenshots: bool,
    /// Receive download progress from the browser.
    pub downloads: bool,
    /// Clear cookies through the browser.
    pub cookies: bool,
    /// Show the browser's own window.
    pub native_window: bool,
}

impl Capabilities {
    /// Capabilities implemented by the Chromium CDP adapter.
    pub fn chromium() -> Self {
        Self {
            launch: true,
            navigation: true,
            back_forward: true,
            reload: true,
            stop: true,
            tabs: true,
            page_state: true,
            content: true,
            interaction: true,
            scroll: true,
            screenshots: true,
            downloads: true,
            cookies: true,
            native_window: true,
        }
    }

    /// Capabilities implemented by the Firefox BiDi adapter.
    ///
    /// Download progress and cookie clearing are not reported because this
    /// adapter does not implement a reliable BiDi equivalent.
    pub fn firefox() -> Self {
        Self {
            downloads: false,
            cookies: false,
            ..Self::chromium()
        }
    }

    /// The platform webview embedded in Rover's own window.
    ///
    /// Page text is not extracted. The website itself is in the window.
    pub fn embedded() -> Self {
        Self {
            launch: true,
            navigation: true,
            back_forward: true,
            reload: true,
            stop: true,
            tabs: true,
            page_state: true,
            content: false,
            interaction: false,
            scroll: false,
            screenshots: false,
            downloads: true,
            cookies: true,
            native_window: true,
        }
    }

    /// Nothing is available.
    pub fn none() -> Self {
        Self {
            launch: false,
            navigation: false,
            back_forward: false,
            reload: false,
            stop: false,
            tabs: false,
            page_state: false,
            content: false,
            interaction: false,
            scroll: false,
            screenshots: false,
            downloads: false,
            cookies: false,
            native_window: false,
        }
    }

    /// Labels and values for the browser screen.
    pub fn entries(&self) -> Vec<(&'static str, bool)> {
        vec![
            ("Navigation", self.navigation),
            ("Back and forward", self.back_forward),
            ("Reload", self.reload),
            ("Stop", self.stop),
            ("Tabs", self.tabs),
            ("Page content", self.content),
            ("Interaction", self.interaction),
            ("Screenshots", self.screenshots),
            ("Downloads", self.downloads),
            ("Clear cookies", self.cookies),
            ("Native window", self.native_window),
        ]
    }
}
