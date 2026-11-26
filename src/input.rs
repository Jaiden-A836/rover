//! Keyboard and mouse actions.

use crate::app::{App, Mode, PromptKind, Sidebar};
use crate::interaction::{Key, PageKey};
use crate::playback::MediaAction;
use crate::ui::{HitMap, Panel};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};

/// A user action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Leave Rover.
    Quit,
    /// Send a key to the focused page element.
    PageKey(PageKey),
    /// Stop typing into the page.
    StopTyping,
    /// Edit the location.
    Location,
    /// Open a URL from the bookmark bar.
    OpenLink {
        /// Destination.
        url: String,
        /// Open in a new tab.
        new_tab: bool,
    },
    /// Accept the current prompt.
    Submit,
    /// Set a field and submit its form.
    SubmitForm,
    /// Close a prompt or overlay, or stop loading.
    Cancel,
    /// Go back.
    Back,
    /// Go forward.
    Forward,
    /// Reload.
    Reload,
    /// Stop loading.
    Stop,
    /// Open a tab.
    NewTab,
    /// Close the active tab.
    CloseTab,
    /// Close a tab by index.
    CloseTabAt(usize),
    /// Next tab.
    NextTab,
    /// Previous tab.
    PrevTab,
    /// Select a tab by index.
    SelectTab(usize),
    /// Scroll the tab strip.
    ShiftTabs(i32),
    /// Move the selection.
    Move(i32),
    /// Scroll the document.
    ScrollLines(i32),
    /// Almost one screen: 1 down, -1 up.
    ScrollScreen(i32),
    /// Jump to the top.
    Top,
    /// Jump to the bottom.
    Bottom,
    /// Activate the selection.
    Activate { new_tab: bool },
    /// Activate an element from a click.
    /// Click the rendered page at a terminal cell.
    PageClick { col: u16, row: u16, new_tab: bool },
    /// Switch between Rover's drawn page and page text.
    ToggleRendered,
    /// Play, pause, seek, mute or change the volume of the page's media.
    Media(crate::playback::MediaAction),
    /// Zoom the page in or out by steps.
    Zoom(i32),
    /// Return the page to 100%.
    ZoomReset,
    ActivateId {
        /// Element id.
        element_id: String,
        /// Link target.
        href: Option<String>,
        /// Open in a new tab.
        new_tab: bool,
    },
    /// Toggle help.
    Help,
    /// Open settings.
    Settings,
    /// Open the browser list.
    Browsers,
    /// Show a sidebar.
    Sidebar(Sidebar),
    /// Bookmark the current page.
    Bookmark,
    /// Copy the selection.
    Copy,
    /// Launch the selected browser again.
    Reconnect,
    /// Move the settings cursor.
    SettingMove(i32),
    /// Select a settings row, or activate it when it is already selected.
    SettingPick(usize),
    /// Cycle a setting.
    SettingCycle(i32),
    /// Edit the selected setting.
    SettingEdit,
    /// Move the browser cursor.
    BrowserMove(i32),
    /// Select a browser row, or connect when it is already selected.
    BrowserPick(usize),
    /// Use the selected browser.
    BrowserConnect,
    /// Look up the newest version of the installed browsers.
    BrowserCheckUpdates,
    /// Copy the selected browser's update command.
    BrowserCopyUpdate,
    /// Open the selected browser's own update page.
    BrowserOpenUpdater,
    /// Move the wallpaper picker.
    PickerMove(i32),
    /// Open the picker selection.
    PickerOpen,
    /// Choose a picker row and open it.
    PickerPick(usize),
    /// Go up one directory in the picker.
    PickerUp,
    /// Add an executable.
    BrowserAdd,
    /// Set a profile directory.
    BrowserProfile,
    /// Move the sidebar cursor.
    SidebarMove(i32),
    /// Open a sidebar row.
    SidebarActivate {
        /// Row index.
        index: usize,
        /// Open in a new tab.
        new_tab: bool,
    },
    /// Hide the sidebar.
    CloseSidebar,
    /// Open the sidebar selection.
    SidebarOpen { new_tab: bool },
    /// Remove the sidebar selection.
    SidebarRemove,
    /// Edit a bookmark title.
    SidebarEdit,
    /// Edit a bookmark URL.
    SidebarUrl,
    /// Create a folder.
    SidebarFolder,
    /// Filter the sidebar.
    SidebarFilter,
    /// Open the download directory.
    RevealDownloads,
    /// Insert a character into the prompt.
    Insert(char),
    /// Delete the character before the cursor.
    Backspace,
    /// Move the prompt cursor.
    MoveCursor(i32),
    /// Delete the character under the cursor.
    DeleteForward,
    /// Delete the word before the cursor.
    DeleteWord,
    /// Move the prompt cursor a word left (negative) or right.
    MoveWord(i32),
    /// Clear the prompt.
    ClearLine,
    /// Move the prompt cursor to a character index.
    PlaceCursor(usize),
    /// Move the highlighted search suggestion.
    SuggestMove(i32),
}

