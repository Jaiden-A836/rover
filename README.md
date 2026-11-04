# Rover

Rover is a lightweight terminal browser. It draws the interface. The browser you already trust loads the web.

Rover does not ship a rendering engine, a JavaScript engine, or its own TLS stack. It starts a dedicated profile in Brave, Chrome, Chromium, Edge, or Firefox and talks to that browser on a loopback port. You update the browser on your own schedule. Rover does not have to ship an engine update for you to get a browser security fix.

## Features

- Terminal interface with keyboard and mouse support.
- Browser choice, discovery, and a manually added executable.
- Tabs, location bar, search, back, forward, reload, and stop.
- Text extracted from the live page after the browser has run its scripts.
- Links, fields, and buttons.
- Screenshot view and an optional native browser window.
- Local bookmarks, history, and download records.
- Compact settings.
- One-file export and import of Rover's own data.

Rover does not include a password manager, an account system, telemetry, ads, or an extension store.

## Use Rover

1. Install a browser you want Rover to launch: Brave, Google Chrome, Chromium, Microsoft Edge, or Firefox.
2. From this repository, build the program:

```bash
cargo build --release
```

3. See which browsers Rover can find:

```bash
./target/release/rover --list-browsers
```

Each line is `id`, family, name, and executable path.

4. Start Rover:

```bash
./target/release/rover
```

Choose a listed id or name with `--browser brave` (or `google-chrome`, `firefox`, and so on). A data directory override is `--data-dir /path/to/rover-data`.

5. Add a browser that was not discovered. Press `o` to open the browser list, press `a`, and enter the full path to the executable. Examples:

```text
/Applications/Brave Browser.app/Contents/MacOS/Brave Browser
/usr/bin/firefox
C:\Program Files\Google\Chrome\Application\chrome.exe
```

Press Enter on that row to connect. Rover starts a profile it owns under its data directory. It does not attach to a browser you already have open, and it refuses everyday Chrome, Brave, Edge, and Firefox profile folders. Press `p` on a row only when you want a different dedicated profile directory.

6. Open a page. Press `ctrl+l`, type a URL or a search, and press Enter. `j` and `k` move between links and fields. Enter activates the selection. `ctrl+enter` opens a link in a new tab.

7. Press `?` for every shortcut and `q` to quit.

`./target/release/rover --check-browser` launches the selected browser, opens a local test page, prints the version, and exits. That checks the connection without staying in the interface.

## Support

| Target | Status |
| --- | --- |
| macOS | Exercised on this project. Brave opened a local page through the Chrome DevTools Protocol. |
| Linux | Implemented with the usual executable locations and `xdg-open`. Not run here. |
| Windows | Implemented with per-user and Program Files locations and `taskkill` for the process tree. Not run here. |
| Brave, Google Chrome, Chromium, Microsoft Edge | One Chromium adapter. Brave was launched and checked. The others use the same protocol and were not launched separately here. |
| Firefox | WebDriver BiDi adapter, no separate driver. Firefox was not installed here, so this adapter is unverified. |
| Safari | Listed when it is installed, and not controllable. WebKit does not expose a supported local control protocol for this design. |

A normal terminal is enough. `NO_COLOR` turns colors off. Screenshot previews use Unicode half blocks when the terminal advertises truecolor. Rover does not draw through Kitty or Sixel.

## Architecture

The interface, tabs, bookmarks, history, and settings depend on `BrowserAdapter`. They do not build protocol messages.

```text
interface, tabs, bookmarks, history, settings
                    |
            BrowserAdapter
             /          \
     Chromium adapter   Firefox adapter
             |                |
      CDP (loopback)     WebDriver BiDi (loopback)
```

Protocol code lives under `src/browser/protocols`. Adding a browser is a new adapter and a registration in `src/browser/factory.rs`. The guide is [docs/adapters.md](docs/adapters.md).

## Requirements

- Rust 1.85 or newer.
- A supported browser installed by you.
- Firefox, when selected, must be a build whose remote agent accepts a BiDi `session.new` command. Rover does not download GeckoDriver.

## Install

```bash
cargo build --release
```

The binary is `target/release/rover`.

```bash
cargo run -- --list-browsers
cargo run -- --check-browser
```

`--check-browser` launches the selected browser headlessly, opens a local test page, prints the browser version, and exits.

## Configuration

Rover stores its data in one directory:

| Platform | Default |
| --- | --- |
| macOS | `~/Library/Application Support/rover` |
| Linux | `~/.local/share/rover` |
| Windows | `%APPDATA%\rover\data` |

`--data-dir` and `ROVER_DATA_DIR` replace that location. `ROVER_LOG` sets the log filter. The log file is `rover.log` inside the data directory. Queries and credentials are removed from URLs before they are logged.

Press `o` for the browser list.

- Enter connects to the selected browser.
- `a` adds an executable path.
- `p` sets a profile directory.

