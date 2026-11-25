//! How a browser was installed, worked out from where its executable lives
//! and which package manager owns it. Nothing here touches the network.

use crate::browser::update::Platform;
use crate::browser::update::product::Product;
use crate::browser::update::system::System;
use crate::browser::update::version::app_bundle;
use std::path::{Path, PathBuf};

/// How an installed browser gets its updates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallSource {
    /// A Homebrew cask.
    Homebrew {
        /// Cask name.
        token: String,
    },
    /// A winget package.
    Winget {
        /// Package id.
        id: String,
    },
    /// A Chocolatey package.
    Chocolatey {
        /// Package name.
        package: String,
    },
    /// A Debian package, updated with apt.
    Apt {
        /// Package name.
        package: String,
    },
    /// An RPM package, updated with dnf.
    Dnf {
        /// Package name.
        package: String,
    },
    /// An RPM package on an openSUSE system, updated with zypper.
    Zypper {
        /// Package name.
        package: String,
    },
    /// An Arch package, updated with pacman.
    Pacman {
        /// Package name.
        package: String,
    },
    /// A Flatpak application.
    Flatpak {
        /// Application id.
        app: String,
    },
    /// A snap.
    Snap {
        /// Snap name.
        name: String,
    },
    /// Installed without a package manager by a browser that updates itself.
    SelfUpdating,
    /// Rover cannot tell.
    Unknown,
}

impl InstallSource {
    /// A short label for the screen.
    pub fn label(&self) -> String {
        match self {
            Self::Homebrew { .. } => "Homebrew".into(),
            Self::Winget { .. } => "winget".into(),
            Self::Chocolatey { .. } => "Chocolatey".into(),
            Self::Apt { .. } => "apt".into(),
            Self::Dnf { .. } => "dnf".into(),
            Self::Zypper { .. } => "zypper".into(),
            Self::Pacman { .. } => "pacman".into(),
            Self::Flatpak { .. } => "Flatpak".into(),
            Self::Snap { .. } => "Snap".into(),
            Self::SelfUpdating => "its own updater".into(),
            Self::Unknown => "unknown".into(),
        }
    }
}

/// Work out how `executable` was installed.
pub fn detect(
    system: &dyn System,
    platform: Platform,
    product: Product,
    executable: &Path,
) -> InstallSource {
    let found = match platform {
        Platform::MacOs => homebrew(system, product, executable),
        Platform::Linux => linux(system, product, executable),
        Platform::Windows => windows(system, product),
    };
    if let Some(source) = found {
        return source;
    }
    if product.self_updates() && self_updating_location(platform, executable) {
        return InstallSource::SelfUpdating;
    }
    InstallSource::Unknown
}

/// Whether the executable sits where the vendor's own installer puts it.
fn self_updating_location(platform: Platform, executable: &Path) -> bool {
    match platform {
        Platform::MacOs => app_bundle(executable).is_some(),
        Platform::Windows => {
            let text = executable.to_string_lossy().to_ascii_lowercase();
            text.contains("program files") || text.contains("appdata")
        }
        // A Linux browser outside any package is a tarball or a build, and
        // nothing is known about how it updates.
        Platform::Linux => false,
    }
}

// ---- macOS: Homebrew -------------------------------------------------------

/// Homebrew prefixes to look in. The environment comes first, then the
/// standard places for Apple silicon, Intel and Linux installs.
fn brew_prefixes(system: &dyn System) -> Vec<PathBuf> {
    let mut prefixes = Vec::new();
    if let Some(prefix) = system.env("HOMEBREW_PREFIX") {
        prefixes.push(PathBuf::from(prefix));
    }
    if let Some(cellar) = system.env("HOMEBREW_CELLAR") {
        if let Some(parent) = Path::new(&cellar).parent() {
            prefixes.push(parent.to_path_buf());
        }
    }
    for fixed in ["/opt/homebrew", "/usr/local", "/home/linuxbrew/.linuxbrew"] {
        prefixes.push(PathBuf::from(fixed));
    }
    let mut seen: Vec<PathBuf> = Vec::new();
    for prefix in prefixes {
        if !seen.contains(&prefix) {
            seen.push(prefix);
        }
    }
    seen
}