/// Shortcut descriptions used by the help screen.
pub fn help_lines() -> &'static [(&'static str, &'static str)] {
    &[
        ("ctrl+l  /", "Search; down and up pick a suggestion"),
        ("enter", "Activate the selection"),
        ("ctrl+enter", "Open in a new tab, or submit a field"),
        ("esc", "Close overlay, cancel, or stop"),
        ("alt+left / alt+right", "Back / forward"),
        ("ctrl+r  f5", "Reload"),
        ("f2", "Switch between the drawn page and page text"),
        ("+ / - / 0", "Zoom the page in / out / back to 100%"),
        (
            "ctrl+click a picture",
            "View it full size; esc or a click closes it",
        ),
        ("ctrl+t / ctrl+w", "New tab / close tab"),
        ("ctrl+tab / ctrl+shift+tab", "Next / previous tab"),
        ("alt+1 to alt+8", "Switch tab"),
        ("j k  down up", "Move between controls"),
        ("pgdn pgup space", "Scroll"),
        ("g / G", "Top / bottom"),
        ("p", "Play or pause the page's video or audio"),
        ("left / right  , / .", "Seek 5 / 10 seconds back or forward"),
        ("m / v / V", "Mute / volume down / volume up"),
        ("ctrl+d", "Bookmark this page"),
        (
            "ctrl+b / ctrl+h / ctrl+j",
            "Bookmarks / history / downloads",
        ),
        ("s / o", "Settings / browsers"),
        ("y", "Copy the selection"),
        ("?  f1", "Help"),
        ("q", "Quit"),
        (
            "mouse",
            "Click controls, drag to scroll, wheel, right-click a tab to close",
        ),
    ]
}

/// Map a key to an action.
pub fn key_action(app: &App, key: KeyEvent) -> Option<Action> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    if ctrl && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('q')) {
        return Some(Action::Quit);
    }
    if let Mode::Prompt(prompt) = &app.mode {
        if matches!(prompt.kind, PromptKind::Location) {
            match key.code {
                KeyCode::Down => return Some(Action::SuggestMove(1)),
                KeyCode::Up => return Some(Action::SuggestMove(-1)),
                KeyCode::Tab if !shift => return Some(Action::SuggestMove(1)),
                KeyCode::BackTab => return Some(Action::SuggestMove(-1)),
                _ => {}
            }
        }
        return prompt_key(key, ctrl);
    }
    if app.typing && matches!(app.mode, Mode::Browse) {
        return typing_key(key);
    }
    match key.code {
        KeyCode::Char('q') if !ctrl => return Some(Action::Quit),
        KeyCode::Esc => return Some(Action::Cancel),
        KeyCode::F(1) | KeyCode::Char('?') => return Some(Action::Help),
        _ => {}
    }
    if matches!(app.mode, Mode::Help) {
        return match key.code {
            KeyCode::Down | KeyCode::Char('j') => Some(Action::ScrollLines(1)),
            KeyCode::Up | KeyCode::Char('k') => Some(Action::ScrollLines(-1)),
            _ => None,
        };
    }
    if matches!(app.mode, Mode::Settings) {
        return settings_key(key, ctrl);
    }
    if matches!(app.mode, Mode::Browsers) {
        return browser_key(key);
    }
    if matches!(app.mode, Mode::Files) {
        return files_key(key);
    }
    browse_key(app, key, ctrl, alt, shift)
}

