//! Browser version numbers: parsing, ordering, and reading the installed one.

use crate::browser::update::Platform;
use crate::browser::update::product::Product;
use crate::browser::update::system::System;
use std::cmp::Ordering;
use std::fmt;
use std::path::{Path, PathBuf};

/// A dotted version such as `131.0.6778.86`.
#[derive(Debug, Clone)]
pub struct Version {
    parts: Vec<u64>,
}

impl Version {
    /// Parse the first dotted number in `text`. A leading `v` and trailing
    /// letters such as `esr` are ignored.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().trim_start_matches(['v', 'V']);
        let mut parts = Vec::new();
        let mut rest = text;
        loop {
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            if digits.is_empty() || digits.len() > 9 {
                return None;
            }
            parts.push(digits.parse().ok()?);
            rest = &rest[digits.len()..];
            match rest.strip_prefix('.') {
                Some(next) if next.starts_with(|c: char| c.is_ascii_digit()) => rest = next,
                _ => break,
            }
        }
        (parts.len() >= 2 || text.chars().all(|c| c.is_ascii_digit())).then_some(Self { parts })
    }

    /// Find the first version-looking word in a program's output, such as
    /// `Google Chrome 131.0.6778.86` or `Mozilla Firefox 128.3.1esr`.
    pub fn from_output(output: &str) -> Option<Self> {
        output
            .split_whitespace()
            .find(|word| word.starts_with(|c: char| c.is_ascii_digit()) && word.contains('.'))
            .and_then(Self::parse)
    }

    /// Read `CFBundleShortVersionString` from the text of an XML `Info.plist`.
    pub fn from_plist(xml: &str) -> Option<Self> {
        let key = xml.find("<key>CFBundleShortVersionString</key>")?;
        let rest = &xml[key..];
        let start = rest.find("<string>")? + "<string>".len();
        let end = rest[start..].find("</string>")?;
        Self::parse(&rest[start..start + end])
    }

    /// The first number, which is how browsers name a release line.
    pub fn major(&self) -> u64 {
        self.parts.first().copied().unwrap_or(0)
    }
}

impl PartialEq for Version {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Version {}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        let len = self.parts.len().max(other.parts.len());
        for index in 0..len {
            let left = self.parts.get(index).copied().unwrap_or(0);
            let right = other.parts.get(index).copied().unwrap_or(0);
            match left.cmp(&right) {
                Ordering::Equal => {}
                other => return other,
            }
        }
        Ordering::Equal
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text: Vec<String> = self.parts.iter().map(u64::to_string).collect();
        f.write_str(&text.join("."))
    }
}

/// The `.app` bundle that contains a macOS executable, if any.
pub fn app_bundle(executable: &Path) -> Option<PathBuf> {
    executable
        .ancestors()
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        })
        .last()
        .map(Path::to_path_buf)
}

/// Read the installed version of a browser without opening a window.
///
/// macOS reads the bundle's `Info.plist`. Windows reads the file's version
/// resource, because running a browser there with `--version` opens it. Linux
/// asks the executable.
pub fn installed(
    system: &dyn System,
    platform: Platform,
    _product: Product,
    executable: &Path,
) -> Option<Version> {
    match platform {
        Platform::MacOs => mac_version(system, executable),
        Platform::Windows => {
            let script = powershell_script(executable)?;
            system
                .run(
                    "powershell",
                    &["-NoProfile", "-NonInteractive", "-Command", &script],
                )
                .as_deref()
                .and_then(Version::from_output_or_parse)
        }
        Platform::Linux => {
            let exe = executable.to_str()?;
            system
                .run(exe, &["--version"])
                .as_deref()
                .and_then(Version::from_output)
        }
    }
}

impl Version {
    fn from_output_or_parse(output: &str) -> Option<Self> {
        Self::from_output(output).or_else(|| Self::parse(output))
    }
}

