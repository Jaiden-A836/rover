//! Keyboard and mouse actions.

use crate::app::{App, Mode, Sidebar};
use crate::ui::HitMap;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};

/// A user action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Leave Rover.
    Quit,
    /// Edit the location.
    Location,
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
    /// Next tab.
    NextTab,
    /// Previous tab.
    PrevTab,
    /// Select a tab by index.
    SelectTab(usize),
    /// Move the selection.
    Move(i32),
    /// Scroll the document.
    ScrollLines(i32),
    /// Jump to the top.
    Top,
    /// Jump to the bottom.
    Bottom,
    /// Activate the selection.
    Activate { new_tab: bool },
    /// Activate an element from a click.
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
    /// Cycle presentation.
    Presentation,
    /// Copy the selection.
    Copy,
    /// Launch the selected browser again.
    Reconnect,
    /// Move the settings cursor.
    SettingMove(i32),
    /// Cycle a setting.
    SettingCycle(i32),
    /// Edit the selected setting.
    SettingEdit,
    /// Move the browser cursor.
    BrowserMove(i32),
    /// Use the selected browser.
    BrowserConnect,
    /// Add an executable.
    BrowserAdd,
    /// Set a profile directory.
    BrowserProfile,
    /// Move the sidebar cursor.
    SidebarMove(i32),
    /// Select a sidebar row.
    SidebarPick(usize),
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
    /// Clear the prompt.
    ClearLine,
}

/// Shortcut descriptions used by the help screen.
pub fn help_lines() -> &'static [(&'static str, &'static str)] {
    &[
        ("ctrl+l  /", "Location"),
        ("enter", "Activate the selection"),
        ("ctrl+enter", "Open in a new tab, or submit a field"),
        ("esc", "Close overlay, cancel, or stop"),
        ("alt+left / alt+right", "Back / forward"),
        ("ctrl+r  f5", "Reload"),
        ("ctrl+t / ctrl+w", "New tab / close tab"),
        ("ctrl+tab / ctrl+shift+tab", "Next / previous tab"),
        ("alt+1 to alt+8", "Switch tab"),
        ("j k  down up", "Move between controls"),
        ("pgdn pgup space", "Scroll"),
        ("g / G", "Top / bottom"),
        ("ctrl+d", "Bookmark this page"),
        (
            "ctrl+b / ctrl+h / ctrl+j",
            "Bookmarks / history / downloads",
        ),
        ("s / o", "Settings / browsers"),
        ("f2", "Document, screenshot, or native window"),
        ("y", "Copy the selection"),
        ("?  f1", "Help"),
        ("q", "Quit"),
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
    if matches!(app.mode, Mode::Prompt(_)) {
        return prompt_key(key, ctrl);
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
    browse_key(app, key, ctrl, alt, shift)
}

fn prompt_key(key: KeyEvent, ctrl: bool) -> Option<Action> {
    let modified = key
        .modifiers
        .intersects(KeyModifiers::ALT | KeyModifiers::SUPER | KeyModifiers::META);
    match key.code {
        KeyCode::Enter if ctrl => Some(Action::SubmitForm),
        KeyCode::Enter => Some(Action::Submit),
        KeyCode::Esc => Some(Action::Cancel),
        KeyCode::Backspace => Some(Action::Backspace),
        KeyCode::Left => Some(Action::MoveCursor(-1)),
        KeyCode::Right => Some(Action::MoveCursor(1)),
        KeyCode::Home => Some(Action::MoveCursor(-10_000)),
        KeyCode::End => Some(Action::MoveCursor(10_000)),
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
        KeyCode::Char('s') => Some(Action::Settings),
        KeyCode::Char('o') => Some(Action::Browsers),
        KeyCode::F(2) => Some(Action::Presentation),
        KeyCode::Char('y') => Some(Action::Copy),
        KeyCode::Char('r') if !app.connected => Some(Action::Reconnect),
        KeyCode::Char('j') | KeyCode::Down => Some(Action::Move(1)),
        KeyCode::Char('k') | KeyCode::Up => Some(Action::Move(-1)),
        KeyCode::PageDown | KeyCode::Char(' ') => Some(Action::ScrollLines(8)),
        KeyCode::PageUp => Some(Action::ScrollLines(-8)),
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

/// Map a mouse event to an action.
pub fn mouse_action(hits: &HitMap, mouse: MouseEvent) -> Option<Action> {
    let position = Position::new(mouse.column, mouse.row);
    match mouse.kind {
        MouseEventKind::ScrollUp => scroll_target(hits, position, -3),
        MouseEventKind::ScrollDown => scroll_target(hits, position, 3),
        MouseEventKind::Down(button) => click(hits, position, button),
        _ => None,
    }
}

fn scroll_target(hits: &HitMap, position: Position, delta: i32) -> Option<Action> {
    if hits
        .sidebar_area
        .is_some_and(|area| area.contains(position))
    {
        Some(Action::SidebarMove(delta.signum()))
    } else {
        Some(Action::ScrollLines(delta))
    }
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
        return Some(Action::Location);
    }
    if contains(hits.browser, position) {
        return Some(Action::Browsers);
    }
    if contains(hits.new_tab, position) {
        return Some(Action::NewTab);
    }
    for (rect, index) in &hits.tabs {
        if rect.contains(position) {
            return Some(Action::SelectTab(*index));
        }
    }
    for (rect, index) in &hits.sidebar {
        if rect.contains(position) {
            return Some(if new_tab {
                Action::SidebarOpen { new_tab: true }
            } else {
                Action::SidebarPick(*index)
            });
        }
    }
    for line in &hits.lines {
        if line.y == position.y {
            return Some(Action::ActivateId {
                element_id: line.element_id.clone(),
                href: line.href.clone(),
                new_tab,
            });
        }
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
}
