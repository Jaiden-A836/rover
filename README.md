# Rover

Rover is a terminal browser. Everything is drawn in the terminal by Rover: the address bar, tabs, settings, and the page itself.

Rover does not implement HTML, CSS, or JavaScript. It controls a browser you choose, headlessly, over its automation protocol, and reads the page's layout, text, colors, links, forms, and images. Rover paints the page itself from that data and draws the pixels in the terminal. The browser never opens a window and never supplies screenshots.

## Features

- Terminal interface with keyboard and mouse support.
- Rover paints pages itself: backgrounds, borders, rounded corners, gradients, fonts, text, and images, then shows them with Kitty, iTerm2, or Sixel graphics. Terminals without those protocols get the page as text. `f2` switches between the two.
- Click links, buttons, and fields on the drawn page. `j`/`k` move between them, `enter` activates, and the wheel scrolls.
- Tabs, location bar, search, back, forward, reload, and stop.
- Local bookmarks, history, and download records.
- Compact settings.
- One-file export and import of Rover's own data.

Rover does not include a password manager, an account system, telemetry, ads, or an extension store.

## Use Rover

1. From this repository, build the program:

```bash
cargo build --release
```

2. See which installed browsers Rover can discover. Discovery does not embed those browsers:

```bash
./target/release/rover --list-browsers
```

Each line is `id`, family, name, and executable path.

3. Start Rover:

```bash
./target/release/rover
```

A data directory override is `--data-dir /path/to/rover-data`.

Rover needs a Chromium-family browser or Firefox installed to read pages. Settings and the browser list choose which one.

4. The browser list still shows discovered executables. Press `o`, then `a`, to record a path. Examples:

```text
/Applications/Brave Browser.app/Contents/MacOS/Brave Browser
/usr/bin/firefox
C:\Program Files\Google\Chrome\Application\chrome.exe
```

Press `p` on a row only when you want a different dedicated profile directory for that browser.

5. Open a page. Press `ctrl+l`, type a URL or a search, and press Enter. The website appears in Rover's window. Back, forward, reload, and tab switches operate on that window. `ctrl+enter` opens a link in a new tab.

6. Press `?` for every shortcut and `q` to quit.

`--check-browser` launches the selected browser headlessly, opens a local test page, prints the browser version, and exits.

## Architecture

```text
terminal interface, tabs, bookmarks, history, settings
                    |
                 Rover core
                    |
      headless browser over CDP / WebDriver BiDi
      (layout, text, and image data only)
                    |
      src/render: scene -> SVG -> resvg pixels
                    |
      Kitty / iTerm2 / Sixel image in the terminal
```

`src/browser` launches the browser headlessly and talks CDP or WebDriver BiDi. `src/render` turns the layout it reads into a scene, paints it with `resvg` and system fonts, and `src/ui` shows the pixels. `src/content` is the text view used when the terminal cannot show pictures.

The adapter guide is [docs/adapters.md](docs/adapters.md).

## Requirements

- Rust 1.85 or newer.
- A Chromium-family browser or Firefox.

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

Websites are drawn in the browsing area under Rover's tabs and address bar. Move between links and fields with the keyboard or mouse. `esc` or `ctrl+l` returns to the address bar.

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
| `y` | Copy the selection |
| `?`, `f1` | Help |
| `q` | Quit |

In the sidebar, `[` and `]` move, `enter` opens, `x` removes a record, `e` edits a title, `u` edits a URL, `n` adds a folder, and `ctrl+f` filters. In settings, left and right change toggles and enter edits text. In browsers, `a` adds a path and `p` sets a profile directory.

`ctrl+u` clears a prompt. Rover does not copy password fields.

## Mouse

Click the navigation controls, the location field, the browser name, a tab, a link, a settings row, or a browser row. Middle click or right click opens a link in a new tab. Right click a tab, or click its `x`, to close it. Click the sidebar heading to close the sidebar. Click `? help` for help.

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
| `profiles/` | Dedicated profiles for the automation adapters |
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

- Rover does not ship a browser. It needs an installed Chromium-family browser or Firefox to run the page's HTML, CSS and JavaScript headlessly. Rover paints the result itself.
- Supported painting: backgrounds, two-stop gradients, borders, rounded corners, outer box shadows, text, images (including lazy-loaded ones), SVG, canvas, form controls, same-origin iframes, and the CSS filters blur, grayscale, brightness, contrast, invert and saturate on boxes and images.
- Not supported: CSS masks (masked boxes are skipped), inset shadows, text shadows, filters on text, cross-origin iframes, video playback, and exact stacking order. Overlap is ordered by z-index, then positioned or transformed elements, then document order.
- Images load for the part of the page near the view. The least recently used ones are dropped over a 192 MB budget, so scrolling far away and back fetches them again.
- Page changes made by JavaScript are noticed through a change counter that Rover reads about twice a second. Rover re-reads the layout once the page has been quiet for 300 ms, at most once a second (less often while the page keeps changing), and repaints only when the layout differs.
- The drawn view needs a terminal with Kitty, iTerm2, or Sixel graphics. Other terminals use the text view.

## Testing the drawn view by hand

Automated tests cover the layout reader (against a real headless Chromium), the painter, and the escape sequences each protocol produces. They do not run inside Kitty, iTerm2 or a Sixel terminal. To check a terminal yourself:

1. Run `rover` in Kitty, iTerm2 or WezTerm, or a Sixel terminal such as foot, xterm with `-ti 340`, or Windows Terminal 1.22 or later. Rover shows the page as drawn pixels; in any other terminal it shows the text view.
2. Open `https://en.wikipedia.org/wiki/Terminal_emulator`. Check the text, the logo and the thumbnails.
3. Scroll with `j`, `k`, space and the mouse wheel to the bottom and back. Images further down should appear as you approach them.
4. Press `j` and `k` and check that the orange outline moves between links. Press `enter` on a link. Click a link and a form field with the mouse.
5. Resize the window. The page should reflow after a moment.
6. Open a page that changes by itself, for example `https://time.is`. The text should update about once a second.
7. Press `f2` to switch to the text view and back.

Note the terminal, its version, and anything that looks wrong.
- Download completion is reported. Byte-by-byte progress is not.
- Quit from the terminal.