fn mac_version(system: &dyn System, executable: &Path) -> Option<Version> {
    if let Some(bundle) = app_bundle(executable) {
        let plist = bundle.join("Contents").join("Info.plist");
        if let Some(version) = system
            .read_to_string(&plist)
            .as_deref()
            .and_then(Version::from_plist)
        {
            return Some(version);
        }
        // A binary property list is not text; plutil reads either kind.
        let path = plist.to_str()?;
        if let Some(version) = system
            .run(
                "plutil",
                &[
                    "-extract",
                    "CFBundleShortVersionString",
                    "raw",
                    "-o",
                    "-",
                    path,
                ],
            )
            .as_deref()
            .and_then(Version::parse)
        {
            return Some(version);
        }
    }
    let exe = executable.to_str()?;
    system
        .run(exe, &["--version"])
        .as_deref()
        .and_then(Version::from_output)
}

/// A PowerShell command that prints a file's product version. The path is
/// single-quoted, so a quote inside it is doubled.
fn powershell_script(executable: &Path) -> Option<String> {
    let path = executable.to_str()?;
    Some(format!(
        "(Get-Item -LiteralPath '{}').VersionInfo.ProductVersion",
        path.replace('\'', "''")
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn quotes_windows_paths() {
        let script = powershell_script(Path::new("C:\\Users\\O'Neil\\chrome.exe")).unwrap();
        assert!(script.contains("O''Neil"));
        assert!(script.starts_with("(Get-Item -LiteralPath 'C:"));
    }

    #[test]
    fn parses_versions() {
        assert_eq!(
            Version::parse("131.0.6778.86").unwrap().to_string(),
            "131.0.6778.86"
        );
        assert_eq!(Version::parse("v1.73.101").unwrap().to_string(), "1.73.101");
        assert_eq!(Version::parse("128.3.1esr").unwrap().to_string(), "128.3.1");
        assert_eq!(Version::parse("  131.0.2\n").unwrap().major(), 131);
        assert!(Version::parse("").is_none());
        assert!(Version::parse("abc").is_none());
        assert!(Version::parse("1.x").is_none());
        assert_eq!(Version::parse("5").unwrap().major(), 5);
        assert!(Version::parse("99999999999.1").is_none());
    }

    #[test]
    fn orders_numerically_not_textually() {
        let a = Version::parse("131.0.6778.9").unwrap();
        let b = Version::parse("131.0.6778.86").unwrap();
        assert!(a < b);
        assert!(Version::parse("9.0").unwrap() < Version::parse("10.0").unwrap());
        assert_eq!(
            Version::parse("131.0").unwrap(),
            Version::parse("131.0.0").unwrap()
        );
        assert!(Version::parse("131.0.1").unwrap() > Version::parse("131.0").unwrap());
    }

    #[test]
    fn finds_versions_in_program_output() {
        let cases = [
            ("Google Chrome 131.0.6778.86 \n", "131.0.6778.86"),
            ("Mozilla Firefox 128.3.1esr", "128.3.1"),
            (
                "Chromium 131.0.6778.85 built on Debian GNU/Linux 12",
                "131.0.6778.85",
            ),
            ("Brave Browser 131.1.73.101", "131.1.73.101"),
            ("Microsoft Edge 131.0.2903.51 ", "131.0.2903.51"),
        ];
        for (output, want) in cases {
            assert_eq!(Version::from_output(output).unwrap().to_string(), want);
        }
        assert!(Version::from_output("no version here").is_none());
        assert!(Version::from_output("").is_none());
    }

    #[test]
    fn reads_the_plist_version() {
        let xml = r#"<?xml version="1.0"?><plist><dict>
            <key>CFBundleVersion</key><string>6778.86</string>
            <key>CFBundleShortVersionString</key>
            <string>131.0.6778.86</string>
            </dict></plist>"#;
        assert_eq!(
            Version::from_plist(xml).unwrap().to_string(),
            "131.0.6778.86"
        );
        assert!(Version::from_plist("<plist></plist>").is_none());
        assert!(Version::from_plist("bplist00\u{1}\u{2}").is_none());
        assert!(Version::from_plist("<key>CFBundleShortVersionString</key>").is_none());
    }

    #[test]
    fn finds_the_outermost_bundle() {
        let exe = Path::new("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome");
        assert_eq!(
            app_bundle(exe).unwrap(),
            PathBuf::from("/Applications/Google Chrome.app")
        );
        assert!(app_bundle(Path::new("/usr/bin/firefox")).is_none());
    }
}
