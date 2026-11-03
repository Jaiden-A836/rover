//! Locate installed browsers without assuming one operating system layout.

use crate::browser::types::{BrowserFamily, BrowserRecord, BrowserSource};
use std::path::{Path, PathBuf};

/// Find browsers Rover knows how to recognize.
pub fn discover() -> Vec<BrowserRecord> {
    let mut found = Vec::new();
    for known in known_browsers() {
        if let Some(path) = first_existing(&known.paths) {
            found.push(record(known, path, BrowserSource::Discovered));
        }
    }
    for name in path_names() {
        if let Some(path) = search_path(name) {
            let family = BrowserFamily::from_name(name);
            if family == BrowserFamily::Unknown {
                continue;
            }
            let id = slug(name);
            if found
                .iter()
                .any(|browser| browser.executable == path || browser.id == id)
            {
                continue;
            }
            found.push(BrowserRecord {
                id,
                name: display_name(name),
                family,
                executable: path,
                profile_dir: None,
                extra_args: Vec::new(),
                source: BrowserSource::Discovered,
            });
        }
    }
    found.sort_by(|left, right| left.name.cmp(&right.name));
    found
}

/// The first Chromium-family browser, if one is installed.
pub fn first_chromium() -> Option<BrowserRecord> {
    discover()
        .into_iter()
        .find(|browser| browser.family == BrowserFamily::Chromium)
}

/// Build a manual record from an executable path.
pub fn manual(path: &Path) -> BrowserRecord {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("Browser")
        .to_string();
    let family = BrowserFamily::from_name(&name);
    BrowserRecord {
        id: format!("manual-{}", slug(&name)),
        name: display_name(&name),
        family,
        executable: path.to_path_buf(),
        profile_dir: None,
        extra_args: Vec::new(),
        source: BrowserSource::Manual,
    }
}

/// Merge discovered browsers with saved manual records.
///
/// Manual records replace a discovered browser with the same id.
pub fn merge(discovered: Vec<BrowserRecord>, manual: Vec<BrowserRecord>) -> Vec<BrowserRecord> {
    let mut browsers = discovered;
    for record in manual {
        if let Some(existing) = browsers.iter_mut().find(|browser| browser.id == record.id) {
            *existing = record;
        } else {
            browsers.push(record);
        }
    }
    browsers.sort_by(|left, right| left.name.cmp(&right.name));
    browsers
}

struct KnownBrowser {
    id: &'static str,
    name: &'static str,
    family: BrowserFamily,
    paths: Vec<PathBuf>,
}

fn known_browsers() -> Vec<KnownBrowser> {
    vec![
        known("brave", "Brave", BrowserFamily::Chromium, brave_paths()),
        known(
            "google-chrome",
            "Google Chrome",
            BrowserFamily::Chromium,
            chrome_paths(),
        ),
        known(
            "chromium",
            "Chromium",
            BrowserFamily::Chromium,
            chromium_paths(),
        ),
        known(
            "microsoft-edge",
            "Microsoft Edge",
            BrowserFamily::Chromium,
            edge_paths(),
        ),
        known(
            "firefox",
            "Firefox",
            BrowserFamily::Firefox,
            firefox_paths(),
        ),
        known("safari", "Safari", BrowserFamily::Safari, safari_paths()),
    ]
}

fn known(
    id: &'static str,
    name: &'static str,
    family: BrowserFamily,
    paths: Vec<PathBuf>,
) -> KnownBrowser {
    KnownBrowser {
        id,
        name,
        family,
        paths,
    }
}

fn record(known: KnownBrowser, path: PathBuf, source: BrowserSource) -> BrowserRecord {
    BrowserRecord {
        id: known.id.into(),
        name: known.name.into(),
        family: known.family,
        executable: path,
        profile_dir: None,
        extra_args: Vec::new(),
        source,
    }
}

fn first_existing(paths: &[PathBuf]) -> Option<PathBuf> {
    paths.iter().find(|path| path.is_file()).cloned()
}

fn search_path(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&paths) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            let with_exe = dir.join(format!("{name}.exe"));
            if with_exe.is_file() {
                return Some(with_exe);
            }
        }
    }
    None
}

fn path_names() -> &'static [&'static str] {
    &[
        "google-chrome",
        "google-chrome-stable",
        "chromium",
        "chromium-browser",
        "brave",
        "brave-browser",
        "microsoft-edge",
        "microsoft-edge-stable",
        "msedge",
        "firefox",
        "firefox-esr",
    ]
}

fn slug(name: &str) -> String {
    let mut slug = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if (ch == '-' || ch == '_' || ch.is_whitespace()) && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.trim_matches('-').to_string()
}

fn display_name(name: &str) -> String {
    match slug(name).as_str() {
        "brave" | "brave-browser" => "Brave".to_string(),
        "google-chrome" | "google-chrome-stable" => "Google Chrome".to_string(),
        "chromium" | "chromium-browser" => "Chromium".to_string(),
        "microsoft-edge" | "microsoft-edge-stable" | "msedge" => "Microsoft Edge".to_string(),
        "firefox" | "firefox-esr" => "Firefox".to_string(),
        "safari" => "Safari".to_string(),
        _ => name.to_string(),
    }
}

