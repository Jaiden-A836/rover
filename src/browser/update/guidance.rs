//! What to tell the user to do about an update. Pure: the install source and
//! product go in, text and an optional command come out. Rover never runs the
//! command; it shows it and can copy it.

use crate::browser::update::Platform;
use crate::browser::update::product::Product;
use crate::browser::update::source::InstallSource;

/// The one concrete thing Rover can offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// A command to copy and run in a terminal.
    Command(String),
    /// The browser's own update page, which Rover can open in that browser.
    OpenAbout(String),
    /// Written instructions only.
    Instructions,
}

/// Advice for one installed browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guidance {
    /// What Rover can do for the user.
    pub action: Action,
    /// Lines to show, in order.
    pub lines: Vec<String>,
}

impl Guidance {
    /// Whether Rover can hand the user something to run or open, as opposed
    /// to only explaining what to do.
    pub fn facilitated(&self) -> bool {
        !matches!(self.action, Action::Instructions)
    }

    /// The command to copy, when there is one.
    pub fn command(&self) -> Option<&str> {
        match &self.action {
            Action::Command(command) => Some(command),
            _ => None,
        }
    }

    /// The page to open in the browser, when there is one.
    pub fn about_page(&self) -> Option<&str> {
        match &self.action {
            Action::OpenAbout(page) => Some(page),
            _ => None,
        }
    }
}

/// Choose the advice for a browser installed from `source`.
pub fn guide(platform: Platform, product: Product, source: &InstallSource) -> Guidance {
    let name = product.label();
    match source {
        InstallSource::Homebrew { token } => homebrew(name, token, product),
        InstallSource::Winget { id } => command(
            format!("winget upgrade --id {id} --exact"),
            vec![
                format!("{name} was installed with winget."),
                "Run this in a terminal. Some updates ask for administrator approval.".into(),
            ],
        ),
        InstallSource::Chocolatey { package } => command(
            format!("choco upgrade {package}"),
            vec![
                format!("{name} was installed with Chocolatey."),
                "Run this in a terminal opened as administrator.".into(),
            ],
        ),
        InstallSource::Apt { package } => command(
            format!("sudo apt update && sudo apt install --only-upgrade {package}"),
            vec![format!("{name} is the apt package {package}.")],
        ),
        InstallSource::Dnf { package } => command(
            format!("sudo dnf upgrade {package}"),
            vec![format!("{name} is the dnf package {package}.")],
        ),
        InstallSource::Zypper { package } => command(
            format!("sudo zypper update {package}"),
            vec![format!("{name} is the zypper package {package}.")],
        ),
        InstallSource::Pacman { package } => command(
            "sudo pacman -Syu".into(),
            vec![
                format!("{name} is the pacman package {package}."),
                "Arch does not support updating one package alone, so this updates the whole system."
                    .into(),
            ],
        ),
        InstallSource::Flatpak { app } => command(
            format!("flatpak update {app}"),
            vec![format!("{name} is the Flatpak {app}.")],
        ),
        InstallSource::Snap { name: snap } => command(
            format!("sudo snap refresh {snap}"),
            vec![format!(
                "{name} is the snap {snap}. Snaps also refresh themselves in the background."
            )],
        ),
        InstallSource::SelfUpdating => match product.about_page() {
            Some(page) => Guidance {
                action: Action::OpenAbout(page.into()),
                lines: vec![
                    format!("{name} updates itself."),
                    format!(
                        "Rover can open {page} in {name}, which checks for and applies the update."
                    ),
                    "Restart that browser when it asks.".into(),
                ],
            },
            None => unknown(platform, product),
        },
        InstallSource::Unknown => unknown(platform, product),
    }
}

fn command(command: String, mut lines: Vec<String>) -> Guidance {
    lines.push(command.clone());
    Guidance {
        action: Action::Command(command),
        lines,
    }
}

fn homebrew(name: &str, token: &str, product: Product) -> Guidance {
    // Homebrew skips a cask that updates itself unless asked not to.
    let greedy = product.brew_cask().is_some_and(|(_, auto)| auto) || token.contains("@");
    let flag = if greedy { " --greedy" } else { "" };
    let mut lines = vec![
        format!("{name} was installed with Homebrew (cask {token})."),
        "Run this in a terminal:".into(),
    ];
    let command = format!("brew upgrade --cask{flag} {token}");
    lines.push(command.clone());
    if greedy {
        lines.push(format!(
            "Why --greedy: {name} updates itself, so Homebrew treats the cask as up to date and \
             skips it. --greedy makes brew upgrade it anyway."
        ));
    }
    Guidance {
        action: Action::Command(command),
        lines,
    }
}

