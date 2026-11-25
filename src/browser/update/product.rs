//! Which browser product a record is, and the facts about it that do not
//! depend on the computer: package names, update pages and feeds.

use crate::browser::types::{BrowserFamily, BrowserRecord};

/// A browser product Rover knows how to give update advice for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Product {
    /// Google Chrome.
    Chrome,
    /// The open-source Chromium build.
    Chromium,
    /// Brave.
    Brave,
    /// Microsoft Edge.
    Edge,
    /// Firefox on the regular release channel.
    Firefox,
    /// Firefox Extended Support Release.
    FirefoxEsr,
    /// Safari. Rover cannot drive it, but it stays in the list.
    Safari,
    /// Anything else, such as a manually added executable.
    Other,
}

/// Which vendor feed reports a product's newest stable version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FeedKind {
    /// Google's Chrome version history.
    Chrome,
    /// Mozilla's Firefox release list.
    Firefox,
    /// Mozilla's Firefox ESR release list.
    FirefoxEsr,
}

impl Product {
    /// Work out the product from a browser record.
    pub fn of(record: &BrowserRecord) -> Self {
        if record.family == BrowserFamily::Safari {
            return Self::Safari;
        }
        let file = record
            .executable
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        let text = format!("{} {} {file}", record.id, record.name).to_ascii_lowercase();
        Self::from_text(&text)
    }

    fn from_text(text: &str) -> Self {
        if text.contains("brave") {
            Self::Brave
        } else if text.contains("edge") {
            Self::Edge
        } else if text.contains("firefox") {
            if text.contains("esr") {
                Self::FirefoxEsr
            } else {
                Self::Firefox
            }
        } else if text.contains("chromium") {
            Self::Chromium
        } else if text.contains("chrome") {
            Self::Chrome
        } else if text.contains("safari") {
            Self::Safari
        } else {
            Self::Other
        }
    }

