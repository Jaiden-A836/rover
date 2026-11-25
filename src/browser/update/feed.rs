//! Vendor feeds that report the newest stable version of a browser.
//!
//! This is the only code in Rover that contacts a browser vendor. It runs
//! when the user asks for an update check and at no other time. Each request
//! carries no cookies, no account and no identifying header.

use crate::browser::update::Platform;
use crate::browser::update::product::FeedKind;
use crate::browser::update::version::Version;
use std::fmt;
use std::time::Duration;

/// Longest answer Rover will read from a feed.
const MAX_BODY: u64 = 512 * 1024;

/// Why a check failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedError {
    /// The server could not be reached or did not answer in time.
    Network(String),
    /// The server answered with an error status.
    Status(u16),
    /// The answer was not in the expected shape.
    Parse(String),
}

impl fmt::Display for FeedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Network(reason) => write!(f, "could not reach the server ({reason})"),
            Self::Status(code) => write!(f, "the server answered {code}"),
            Self::Parse(reason) => write!(f, "unexpected answer ({reason})"),
        }
    }
}

/// Something that can report the newest stable version.
pub trait Feed {
    /// The newest stable version for `kind` on `platform`.
    fn latest(&self, kind: FeedKind, platform: Platform) -> Result<Version, FeedError>;
}

/// The address a feed is read from.
pub fn url(kind: FeedKind, platform: Platform) -> String {
    match kind {
        FeedKind::Chrome => {
            let target = match platform {
                Platform::MacOs => "mac",
                Platform::Windows => "win64",
                Platform::Linux => "linux",
            };
            format!(
                "https://versionhistory.googleapis.com/v1/chrome/platforms/{target}/channels/stable/versions?pageSize=1&orderBy=version%20desc"
            )
        }
        FeedKind::Firefox | FeedKind::FirefoxEsr => {
            "https://product-details.mozilla.org/1.0/firefox_versions.json".into()
        }
    }
}

/// The server a feed contacts, for telling the user before it happens.
pub fn host(kind: FeedKind) -> &'static str {
    match kind {
        FeedKind::Chrome => "versionhistory.googleapis.com",
        FeedKind::Firefox | FeedKind::FirefoxEsr => "product-details.mozilla.org",
    }
}

/// Read the newest version out of a feed's answer.
pub fn parse(kind: FeedKind, body: &str) -> Result<Version, FeedError> {
    let json: serde_json::Value =
        serde_json::from_str(body).map_err(|error| FeedError::Parse(error.to_string()))?;
    let text = match kind {
        FeedKind::Chrome => json
            .get("versions")
            .and_then(|versions| versions.as_array())
            .and_then(|versions| versions.first())
            .and_then(|entry| entry.get("version"))
            .and_then(|version| version.as_str()),
        FeedKind::Firefox => json
            .get("LATEST_FIREFOX_VERSION")
            .and_then(|version| version.as_str()),
        FeedKind::FirefoxEsr => json.get("FIREFOX_ESR").and_then(|version| version.as_str()),
    };
    let text = text.ok_or_else(|| FeedError::Parse("no version in the answer".into()))?;
    Version::parse(text).ok_or_else(|| FeedError::Parse(format!("not a version: {text:?}")))
}

/// Reads the real feeds over HTTPS.
#[derive(Debug, Default, Clone, Copy)]
pub struct HttpFeed;

impl Feed for HttpFeed {
    fn latest(&self, kind: FeedKind, platform: Platform) -> Result<Version, FeedError> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .https_only(true)
            .user_agent("rover-update-check")
            .build()
            .into();
        let mut response = agent
            .get(url(kind, platform))
            .call()
            .map_err(|error| match error {
                ureq::Error::StatusCode(code) => FeedError::Status(code),
                other => FeedError::Network(other.to_string()),
            })?;
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_string()
            .map_err(|error| FeedError::Network(error.to_string()))?;
        parse(kind, &body)
    }
}

/// Answers from a table, for tests.
#[cfg(test)]
pub struct FakeFeed {
    pub answers: std::collections::HashMap<FeedKind, Result<Version, FeedError>>,
    pub asked: std::sync::Mutex<Vec<FeedKind>>,
}

#[cfg(test)]
impl FakeFeed {
    pub fn new(answers: Vec<(FeedKind, Result<Version, FeedError>)>) -> Self {
        Self {
            answers: answers.into_iter().collect(),
            asked: std::sync::Mutex::new(Vec::new()),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
impl Feed for FakeFeed {
    fn latest(&self, kind: FeedKind, _platform: Platform) -> Result<Version, FeedError> {
        self.asked.lock().unwrap().push(kind);
        self.answers
            .get(&kind)
            .cloned()
            .unwrap_or(Err(FeedError::Network("no answer scripted".into())))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    const CHROME: &str = r#"{"versions":[{"name":"chrome/platforms/mac/channels/stable/versions/131.0.6778.86","version":"131.0.6778.86"}],"nextPageToken":"x"}"#;
    const FIREFOX: &str = r#"{"FIREFOX_NIGHTLY":"134.0a1","FIREFOX_ESR":"128.5.0esr","LATEST_FIREFOX_VERSION":"133.0.3","FIREFOX_DEVEDITION":"134.0b1"}"#;

    #[test]
    fn chrome_answer_is_parsed() {
        assert_eq!(
            parse(FeedKind::Chrome, CHROME).unwrap().to_string(),
            "131.0.6778.86"
        );
    }

    #[test]
    fn firefox_answers_pick_the_right_channel() {
        assert_eq!(
            parse(FeedKind::Firefox, FIREFOX).unwrap().to_string(),
            "133.0.3"
        );
        assert_eq!(
            parse(FeedKind::FirefoxEsr, FIREFOX).unwrap().to_string(),
            "128.5.0"
        );
    }

    #[test]
    fn bad_answers_are_errors_not_panics() {
        for body in [
            "",
            "not json",
            "[]",
            "{}",
            r#"{"versions":[]}"#,
            r#"{"versions":[{"version":7}]}"#,
            r#"{"LATEST_FIREFOX_VERSION":"soon"}"#,
        ] {
            assert!(
                matches!(parse(FeedKind::Chrome, body), Err(FeedError::Parse(_))),
                "{body}"
            );
            assert!(
                matches!(parse(FeedKind::Firefox, body), Err(FeedError::Parse(_))),
                "{body}"
            );
        }
    }

    #[test]
    fn urls_are_https_and_name_the_host() {
        for platform in [Platform::MacOs, Platform::Windows, Platform::Linux] {
            for kind in [FeedKind::Chrome, FeedKind::Firefox, FeedKind::FirefoxEsr] {
                let address = url(kind, platform);
                assert!(address.starts_with("https://"), "{address}");
                assert!(address.contains(host(kind)), "{address}");
            }
        }
        assert!(url(FeedKind::Chrome, Platform::Windows).contains("/win64/"));
        assert!(url(FeedKind::Chrome, Platform::MacOs).contains("/mac/"));
        assert!(url(FeedKind::Chrome, Platform::Linux).contains("/linux/"));
    }

    #[test]
    fn errors_read_plainly() {
        assert_eq!(
            FeedError::Status(503).to_string(),
            "the server answered 503"
        );
        assert!(
            FeedError::Network("timeout".into())
                .to_string()
                .contains("timeout")
        );
    }
}
