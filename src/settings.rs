//! Compact, local application settings.
//!
//! Settings cover browsing preferences only. Rover has no account, telemetry,
//! or password-manager options.

use serde::{Deserialize, Serialize};

/// What Rover opens after the browser connects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StartupBehavior {
    /// Open the configured homepage.
    #[default]
    Homepage,
    /// Open a blank browser tab.
    Blank,
    /// Reopen the tabs saved from the previous session.
    Restore,
}

/// Color treatment for the interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    /// Industrial Forge palette, when the terminal can show color.
    #[default]
    Forge,
    /// The terminal's own colors.
    Terminal,
}

/// Vertical spacing of extracted page content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    Compact,
    #[default]
    Comfortable,
}

/// Which sidebar opens at startup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SidebarDefault {
    #[default]
    Hidden,
    Bookmarks,
    History,
    Downloads,
}

/// General browsing preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneralSettings {
    /// Label shown for the search engine. It is not sent anywhere by itself.
    pub search_name: String,
    /// URL template containing the literal `{query}` placeholder.
    pub search_template: String,
    /// Page opened for the homepage startup behavior. `rover://welcome` is local.
    pub homepage: String,
    /// What to open once a browser is connected.
    pub startup: StartupBehavior,
    /// Id of the preferred browser record.
    pub default_browser_id: Option<String>,
}

/// How Rover launches the selected browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserSettings {
    /// Launch without a visible window. Native presentation turns this off for the session.
    pub headless: bool,
    /// Directory where the browser saves downloads.
    pub download_dir: Option<String>,
}

/// Local privacy preferences.
///
/// These do not disable tracking performed by websites or by the browser itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivacySettings {
    /// Record visited http(s) URLs on this computer.
    pub history_enabled: bool,
    /// Drop history older than this many days. Zero keeps entries until the local cap.
    pub history_retention_days: u32,
    /// Ask the browser to clear cookies when Rover disconnects.
    pub clear_cookies_on_exit: bool,
    /// On a new Chromium profile, ask the browser to block third-party cookies.
    pub block_third_party_cookies: bool,
    /// Use a temporary profile that is deleted when the session ends.
    pub private_session: bool,
}

/// Interface preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterfaceSettings {
    /// Color palette.
    pub theme: ThemeChoice,
    /// Spacing of page content.
    pub density: Density,
    /// Sidebar shown when Rover starts.
    pub sidebar: SidebarDefault,
}

/// Persisted settings document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// Schema version of this document.
    pub version: u32,
    /// General preferences.
    pub general: GeneralSettings,
    /// Browser launch preferences.
    pub browser: BrowserSettings,
    /// Local privacy preferences.
    pub privacy: PrivacySettings,
    /// Interface preferences.
    pub interface: InterfaceSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: 1,
            general: GeneralSettings {
                search_name: "DuckDuckGo".into(),
                search_template: "https://duckduckgo.com/?q={query}".into(),
                homepage: "rover://welcome".into(),
                startup: StartupBehavior::Homepage,
                default_browser_id: None,
            },
            browser: BrowserSettings {
                headless: true,
                download_dir: None,
            },
            privacy: PrivacySettings {
                history_enabled: true,
                history_retention_days: 90,
                clear_cookies_on_exit: false,
                block_third_party_cookies: false,
                private_session: false,
            },
            interface: InterfaceSettings {
                theme: ThemeChoice::Forge,
                density: Density::Comfortable,
                sidebar: SidebarDefault::Hidden,
            },
        }
    }
}

impl Settings {
    /// Current schema version written by this build.
    pub const VERSION: u32 = 1;

    /// Known search templates a person can switch to. None of them is mandatory.
    pub fn search_presets() -> &'static [(&'static str, &'static str)] {
        &[
            ("DuckDuckGo", "https://duckduckgo.com/?q={query}"),
            ("Brave Search", "https://search.brave.com/search?q={query}"),
            ("Google", "https://www.google.com/search?q={query}"),
        ]
    }
}

/// A setting the interface can edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingKey {
    SearchName,
    SearchTemplate,
    Homepage,
    Startup,
    DefaultBrowser,
    History,
    HistoryDays,
    ClearCookies,
    ThirdPartyCookies,
    PrivateSession,
    Theme,
    Density,
    Sidebar,
    Headless,
    DownloadDir,
    ClearHistory,
    ClearCache,
    Export,
    Import,
}

impl SettingKey {
    /// Settings shown in the interface, in order.
    pub fn all() -> &'static [SettingKey] {
        &[
            Self::SearchName,
            Self::SearchTemplate,
            Self::Homepage,
            Self::Startup,
            Self::DefaultBrowser,
            Self::History,
            Self::HistoryDays,
            Self::ClearCookies,
            Self::ThirdPartyCookies,
            Self::PrivateSession,
            Self::Theme,
            Self::Density,
            Self::Sidebar,
            Self::Headless,
            Self::DownloadDir,
            Self::ClearHistory,
            Self::ClearCache,
            Self::Export,
            Self::Import,
        ]
    }

    /// Short label.
    pub fn label(self) -> &'static str {
        match self {
            Self::SearchName => "Search engine",
            Self::SearchTemplate => "Search URL",
            Self::Homepage => "Homepage",
            Self::Startup => "Startup",
            Self::DefaultBrowser => "Default browser",
            Self::History => "Record history",
            Self::HistoryDays => "History retention",
            Self::ClearCookies => "Clear cookies on exit",
            Self::ThirdPartyCookies => "Block third-party cookies",
            Self::PrivateSession => "Private session",
            Self::Theme => "Theme",
            Self::Density => "Density",
            Self::Sidebar => "Sidebar",
            Self::Headless => "Headless browser",
            Self::DownloadDir => "Download directory",
            Self::ClearHistory => "Clear history",
            Self::ClearCache => "Clear cache",
            Self::Export => "Export data",
            Self::Import => "Import data",
        }
    }

    /// Whether left and right change the value without a text prompt.
    pub fn cycles(self) -> bool {
        matches!(
            self,
            Self::Startup
                | Self::DefaultBrowser
                | Self::History
                | Self::ClearCookies
                | Self::ThirdPartyCookies
                | Self::PrivateSession
                | Self::Theme
                | Self::Density
                | Self::Sidebar
                | Self::Headless
        )
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn default_search_template_has_a_placeholder() {
        assert!(
            Settings::default()
                .general
                .search_template
                .contains("{query}")
        );
    }
}
