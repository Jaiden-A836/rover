# Rover

Rover is a terminal browser. Everything is drawn in the terminal by Rover: the address bar, tabs, settings, and the page itself.

Rover does not implement HTML, CSS, or JavaScript. It controls a browser you choose, headlessly, over its automation protocol, and reads the page's layout, text, colors, links, forms, and images. Rover paints the page itself from that data and draws the pixels in the terminal. The browser never opens a window and never supplies screenshots.

## Features

- Terminal interface with keyboard and mouse support.
- Rover paints pages itself: backgrounds, borders, rounded corners, gradients, fonts, text, and images, then shows them with Kitty, iTerm2, or Sixel graphics. Terminals without those protocols get the page as text. `f2` switches between the two.
- In a Kitty, iTerm2 or Sixel terminal, Rover shows the page as the browser itself draws it (a screenshot of the part near the view, refreshed only where the page changes). Every font, effect and image then matches the browser. The page layout is still read for links, hover, selection and video controls. Turn it off with the Settings entry "Browser-drawn pages" to have Rover paint the page instead. Half blocks and Safari (which cannot take pictures) always use Rover's painter, and Rover falls back to it by itself after three failed pictures in a row.
- Type into page fields live: click a field, or select it and press `enter`, then type. Keys, Tab, Backspace, arrows, shortcuts and pasted text go to the page as real key events.
- Play the page's video and audio: the browser decodes and plays the sound, and Rover shows the picture in the terminal about ten to fifteen times a second. `p` plays and pauses, the arrows seek, `m` and `v`/`V` change the sound.
- Click links, buttons, and fields on the drawn page. `j`/`k` move between them, `enter` activates, and the wheel scrolls.
- Tabs, location bar, search, back, forward, reload, and stop.
- Local bookmarks, history, and download records.
- Compact settings.
- Open tabs come back on the next start. Turn this off with Restore tabs in settings.
- Fast loading: pictures, fonts and style sheets are fetched in parallel, nearest the view first, and kept in an on-disk cache.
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

`src/browser` launches the browser headlessly and talks CDP or WebDriver BiDi. `src/render` turns the layout it reads into a scene, paints it with `resvg` using system fonts and the page's own web fonts, and `src/ui` shows the pixels. `src/content` is the text view used when the terminal cannot show pictures.

The adapter guide is [docs/adapters.md](docs/adapters.md).

## Requirements

- Rust 1.86 or newer.
- A Chromium-family browser (Chrome, Brave, Edge, Vivaldi, Opera, Chromium), Firefox, or Safari on macOS.

## Browsers

Rover finds these when they are installed in the usual place, and `--list-browsers` shows what it found. Add others from the Browsers screen with `a`.

| Browser | Control | Checked here |
| --- | --- | --- |
| Chrome, Brave, Edge, Vivaldi | DevTools protocol | macOS: opened a page, painted it, typed into fields |
| Firefox | WebDriver BiDi | macOS: opened a page, painted it, typed into fields |
| Opera, Chrome Beta | same as the family | Video and audio keys checked on macOS |
| Edge Beta, Firefox Developer Edition, Firefox Nightly | same as the family | Looked up, not run |
| Safari | `safaridriver` (WebDriver) | Not run: unit tests only. A live session needs the one-time setup below |
| DuckDuckGo browser | none | Not supported: it has no remote control interface |

Linux was checked in a Debian 12 container (Chromium 156 and Firefox ESR 153) for the build, the lib tests and video playback. Windows was only compile-checked, and neither was run on real hardware or in a real terminal. Vivaldi can take 15 to 20 seconds to start the first time.

### Safari

Apple only lets a program drive Safari after you allow it once. Without that, launching Safari from Rover stops with these same steps.

1. Open Safari, then Safari > Settings > Developer, and tick "Allow remote automation". On older macOS, tick "Show features for web developers" in Settings > Advanced, then use Develop > Allow Remote Automation.
2. In a terminal run `sudo safaridriver --enable` and enter your password. This is needed once.
3. Start Rover with `rover --browser safari`, or choose Safari on the Browsers screen.

Things to know:

