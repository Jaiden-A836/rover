//! Protocol clients used by browser adapters.
//!
//! The rest of Rover does not import these modules.

pub mod bidi;
pub mod cdp;
pub mod http;
pub mod input;
pub mod webdriver;
pub mod ws;

use serde_json::Value;

/// Find a string result inside a CDP or BiDi evaluation payload.
pub fn json_string(value: &Value) -> Option<String> {
    fn find(value: &Value, depth: u8) -> Option<String> {
        if depth > 6 {
            return None;
        }
        let object = value.as_object()?;
        if object.get("type").and_then(Value::as_str) == Some("string") {
            if let Some(text) = object.get("value").and_then(Value::as_str) {
                return Some(text.to_string());
            }
        }
        for key in ["result", "value"] {
            if let Some(child) = object.get(key) {
                if let Some(found) = find(child, depth + 1) {
                    return Some(found);
                }
            }
        }
        None
    }
    find(value, 0)
}
