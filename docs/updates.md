# Browser updates

Rover drives a browser you installed. It does not ship one, and it never
downloads, installs, or replaces one. The browser list (`o`) shows what is
installed and how to update it.

## What the list shows

For each browser: its name, installed version, a status, and its path. The
selected row also shows how it was installed and the steps to update it.

| Status | Meaning |
| --- | --- |
| `not checked` | No check has run yet |
| `up to date` | The installed version is the newest stable |
| `update X available` | A newer version exists and Rover can give you a command or page for it |
| `update X available (manual)` | A newer version exists but Rover cannot tell how to update this install, so it gives general steps |
| `cannot check` | Rover has no version feed for this browser. It stays listed with update steps |
| `check failed` | The lookup failed. The reason is shown |

Keys: `c` checks, `y` copies the command, `u` opens the browser's own update
page in that browser.

## Network use

Reading versions and install sources looks only at your computer. `c` is the
only time Rover contacts a vendor, and only for browsers you have installed:

- Chrome: `versionhistory.googleapis.com`
- Firefox and Firefox ESR: `product-details.mozilla.org`

Requests use HTTPS, carry no cookies or account, and send the user agent
`rover-update-check`. A private session refuses the check before any request.
There are no checks at startup and no background polling.

## How the install is recognised

| System | Recognised | Shown |
| --- | --- | --- |
| macOS | Homebrew cask | `brew upgrade --cask [--greedy] <cask>` |
| macOS | Vendor install in an `.app` | Opens the browser's About page |
| Windows | winget | `winget upgrade --id <id> --exact` |
| Windows | Chocolatey | `choco upgrade <package>` |
| Windows | Vendor install under Program Files or AppData | Opens the browser's About page |
| Linux | apt | `sudo apt update && sudo apt install --only-upgrade <package>` |
| Linux | dnf | `sudo dnf upgrade <package>` |
| Linux | zypper | `sudo zypper update <package>` |
| Linux | pacman | `sudo pacman -Syu` |
| Linux | Flatpak | `flatpak update <app>` |
| Linux | Snap | `sudo snap refresh <name>` |

Anything else is shown as unknown with general steps. Rover does not guess a
command.

**Why `--greedy`.** Chrome, Firefox, Brave, and Edge update themselves, so
Homebrew treats their casks as up to date and skips them. `--greedy` makes
`brew upgrade` upgrade them anyway. Rover adds it for those casks and says why.

Homebrew is found by looking for the cask's record under the Caskroom of every
known prefix (`HOMEBREW_PREFIX`, `/opt/homebrew`, `/usr/local`, Linuxbrew), and
by following a symlink from the application into a Caskroom. A record alone
does not count when the application sits outside `/Applications`,
`~/Applications`, or a `--appdir` in `HOMEBREW_CASK_OPTS`, so a copy dragged
somewhere by hand is not mistaken for Homebrew's.

## Versions

macOS reads the bundle's `Info.plist` and falls back to `plutil`, then
`--version`. Windows reads the file's product version with PowerShell, because
starting a browser with `--version` there opens it. Linux runs `--version`.
Brave numbers releases differently from the Chromium it reports, so Rover shows
its version and does not compare the two.

After you update, press `c` again. If the running browser is older than the
installed one, the list says so; press Enter to reconnect.

## Layout

The code is under `src/browser/update/`:

- `product`: which browser a record is and facts about that product.
- `version`: parsing, ordering, reading the installed version.
- `source`: install-source detection.
- `feed`: vendor feeds, behind a `Feed` trait.
- `guidance`: the text and command for each install source. Pure.
- `system`: every file, environment, program, and clipboard access, behind a
  `System` trait so tests describe any operating system with a fake.
- `board`: the state behind the screen. Slow work runs on its own thread.

Adding a package manager means a variant in `InstallSource`, a detector in
`source`, and a case in `guidance`.

## Verification status

- macOS: unit tests, and a live run against the real Chrome feed.
- Windows and Linux: unit tests with scripted fakes of those systems, run on
  macOS. The platform-specific modules compile for
  `x86_64-pc-windows-msvc` and `x86_64-unknown-linux-gnu`. Nothing has run on a
  real Windows or Linux machine, so the `dpkg`, `rpm`, `pacman`, `winget`,
  PowerShell, and clipboard-tool invocations are unverified there.
- Brave, Edge, and Chromium have no feed, so their newest versions are not
  looked up.