/// Folders casks install applications into: the defaults plus any
/// `--appdir=` the user set through `HOMEBREW_CASK_OPTS`.
fn app_folders(system: &dyn System) -> Vec<PathBuf> {
    let mut folders = vec![PathBuf::from("/Applications")];
    if let Some(home) = system.home() {
        folders.push(home.join("Applications"));
    }
    if let Some(options) = system.env("HOMEBREW_CASK_OPTS") {
        for word in options.split_whitespace() {
            if let Some(dir) = word.strip_prefix("--appdir=") {
                let dir = dir.trim_matches(['"', '\'']);
                if !dir.is_empty() {
                    folders.push(PathBuf::from(dir));
                }
            }
        }
    }
    folders
}

fn homebrew(system: &dyn System, product: Product, executable: &Path) -> Option<InstallSource> {
    let (token, _) = product.brew_cask()?;
    let bundle = app_bundle(executable)?;
    let prefixes = brew_prefixes(system);
    // Older Homebrew linked the application out of the Caskroom, so a bundle
    // that resolves into one is Homebrew's whatever its name.
    for path in [Some(bundle.clone()), system.canonical(&bundle)]
        .into_iter()
        .flatten()
    {
        for prefix in &prefixes {
            if let Ok(rest) = path.strip_prefix(prefix.join("Caskroom")) {
                let name = rest.components().next()?.as_os_str().to_str()?;
                return Some(InstallSource::Homebrew { token: name.into() });
            }
        }
    }
    // Newer Homebrew copies the application into place and keeps a record in
    // the Caskroom. A record alone is not enough: a copy dragged somewhere
    // else by hand must not be mistaken for Homebrew's.
    let parent = bundle.parent()?;
    let in_app_folder = app_folders(system).iter().any(|folder| folder == parent);
    if !in_app_folder {
        return None;
    }
    prefixes
        .iter()
        .map(|prefix| prefix.join("Caskroom").join(token))
        .any(|dir| system.is_dir(&dir) && !system.read_dir(&dir).is_empty())
        .then(|| InstallSource::Homebrew {
            token: token.into(),
        })
}

// ---- Linux: Flatpak, Snap and distribution packages --------------------------

fn linux(system: &dyn System, _product: Product, executable: &Path) -> Option<InstallSource> {
    let canonical = system.canonical(executable);
    let paths: Vec<&Path> = std::iter::once(executable)
        .chain(canonical.as_deref())
        .collect();
    for path in &paths {
        if let Some(app) = flatpak_app(path) {
            return Some(InstallSource::Flatpak { app });
        }
        if let Some(name) = snap_name(path) {
            return Some(InstallSource::Snap { name });
        }
    }
    let hint = distribution(system);
    for path in paths {
        let Some(path) = path.to_str() else { continue };
        if let Some(source) = owning_package(system, &hint, path) {
            return Some(source);
        }
    }
    None
}

/// A path as `/`-separated parts, whatever separator the host uses.
fn parts(path: &Path) -> Vec<String> {
    path.to_string_lossy()
        .replace('\\', "/")
        .split('/')
        .filter(|part| !part.is_empty())
        .map(String::from)
        .collect()
}

/// The Flatpak application id in a path under a Flatpak exports or app folder.
fn flatpak_app(path: &Path) -> Option<String> {
    let parts = parts(path);
    let index = parts.iter().position(|part| part == "flatpak")?;
    match &parts[index + 1..] {
        [kind, rest @ ..] if kind == "exports" => match rest {
            [bin, id, ..] if bin == "bin" && id.contains('.') => Some(id.clone()),
            _ => None,
        },
        [kind, id, ..] if kind == "app" && id.contains('.') => Some(id.clone()),
        _ => None,
    }
}

/// The snap name for a path under `/snap` or `/var/lib/snapd/snap`.
fn snap_name(path: &Path) -> Option<String> {
    let parts = parts(path);
    let rest: &[String] = match parts.as_slice() {
        [snap, rest @ ..] if snap == "snap" => rest,
        [var, lib, snapd, snap, rest @ ..]
            if var == "var" && lib == "lib" && snapd == "snapd" && snap == "snap" =>
        {
            rest
        }
        _ => return None,
    };
    match rest {
        [bin, name, ..] if bin == "bin" => Some(name.clone()),
        [name, ..] if name != "bin" => Some(name.clone()),
        _ => None,
    }
}

/// Which family of package tools the distribution uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Debian,
    Fedora,
    Suse,
    Arch,
    Other,
}

