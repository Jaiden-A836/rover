//! Page interactions expressed without a browser protocol.
//!
//! Adapters turn these operations into CDP or WebDriver BiDi calls. Element
//! ids are created by Rover's extraction script and are checked again before
//! they are placed into JavaScript.

use crate::error::RoverError;
use serde::{Deserialize, Serialize};

/// Something the user can activate on a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractiveKind {
    /// A link.
    Link,
    /// A text-like field.
    Field,
    /// A password field. Rover does not store the value.
    Password,
    /// A drop-down list. It is set from a typed value, not typed into.
    Select,
    /// A button or submit control.
    Button,
    /// A file input. Rover does not read the file.
    File,
    /// A video or audio player. Activating it plays or pauses.
    Media,
}

/// A user action to perform in the selected browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Interaction {
    /// Click an element.
    Activate { element_id: String },
    /// Set a field value and dispatch input events.
    SetValue { element_id: String, value: String },
    /// Submit the form that owns an element.
    Submit { element_id: String },
    /// Click whatever is at a point of the page, in page pixels. Used for
    /// controls the extraction did not mark, such as picture tiles.
    ClickAt { x: i32, y: i32 },
}

/// Build the script that clicks the element at a page point.
pub fn click_at_script(x: i32, y: i32) -> String {
    format!(
        r#"(function() {{ try {{ var el = document.elementFromPoint({x}, {y} - window.scrollY); if (!el) return JSON.stringify({{ok:false, error:"nothing there"}}); var o = {{bubbles:true, cancelable:true, clientX:{x}, clientY:{y} - window.scrollY, view:window}}; el.dispatchEvent(new MouseEvent("mousedown", o)); el.dispatchEvent(new MouseEvent("mouseup", o)); el.click(); return JSON.stringify({{ok:true}}); }} catch (e) {{ return JSON.stringify({{ok:false, error:String(e)}}); }} }})()"#
    )
}

/// Build the script that clicks an element Rover previously marked.
pub fn activation_script(element_id: &str) -> Result<String, RoverError> {
    let element_id = check_id(element_id)?;
    Ok(format!(
        r#"(function() {{ try {{ var el = document.querySelector('[data-rover-id="{element_id}"]'); if (!el) return JSON.stringify({{ok:false, error:"missing"}}); el.click(); return JSON.stringify({{ok:true, href: el.href || ""}}); }} catch (e) {{ return JSON.stringify({{ok:false, error:String(e)}}); }} }})()"#
    ))
}

/// Build the script that sets a field value.
///
/// The value is JSON-encoded. Password values are sent only to the browser and
/// are not written into Rover's history or logs by this function.
pub fn set_value_script(element_id: &str, value: &str) -> Result<String, RoverError> {
    let element_id = check_id(element_id)?;
    let encoded = serde_json::to_string(value)?;
    Ok(format!(
        r#"(function() {{ try {{ var el = document.querySelector('[data-rover-id="{element_id}"]'); if (!el) return JSON.stringify({{ok:false, error:"missing"}}); el.focus(); el.value = {encoded}; el.dispatchEvent(new Event("input", {{bubbles:true}})); el.dispatchEvent(new Event("change", {{bubbles:true}})); return JSON.stringify({{ok:true}}); }} catch (e) {{ return JSON.stringify({{ok:false, error:String(e)}}); }} }})()"#
    ))
}

/// Build the script that submits the surrounding form.
pub fn submit_script(element_id: &str) -> Result<String, RoverError> {
    let element_id = check_id(element_id)?;
    Ok(format!(
        r#"(function() {{ try {{ var el = document.querySelector('[data-rover-id="{element_id}"]'); if (!el) return JSON.stringify({{ok:false, error:"missing"}}); var form = el.form || (el.closest && el.closest("form")); if (form && form.requestSubmit) form.requestSubmit(); else if (form) form.submit(); else el.click(); return JSON.stringify({{ok:true}}); }} catch (e) {{ return JSON.stringify({{ok:false, error:String(e)}}); }} }})()"#
    ))
}