fn home() -> PathBuf {
    directories::BaseDirs::new()
        .map(|dirs| dirs.home_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(target_os = "macos")]
fn brave_paths() -> Vec<PathBuf> {
    vec![
        PathBuf::from("/Applications/Brave Browser.app/Contents/MacOS/Brave Browser"),
        home().join("Applications/Brave Browser.app/Contents/MacOS/Brave Browser"),
    ]
}

#[cfg(target_os = "macos")]
fn chrome_paths() -> Vec<PathBuf> {
    vec![
        PathBuf::from("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"),
        home().join("Applications/Google Chrome.app/Contents/MacOS/Google Chrome"),
    ]
}

#[cfg(target_os = "macos")]
fn chromium_paths() -> Vec<PathBuf> {
    vec![PathBuf::from(
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
    )]
}

#[cfg(target_os = "macos")]
fn edge_paths() -> Vec<PathBuf> {
    vec![PathBuf::from(
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    )]
}

#[cfg(target_os = "macos")]
fn firefox_paths() -> Vec<PathBuf> {
    vec![
        PathBuf::from("/Applications/Firefox.app/Contents/MacOS/firefox"),
        home().join("Applications/Firefox.app/Contents/MacOS/firefox"),
    ]
}

#[cfg(target_os = "macos")]
fn safari_paths() -> Vec<PathBuf> {
    vec![PathBuf::from(
        "/Applications/Safari.app/Contents/MacOS/Safari",
    )]
}

#[cfg(target_os = "linux")]
fn brave_paths() -> Vec<PathBuf> {
    vec![
        PathBuf::from("/usr/bin/brave-browser"),
        PathBuf::from("/usr/bin/brave"),
        PathBuf::from("/snap/bin/brave"),
    ]
}

#[cfg(target_os = "linux")]
fn chrome_paths() -> Vec<PathBuf> {
    vec![
        PathBuf::from("/usr/bin/google-chrome"),
        PathBuf::from("/usr/bin/google-chrome-stable"),
    ]
}

#[cfg(target_os = "linux")]
fn chromium_paths() -> Vec<PathBuf> {
    vec![
        PathBuf::from("/usr/bin/chromium"),
        PathBuf::from("/usr/bin/chromium-browser"),
    ]
}

#[cfg(target_os = "linux")]
fn edge_paths() -> Vec<PathBuf> {
    vec![
        PathBuf::from("/usr/bin/microsoft-edge"),
        PathBuf::from("/usr/bin/microsoft-edge-stable"),
    ]
}

#[cfg(target_os = "linux")]
fn firefox_paths() -> Vec<PathBuf> {
    vec![
        PathBuf::from("/usr/bin/firefox"),
        PathBuf::from("/usr/bin/firefox-esr"),
        PathBuf::from("/snap/bin/firefox"),
    ]
}

#[cfg(target_os = "linux")]
fn safari_paths() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(target_os = "windows")]
fn program_files() -> Vec<PathBuf> {
    ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(|key| std::env::var_os(key).map(PathBuf::from))
        .collect()
}

#[cfg(target_os = "windows")]
fn brave_paths() -> Vec<PathBuf> {
    program_files()
        .into_iter()
        .map(|root| root.join("BraveSoftware/Brave-Browser/Application/brave.exe"))
        .collect()
}

#[cfg(target_os = "windows")]
fn chrome_paths() -> Vec<PathBuf> {
    program_files()
        .into_iter()
        .map(|root| root.join("Google/Chrome/Application/chrome.exe"))
        .collect()
}

#[cfg(target_os = "windows")]
fn chromium_paths() -> Vec<PathBuf> {
    program_files()
        .into_iter()
        .map(|root| root.join("Chromium/Application/chrome.exe"))
        .collect()
}

#[cfg(target_os = "windows")]
fn edge_paths() -> Vec<PathBuf> {
    program_files()
        .into_iter()
        .map(|root| root.join("Microsoft/Edge/Application/msedge.exe"))
        .collect()
}

#[cfg(target_os = "windows")]
fn firefox_paths() -> Vec<PathBuf> {
    program_files()
        .into_iter()
        .map(|root| root.join("Mozilla Firefox/firefox.exe"))
        .collect()
}

#[cfg(target_os = "windows")]
fn safari_paths() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn brave_paths() -> Vec<PathBuf> {
    Vec::new()
}
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn chrome_paths() -> Vec<PathBuf> {
    Vec::new()
}
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn chromium_paths() -> Vec<PathBuf> {
    Vec::new()
}
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn edge_paths() -> Vec<PathBuf> {
    Vec::new()
}
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn firefox_paths() -> Vec<PathBuf> {
    Vec::new()
}
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn safari_paths() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn manual_record_uses_the_executable_name() {
        let record = manual(Path::new("/opt/firefox"));
        assert_eq!(record.family, BrowserFamily::Firefox);
        assert_eq!(record.source, BrowserSource::Manual);
    }
}