fn distribution(system: &dyn System) -> Family {
    let Some(text) = system.read_to_string(Path::new("/etc/os-release")) else {
        return Family::Other;
    };
    let mut words = Vec::new();
    for line in text.lines() {
        for key in ["ID=", "ID_LIKE="] {
            if let Some(value) = line.strip_prefix(key) {
                words.extend(
                    value
                        .trim_matches('"')
                        .split_whitespace()
                        .map(str::to_ascii_lowercase),
                );
            }
        }
    }
    let has = |names: &[&str]| words.iter().any(|word| names.contains(&word.as_str()));
    if has(&["debian", "ubuntu"]) {
        Family::Debian
    } else if has(&["suse", "opensuse", "sles"]) {
        Family::Suse
    } else if has(&["fedora", "rhel", "centos"]) {
        Family::Fedora
    } else if has(&["arch"]) {
        Family::Arch
    } else {
        Family::Other
    }
}

/// Ask the package databases which package owns a file.
fn owning_package(system: &dyn System, family: &Family, path: &str) -> Option<InstallSource> {
    let order: &[Family] = match family {
        Family::Debian => &[Family::Debian],
        Family::Fedora => &[Family::Fedora],
        Family::Suse => &[Family::Suse],
        Family::Arch => &[Family::Arch],
        Family::Other => &[Family::Debian, Family::Fedora, Family::Arch],
    };
    for kind in order {
        let source = match kind {
            Family::Debian => system
                .run("dpkg", &["-S", path])
                .as_deref()
                .and_then(parse_dpkg)
                .map(|package| InstallSource::Apt { package }),
            Family::Fedora | Family::Suse => system
                .run("rpm", &["-qf", "--qf", "%{NAME}", path])
                .as_deref()
                .and_then(parse_name)
                .map(|package| {
                    if *kind == Family::Suse {
                        InstallSource::Zypper { package }
                    } else {
                        InstallSource::Dnf { package }
                    }
                }),
            Family::Arch => system
                .run("pacman", &["-Qoq", path])
                .as_deref()
                .and_then(parse_name)
                .map(|package| InstallSource::Pacman { package }),
            Family::Other => None,
        };
        if source.is_some() {
            return source;
        }
    }
    None
}

/// `dpkg -S` prints `package[:arch]: /path`. Diversions and errors are ignored.
fn parse_dpkg(output: &str) -> Option<String> {
    let line = output.lines().find(|line| !line.starts_with("diversion"))?;
    let (names, owned) = line.split_once(": ")?;
    if !owned.trim_start().starts_with('/') {
        return None;
    }
    // A file owned by several packages lists them as "a, b".
    let first = names.split(',').next()?.trim();
    parse_name(first.split(':').next()?)
}

/// A single package name on one line, and nothing odd.
fn parse_name(output: &str) -> Option<String> {
    let name = output.lines().next()?.trim();
    let valid = !name.is_empty()
        && name.len() < 128
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+' | '@'));
    valid.then(|| name.to_string())
}

// ---- Windows: winget and Chocolatey ------------------------------------------

fn windows(system: &dyn System, product: Product) -> Option<InstallSource> {
    if let Some(package) = chocolatey_package(system, product) {
        return Some(InstallSource::Chocolatey { package });
    }
    let id = product.winget_id()?;
    let output = system.run(
        "winget",
        &[
            "list",
            "--id",
            id,
            "--exact",
            "--accept-source-agreements",
            "--disable-interactivity",
        ],
    )?;
    winget_lists(&output, id).then(|| InstallSource::Winget { id: id.into() })
}

/// A Chocolatey package folder for this product, when Chocolatey is present.
fn chocolatey_package(system: &dyn System, product: Product) -> Option<String> {
    let root = system
        .env("ChocolateyInstall")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData\chocolatey"));
    let lib = root.join("lib");
    product
        .choco_names()
        .iter()
        .find(|name| system.is_dir(&lib.join(name)))
        .map(|name| (*name).to_string())
}