- Safari opens its own window while Rover controls it, and it cannot run without one.
- Only one automation session runs at a time. Quit other tools that drive Safari first.
- Rover uses a clean automation window. Your Safari logins and history are not used.
- Downloads and screenshots are not available through Safari.
- Safari updates with macOS.
- `rover --browser safari --check-browser` tests the setup.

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
- `c` checks for browser updates.
- `y` copies the selected browser's update command.
- `u` opens the selected browser's own update page.

Each row shows the version, how the browser was installed, and whether a newer version exists. Rover only shows or copies an update command. It never downloads, installs, or replaces a browser, so you can keep updating browsers the way you already do. `c` is the only thing in Rover that contacts a browser vendor, and it does nothing in a private session. See [docs/updates.md](docs/updates.md).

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
| `p` | Play or pause the page's video or audio |
| left, right, `,`, `.` | Seek back or forward 5 or 10 seconds |
| `m`, `v`, `V` | Mute, volume down, volume up |
| `ctrl+d` | Bookmark this page |
| `ctrl+b`, `ctrl+h`, `ctrl+j` | Bookmarks, history, downloads |
| `s`, `o` | Settings, browsers |
| `y` | Copy the selection |
| `?`, `f1` | Help |
| `q` | Quit |

In the sidebar, `[` and `]` move, `enter` opens, `x` removes a record, `e` edits a title, `u` edits a URL, `n` adds a folder, and `ctrl+f` filters. In settings, left and right change toggles and enter edits text. In browsers, `a` adds a path, `p` sets a profile directory, `c` checks for updates, `y` copies the update command, and `u` opens the browser's update page.

`ctrl+u` clears a prompt. Rover does not copy password fields.

### Typing in a page

Click a text field, text area or editable area, or select it with `j`/`k` and press `enter`. The status line says "Keys go to the page". Keys then go to the page as real key presses: letters, `backspace`, `delete`, arrows, `home`/`end`, `tab`/`shift+tab` to move between fields, `enter` to submit, and `ctrl+a`/`ctrl+z` style shortcuts. Pasting in the terminal inserts the text. `esc` stops typing and removes the focus. `ctrl+l`, `ctrl+t`, `ctrl+w`, `ctrl+tab` and `f5` still work as browser shortcuts. Drop-down lists still open a one-line prompt. Password text goes straight to the browser and is never stored or logged. Checked live on Chrome, Brave, Edge, Vivaldi, Firefox and Safari on macOS; On Debian 12 (arm64, in a container, driven through a pseudo-terminal) Chromium and Firefox ESR passed play, pause, seek, mute and volume. A virtual audio sink recorded the sound, which stopped on mute and with the Mute page sound setting. Windows is only compile-checked.

### Video and audio

The browser plays the media, sound included, on the computer's speakers. Rover controls the page's own `<video>` and `<audio>` elements and draws the picture from frames the browser hands over.

- Select a player with `j`/`k` and press `enter` to play or pause. `p` does the same for the player you selected, else the one playing, else the biggest on the page. The status line shows `video playing 1:05 / 5:00, volume 80%`.
- A page can start playing on its own. Rover notices and draws the frames. Browsers still block unrequested sound until you act, as they do in a window.
- Safari does not treat a script as your action, so Rover sends a harmless Shift key press first. Only a click or key from you starts sound.
- Pictures are read from the page's canvas. When a site's rules block that (a video from another site), Chromium and Firefox are asked for a screenshot of the video's area instead. Safari cannot, so those videos keep sound and controls but show no picture.
- Settings has Mute page sound, which starts the browser silent (Chromium `--mute-audio`, Firefox `media.volume_scale`). Safari has no equivalent; use `m`.
- What plays depends on the browser's codecs. An H.264 and AAC MP4 played in Chrome, Chrome Beta, Edge, Brave, Vivaldi, Opera, Firefox and Safari on macOS. A click on a video plays or pauses it (checked on Chrome and Firefox). Chromium builds and Firefox on Linux may lack H.264 or AAC without system codecs. Protected (DRM) video: a Widevine test stream played with sound and a picture on Chrome and Firefox on macOS. Chromium gets Widevine from its component updater, so Rover allows that unless "Protected video (DRM)" is off in Settings; the first launch of a new profile needs about 30 seconds and a network connection. The picture comes from a browser screenshot, so it is slower than other video. The status line adds "protected". Safari FairPlay and streaming sites that require hardware DRM (HD on Netflix and similar) were not tried.
- Videos inside another site's iframe, such as most embedded players, cannot be controlled from Rover; the iframe is drawn as a still frame.
- One frame costs the browser a small JPEG and Rover one repaint of the video's rows. Kitty, iTerm2 and WezTerm manage 12 to 18 frames a second in a 150-column window. Sixel redraws the whole visible band each frame and flickers more.
- Checked live on macOS with Chrome, Edge, Brave, Vivaldi, Firefox and Safari (play, pause, seek, mute and volume; the cross-origin video only on Chrome), and in Terminal.app (half blocks), Kitty, WezTerm (iTerm2 graphics and Sixel) and iTerm2. Windows and Linux are untested.