/// Scroll the browser window by a pixel delta.
pub fn scroll_script(delta_y: i32) -> String {
    format!(
        r#"(function() {{ window.scrollBy(0, {delta_y}); return JSON.stringify({{ok:true, y: window.scrollY || 0}}); }})()"#
    )
}

/// Read the title, URL, and ready state.
pub fn state_script() -> &'static str {
    r#"(function() { return JSON.stringify({ title: document.title || "", url: location.href, ready: document.readyState, scrollY: window.scrollY || 0 }); })()"#
}

/// Stop the browser's current load.
pub fn stop_script() -> &'static str {
    r#"(function() { window.stop(); return JSON.stringify({ok:true}); })()"#
}

/// A key as the page should see it, independent of the terminal library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A character key. The character is what the keyboard produced.
    Char(char),
    /// Enter or Return.
    Enter,
    /// Tab.
    Tab,
    /// Backspace.
    Backspace,
    /// Forward delete.
    Delete,
    /// Escape.
    Escape,
    /// Arrow left.
    Left,
    /// Arrow right.
    Right,
    /// Arrow up.
    Up,
    /// Arrow down.
    Down,
    /// Home.
    Home,
    /// End.
    End,
    /// Page up.
    PageUp,
    /// Page down.
    PageDown,
    /// Insert.
    Insert,
    /// A function key, 1 to 12.
    F(u8),
}

/// A key press with its modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageKey {
    /// The key.
    pub key: Key,
    /// Control is held.
    pub ctrl: bool,
    /// Alt or Option is held.
    pub alt: bool,
    /// Shift is held.
    pub shift: bool,
    /// Command, Windows or Super is held.
    pub meta: bool,
}

impl PageKey {
    /// A key with no modifiers.
    pub fn plain(key: Key) -> Self {
        Self {
            key,
            ctrl: false,
            alt: false,
            shift: false,
            meta: false,
        }
    }

    /// The character this press types, when it types one. Shortcuts do not.
    pub fn typed_char(&self) -> Option<char> {
        match self.key {
            Key::Char(ch) if !self.ctrl && !self.alt && !self.meta && !ch.is_control() => Some(ch),
            _ => None,
        }
    }

    /// Modifier bits in the form the DevTools protocol uses.
    pub fn modifier_bits(&self) -> u8 {
        u8::from(self.alt)
            | u8::from(self.ctrl) << 1
            | u8::from(self.meta) << 2
            | u8::from(self.shift) << 3
    }

    /// The `key` value of a DOM keyboard event.
    pub fn dom_key(&self) -> String {
        match self.key {
            Key::Char(ch) => ch.to_string(),
            Key::Enter => "Enter".into(),
            Key::Tab => "Tab".into(),
            Key::Backspace => "Backspace".into(),
            Key::Delete => "Delete".into(),
            Key::Escape => "Escape".into(),
            Key::Left => "ArrowLeft".into(),
            Key::Right => "ArrowRight".into(),
            Key::Up => "ArrowUp".into(),
            Key::Down => "ArrowDown".into(),
            Key::Home => "Home".into(),
            Key::End => "End".into(),
            Key::PageUp => "PageUp".into(),
            Key::PageDown => "PageDown".into(),
            Key::Insert => "Insert".into(),
            Key::F(n) => format!("F{n}"),
        }
    }

    /// The `code` value of a DOM keyboard event, empty when unknown.
    pub fn dom_code(&self) -> String {
        match self.key {
            Key::Char(ch) if ch.is_ascii_alphabetic() => {
                format!("Key{}", ch.to_ascii_uppercase())
            }
            Key::Char(ch) if ch.is_ascii_digit() => format!("Digit{ch}"),
            Key::Char(' ') => "Space".into(),
            Key::Char(_) => String::new(),
            Key::Left => "ArrowLeft".into(),
            Key::Right => "ArrowRight".into(),
            Key::Up => "ArrowUp".into(),
            Key::Down => "ArrowDown".into(),
            _ => self.dom_key(),
        }
    }