Rover creates `profiles/<browser-id>` and launches the browser with that directory. It will not attach to an everyday Chrome, Brave, Edge, or Firefox profile, and it will not attach to a browser you already have open. The debug port is bound to `127.0.0.1`. Certificate checks, the sandbox, and site isolation are left on. Arguments that disable those protections are dropped.

The default search template is DuckDuckGo. It is only a default. Settings can point `{query}` at any other template.

## Usage

```bash
rover
rover --browser brave
rover --data-dir /path/to/rover-data
```

The location field accepts a URL or a search. `javascript:` and `vbscript:` are rejected. Internal pages such as `rover://welcome` stay inside Rover and are not sent to the browser.

The home screen can show the Rover wordmark, a welcome sentence, and a few shortcuts. In Settings, Home screen can be minimal, the wordmark and welcome sentence can be hidden, and a local image can be used as wallpaper. Terminals without truecolor keep the Forge background.

Press `f2` to cycle presentation:

1. Extracted text. This is the normal view.
2. A screenshot from the browser, also written to `cache/latest-screenshot.png`.
3. The browser's own window, using the same dedicated profile. Rover restarts the browser without headless mode. This is the fallback for sites that do not reduce to text.

File uploads are not read by Rover. Use the native window for those.

## Keyboard

| Keys | Action |
| --- | --- |
| `ctrl+l`, `/` | Location |
| `enter` | Activate the selection |
| `ctrl+enter` | Open in a new tab, or submit a field |
| `esc` | Close an overlay, cancel a prompt, or stop loading |
| `alt+left`, `alt+right` | Back, forward |
| `ctrl+r`, `f5` | Reload |
| `ctrl+t`, `ctrl+w` | New tab, close tab |
| `ctrl+tab`, `ctrl+shift+tab` | Next tab, previous tab |
| `alt+1` to `alt+8` | Switch tab |
| `j`, `k`, down, up | Move between controls |
| `pgdn`, `pgup`, space | Scroll |
| `g`, `G` | Top, bottom |
| `ctrl+d` | Bookmark this page |
| `ctrl+b`, `ctrl+h`, `ctrl+j` | Bookmarks, history, downloads |
| `s`, `o` | Settings, browsers |
| `f2` | Cycle presentation |
| `y` | Copy the selection |
| `?`, `f1` | Help |
| `q` | Quit |

In the sidebar, `[` and `]` move, `enter` opens, `x` removes a record, `e` edits a title, `u` edits a URL, `n` adds a folder, and `ctrl+f` filters. In settings, left and right change toggles and enter edits text. In browsers, `a` adds a path and `p` sets a profile directory.

`ctrl+u` clears a prompt. Rover does not copy password fields.

## Mouse

Click the navigation controls, the location field, the browser name, a tab, a link, a settings row, or a browser row. Drag inside the page to scroll. The scroll wheel moves the page, the open list, or the sidebar under the pointer. Middle click or right click opens a link in a new tab. Right click a tab, or click its `x`, to close it. Click the sidebar heading to close the sidebar. Click `text`, `screenshot`, or `window` in the status bar to change presentation, and click `? help` for help.

## Privacy

Rover does not phone home, upload history, or upload bookmarks. History is optional and stays in the data directory. A private session uses a temporary profile that is deleted when the session ends, and it does not record history.

The selected browser still applies its own policies. Sites can still track you through that browser. Rover does not claim to be more secure than the browser it launches. Clearing cookies on exit uses the browser's cookie command when that command exists. Blocking third-party cookies is requested only when Rover creates a fresh Chromium profile.

## Local data and backups

| File | Contents |
| --- | --- |
| `settings.json` | Settings |
| `bookmarks.json` | Bookmarks |
| `history.json` | History |
| `downloads.json` | Download metadata, not the files |
| `browsers.json` | Manual browsers and profile overrides |
| `session.json` | Tab URLs for restore |
| `profiles/` | Dedicated browser profiles, including site data the browser stores |
| `cache/` | Rover's page cache and the latest screenshot |
| `downloads/` | Default download directory |

Export writes one JSON document. The schema is [docs/backup-schema.md](docs/backup-schema.md). Browser profiles are not part of the backup.

In settings, Export and Import ask for a line such as:

```text
all /path/to/rover-backup.json
bookmarks,history /path/to/partial.json
```

Import asks you to type `import`. Rover copies the current files into `backups/pre-import-<timestamp>/` first. If that copy fails, nothing is replaced. A backup with the wrong schema or version is rejected.

## Development

```bash
cargo fmt --check
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release
```

`cargo test` launches a Chromium-family browser when one is installed. The test is skipped, and reported as a pass, when none is installed.

## Limitations

- Terminal text is not the page's layout. Complex applications, canvas, and WebGL need the screenshot or the native window.
- Firefox forward history is not tracked by this adapter. Back is tracked only for navigations Rover requested. The adapter has not been run against Firefox here.
- Download progress depends on Chromium download events. The Firefox adapter reports downloads as unavailable.
- Linux and Windows paths and process shutdown are implemented and untested here.
- Rover cannot answer a permission prompt while the browser is headless. Use the native window.
