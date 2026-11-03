//! Guards around browser control, imported data, and untrusted page text.
//!
//! Rover does not replace the browser's TLS, site isolation, or sandbox.
//! These checks keep Rover from widening that browser's attack surface.

use crate::error::RoverError;
use std::path::Path;

/// Largest accepted backup, in bytes.
pub const MAX_BACKUP_BYTES: u64 = 32 * 1024 * 1024;

/// Longest stored URL.
pub const MAX_URL_LEN: usize = 8_192;

/// Longest stored title or label.
pub const MAX_TEXT_LEN: usize = 2_048;

/// Bind address for every browser control port.
pub const LOOPBACK: &str = "127.0.0.1";

/// Command-line switches that would weaken the browser or move the debug port.
const BLOCKED_ARGUMENTS: &[&str] = &[
    "ignore-certificate-errors",
    "ignore-certificate-errors-spki-list",
    "disable-web-security",
    "allow-running-insecure-content",
    "reduce-security-for-testing",
    "disable-site-isolation-trials",
    "no-sandbox",
    "disable-setuid-sandbox",
    "remote-debugging-address",
    "remote-debugging-port",
    "remote-allow-origins",
    "remote-debugging-pipe",
    "disable-features=isolateorigins",
    "disable-features=site-per-process",
];

/// Split user-supplied browser arguments into those Rover will keep and those it drops.
pub fn partition_browser_args(args: &[String]) -> (Vec<String>, Vec<String>) {
    let mut kept = Vec::new();
    let mut rejected = Vec::new();
    for arg in args {
        let normalized = arg.trim().trim_start_matches('-').to_ascii_lowercase();
        if BLOCKED_ARGUMENTS
            .iter()
            .any(|blocked| normalized == *blocked || normalized.starts_with(&format!("{blocked}=")))
        {
            rejected.push(arg.clone());
        } else {
            kept.push(arg.clone());
        }
    }
    (kept, rejected)
}

/// Accept only loopback WebSocket URLs advertised by a browser we launched.
pub fn ensure_loopback_ws(url: &str) -> Result<(), RoverError> {
    let parsed = url::Url::parse(url)
        .map_err(|_| RoverError::Connection("browser returned an invalid control URL".into()))?;
    if parsed.scheme() != "ws" && parsed.scheme() != "wss" {
        return Err(RoverError::Connection(
            "browser control URL is not a WebSocket".into(),
        ));
    }
    let host = parsed.host_str().unwrap_or_default();
    if host != LOOPBACK && host != "localhost" && host != "[::1]" {
        return Err(RoverError::Connection(
            "refusing a browser control endpoint that is not on loopback".into(),
        ));
    }
    if parsed.port().is_none() {
        return Err(RoverError::Connection(
            "browser control URL is missing a port".into(),
        ));
    }
    Ok(())
}

/// Remove query strings and fragments before a URL is written to a log.
pub fn redact_url(url: &str) -> String {
    let Ok(mut parsed) = url::Url::parse(url) else {
        return "[unparsed-url]".to_string();
    };
    parsed.set_query(None);
    parsed.set_fragment(None);
    parsed.set_password(None).ok();
    parsed.set_username("").ok();
    parsed.to_string()
}

/// Strip control characters and ANSI sequences from text that will be drawn.
pub fn sanitize_terminal_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for next in chars.by_ref() {
                    if next.is_ascii_alphabetic() {
                        break;
                    }
                }
            } else if chars.peek() == Some(&']') {
                chars.next();
                for next in chars.by_ref() {
                    if next == '\u{7}' || next == '\u{1b}' {
                        break;
                    }
                }
            }
            continue;
        }
        if ch == '\n' || ch == '\t' {
            out.push(' ');
            continue;
        }
        if ch.is_control() {
            continue;
        }
        out.push(ch);
    }
    out
}

/// Trim and reject empty or oversized user text.
pub fn bounded_text(label: &str, value: &str, max: usize) -> Result<String, RoverError> {
    let cleaned = sanitize_terminal_text(value).trim().to_string();
    if cleaned.is_empty() {
        return Err(RoverError::InvalidInput(format!("{label} is empty")));
    }
    if cleaned.chars().count() > max {
        return Err(RoverError::InvalidInput(format!(
            "{label} is longer than {max} characters"
        )));
    }
    Ok(cleaned)
}

/// Whether `path` is a known everyday browser profile Rover must not claim.
pub fn is_everyday_browser_profile(path: &Path) -> bool {
    let value = path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    const MARKERS: &[&str] = &[
        "/library/application support/google/chrome",
        "/library/application support/brave",
        "/library/application support/microsoft edge",
        "/library/application support/chromium",
        "/library/application support/firefox",
        "/.config/google-chrome",
        "/.config/chromium",
        "/.config/brave",
        "/.config/microsoft-edge",
        "/.mozilla/firefox",
        "/appdata/local/google/chrome/user data",
        "/appdata/local/brave",
        "/appdata/local/microsoft/edge/user data",
        "/appdata/local/chromium/user data",
        "/appdata/roaming/mozilla/firefox",
    ];
    MARKERS.iter().any(|marker| value.contains(marker))
}

/// Refuse profile paths that would take over an everyday browser profile or a root directory.
pub fn validate_profile_dir(path: &Path) -> Result<(), RoverError> {
    if path.as_os_str().is_empty() {
        return Err(RoverError::ProfileRejected {
            path: path.to_path_buf(),
            reason: "the path is empty".into(),
        });
    }
    if path == Path::new("/") || path == Path::new("\\") {
        return Err(RoverError::ProfileRejected {
            path: path.to_path_buf(),
            reason: "the filesystem root is not a browser profile".into(),
        });
    }
    if is_everyday_browser_profile(path) {
        return Err(RoverError::ProfileRejected {
            path: path.to_path_buf(),
            reason: "Rover will not attach to an everyday browser profile. Choose a directory dedicated to Rover.".into(),
        });
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn drops_flags_that_weaken_the_browser() {
        let (kept, rejected) = partition_browser_args(&[
            "--disable-sync".into(),
            "--ignore-certificate-errors".into(),
            "--no-sandbox".into(),
            "--user-agent=rover".into(),
        ]);
        assert_eq!(kept, vec!["--disable-sync", "--user-agent=rover"]);
        assert_eq!(rejected.len(), 2);
    }

    #[test]
    fn rejects_non_loopback_control_urls() {
        assert!(ensure_loopback_ws("ws://127.0.0.1:9222/devtools/browser/abc").is_ok());
        assert!(ensure_loopback_ws("ws://localhost:9222/session").is_ok());
        assert!(ensure_loopback_ws("ws://10.0.0.8:9222/devtools/browser/abc").is_err());
        assert!(ensure_loopback_ws("http://127.0.0.1:9222/json").is_err());
    }

    #[test]
    fn redacts_queries_and_credentials() {
        let redacted = redact_url("https://user:secret@example.com/a?token=1#frag");
        assert_eq!(redacted, "https://example.com/a");
    }

    #[test]
    fn strips_terminal_escapes() {
        let cleaned = sanitize_terminal_text("hi\u{1b}[31mred\u{1b}[0m\nthere");
        assert_eq!(cleaned, "hired there");
    }

    #[test]
    fn recognizes_everyday_profiles() {
        assert!(is_everyday_browser_profile(Path::new(
            "/Users/me/Library/Application Support/Google/Chrome"
        )));
        assert!(!is_everyday_browser_profile(Path::new(
            "/Users/me/Library/Application Support/rover/profiles/chrome"
        )));
    }
}