    /// The Windows virtual key code, 0 when unknown.
    pub fn virtual_key(&self) -> u32 {
        match self.key {
            Key::Char(ch) if ch.is_ascii_alphabetic() => u32::from(ch.to_ascii_uppercase()),
            Key::Char(ch) if ch.is_ascii_digit() || ch == ' ' => u32::from(ch),
            Key::Char(_) => 0,
            Key::Backspace => 8,
            Key::Tab => 9,
            Key::Enter => 13,
            Key::Escape => 27,
            Key::PageUp => 33,
            Key::PageDown => 34,
            Key::End => 35,
            Key::Home => 36,
            Key::Left => 37,
            Key::Up => 38,
            Key::Right => 39,
            Key::Down => 40,
            Key::Insert => 45,
            Key::Delete => 46,
            Key::F(n) => 111 + u32::from(n),
        }
    }

    /// The text a key down carries, for keys that insert something.
    pub fn key_down_text(&self) -> Option<String> {
        match self.key {
            Key::Enter => Some("\r".into()),
            _ => self.typed_char().map(String::from),
        }
    }

    /// The browser editing command this shortcut stands for.
    pub fn edit_command(&self) -> Option<&'static str> {
        let Key::Char(ch) = self.key else {
            return None;
        };
        if !(self.ctrl || self.meta) || self.alt {
            return None;
        }
        match (ch.to_ascii_lowercase(), self.shift) {
            ('a', false) => Some("selectAll"),
            ('c', false) => Some("copy"),
            ('x', false) => Some("cut"),
            ('v', false) => Some("paste"),
            ('z', false) => Some("undo"),
            ('z', true) | ('y', false) => Some("redo"),
            _ => None,
        }
    }

    /// The WebDriver key value for this key, as one string.
    pub fn webdriver_value(&self) -> String {
        let code = |point: u32| char::from_u32(point).unwrap_or('\u{e000}').to_string();
        match self.key {
            Key::Char(ch) => ch.to_string(),
            Key::Backspace => code(0xE003),
            Key::Tab => code(0xE004),
            Key::Enter => code(0xE006),
            Key::Escape => code(0xE00C),
            Key::PageUp => code(0xE00E),
            Key::PageDown => code(0xE00F),
            Key::End => code(0xE010),
            Key::Home => code(0xE011),
            Key::Left => code(0xE012),
            Key::Up => code(0xE013),
            Key::Right => code(0xE014),
            Key::Down => code(0xE015),
            Key::Insert => code(0xE016),
            Key::Delete => code(0xE017),
            Key::F(n) => code(0xE031 + u32::from(n.clamp(1, 12)) - 1),
        }
    }
}

/// Something the page receives as if the user did it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputEvent {
    /// A mouse click at a page point, in the same units as [`Interaction::ClickAt`].
    Click { x: i32, y: i32 },
    /// The pointer resting on a page point, so hover styles and menus show.
    Hover { x: i32, y: i32 },
    /// Put the keyboard focus in a marked element, caret at the end.
    Focus { element_id: String },
    /// Take the keyboard focus out of whatever has it.
    Blur,
    /// Move a focused drop-down list to the next or previous choice.
    SelectStep(i32),
    /// A key press.
    Key(PageKey),
    /// Text typed or pasted.
    Text(String),
}

impl InputEvent {
    /// Whether the page may have moved on afterwards, so Rover reads it again.
    pub fn may_navigate(&self) -> bool {
        match self {
            Self::Click { .. } => true,
            Self::Key(key) => matches!(key.key, Key::Enter),
            _ => false,
        }
    }