/// Keys while the page has the keyboard. Rover keeps only what a browser
/// keeps for itself; everything else goes to the page.
fn typing_key(key: KeyEvent) -> Option<Action> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    match key.code {
        KeyCode::Esc => return Some(Action::StopTyping),
        KeyCode::Char('l') if ctrl => return Some(Action::Location),
        KeyCode::Char('t') if ctrl => return Some(Action::NewTab),
        KeyCode::Char('w') if ctrl => return Some(Action::CloseTab),
        KeyCode::Tab if ctrl && shift => return Some(Action::PrevTab),
        KeyCode::Tab if ctrl => return Some(Action::NextTab),
        KeyCode::BackTab if ctrl => return Some(Action::PrevTab),
        KeyCode::F(5) => return Some(Action::Reload),
        _ => {}
    }
    page_key(key).map(Action::PageKey)
}

/// The key as the page should see it.
pub fn page_key(key: KeyEvent) -> Option<PageKey> {
    let mods = key.modifiers;
    let mut out = PageKey {
        key: Key::Enter,
        ctrl: mods.contains(KeyModifiers::CONTROL),
        alt: mods.contains(KeyModifiers::ALT),
        shift: mods.contains(KeyModifiers::SHIFT),
        meta: mods.intersects(KeyModifiers::SUPER | KeyModifiers::META),
    };
    out.key = match key.code {
        KeyCode::Char(ch) => Key::Char(ch),
        KeyCode::Enter => Key::Enter,
        KeyCode::Tab => Key::Tab,
        KeyCode::BackTab => {
            out.shift = true;
            Key::Tab
        }
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Delete => Key::Delete,
        KeyCode::Esc => Key::Escape,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        KeyCode::Insert => Key::Insert,
        KeyCode::F(n) if (1..=12).contains(&n) => Key::F(n),
        _ => return None,
    };
    Some(out)
}

fn prompt_key(key: KeyEvent, ctrl: bool) -> Option<Action> {
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let modified = key
        .modifiers
        .intersects(KeyModifiers::ALT | KeyModifiers::SUPER | KeyModifiers::META);
    match key.code {
        KeyCode::F(2) => Some(Action::ToggleRendered),
        KeyCode::Enter if ctrl => Some(Action::SubmitForm),
        KeyCode::Enter => Some(Action::Submit),
        KeyCode::Esc => Some(Action::Cancel),
        KeyCode::Backspace if ctrl || alt => Some(Action::DeleteWord),
        KeyCode::Backspace => Some(Action::Backspace),
        KeyCode::Delete => Some(Action::DeleteForward),
        KeyCode::Left if ctrl || alt => Some(Action::MoveWord(-1)),
        KeyCode::Right if ctrl || alt => Some(Action::MoveWord(1)),
        KeyCode::Left => Some(Action::MoveCursor(-1)),
        KeyCode::Right => Some(Action::MoveCursor(1)),
        KeyCode::Home => Some(Action::MoveCursor(-10_000)),
        KeyCode::End => Some(Action::MoveCursor(10_000)),
        KeyCode::Char('a') if ctrl => Some(Action::MoveCursor(-10_000)),
        KeyCode::Char('e') if ctrl => Some(Action::MoveCursor(10_000)),
        KeyCode::Char('w') if ctrl => Some(Action::DeleteWord),
        KeyCode::Char('b') if alt => Some(Action::MoveWord(-1)),
        KeyCode::Char('f') if alt => Some(Action::MoveWord(1)),
        KeyCode::Char('u') if ctrl => Some(Action::ClearLine),
        KeyCode::Char(ch) if !ctrl && !modified => Some(Action::Insert(ch)),
        _ => None,
    }
}

fn settings_key(key: KeyEvent, ctrl: bool) -> Option<Action> {
    match key.code {
        KeyCode::Down | KeyCode::Char('j') => Some(Action::SettingMove(1)),
        KeyCode::Up | KeyCode::Char('k') => Some(Action::SettingMove(-1)),
        KeyCode::Right | KeyCode::Char('l') if !ctrl => Some(Action::SettingCycle(1)),
        KeyCode::Left | KeyCode::Char('h') => Some(Action::SettingCycle(-1)),
        KeyCode::Enter => Some(Action::SettingEdit),
        KeyCode::Char('l') if ctrl => Some(Action::Location),
        _ => None,
    }
}

fn browser_key(key: KeyEvent) -> Option<Action> {
    match key.code {
        KeyCode::Down | KeyCode::Char('j') => Some(Action::BrowserMove(1)),
        KeyCode::Up | KeyCode::Char('k') => Some(Action::BrowserMove(-1)),
        KeyCode::Enter => Some(Action::BrowserConnect),
        KeyCode::Char('a') => Some(Action::BrowserAdd),
        KeyCode::Char('p') => Some(Action::BrowserProfile),
        KeyCode::Char('c') => Some(Action::BrowserCheckUpdates),
        KeyCode::Char('y') => Some(Action::BrowserCopyUpdate),
        KeyCode::Char('u') => Some(Action::BrowserOpenUpdater),
        _ => None,
    }
}

