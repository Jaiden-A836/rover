//! Browser identity, page state, and launch configuration.
//!
//! These types are shared by every adapter. Protocol payloads do not appear here.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// A family of browsers that share a control protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserFamily {
    /// Chrome, Brave, Edge, Chromium, and other CDP browsers.
    Chromium,
    /// Firefox, controlled through WebDriver BiDi when the installed build supports it.
    Firefox,
    /// Detected so Rover can explain that it is not supported.
    Safari,
    /// A manually added executable whose protocol is not known.
    Unknown,
}

impl BrowserFamily {
    /// Infer a family from an executable or display name.
    pub fn from_name(name: &str) -> Self {
        let name = name.to_ascii_lowercase();
        if name.contains("firefox") {
            Self::Firefox
        } else if name.contains("safari") && !name.contains("chromium") {
            Self::Safari
        } else if name.contains("chrome")
            || name.contains("chromium")
            || name.contains("brave")
            || name.contains("edge")
            || name.contains("msedge")
        {
            Self::Chromium
        } else {
            Self::Unknown
        }
    }

    /// Short label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Chromium => "Chromium",
            Self::Firefox => "Firefox",
            Self::Safari => "Safari",
            Self::Unknown => "Unknown",
        }
    }
}

/// Where a browser record came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserSource {
    /// Found on this computer.
    Discovered,
    /// Added by the user.
    Manual,
}

/// A browser Rover can try to launch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserRecord {
    /// Stable id used in settings.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Control protocol family.
    pub family: BrowserFamily,
    /// Executable path.
    pub executable: PathBuf,
    /// Dedicated profile directory, when the user chose one.
    pub profile_dir: Option<PathBuf>,
    /// Extra arguments. Dangerous flags are removed at launch.
    #[serde(default)]
    pub extra_args: Vec<String>,
    /// How the record was obtained.
    pub source: BrowserSource,
}

/// How to start a browser for a Rover session.
#[derive(Debug, Clone)]
pub struct LaunchRequest {
    /// Profile directory. This must not be an everyday browser profile.
    pub profile_dir: PathBuf,
    /// Launch without a visible window.
    pub headless: bool,
    /// Directory the browser should save downloads into.
    pub download_dir: PathBuf,
    /// User arguments, already stored on the browser record.
    pub extra_args: Vec<String>,
    /// Delete the profile when the session ends.
    pub private_session: bool,
    /// Ask a fresh Chromium profile to block third-party cookies.
    pub block_third_party_cookies: bool,
}

/// A PNG of the browser's current viewport, plus its CSS size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewportShot {
    /// PNG bytes from the browser.
    pub png: Vec<u8>,
    /// Layout viewport width in CSS pixels.
    pub css_width: u32,
    /// Layout viewport height in CSS pixels.
    pub css_height: u32,
}

/// Result of a successful launch. The control URL is not retained here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionInfo {
    /// Loopback port.
    pub port: u16,
    /// Browser version string reported by the browser.
    pub version: String,
}

/// A tab inside the browser process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabInfo {
    /// Adapter-specific target id.
    pub target_id: String,
    /// URL after creation.
    pub url: String,
    /// Title after creation.
    pub title: String,
}

/// Navigation state read from the browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageState {
    /// Current URL.
    pub url: String,
    /// Current title.
    pub title: String,
    /// Whether the document is still loading.
    pub loading: bool,
    /// Whether back navigation is available.
    pub can_go_back: bool,
    /// Whether forward navigation is available.
    pub can_go_forward: bool,
    /// Browser-reported navigation error.
    pub error: Option<String>,
}

impl PageState {
    /// A blank state used before the first successful read.
    pub fn blank() -> Self {
        Self {
            url: "about:blank".into(),
            title: String::new(),
            loading: false,
            can_go_back: false,
            can_go_forward: false,
            error: None,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn classifies_known_browsers() {
        assert_eq!(
            BrowserFamily::from_name("Brave Browser"),
            BrowserFamily::Chromium
        );
        assert_eq!(BrowserFamily::from_name("firefox"), BrowserFamily::Firefox);
        assert_eq!(BrowserFamily::from_name("Safari"), BrowserFamily::Safari);
        assert_eq!(BrowserFamily::from_name("lynx"), BrowserFamily::Unknown);
    }
}