    /// Whether the keyboard focus may have changed, so Rover asks where it is.
    pub fn may_move_focus(&self) -> bool {
        match self {
            Self::Click { .. } | Self::Focus { .. } | Self::Blur | Self::SelectStep(_) => true,
            Self::Key(key) => matches!(key.key, Key::Enter | Key::Tab | Key::Escape),
            Self::Text(_) | Self::Hover { .. } => false,
        }
    }
}

/// Where the keyboard focus is after an input event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputOutcome {
    /// Something that takes typed text has the focus.
    pub editable: bool,
    /// Some control, text or not, has the focus, so keys belong to the page.
    pub focused: bool,
    /// The focused control is a drop-down list.
    pub select: bool,
}

impl InputOutcome {
    /// Read the result of [`focus_script`].
    pub fn parse(text: &str) -> Self {
        let value = serde_json::from_str::<serde_json::Value>(text).unwrap_or_default();
        let flag = |name: &str| {
            value
                .get(name)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
        };
        Self {
            editable: flag("editable"),
            focused: flag("focused"),
            select: flag("select"),
        }
    }
}

/// Report whether the focused element takes typed text.
pub fn focus_script() -> &'static str {
    r#"(function() { try { var a = document.activeElement; var guard = 0; while (a && a.shadowRoot && a.shadowRoot.activeElement && guard++ < 8) a = a.shadowRoot.activeElement; var f = !!a && a !== document.body && a !== document.documentElement; var e = f && (a.isContentEditable === true || a.tagName === "TEXTAREA" || a.tagName === "IFRAME" || (a.tagName === "INPUT" && !/^(button|submit|reset|checkbox|radio|image|file|range|color|hidden)$/i.test(a.type || "text"))); return JSON.stringify({editable: e, focused: f, select: f && a.tagName === "SELECT"}); } catch (e) { return JSON.stringify({editable: false, focused: false, select: false}); } })()"#
}

/// Focus a marked element and put the caret after its text.
pub fn focus_element_script(element_id: &str) -> Result<String, RoverError> {
    let element_id = check_id(element_id)?;
    Ok(format!(
        r#"(function() {{ try {{ var el = document.querySelector('[data-rover-id="{element_id}"]'); if (!el) return JSON.stringify({{ok:false, error:"missing"}}); el.focus(); try {{ if (typeof el.setSelectionRange === "function" && el.type !== "email" && el.type !== "number") {{ var n = (el.value || "").length; el.setSelectionRange(n, n); }} else if (el.isContentEditable) {{ var r = document.createRange(); r.selectNodeContents(el); r.collapse(false); var s = window.getSelection(); s.removeAllRanges(); s.addRange(r); }} }} catch (e) {{}} return JSON.stringify({{ok:true}}); }} catch (e) {{ return JSON.stringify({{ok:false, error:String(e)}}); }} }})()"#
    ))
}

/// Move the focused drop-down list by `delta` choices and tell the page.
pub fn select_step_script(delta: i32) -> String {
    format!(
        r#"(function() {{ try {{ var s = document.activeElement; if (!s || s.tagName !== "SELECT") return JSON.stringify({{ok:false}}); var n = s.options.length; var i = Math.max(0, Math.min(n - 1, s.selectedIndex + ({delta}))); if (i !== s.selectedIndex) {{ s.selectedIndex = i; s.dispatchEvent(new Event("input", {{bubbles:true}})); s.dispatchEvent(new Event("change", {{bubbles:true}})); }} return JSON.stringify({{ok:true}}); }} catch (e) {{ return JSON.stringify({{ok:false}}); }} }})()"#
    )
}

/// Remove the keyboard focus from the focused element.
pub fn blur_script() -> &'static str {
    r#"(function() { try { var a = document.activeElement; if (a && a.blur) a.blur(); return JSON.stringify({ok:true}); } catch (e) { return JSON.stringify({ok:false}); } })()"#
}