fn files_key(key: KeyEvent) -> Option<Action> {
    match key.code {
        KeyCode::Down | KeyCode::Char('j') => Some(Action::PickerMove(1)),
        KeyCode::Up | KeyCode::Char('k') => Some(Action::PickerMove(-1)),
        KeyCode::Enter => Some(Action::PickerOpen),
        KeyCode::Backspace | KeyCode::Left => Some(Action::PickerUp),
        _ => None,
    }
}

fn browse_key(app: &App, key: KeyEvent, ctrl: bool, alt: bool, shift: bool) -> Option<Action> {
    if alt {
        if let KeyCode::Char(ch) = key.code {
            if let Some(index) = ch.to_digit(10) {
                let index = if index == 0 { 9 } else { index as usize - 1 };
                return Some(Action::SelectTab(index));
            }
        }
    }
    match key.code {
        KeyCode::Char('l') if ctrl => Some(Action::Location),
        KeyCode::Char('/') => Some(Action::Location),
        KeyCode::Enter if ctrl => Some(Action::Activate { new_tab: true }),
        KeyCode::Enter => Some(Action::Activate { new_tab: false }),
        KeyCode::Left if alt => Some(Action::Back),
        KeyCode::Right if alt => Some(Action::Forward),
        KeyCode::Char('r') if ctrl => Some(Action::Reload),
        KeyCode::F(5) => Some(Action::Reload),
        KeyCode::Char('t') if ctrl => Some(Action::NewTab),
        KeyCode::Char('w') if ctrl => Some(Action::CloseTab),
        KeyCode::Tab if ctrl && shift => Some(Action::PrevTab),
        KeyCode::Tab if ctrl => Some(Action::NextTab),
        KeyCode::BackTab if ctrl => Some(Action::PrevTab),
        KeyCode::Char('d') if ctrl => Some(Action::Bookmark),
        KeyCode::Char('b') if ctrl => Some(Action::Sidebar(Sidebar::Bookmarks)),
        KeyCode::Char('h') if ctrl => Some(Action::Sidebar(Sidebar::History)),
        KeyCode::Char('j') if ctrl => Some(Action::Sidebar(Sidebar::Downloads)),
        KeyCode::Char('+' | '=') => Some(Action::Zoom(1)),
        KeyCode::Char('-' | '_') => Some(Action::Zoom(-1)),
        KeyCode::Char('0') => Some(Action::ZoomReset),
        KeyCode::Char('p') => Some(Action::Media(MediaAction::Toggle)),
        KeyCode::Char('m') => Some(Action::Media(MediaAction::Mute)),
        KeyCode::Char('v') => Some(Action::Media(MediaAction::Volume(-10))),
        KeyCode::Char('V') => Some(Action::Media(MediaAction::Volume(10))),
        KeyCode::Left => Some(Action::Media(MediaAction::Seek(-5))),
        KeyCode::Right => Some(Action::Media(MediaAction::Seek(5))),
        KeyCode::Char(',') => Some(Action::Media(MediaAction::Seek(-10))),
        KeyCode::Char('.') => Some(Action::Media(MediaAction::Seek(10))),
        KeyCode::Char('s') => Some(Action::Settings),
        KeyCode::Char('o') => Some(Action::Browsers),
        KeyCode::Char('y') => Some(Action::Copy),
        KeyCode::Char('r') if !app.connected => Some(Action::Reconnect),
        KeyCode::Char('j') | KeyCode::Down => Some(Action::Move(1)),
        KeyCode::Char('k') | KeyCode::Up => Some(Action::Move(-1)),
        KeyCode::Char(' ') if key.modifiers.contains(KeyModifiers::SHIFT) => {
            Some(Action::ScrollScreen(-1))
        }
        KeyCode::PageDown | KeyCode::Char(' ') => Some(Action::ScrollScreen(1)),
        KeyCode::PageUp => Some(Action::ScrollScreen(-1)),
        KeyCode::Char('g') => Some(Action::Top),
        KeyCode::Char('G') => Some(Action::Bottom),
        KeyCode::Char('x') if !matches!(app.sidebar, Sidebar::Hidden) => {
            Some(Action::SidebarRemove)
        }
        KeyCode::Char('e') if !matches!(app.sidebar, Sidebar::Hidden) => Some(Action::SidebarEdit),
        KeyCode::Char('u') if !matches!(app.sidebar, Sidebar::Hidden) => Some(Action::SidebarUrl),
        KeyCode::Char('n') if !matches!(app.sidebar, Sidebar::Hidden) => {
            Some(Action::SidebarFolder)
        }
        KeyCode::Char('f') if ctrl => Some(Action::SidebarFilter),
        KeyCode::Char(']') if !matches!(app.sidebar, Sidebar::Hidden) => {
            Some(Action::SidebarMove(1))
        }
        KeyCode::Char('[') if !matches!(app.sidebar, Sidebar::Hidden) => {
            Some(Action::SidebarMove(-1))
        }
        _ => None,
    }
}