fn unknown(platform: Platform, product: Product) -> Guidance {
    let name = product.label();
    let mut lines = Vec::new();
    if product == Product::Safari {
        lines.push("Safari updates with macOS.".into());
        lines.push("Open System Settings, then General, then Software Update.".into());
        return Guidance {
            action: Action::Instructions,
            lines,
        };
    }
    lines.push(format!(
        "Rover could not tell how {name} was installed, so it will not guess a command."
    ));
    lines.push(format!(
        "Update {name} the way you installed it{}.",
        match platform {
            Platform::MacOs => ", or replace the application in /Applications",
            Platform::Windows => ", or run the vendor's installer again",
            Platform::Linux => ", or through your distribution's software tool",
        }
    ));
    if let Some(page) = product.download_page() {
        lines.push(format!("Latest downloads: {page}"));
    }
    if let Some(page) = product.about_page() {
        lines.push(format!(
            "Its About page ({page}) shows whether it can update itself."
        ));
    }
    Guidance {
        action: Action::Instructions,
        lines,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn brew(token: &str) -> InstallSource {
        InstallSource::Homebrew {
            token: token.into(),
        }
    }

    #[test]
    fn auto_updating_casks_get_greedy_and_the_reason() {
        for (product, token) in [
            (Product::Chrome, "google-chrome"),
            (Product::Firefox, "firefox"),
            (Product::Brave, "brave-browser"),
            (Product::Edge, "microsoft-edge"),
        ] {
            let g = guide(Platform::MacOs, product, &brew(token));
            assert_eq!(
                g.command(),
                Some(format!("brew upgrade --cask --greedy {token}").as_str())
            );
            assert!(
                g.lines.iter().any(|l| l.contains("Why --greedy")),
                "{token}"
            );
            assert!(g.facilitated());
        }
    }

    #[test]
    fn plain_casks_do_not_get_greedy() {
        let g = guide(Platform::MacOs, Product::Chromium, &brew("chromium"));
        assert_eq!(g.command(), Some("brew upgrade --cask chromium"));
        assert!(!g.lines.iter().any(|l| l.contains("greedy")));
    }

    #[test]
    fn linux_packages_give_the_right_commands() {
        let cases = [
            (
                InstallSource::Apt {
                    package: "google-chrome-stable".into(),
                },
                "sudo apt update && sudo apt install --only-upgrade google-chrome-stable",
            ),
            (
                InstallSource::Dnf {
                    package: "firefox".into(),
                },
                "sudo dnf upgrade firefox",
            ),
            (
                InstallSource::Zypper {
                    package: "MozillaFirefox".into(),
                },
                "sudo zypper update MozillaFirefox",
            ),
            (
                InstallSource::Pacman {
                    package: "firefox".into(),
                },
                "sudo pacman -Syu",
            ),
            (
                InstallSource::Flatpak {
                    app: "org.mozilla.firefox".into(),
                },
                "flatpak update org.mozilla.firefox",
            ),
            (
                InstallSource::Snap {
                    name: "firefox".into(),
                },
                "sudo snap refresh firefox",
            ),
        ];
        for (source, want) in cases {
            let g = guide(Platform::Linux, Product::Firefox, &source);
            assert_eq!(g.command(), Some(want), "{source:?}");
            assert!(
                g.lines
                    .iter()
                    .any(|line| Some(line.as_str()) == g.command()),
                "the command is shown"
            );
        }
        let g = guide(
            Platform::Linux,
            Product::Firefox,
            &InstallSource::Pacman {
                package: "firefox".into(),
            },
        );
        assert!(g.lines.iter().any(|l| l.contains("whole system")));
    }

    #[test]
    fn windows_packages_give_the_right_commands() {
        let g = guide(
            Platform::Windows,
            Product::Chrome,
            &InstallSource::Winget {
                id: "Google.Chrome".into(),
            },
        );
        assert_eq!(
            g.command(),
            Some("winget upgrade --id Google.Chrome --exact")
        );
        let g = guide(
            Platform::Windows,
            Product::Chrome,
            &InstallSource::Chocolatey {
                package: "googlechrome".into(),
            },
        );
        assert_eq!(g.command(), Some("choco upgrade googlechrome"));
    }

    #[test]
    fn self_updating_browsers_open_their_about_page() {
        let g = guide(
            Platform::MacOs,
            Product::Chrome,
            &InstallSource::SelfUpdating,
        );
        assert_eq!(g.about_page(), Some("chrome://settings/help"));
        assert!(g.command().is_none());
        assert!(g.facilitated());
        let g = guide(
            Platform::Windows,
            Product::Firefox,
            &InstallSource::SelfUpdating,
        );
        assert_eq!(g.about_page(), Some("about:preferences#general"));
    }

    #[test]
    fn unknown_source_gets_instructions_and_no_command() {
        for platform in [Platform::MacOs, Platform::Windows, Platform::Linux] {
            let g = guide(platform, Product::Firefox, &InstallSource::Unknown);
            assert_eq!(g.action, Action::Instructions);
            assert!(!g.facilitated());
            assert!(g.lines.iter().any(|l| l.contains("will not guess")));
            assert!(g.lines.iter().any(|l| l.contains("mozilla.org")));
        }
    }

    #[test]
    fn products_without_pages_still_get_advice() {
        let g = guide(Platform::MacOs, Product::Other, &InstallSource::Unknown);
        assert_eq!(g.action, Action::Instructions);
        assert!(!g.lines.is_empty());
        // Self-updating with no known page falls back to instructions.
        let g = guide(
            Platform::MacOs,
            Product::Other,
            &InstallSource::SelfUpdating,
        );
        assert_eq!(g.action, Action::Instructions);
        let g = guide(Platform::MacOs, Product::Safari, &InstallSource::Unknown);
        assert!(g.lines.iter().any(|l| l.contains("Software Update")));
    }
}
