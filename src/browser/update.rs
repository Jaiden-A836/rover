//! Keeping the browser engines Rover drives up to date.
//!
//! Rover never downloads, installs or replaces a browser. It reads what is
//! installed, works out how it was installed, and tells the user the command
//! or page that updates it. Looking up the newest version contacts a vendor
//! only when the user asks, and never in a private session.
//!
//! The work is split so each part can be tested alone:
//!
//! - [`product`]: which browser a record is, and facts about that product.
//! - [`version`]: version numbers and reading the installed one.
//! - [`source`]: how the browser was installed.
//! - [`feed`]: the vendor feeds that report the newest version.
//! - [`guidance`]: what to tell the user to do.
//! - [`system`]: the one place that touches files, programs and the clipboard.

pub mod board;
pub mod feed;
pub mod guidance;
pub mod product;
pub mod source;
pub mod system;
pub mod version;

use crate::browser::types::BrowserRecord;
use feed::{Feed, FeedError};
use guidance::Guidance;
use product::{FeedKind, Product};
use source::InstallSource;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use system::System;
use version::Version;

/// An operating system family. Passed explicitly so every platform's logic
/// can be tested on any computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    /// macOS.
    MacOs,
    /// Windows.
    Windows,
    /// Linux and other Unix systems that package software the Linux way.
    Linux,
}

impl Platform {
    /// The platform Rover is running on.
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(windows) {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

/// What Rover learned about one installed browser, without any network use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inspection {
    /// Which product it is.
    pub product: Product,
    /// The installed version, when it could be read.
    pub version: Option<Version>,
    /// How it was installed.
    pub source: InstallSource,
    /// What to tell the user to do about an update.
    pub guidance: Guidance,
}

/// Look at an installed browser.
pub fn inspect(system: &dyn System, platform: Platform, record: &BrowserRecord) -> Inspection {
    let product = Product::of(record);
    let version = version::installed(system, platform, product, &record.executable);
    let source = source::detect(system, platform, product, &record.executable);
    let guidance = guidance::guide(platform, product, &source);
    Inspection {
        product,
        version,
        source,
        guidance,
    }
}

/// What is known about the newest version of a browser.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Latest {
    /// No check has run yet.
    #[default]
    NotChecked,
    /// A check is running.
    Checking,
    /// Rover has no feed for this browser.
    Unsupported,
    /// The check failed.
    Failed(String),
    /// The newest stable version.
    Known(Version),
}

/// Where a browser stands, for the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Nothing has been checked.
    NotChecked,
    /// A check is running.
    Checking,
    /// Rover cannot look up this browser's newest version.
    Unsupported,
    /// The lookup failed.
    CheckFailed(String),
    /// The newest version is known but the installed one could not be read.
    VersionUnreadable(Version),
    /// The installed version is the newest.
    UpToDate,
    /// A newer version exists.
    Available {
        /// The newer version.
        latest: Version,
        /// Whether Rover can hand the user a command or page for it.
        facilitated: bool,
    },
}

/// Compare an installed browser with the newest version.
pub fn status(inspection: &Inspection, latest: &Latest) -> Status {
    match latest {
        Latest::NotChecked => Status::NotChecked,
        Latest::Checking => Status::Checking,
        Latest::Unsupported => Status::Unsupported,
        Latest::Failed(reason) => Status::CheckFailed(reason.clone()),
        Latest::Known(newest) => match &inspection.version {
            None => Status::VersionUnreadable(newest.clone()),
            Some(installed) if installed >= newest => Status::UpToDate,
            Some(_) => Status::Available {
                latest: newest.clone(),
                facilitated: inspection.guidance.facilitated(),
            },
        },
    }
}

impl Status {
    /// Short text for the list.
    pub fn label(&self) -> String {
        match self {
            Self::NotChecked => "not checked".into(),
            Self::Checking => "checking...".into(),
            Self::Unsupported => "cannot check".into(),
            Self::CheckFailed(_) => "check failed".into(),
            Self::VersionUnreadable(latest) => format!("latest {latest}"),
            Self::UpToDate => "up to date".into(),
            Self::Available {
                latest,
                facilitated: true,
            } => format!("update {latest} available"),
            Self::Available {
                latest,
                facilitated: false,
            } => format!("update {latest} available (manual)"),
        }
    }
}

