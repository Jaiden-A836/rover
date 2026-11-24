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
    /// A button or submit control.
    Button,
    /// A file input. Rover does not read the file.
    File,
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
    fn encodes_field_values_as_json() {
        let script = set_value_script("field1", "a\"b").unwrap();
        assert!(script.contains(r#""a\"b""#));
        assert!(!script.contains("a\"b"));
    }
}