/// Turn a page point into a point in the browser window.
pub fn viewport_point_script(x: i32, y: i32) -> String {
    format!(
        r#"(function() {{ return JSON.stringify({{x: {x}, y: {y} - (window.scrollY || 0)}}); }})()"#
    )
}

/// Read the point [`viewport_point_script`] returned.
pub fn parse_viewport_point(text: &str) -> Option<(f64, f64)> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    Some((value.get("x")?.as_f64()?, value.get("y")?.as_f64()?))
}

/// Insert text into the focused element as one edit, for browsers whose
/// automation protocol has no direct way to do it. Returns whether it worked.
pub fn insert_text_script(text: &str) -> Result<String, RoverError> {
    let encoded = serde_json::to_string(text)?;
    Ok(format!(
        r#"(function() {{ try {{ return JSON.stringify({{ok: document.execCommand("insertText", false, {encoded})}}); }} catch (e) {{ return JSON.stringify({{ok:false}}); }} }})()"#
    ))
}

fn check_id(id: &str) -> Result<&str, RoverError> {
    if (1..=64).contains(&id.len())
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
    {
        Ok(id)
    } else {
        Err(RoverError::InvalidInput(
            "the page element id is not one Rover created".into(),
        ))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn rejects_ids_that_could_break_out_of_the_script() {
        assert!(activation_script("rabc123").is_ok());
        assert!(activation_script("');alert(1)//").is_err());
    }

    #[test]
    fn typed_characters_are_text_and_shortcuts_are_not() {
        assert_eq!(PageKey::plain(Key::Char('a')).typed_char(), Some('a'));
        let mut shortcut = PageKey::plain(Key::Char('a'));
        shortcut.ctrl = true;
        assert_eq!(shortcut.typed_char(), None);
        assert_eq!(shortcut.edit_command(), Some("selectAll"));
        assert_eq!(PageKey::plain(Key::Enter).typed_char(), None);
        assert_eq!(
            PageKey::plain(Key::Enter).key_down_text().as_deref(),
            Some("\r")
        );
    }

    #[test]
    fn key_names_codes_and_modifiers() {
        let mut key = PageKey::plain(Key::Char('q'));
        key.shift = true;
        key.ctrl = true;
        assert_eq!(key.modifier_bits(), 2 | 8);
        assert_eq!(key.dom_code(), "KeyQ");
        assert_eq!(key.virtual_key(), 81);
        assert_eq!(PageKey::plain(Key::Left).dom_key(), "ArrowLeft");
        assert_eq!(PageKey::plain(Key::F(1)).virtual_key(), 112);
        assert_eq!(PageKey::plain(Key::F(1)).webdriver_value(), "\u{e031}");
        assert_eq!(PageKey::plain(Key::Backspace).webdriver_value(), "\u{e003}");
    }

    #[test]
    fn input_events_say_when_the_page_may_change() {
        assert!(InputEvent::Click { x: 1, y: 1 }.may_navigate());
        assert!(InputEvent::Key(PageKey::plain(Key::Enter)).may_navigate());
        assert!(!InputEvent::Text("a".into()).may_navigate());
        assert!(InputEvent::Key(PageKey::plain(Key::Tab)).may_move_focus());
        assert!(!InputEvent::Key(PageKey::plain(Key::Left)).may_move_focus());
    }

    #[test]
    fn focus_outcome_reads_the_script_result() {
        assert!(InputOutcome::parse(r#"{"editable":true,"focused":true}"#).editable);
        assert!(InputOutcome::parse(r#"{"focused":true}"#).focused);
        assert!(!InputOutcome::parse("nonsense").focused);
        assert_eq!(
            parse_viewport_point(r#"{"x":3,"y":-2.5}"#),
            Some((3.0, -2.5))
        );
    }

    #[test]
    fn encodes_field_values_as_json() {
        let script = set_value_script("field1", "a\"b").unwrap();
        assert!(script.contains(r#""a\"b""#));
        assert!(!script.contains("a\"b"));
    }
}
