# Adding a browser adapter

Rover's interface talks to `BrowserAdapter` in `src/browser/adapter.rs`. A new browser is a new implementation of that trait plus a branch in `src/browser/factory.rs`. Tabs, bookmarks, history, settings, and the terminal view should not gain protocol types.

## What the adapter owns

- Starting and stopping a browser process Rover launched.
- A loopback control connection.
- Tabs, navigation, page text, interaction, and the optional operations in `Capabilities`.
- Mapping browser errors into `RoverError`.

## What stays outside the adapter

- The address bar and search templates.
- Tab ids shown to the user. The runtime maps those ids to the adapter's target ids.
- Bookmarks, history, download records, and settings files.
- Terminal layout.

## Steps

1. Add a `BrowserFamily` variant if the browser is not Chromium or Firefox.
2. Add discovery locations in `src/browser/discovery.rs`. Keep paths per operating system. Also search `PATH`.
3. Create `src/browser/adapters/<name>.rs` and export it from `src/browser/adapters.rs`.
4. Implement `BrowserAdapter`. Set `Capabilities` from what the code actually calls. Return `RoverError::Unsupported` for the rest.
5. Put protocol messages in `src/browser/protocols/<name>.rs`. The adapter should pass Rover types in and page text out.
6. Register the adapter in `factory::launch`.
7. Launch with a dedicated profile from `browser::profile`. Refuse everyday profile directories through `security::validate_profile_dir`.
8. Bind any control port to `127.0.0.1`. Reject a WebSocket URL that is not loopback with `security::ensure_loopback_ws`.
9. Run new arguments through `security::partition_browser_args`. Do not add flags that disable certificate checks, the sandbox, or site isolation.
10. Add a test that does not need the browser, and a live test that skips cleanly when the executable is absent.

## Protocol notes

Chromium-family browsers use the Chrome DevTools Protocol. Rover opens `http://127.0.0.1:<port>/json/version`, then the browser WebSocket, then one page socket per tab. The page script that builds terminal content is shared and lives in `src/content/extract.rs`.

Firefox uses WebDriver BiDi on `ws://127.0.0.1:<port>/session`. Rover does not start GeckoDriver. `remote.active-protocols` is set to BiDi in a dedicated profile. If `session.new` fails, the adapter returns that error.

Safari uses classic WebDriver through `/usr/bin/safaridriver -p <port>` on loopback (`src/browser/protocols/webdriver.rs`, `src/browser/adapters/safari.rs`). Safari has no headless mode, no download events and no screenshot support in this adapter. Windows are tabs, so each command first switches to the tab it targets. A refused session returns the steps in `SAFARI_SETUP`.

Media control uses two optional methods. `page_script` runs one page script and returns its text; `user_action` is true when the user asked for the action, so the browser lets it start sound (CDP `userGesture`, BiDi `userActivation`; Safari gets a real Shift key press first). `capture_region` returns a JPEG of a page region and is used when the page's canvas is tainted. Both return `Unsupported` by default.

Do not report a capability because a specification mentions it. Report it when this adapter handles the response.

## Reading in bulk

The runtime asks for pictures, fonts and style sheets in batches. `BrowserAdapter::read_images` has a sequential default. An adapter whose connection allows concurrent requests, as the Chromium one does, should override it and read the batch at once. The runtime checks the on-disk resource cache before calling the adapter and saves what it returns, so adapters do not cache anything themselves.

## Process lifetime

`ManagedProcess` starts the browser in its own process group on Unix and signals that group on drop. Windows uses `taskkill /T` and has not been run in this repository. Close the control session with the browser's own close command first when it has one.

## Checks

```bash
cargo test
cargo clippy --all-targets -- -D warnings
```

A live check for an installed Chromium-family browser:

```bash
cargo run -- --check-browser
```