/// Why a check was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Private sessions never contact vendors.
    PrivateSession,
    /// No installed browser has a feed.
    NothingToCheck,
}

impl Refusal {
    /// Text for the status line.
    pub fn message(&self) -> &'static str {
        match self {
            Self::PrivateSession => {
                "Update checks are off in a private session. Turn it off in settings to check."
            }
            Self::NothingToCheck => "None of these browsers has a version feed Rover can read.",
        }
    }
}

/// The feeds a check would contact. Fails before any contact in a private
/// session.
pub fn feeds_to_check(
    private_session: bool,
    products: impl IntoIterator<Item = Product>,
) -> Result<Vec<FeedKind>, Refusal> {
    if private_session {
        return Err(Refusal::PrivateSession);
    }
    let kinds: Vec<FeedKind> = products
        .into_iter()
        .filter_map(Product::feed)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    if kinds.is_empty() {
        Err(Refusal::NothingToCheck)
    } else {
        Ok(kinds)
    }
}

/// Ask each feed once.
pub fn fetch_latest(
    feed: &dyn Feed,
    platform: Platform,
    kinds: &[FeedKind],
) -> BTreeMap<FeedKind, Result<Version, FeedError>> {
    kinds
        .iter()
        .map(|kind| (*kind, feed.latest(*kind, platform)))
        .collect()
}