/// Map a click or wheel event to an action.
///
/// Button presses and drags are handled by the caller so a drag does not also
/// activate the control under the pointer.
pub fn mouse_action(hits: &HitMap, mouse: MouseEvent) -> Option<Action> {
    let position = Position::new(mouse.column, mouse.row);
    match mouse.kind {
        MouseEventKind::ScrollUp => scroll_target(hits, position, -3),
        MouseEventKind::ScrollDown => scroll_target(hits, position, 3),
        MouseEventKind::ScrollLeft => Some(Action::Back),
        MouseEventKind::ScrollRight => Some(Action::Forward),
        MouseEventKind::Up(button) => click(hits, position, button),
        _ => None,
    }
}

fn scroll_target(hits: &HitMap, position: Position, delta: i32) -> Option<Action> {
    if hits.tab_strip.is_some_and(|area| area.contains(position)) {
        return Some(Action::ShiftTabs(delta.signum()));
    }
    if hits
        .sidebar_area
        .is_some_and(|area| area.contains(position))
    {
        return Some(Action::SidebarMove(delta.signum()));
    }
    if hits.list_area.is_some_and(|area| area.contains(position)) {
        return match hits.panel {
            Some(Panel::Settings) => Some(Action::SettingMove(delta.signum())),
            Some(Panel::Browsers { .. }) => Some(Action::BrowserMove(delta.signum())),
            Some(Panel::Files { .. }) => Some(Action::PickerMove(delta.signum())),
            Some(Panel::Help) | None => Some(Action::ScrollLines(delta)),
        };
    }
    Some(Action::ScrollLines(delta))
}

fn click(hits: &HitMap, position: Position, button: MouseButton) -> Option<Action> {
    let new_tab = button == MouseButton::Middle;
    if contains(hits.back, position) {
        return Some(Action::Back);
    }
    if contains(hits.forward, position) {
        return Some(Action::Forward);
    }
    if contains(hits.reload, position) {
        return Some(Action::Reload);
    }
    if contains(hits.stop, position) {
        return Some(Action::Stop);
    }
    if contains(hits.url, position) {
        if hits.editing {
            let column = position
                .x
                .saturating_sub(hits.url.map(|rect| rect.x).unwrap_or(0));
            let mut cursor = column.saturating_sub(hits.prompt_origin) as usize;
            if hits.prompt_caret != u16::MAX && cursor > hits.prompt_caret as usize {
                cursor = cursor.saturating_sub(1);
            }
            return Some(Action::PlaceCursor(cursor));
        }
        return Some(Action::Location);
    }
    if contains(hits.browser, position) {
        return Some(Action::Browsers);
    }
    for (rect, url) in &hits.bookmark_links {
        if rect.contains(position) {
            return Some(Action::OpenLink {
                url: url.clone(),
                new_tab,
            });
        }
    }
    if contains(hits.tab_earlier, position) {
        return Some(Action::ShiftTabs(-1));
    }
    if contains(hits.tab_later, position) {
        return Some(Action::ShiftTabs(1));
    }
    if contains(hits.new_tab, position) {
        return Some(Action::NewTab);
    }
    for (rect, index) in &hits.tab_close {
        if rect.contains(position) {
            return Some(Action::CloseTabAt(*index));
        }
    }
    for (rect, index) in &hits.tabs {
        if rect.contains(position) {
            return Some(if button == MouseButton::Right {
                Action::CloseTabAt(*index)
            } else {
                Action::SelectTab(*index)
            });
        }
    }
    if contains(hits.sidebar_title, position) {
        return Some(Action::CloseSidebar);
    }
    for (rect, index) in &hits.sidebar {
        if rect.contains(position) {
            return Some(Action::SidebarActivate {
                index: *index,
                new_tab,
            });
        }
    }
    for (rect, index) in &hits.list_rows {
        if rect.contains(position) {
            return match hits.panel {
                Some(Panel::Settings) => Some(Action::SettingPick(*index)),
                Some(Panel::Browsers { .. }) => Some(Action::BrowserPick(*index)),
                Some(Panel::Files { .. }) => Some(Action::PickerPick(*index)),
                Some(Panel::Help) | None => None,
            };
        }
    }
    if let Some(area) = hits.page {
        if area.contains(position) {
            return Some(Action::PageClick {
                col: position.x,
                row: position.y,
                new_tab,
            });
        }
    }
    for (rect, value) in &hits.suggestions {
        if rect.contains(position) {
            return Some(Action::OpenLink {
                url: value.clone(),
                new_tab,
            });
        }
    }
    for line in &hits.lines {
        if line.rect.contains(position) {
            return Some(Action::ActivateId {
                element_id: line.element_id.clone(),
                href: line.href.clone(),
                new_tab,
            });
        }
    }
    if contains(hits.help, position) {
        return Some(Action::Help);
    }
    None
}