## Mouse

Click the navigation controls, the location field, the browser name, a tab, a link, a settings row, or a browser row. Middle click or right click opens a link in a new tab. Right click a tab, or click its `x`, to close it. Click the sidebar heading to close the sidebar. Click `? help` for help.

## Privacy

Rover does not phone home, upload history, or upload bookmarks. History is optional and stays in the data directory. A private session uses a temporary profile that is deleted when the session ends, and it does not record history.

The selected browser still applies its own policies. Sites can still track you through that browser. Rover does not claim to be more secure than the browser it launches. Clearing cookies on exit uses the browser's cookie command when that command exists. Blocking third-party cookies is requested only when Rover creates a fresh Chromium profile.

## Resource cache

Rover saves the pictures, style sheets and fonts it fetches in `cache/resources/`, so a page opened again, or another page that shares them, does not download them twice. It uses only standard file operations and works the same on every platform.

- Only `http` and `https` addresses are saved. Entries over 12 MB are skipped.
- Pictures and style sheets stay fresh for 24 hours, fonts for 30 days.
- The folder is limited to 256 MB. The least recently used entries go first.
- Every entry is checked on read, so a damaged file is dropped, not shown. Files are written atomically and are readable only by you on Unix.
- A private session does not use the cache. Settings → Clear cache empties it, and so does quitting with Clear cookies on exit turned on.
- Deleting the folder at any time is safe.

## Local data and backups

| File | Contents |
| --- | --- |
| `settings.json` | Settings |
| `bookmarks.json` | Bookmarks |
| `history.json` | History |
| `downloads.json` | Download metadata, not the files |
| `browsers.json` | Manual browsers and profile overrides |
| `session.json` | Open tab URLs, restored on the next start |
| `profiles/` | Dedicated profiles for the automation adapters |
| `cache/` | Rover's page cache and the latest screenshot |
| `cache/resources/` | Pictures, style sheets and fonts saved by address (see below) |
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

### Debug tools

Builds with debug assertions (`cargo build`, not `--release`) add tools that do not exist in release builds:

| Key | Action |
| --- | --- |
| `f12` | Show or hide a line of stats on the bookmarks row: frames per second, draw time, wake-ups per second (`k` keys, `e` browser events, `r` pictures, `t` ticks), memory, window size, graphics path and mode |
| `f10` or `ctrl+\` | Force quit at once, even if the main loop is stuck. It restores the terminal, kills every browser Rover started, and exits |

Set `ROVER_DEBUG=1` to start with the stats shown. Set `ROVER_DEBUG_LOG=<file>` to append one stats line a second, and a notice when the main loop stops responding for 3 seconds. That file is how an automated run reads the numbers. `tools/term.py key f12` and `tools/term.py key f10` send these keys.

## Limitations

- Rover does not ship a browser. It needs an installed Chromium-family browser, Firefox or Safari to run the page's HTML, CSS and JavaScript headlessly. Rover paints the result itself.
- Supported painting: backgrounds, linear and radial gradients (any number of stops, repeating, several layers, `background-size` tiles), borders, rounded corners, outer and inset box shadows, text with text shadows, images (including lazy-loaded ones) with `object-position`, background position, size and repeat, inline SVG (with the symbols and gradients it refers to), canvas, a video's poster or live frames, form controls, same-origin and cross-origin iframes, `mask-image` (an image URL painted in the element's color, or a gradient that fades the element), `mix-blend-mode`, and the CSS filters blur, grayscale, brightness, contrast, invert and saturate on boxes and images. Closed `<details>` and `content-visibility: hidden` content are skipped like a browser skips them.
- Web fonts: Rover reads each page's `@font-face` rules, fetches the files its text uses through the headless browser (WOFF2, WOFF, TrueType and OpenType), and paints with them. Style sheets the page cannot read from script are fetched and parsed by Rover. Only the Latin subset of a family is used, so other scripts fall back to system fonts, as do fonts Rover cannot draw (older EOT files, and variable-component `VARC` fonts). Text is also fitted to the width the browser measured for each line, so a missing font changes letter shapes but not where lines and links sit.
- Cross-origin iframes are read from the browser's own frame target (Chromium family only). Their content is drawn, but links, fields and buttons inside them cannot be clicked from Rover. Web fonts also need the Chromium family.
- Paint order follows CSS in layers within each stacking context: block backgrounds, floats, then inline content, with inline-blocks and flex items painted as units, and positioned elements and z-index above them. A gradient mask or blend mode on an element applies to each item inside it separately, not to the element as one flattened group.
- Not supported: `backdrop-filter` (the translucent background still draws, but what is behind it is not blurred), conic gradients, filters on text, and masks that use `mask-size`, `mask-position` or `mask-composite`.
- Images load for the part of the page near the view. The least recently used ones are dropped over a 192 MB budget, so scrolling far away and back fetches them again, from the resource cache when the address was saved.
- Page changes made by JavaScript are noticed through a change counter that Rover reads about twice a second. Rover re-reads the layout once the page has been quiet for 300 ms, at most once a second (less often while the page keeps changing). When only part of the page differs, or an image arrives, Rover repaints just those rows of the painted band and keeps the rest. The selected link stays selected when the layout shifts.
- The drawn view uses Kitty, iTerm2, or Sixel graphics when the terminal answers for them, and half blocks otherwise. `f2` switches to the text view.

## Testing the drawn view by hand

What is tested without a graphics terminal: the layout reader runs against a real headless Chromium; the painter is checked pixel by pixel; and the Kitty, iTerm2 and Sixel output is decoded again with WezTerm's escape parser (`termwiz`, a separate implementation) to confirm each sequence is well formed and carries the right image. None of that runs inside Kitty, iTerm2 or a Sixel terminal, so how those terminals draw, scroll, clear and resize Rover's output is **not verified**.

If your terminal supports a graphics protocol but does not answer Rover's queries (common inside tmux), force one with `rover --graphics kitty|iterm2|sixel` or `ROVER_GRAPHICS`. Half blocks are the automatic fallback (including Apple's Terminal.app, in 256 colors); they have only two pixels per cell, so small text is not readable. `--graphics text` forces the text view.

To check a terminal yourself:

1. Run `rover --check-graphics` in the terminal. It prints the protocol it detected, the cell size in pixels, and the size in cells (the page is laid out at the terminal's pixel width divided by its density, which Rover takes from the cell height: 16 pixels is one-to-one) and draws a test card: red top-left, green top-right, blue bottom-left, yellow bottom-right, white border. Resize the window and the card should rescale. `graphics: text` means the terminal answered no protocol.
2. Run `rover` in Kitty, iTerm2 or WezTerm, or a Sixel terminal such as foot, xterm with `-ti 340`, or Windows Terminal 1.22 or later.
3. Open `https://en.wikipedia.org/wiki/Terminal_emulator`. Check the text, the logo and the thumbnails.
4. Scroll with `j`, `k`, space and the mouse wheel to the bottom and back. Images further down should appear as you approach them, without flicker.
5. Press `j` and `k` and check that the orange outline moves between links. Press `enter` on a link. Click a link and a form field with the mouse.
6. Resize the window. The page should reflow after a moment, with no leftover image fragments.
7. Open a page that changes by itself, for example `https://time.is`. The text should update about once a second without the whole page flashing.
8. Press `f2` to switch to the text view and back. Switch tabs and back. No stale image should remain.
9. Quit with `q`. The terminal should be left clean.

Report the terminal name and version and anything that looks wrong. Do not treat a protocol as working until every step passes in it.