    /// Name used in advice.
    pub fn label(self) -> &'static str {
        match self {
            Self::Chrome => "Google Chrome",
            Self::Chromium => "Chromium",
            Self::Brave => "Brave",
            Self::Edge => "Microsoft Edge",
            Self::Firefox => "Firefox",
            Self::FirefoxEsr => "Firefox ESR",
            Self::Safari => "Safari",
            Self::Other => "This browser",
        }
    }

    /// The vendor feed that reports the newest version, when Rover has one.
    pub fn feed(self) -> Option<FeedKind> {
        match self {
            Self::Chrome => Some(FeedKind::Chrome),
            Self::Firefox => Some(FeedKind::Firefox),
            Self::FirefoxEsr => Some(FeedKind::FirefoxEsr),
            _ => None,
        }
    }

    /// Homebrew cask token and whether the cask updates itself.
    pub fn brew_cask(self) -> Option<(&'static str, bool)> {
        match self {
            Self::Chrome => Some(("google-chrome", true)),
            Self::Chromium => Some(("chromium", false)),
            Self::Brave => Some(("brave-browser", true)),
            Self::Edge => Some(("microsoft-edge", true)),
            Self::Firefox => Some(("firefox", true)),
            Self::FirefoxEsr => Some(("firefox@esr", true)),
            Self::Safari | Self::Other => None,
        }
    }

    /// winget package id.
    pub fn winget_id(self) -> Option<&'static str> {
        match self {
            Self::Chrome => Some("Google.Chrome"),
            Self::Brave => Some("Brave.Brave"),
            Self::Edge => Some("Microsoft.Edge"),
            Self::Firefox => Some("Mozilla.Firefox"),
            Self::FirefoxEsr => Some("Mozilla.Firefox.ESR"),
            Self::Chromium => Some("Hibbiki.Chromium"),
            Self::Safari | Self::Other => None,
        }
    }

    /// Chocolatey package names.
    pub fn choco_names(self) -> &'static [&'static str] {
        match self {
            Self::Chrome => &["googlechrome"],
            Self::Brave => &["brave"],
            Self::Edge => &["microsoft-edge"],
            Self::Firefox => &["firefox"],
            Self::FirefoxEsr => &["firefoxesr", "firefox-esr"],
            Self::Chromium => &["chromium"],
            Self::Safari | Self::Other => &[],
        }
    }

    /// Whether the browser keeps itself up to date when it was installed
    /// without a package manager.
    pub fn self_updates(self) -> bool {
        matches!(
            self,
            Self::Chrome | Self::Brave | Self::Edge | Self::Firefox | Self::FirefoxEsr
        )
    }

    /// The browser's own "about" page, which checks for and applies updates.
    pub fn about_page(self) -> Option<&'static str> {
        match self {
            Self::Chrome | Self::Chromium => Some("chrome://settings/help"),
            Self::Brave => Some("brave://settings/help"),
            Self::Edge => Some("edge://settings/help"),
            Self::Firefox | Self::FirefoxEsr => Some("about:preferences#general"),
            Self::Safari | Self::Other => None,
        }
    }

    /// Where a fresh installer can be downloaded.
    pub fn download_page(self) -> Option<&'static str> {
        match self {
            Self::Chrome => Some("https://www.google.com/chrome/"),
            Self::Chromium => Some("https://www.chromium.org/getting-involved/download-chromium/"),
            Self::Brave => Some("https://brave.com/download/"),
            Self::Edge => Some("https://www.microsoft.com/edge/download"),
            Self::Firefox => Some("https://www.mozilla.org/firefox/new/"),
            Self::FirefoxEsr => Some("https://www.mozilla.org/firefox/enterprise/"),
            Self::Safari | Self::Other => None,
        }
    }

    /// Package names distributions commonly use, to recognise a package that
    /// owns the executable.
    pub fn flatpak_ids(self) -> &'static [&'static str] {
        match self {
            Self::Chrome => &["com.google.Chrome"],
            Self::Chromium => &["org.chromium.Chromium"],
            Self::Brave => &["com.brave.Browser"],
            Self::Edge => &["com.microsoft.Edge"],
            Self::Firefox => &["org.mozilla.firefox"],
            Self::FirefoxEsr | Self::Safari | Self::Other => &[],
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::browser::types::BrowserSource;
    use std::path::PathBuf;

    fn record(id: &str, name: &str, family: BrowserFamily, exe: &str) -> BrowserRecord {
        BrowserRecord {
            id: id.into(),
            name: name.into(),
            family,
            executable: PathBuf::from(exe),
            profile_dir: None,
            extra_args: Vec::new(),
            source: BrowserSource::Discovered,
        }
    }

    #[test]
    fn products_are_recognised_from_records() {
        let cases = [
            (
                "google-chrome",
                "Google Chrome",
                BrowserFamily::Chromium,
                "/a/Google Chrome",
                Product::Chrome,
            ),
            (
                "google-chrome-stable",
                "Google Chrome Stable",
                BrowserFamily::Chromium,
                "/usr/bin/google-chrome-stable",
                Product::Chrome,
            ),
            (
                "chromium",
                "Chromium",
                BrowserFamily::Chromium,
                "/usr/bin/chromium",
                Product::Chromium,
            ),
            (
                "brave",
                "Brave",
                BrowserFamily::Chromium,
                "/a/Brave Browser",
                Product::Brave,
            ),
            (
                "microsoft-edge",
                "Microsoft Edge",
                BrowserFamily::Chromium,
                "/a/msedge",
                Product::Edge,
            ),
            (
                "firefox",
                "Firefox",
                BrowserFamily::Firefox,
                "/a/firefox",
                Product::Firefox,
            ),
            (
                "firefox-esr",
                "Firefox Esr",
                BrowserFamily::Firefox,
                "/usr/bin/firefox-esr",
                Product::FirefoxEsr,
            ),
            (
                "safari",
                "Safari",
                BrowserFamily::Safari,
                "/a/Safari",
                Product::Safari,
            ),
            (
                "manual-foo",
                "foo",
                BrowserFamily::Unknown,
                "/opt/foo",
                Product::Other,
            ),
        ];
        for (id, name, family, exe, want) in cases {
            assert_eq!(Product::of(&record(id, name, family, exe)), want, "{id}");
        }
    }

    #[test]
    fn only_chrome_and_firefox_have_feeds() {
        assert_eq!(Product::Chrome.feed(), Some(FeedKind::Chrome));
        assert_eq!(Product::Firefox.feed(), Some(FeedKind::Firefox));
        assert_eq!(Product::FirefoxEsr.feed(), Some(FeedKind::FirefoxEsr));
        for product in [
            Product::Chromium,
            Product::Brave,
            Product::Edge,
            Product::Safari,
            Product::Other,
        ] {
            assert_eq!(product.feed(), None);
        }
    }
}