/// Whether `winget list` shows `id` as a package from the winget source.
/// Only that source can be upgraded by id; an entry with no source cannot.
fn winget_lists(output: &str, id: &str) -> bool {
    output.lines().any(|line| {
        let mut words = line.split_whitespace();
        words.any(|word| word.eq_ignore_ascii_case(id))
            && line.split_whitespace().any(|word| word == "winget")
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::browser::update::system::FakeSystem;

    const CHROME_EXE: &str = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";

    fn detect_mac(sys: &FakeSystem, product: Product, exe: &str) -> InstallSource {
        detect(sys, Platform::MacOs, product, Path::new(exe))
    }

    #[test]
    fn homebrew_cask_in_applications_is_found() {
        let sys = FakeSystem::default()
            .home("/Users/me")
            .file(
                "/opt/homebrew/Caskroom/google-chrome/131.0.6778.86/.metadata/x",
                "",
            )
            .file(CHROME_EXE, "");
        assert_eq!(
            detect_mac(&sys, Product::Chrome, CHROME_EXE),
            InstallSource::Homebrew {
                token: "google-chrome".into()
            }
        );
    }

    #[test]
    fn homebrew_intel_and_custom_prefixes_are_found() {
        let sys = FakeSystem::default()
            .file("/usr/local/Caskroom/firefox/131.0/x", "")
            .file("/Applications/Firefox.app/Contents/MacOS/firefox", "");
        assert!(matches!(
            detect_mac(
                &sys,
                Product::Firefox,
                "/Applications/Firefox.app/Contents/MacOS/firefox"
            ),
            InstallSource::Homebrew { .. }
        ));
        let sys = FakeSystem::default()
            .var("HOMEBREW_PREFIX", "/Users/me/brew")
            .file("/Users/me/brew/Caskroom/firefox/131.0/x", "")
            .file("/Applications/Firefox.app/Contents/MacOS/firefox", "");
        assert!(matches!(
            detect_mac(
                &sys,
                Product::Firefox,
                "/Applications/Firefox.app/Contents/MacOS/firefox"
            ),
            InstallSource::Homebrew { .. }
        ));
        let sys = FakeSystem::default()
            .var("HOMEBREW_CELLAR", "/data/brew/Cellar")
            .file("/data/brew/Caskroom/firefox/131.0/x", "");
        assert_eq!(brew_prefixes(&sys)[0], PathBuf::from("/data/brew"));
        assert!(matches!(
            detect_mac(
                &sys,
                Product::Firefox,
                "/Applications/Firefox.app/Contents/MacOS/firefox"
            ),
            InstallSource::Homebrew { .. }
        ));
    }

    #[test]
    fn symlink_into_the_caskroom_is_homebrew_even_in_another_folder() {
        let sys = FakeSystem::default()
            .file("/opt/homebrew/Caskroom/brave-browser/1.73/Brave Browser.app/Contents/MacOS/Brave Browser", "")
            .link(
                "/Users/me/Apps/Brave Browser.app",
                "/opt/homebrew/Caskroom/brave-browser/1.73/Brave Browser.app",
            );
        assert_eq!(
            detect_mac(
                &sys,
                Product::Brave,
                "/Users/me/Apps/Brave Browser.app/Contents/MacOS/Brave Browser"
            ),
            InstallSource::Homebrew {
                token: "brave-browser".into()
            }
        );
    }

    #[test]
    fn custom_appdir_is_respected() {
        let sys = FakeSystem::default()
            .var(
                "HOMEBREW_CASK_OPTS",
                "--no-quarantine --appdir=/Users/me/Apps",
            )
            .file("/opt/homebrew/Caskroom/firefox/131.0/x", "");
        assert!(matches!(
            detect_mac(
                &sys,
                Product::Firefox,
                "/Users/me/Apps/Firefox.app/Contents/MacOS/firefox"
            ),
            InstallSource::Homebrew { .. }
        ));
    }

    #[test]
    fn manual_copy_with_a_stale_caskroom_record_is_not_homebrew() {
        let sys = FakeSystem::default().file("/opt/homebrew/Caskroom/google-chrome/131.0/x", "");
        let exe = "/Users/me/Downloads/Google Chrome.app/Contents/MacOS/Google Chrome";
        assert_eq!(
            detect_mac(&sys, Product::Chrome, exe),
            InstallSource::SelfUpdating
        );
    }

    #[test]
    fn empty_caskroom_folder_does_not_count() {
        let sys = FakeSystem::default().dir("/opt/homebrew/Caskroom/google-chrome");
        assert_eq!(
            detect_mac(&sys, Product::Chrome, CHROME_EXE),
            InstallSource::SelfUpdating
        );
    }

    #[test]
    fn mac_without_homebrew_is_self_updating_or_unknown() {
        let sys = FakeSystem::default();
        assert_eq!(
            detect_mac(&sys, Product::Chrome, CHROME_EXE),
            InstallSource::SelfUpdating
        );
        assert_eq!(
            detect_mac(
                &sys,
                Product::Chromium,
                "/Applications/Chromium.app/Contents/MacOS/Chromium"
            ),
            InstallSource::Unknown
        );
        assert_eq!(
            detect_mac(&sys, Product::Other, "/opt/odd"),
            InstallSource::Unknown
        );
        assert_eq!(
            detect_mac(
                &sys,
                Product::Safari,
                "/Applications/Safari.app/Contents/MacOS/Safari"
            ),
            InstallSource::Unknown
        );
    }

    fn detect_linux(sys: &FakeSystem, product: Product, exe: &str) -> InstallSource {
        detect(sys, Platform::Linux, product, Path::new(exe))
    }

    #[test]
    fn debian_package_is_found_with_dpkg() {
        let sys = FakeSystem::default()
            .file("/etc/os-release", "ID=ubuntu\nID_LIKE=debian\n")
            .file("/usr/bin/google-chrome-stable", "")
            .program(
                "dpkg -S /usr/bin/google-chrome-stable",
                "google-chrome-stable: /usr/bin/google-chrome-stable\n",
            );
        assert_eq!(
            detect_linux(&sys, Product::Chrome, "/usr/bin/google-chrome-stable"),
            InstallSource::Apt {
                package: "google-chrome-stable".into()
            }
        );
    }

    #[test]
    fn symlinked_executable_asks_about_the_resolved_path() {
        let sys = FakeSystem::default()
            .file("/etc/os-release", "ID=debian\n")
            .file("/usr/lib/firefox-esr/firefox-esr", "")
            .link("/usr/bin/firefox-esr", "/usr/lib/firefox-esr/firefox-esr")
            .program(
                "dpkg -S /usr/lib/firefox-esr/firefox-esr",
                "firefox-esr:amd64: /usr/lib/firefox-esr/firefox-esr\n",
            );
        assert_eq!(
            detect_linux(&sys, Product::FirefoxEsr, "/usr/bin/firefox-esr"),
            InstallSource::Apt {
                package: "firefox-esr".into()
            }
        );
    }

    #[test]
    fn fedora_suse_and_arch_use_their_own_tools() {
        let sys = FakeSystem::default()
            .file("/etc/os-release", "ID=fedora\n")
            .file("/usr/bin/firefox", "")
            .program("rpm -qf --qf %{NAME} /usr/bin/firefox", "firefox");
        assert_eq!(
            detect_linux(&sys, Product::Firefox, "/usr/bin/firefox"),
            InstallSource::Dnf {
                package: "firefox".into()
            }
        );
        let sys = FakeSystem::default()
            .file(
                "/etc/os-release",
                "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n",
            )
            .file("/usr/bin/firefox", "")
            .program("rpm -qf --qf %{NAME} /usr/bin/firefox", "MozillaFirefox");
        assert_eq!(
            detect_linux(&sys, Product::Firefox, "/usr/bin/firefox"),
            InstallSource::Zypper {
                package: "MozillaFirefox".into()
            }
        );
        let sys = FakeSystem::default()
            .file("/etc/os-release", "ID=endeavouros\nID_LIKE=arch\n")
            .file("/usr/bin/firefox", "")
            .program("pacman -Qoq /usr/bin/firefox", "firefox\n");
        assert_eq!(
            detect_linux(&sys, Product::Firefox, "/usr/bin/firefox"),
            InstallSource::Pacman {
                package: "firefox".into()
            }
        );
    }

    #[test]
    fn unknown_distribution_tries_each_tool() {
        let sys = FakeSystem::default()
            .file("/usr/bin/chromium", "")
            .program("pacman -Qoq /usr/bin/chromium", "chromium\n");
        assert_eq!(
            detect_linux(&sys, Product::Chromium, "/usr/bin/chromium"),
            InstallSource::Pacman {
                package: "chromium".into()
            }
        );
    }

    #[test]
    fn snap_and_flatpak_are_found_from_paths() {
        let sys = FakeSystem::default().file("/snap/bin/firefox", "");
        assert_eq!(
            detect_linux(&sys, Product::Firefox, "/snap/bin/firefox"),
            InstallSource::Snap {
                name: "firefox".into()
            }
        );
        let sys = FakeSystem::default()
            .file("/snap/chromium/current/usr/lib/chromium-browser/chrome", "");
        assert_eq!(
            detect_linux(
                &sys,
                Product::Chromium,
                "/snap/chromium/current/usr/lib/chromium-browser/chrome"
            ),
            InstallSource::Snap {
                name: "chromium".into()
            }
        );
        let sys =
            FakeSystem::default().file("/var/lib/flatpak/exports/bin/org.mozilla.firefox", "");
        assert_eq!(
            detect_linux(
                &sys,
                Product::Firefox,
                "/var/lib/flatpak/exports/bin/org.mozilla.firefox"
            ),
            InstallSource::Flatpak {
                app: "org.mozilla.firefox".into()
            }
        );
        let sys = FakeSystem::default().file(
            "/home/me/.local/share/flatpak/app/com.google.Chrome/x86_64/stable/active/files/chrome",
            "",
        );
        assert_eq!(
            detect_linux(
                &sys,
                Product::Chrome,
                "/home/me/.local/share/flatpak/app/com.google.Chrome/x86_64/stable/active/files/chrome"
            ),
            InstallSource::Flatpak {
                app: "com.google.Chrome".into()
            }
        );
    }

    #[test]
    fn linux_tarball_is_unknown() {
        let sys = FakeSystem::default()
            .file("/etc/os-release", "ID=ubuntu\n")
            .file("/home/me/firefox/firefox", "");
        assert_eq!(
            detect_linux(&sys, Product::Firefox, "/home/me/firefox/firefox"),
            InstallSource::Unknown
        );
    }

    #[test]
    fn package_output_is_parsed_defensively() {
        assert_eq!(parse_dpkg("a, b: /usr/bin/x\n").as_deref(), Some("a"));
        assert_eq!(
            parse_dpkg("dpkg-query: no path found matching pattern /x\n"),
            None
        );
        assert_eq!(parse_dpkg("diversion by x from: /y\n"), None);
        assert_eq!(parse_dpkg(""), None);
        assert_eq!(parse_name("two words"), None);
        assert_eq!(parse_name("").as_deref(), None);
        assert_eq!(parse_name("lib.name+x\n").as_deref(), Some("lib.name+x"));
    }

    fn detect_windows(sys: &FakeSystem, product: Product, exe: &str) -> InstallSource {
        detect(sys, Platform::Windows, product, Path::new(exe))
    }

    const WIN_CHROME: &str = r"C:\Program Files\Google\Chrome\Application\chrome.exe";

    #[test]
    fn chocolatey_folder_is_found() {
        let sys = FakeSystem::default()
            .var("ChocolateyInstall", r"D:\choco")
            .dir(
                &PathBuf::from(r"D:\choco")
                    .join("lib")
                    .join("googlechrome")
                    .to_string_lossy(),
            );
        assert_eq!(
            detect_windows(&sys, Product::Chrome, WIN_CHROME),
            InstallSource::Chocolatey {
                package: "googlechrome".into()
            }
        );
    }

    #[test]
    fn winget_listing_must_name_the_winget_source() {
        let listed = "Name           Id            Version       Available Source\n\
                      ------------------------------------------------------\n\
                      Google Chrome  Google.Chrome 131.0.6778.86 132.0.1   winget\n";
        let sys = FakeSystem::default().program(
            "winget list --id Google.Chrome --exact --accept-source-agreements --disable-interactivity",
            listed,
        );
        assert_eq!(
            detect_windows(&sys, Product::Chrome, WIN_CHROME),
            InstallSource::Winget {
                id: "Google.Chrome".into()
            }
        );
        // Installed outside winget: the row has no source, so winget cannot upgrade it by id.
        let unmanaged = "Name Id Version\n----\nGoogle Chrome Google.Chrome 131.0.6778.86\n";
        let sys = FakeSystem::default().program(
            "winget list --id Google.Chrome --exact --accept-source-agreements --disable-interactivity",
            unmanaged,
        );
        assert_eq!(
            detect_windows(&sys, Product::Chrome, WIN_CHROME),
            InstallSource::SelfUpdating
        );
    }

    #[test]
    fn windows_without_a_manager() {
        let sys = FakeSystem::default();
        assert_eq!(
            detect_windows(&sys, Product::Chrome, WIN_CHROME),
            InstallSource::SelfUpdating
        );
        assert_eq!(
            detect_windows(
                &sys,
                Product::Firefox,
                r"C:\Users\me\AppData\Local\Mozilla Firefox\firefox.exe"
            ),
            InstallSource::SelfUpdating
        );
        assert_eq!(
            detect_windows(&sys, Product::Firefox, r"D:\tools\firefox\firefox.exe"),
            InstallSource::Unknown
        );
        assert_eq!(
            detect_windows(&sys, Product::Other, r"D:\odd.exe"),
            InstallSource::Unknown
        );
    }
}