/// The program and arguments that open `page` in a browser the user installed.
///
/// macOS opens the application bundle; other systems start the executable.
pub fn open_command(platform: Platform, executable: &Path, page: &str) -> (PathBuf, Vec<String>) {
    if platform == Platform::MacOs {
        if let Some(bundle) = version::app_bundle(executable) {
            return (
                PathBuf::from("open"),
                vec![
                    "-a".into(),
                    bundle.to_string_lossy().into_owned(),
                    page.into(),
                ],
            );
        }
    }
    (executable.to_path_buf(), vec![page.into()])
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::browser::types::{BrowserFamily, BrowserSource};
    use feed::FakeFeed;
    use system::FakeSystem;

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

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    const CHROME_EXE: &str = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
    const PLIST: &str = "/Applications/Google Chrome.app/Contents/Info.plist";

    fn chrome_inspection(version: Option<&str>) -> Inspection {
        let mut sys = FakeSystem::default()
            .file("/opt/homebrew/Caskroom/google-chrome/130.0/x", "")
            .file(CHROME_EXE, "");
        if let Some(version) = version {
            sys = sys.file(
                PLIST,
                &format!("<key>CFBundleShortVersionString</key><string>{version}</string>"),
            );
        }
        inspect(
            &sys,
            Platform::MacOs,
            &record(
                "google-chrome",
                "Google Chrome",
                BrowserFamily::Chromium,
                CHROME_EXE,
            ),
        )
    }

    #[test]
    fn inspection_combines_version_source_and_guidance() {
        let found = chrome_inspection(Some("130.0.6723.92"));
        assert_eq!(found.product, Product::Chrome);
        assert_eq!(found.version, Some(v("130.0.6723.92")));
        assert_eq!(
            found.source,
            InstallSource::Homebrew {
                token: "google-chrome".into()
            }
        );
        assert_eq!(
            found.guidance.command(),
            Some("brew upgrade --cask --greedy google-chrome")
        );
    }

    #[test]
    fn status_separates_available_from_facilitated() {
        let found = chrome_inspection(Some("130.0.6723.92"));
        assert_eq!(
            status(&found, &Latest::Known(v("131.0.6778.86"))),
            Status::Available {
                latest: v("131.0.6778.86"),
                facilitated: true
            }
        );
        assert_eq!(
            status(&found, &Latest::Known(v("130.0.6723.92"))),
            Status::UpToDate
        );
        assert_eq!(status(&found, &Latest::Known(v("129.0"))), Status::UpToDate);

        let manual = Inspection {
            guidance: guidance::guide(Platform::MacOs, Product::Firefox, &InstallSource::Unknown),
            source: InstallSource::Unknown,
            product: Product::Firefox,
            version: Some(v("120.0")),
        };
        let shown = status(&manual, &Latest::Known(v("133.0")));
        assert_eq!(
            shown,
            Status::Available {
                latest: v("133.0"),
                facilitated: false
            }
        );
        assert!(shown.label().ends_with("(manual)"));
    }

    #[test]
    fn status_covers_every_state() {
        let found = chrome_inspection(None);
        assert_eq!(found.version, None);
        assert_eq!(status(&found, &Latest::NotChecked), Status::NotChecked);
        assert_eq!(status(&found, &Latest::Checking), Status::Checking);
        assert_eq!(status(&found, &Latest::Unsupported), Status::Unsupported);
        assert_eq!(
            status(&found, &Latest::Failed("offline".into())),
            Status::CheckFailed("offline".into())
        );
        assert_eq!(
            status(&found, &Latest::Known(v("131.0"))),
            Status::VersionUnreadable(v("131.0"))
        );
        for shown in [
            Status::NotChecked,
            Status::Checking,
            Status::Unsupported,
            Status::UpToDate,
        ] {
            assert!(!shown.label().is_empty());
        }
    }

    #[test]
    fn private_session_refuses_before_any_contact() {
        let found = chrome_inspection(Some("130.0"));
        assert_eq!(
            feeds_to_check(true, [found.product]),
            Err(Refusal::PrivateSession)
        );
        assert!(
            Refusal::PrivateSession
                .message()
                .contains("private session")
        );
    }

    #[test]
    fn only_feeds_for_installed_browsers_are_contacted_once_each() {
        let chrome = chrome_inspection(Some("130.0"));
        let brave = inspect(
            &FakeSystem::default(),
            Platform::MacOs,
            &record(
                "brave",
                "Brave",
                BrowserFamily::Chromium,
                "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
            ),
        );
        assert_eq!(
            feeds_to_check(false, [chrome.product, chrome.product, brave.product]).unwrap(),
            vec![FeedKind::Chrome]
        );
        assert_eq!(
            feeds_to_check(false, [brave.product]),
            Err(Refusal::NothingToCheck)
        );
        assert_eq!(feeds_to_check(false, []), Err(Refusal::NothingToCheck));
    }

    #[test]
    fn fetch_asks_each_feed_once_and_keeps_failures() {
        let feed = FakeFeed::new(vec![
            (FeedKind::Chrome, Ok(v("131.0"))),
            (FeedKind::Firefox, Err(FeedError::Status(503))),
        ]);
        let got = fetch_latest(
            &feed,
            Platform::MacOs,
            &[FeedKind::Chrome, FeedKind::Firefox],
        );
        assert_eq!(got[&FeedKind::Chrome], Ok(v("131.0")));
        assert_eq!(got[&FeedKind::Firefox], Err(FeedError::Status(503)));
        assert_eq!(feed.asked.lock().unwrap().len(), 2);
    }

    #[test]
    fn opening_a_page_uses_the_bundle_on_mac_and_the_executable_elsewhere() {
        let (program, args) = open_command(
            Platform::MacOs,
            Path::new(CHROME_EXE),
            "chrome://settings/help",
        );
        assert_eq!(program, PathBuf::from("open"));
        assert_eq!(
            args,
            [
                "-a",
                "/Applications/Google Chrome.app",
                "chrome://settings/help"
            ]
        );
        let (program, args) = open_command(
            Platform::Linux,
            Path::new("/usr/bin/firefox"),
            "about:preferences#general",
        );
        assert_eq!(program, PathBuf::from("/usr/bin/firefox"));
        assert_eq!(args, ["about:preferences#general"]);
        let (program, _) = open_command(Platform::Windows, Path::new(r"C:\a\chrome.exe"), "x");
        assert_eq!(program, PathBuf::from(r"C:\a\chrome.exe"));
    }

    #[test]
    fn platform_current_matches_the_build() {
        let now = Platform::current();
        if cfg!(target_os = "macos") {
            assert_eq!(now, Platform::MacOs);
        } else if cfg!(windows) {
            assert_eq!(now, Platform::Windows);
        } else {
            assert_eq!(now, Platform::Linux);
        }
    }
}