fn contains(rect: Option<Rect>, position: Position) -> bool {
    rect.is_some_and(|rect| rect.contains(position))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn help_lists_location_and_quit() {
        let text = help_lines()
            .iter()
            .map(|(keys, _)| *keys)
            .collect::<Vec<_>>()
            .join(" ");
        assert!(text.contains("ctrl+l"));
        assert!(text.contains('q'));
    }

    #[test]
    fn media_keys_map_to_playback() {
        use crate::playback::MediaAction;
        let root = std::env::temp_dir().join(format!("rover-keys-{}", uuid::Uuid::new_v4()));
        let app = App::open(root, None, false).expect("app");
        let key = |code| key_action(&app, KeyEvent::new(code, KeyModifiers::NONE));
        assert_eq!(
            key(KeyCode::Char('p')),
            Some(Action::Media(MediaAction::Toggle))
        );
        assert_eq!(
            key(KeyCode::Right),
            Some(Action::Media(MediaAction::Seek(5)))
        );
        assert_eq!(
            key(KeyCode::Char(',')),
            Some(Action::Media(MediaAction::Seek(-10)))
        );
        assert_eq!(
            key(KeyCode::Char('V')),
            Some(Action::Media(MediaAction::Volume(10)))
        );
        assert_eq!(
            key(KeyCode::Char('m')),
            Some(Action::Media(MediaAction::Mute))
        );
    }

    fn event(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::empty(),
        }
    }

    #[test]
    fn mouse_click_waits_for_release() {
        let hits = HitMap {
            back: Some(Rect::new(0, 0, 3, 1)),
            ..HitMap::default()
        };
        let press = event(MouseEventKind::Down(MouseButton::Left), 1, 0);
        assert_eq!(mouse_action(&hits, press), None);
        let release = event(MouseEventKind::Up(MouseButton::Left), 1, 0);
        assert_eq!(mouse_action(&hits, release), Some(Action::Back));
    }

    #[test]
    fn wheel_over_sidebar_moves_the_sidebar() {
        let hits = HitMap {
            sidebar_area: Some(Rect::new(40, 2, 20, 10)),
            ..HitMap::default()
        };
        let wheel = event(MouseEventKind::ScrollDown, 42, 4);
        assert_eq!(mouse_action(&hits, wheel), Some(Action::SidebarMove(1)));
    }

    #[test]
    fn wheel_over_settings_moves_the_list() {
        let hits = HitMap {
            panel: Some(Panel::Settings),
            list_area: Some(Rect::new(0, 2, 40, 10)),
            ..HitMap::default()
        };
        let wheel = event(MouseEventKind::ScrollUp, 4, 5);
        assert_eq!(mouse_action(&hits, wheel), Some(Action::SettingMove(-1)));
    }

    #[test]
    fn click_link_and_middle_click_opens_a_tab() {
        let mut hits = HitMap::default();
        hits.lines.push(crate::ui::LineHit {
            rect: Rect::new(0, 4, 40, 1),
            element_id: "a".into(),
            href: Some("https://example.com".into()),
            kind: crate::interaction::InteractiveKind::Link,
        });
        let left = event(MouseEventKind::Up(MouseButton::Left), 3, 4);
        assert_eq!(
            mouse_action(&hits, left),
            Some(Action::ActivateId {
                element_id: "a".into(),
                href: Some("https://example.com".into()),
                new_tab: false,
            })
        );
        let middle = event(MouseEventKind::Up(MouseButton::Middle), 3, 4);
        assert!(matches!(
            mouse_action(&hits, middle),
            Some(Action::ActivateId { new_tab: true, .. })
        ));
    }

    #[test]
    fn prompt_editing_keys_map_to_actions() {
        let press = |code, modifiers| {
            prompt_key(
                KeyEvent::new(code, modifiers),
                modifiers.contains(KeyModifiers::CONTROL),
            )
        };
        assert_eq!(
            press(KeyCode::Delete, KeyModifiers::NONE),
            Some(Action::DeleteForward)
        );
        assert_eq!(
            press(KeyCode::Left, KeyModifiers::CONTROL),
            Some(Action::MoveWord(-1))
        );
        assert_eq!(
            press(KeyCode::Right, KeyModifiers::ALT),
            Some(Action::MoveWord(1))
        );
        assert_eq!(
            press(KeyCode::Char('w'), KeyModifiers::CONTROL),
            Some(Action::DeleteWord)
        );
        assert_eq!(
            press(KeyCode::Backspace, KeyModifiers::ALT),
            Some(Action::DeleteWord)
        );
        assert_eq!(
            press(KeyCode::Char('a'), KeyModifiers::CONTROL),
            Some(Action::MoveCursor(-10_000))
        );
        assert_eq!(
            press(KeyCode::Char('é'), KeyModifiers::NONE),
            Some(Action::Insert('é'))
        );
    }

    #[test]
    fn click_in_the_prompt_places_the_cursor() {
        let hits = HitMap {
            url: Some(Rect::new(10, 0, 30, 1)),
            editing: true,
            prompt_origin: 9,
            prompt_caret: u16::MAX,
            ..HitMap::default()
        };
        let click = event(MouseEventKind::Up(MouseButton::Left), 22, 0);
        assert_eq!(mouse_action(&hits, click), Some(Action::PlaceCursor(3)));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod typing_tests {
    use super::*;
    use crossterm::event::KeyEventKind;

    fn event(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        let mut key = KeyEvent::new(code, modifiers);
        key.kind = KeyEventKind::Press;
        key
    }

    #[test]
    fn letters_and_shortcuts_keep_their_modifiers() {
        let plain = page_key(event(KeyCode::Char('a'), KeyModifiers::NONE)).unwrap();
        assert_eq!(plain.typed_char(), Some('a'));
        let shortcut = page_key(event(KeyCode::Char('a'), KeyModifiers::CONTROL)).unwrap();
        assert!(shortcut.ctrl);
        assert_eq!(shortcut.typed_char(), None);
        let upper = page_key(event(KeyCode::Char('É'), KeyModifiers::SHIFT)).unwrap();
        assert_eq!(upper.typed_char(), Some('É'));
    }

    #[test]
    fn named_keys_map_and_backtab_is_shift_tab() {
        let back = page_key(event(KeyCode::BackTab, KeyModifiers::SHIFT)).unwrap();
        assert_eq!(back.key, Key::Tab);
        assert!(back.shift);
        assert_eq!(
            page_key(event(KeyCode::Left, KeyModifiers::NONE))
                .unwrap()
                .key,
            Key::Left
        );
        assert_eq!(
            page_key(event(KeyCode::F(5), KeyModifiers::NONE))
                .unwrap()
                .key,
            Key::F(5)
        );
        assert!(page_key(event(KeyCode::F(20), KeyModifiers::NONE)).is_none());
    }

    #[test]
    fn browser_shortcuts_stay_with_rover_while_typing() {
        assert_eq!(
            typing_key(event(KeyCode::Esc, KeyModifiers::NONE)),
            Some(Action::StopTyping)
        );
        assert_eq!(
            typing_key(event(KeyCode::Char('l'), KeyModifiers::CONTROL)),
            Some(Action::Location)
        );
        assert!(matches!(
            typing_key(event(KeyCode::Char('j'), KeyModifiers::NONE)),
            Some(Action::PageKey(_))
        ));
    }
}
