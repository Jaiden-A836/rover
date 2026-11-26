//! Keyboard and mouse messages for the browser protocols.
//!
//! The builders are pure so each protocol's payloads can be tested without a
//! browser. The senders put them on the wire.

use crate::browser::protocols::ws::WsClient;
use crate::error::RoverError;
use crate::interaction::{Key, PageKey};
use serde_json::{Value, json};
use std::time::Duration;

const CALL_LIMIT: Duration = Duration::from_secs(10);

/// The key down and key up messages for one key press, in order.
pub fn cdp_key_events(key: &PageKey) -> Vec<Value> {
    let text = key.key_down_text();
    let mut down = json!({
        "type": if text.is_some() { "keyDown" } else { "rawKeyDown" },
        "modifiers": key.modifier_bits(),
        "key": key.dom_key(),
        "code": key.dom_code(),
        "windowsVirtualKeyCode": key.virtual_key(),
        "nativeVirtualKeyCode": key.virtual_key(),
    });
    if let Some(text) = &text {
        down["text"] = json!(text);
        down["unmodifiedText"] = json!(text);
    }
    if let Some(command) = key.edit_command() {
        down["commands"] = json!([command]);
    }
    let up = json!({
        "type": "keyUp",
        "modifiers": key.modifier_bits(),
        "key": key.dom_key(),
        "code": key.dom_code(),
        "windowsVirtualKeyCode": key.virtual_key(),
        "nativeVirtualKeyCode": key.virtual_key(),
    });
    vec![down, up]
}

/// Mouse messages for a left click at a point in the browser window.
pub fn cdp_click_events(x: f64, y: f64) -> Vec<Value> {
    vec![
        json!({ "type": "mouseMoved", "x": x, "y": y }),
        json!({ "type": "mousePressed", "x": x, "y": y, "button": "left", "buttons": 1, "clickCount": 1 }),
        json!({ "type": "mouseReleased", "x": x, "y": y, "button": "left", "buttons": 0, "clickCount": 1 }),
    ]
}

/// Move the pointer to a point through the DevTools protocol.
pub async fn cdp_hover(page: &WsClient, x: f64, y: f64) -> Result<(), RoverError> {
    page.call(
        "Input.dispatchMouseEvent",
        json!({ "type": "mouseMoved", "x": x, "y": y, "button": "none", "buttons": 0 }),
        CALL_LIMIT,
    )
    .await?;
    Ok(())
}

/// Send a key press through the DevTools protocol.
pub async fn cdp_press(page: &WsClient, key: &PageKey) -> Result<(), RoverError> {
    for event in cdp_key_events(key) {
        page.call("Input.dispatchKeyEvent", event, CALL_LIMIT)
            .await?;
    }
    Ok(())
}

/// Insert text as one edit through the DevTools protocol.
pub async fn cdp_insert(page: &WsClient, text: &str) -> Result<(), RoverError> {
    page.call("Input.insertText", json!({ "text": text }), CALL_LIMIT)
        .await?;
    Ok(())
}

/// Click a point through the DevTools protocol.
pub async fn cdp_click(page: &WsClient, x: f64, y: f64) -> Result<(), RoverError> {
    for event in cdp_click_events(x, y) {
        page.call("Input.dispatchMouseEvent", event, CALL_LIMIT)
            .await?;
    }
    Ok(())
}

/// WebDriver key actions for a key press, modifiers held around it.
pub fn bidi_key_actions(key: &PageKey) -> Vec<Value> {
    let modifiers = [
        (key.ctrl, '\u{e009}'),
        (key.alt, '\u{e00a}'),
        (
            key.shift && !matches!(key.key, Key::Char(_)) || key.shift && key.ctrl,
            '\u{e008}',
        ),
        (key.meta, '\u{e03d}'),
    ];
    let held: Vec<char> = modifiers
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, ch)| *ch)
        .collect();
    let mut actions: Vec<Value> = held
        .iter()
        .map(|ch| json!({ "type": "keyDown", "value": ch.to_string() }))
        .collect();
    let value = if key.ctrl || key.alt || key.meta {
        key.webdriver_value().to_lowercase()
    } else {
        key.webdriver_value()
    };
    actions.push(json!({ "type": "keyDown", "value": value }));
    actions.push(json!({ "type": "keyUp", "value": value }));
    for ch in held.iter().rev() {
        actions.push(json!({ "type": "keyUp", "value": ch.to_string() }));
    }
    actions
}

/// WebDriver key actions that type each character of `text`.
pub fn bidi_text_actions(text: &str) -> Vec<Value> {
    let mut actions = Vec::new();
    for ch in text.chars() {
        let value = if ch == '\n' { '\u{e006}' } else { ch };
        actions.push(json!({ "type": "keyDown", "value": value.to_string() }));
        actions.push(json!({ "type": "keyUp", "value": value.to_string() }));
    }
    actions
}

/// Run a list of key actions in a browsing context.
pub async fn bidi_keys(
    client: &WsClient,
    context: &str,
    actions: Vec<Value>,
) -> Result<(), RoverError> {
    if actions.is_empty() {
        return Ok(());
    }
    client
        .call(
            "input.performActions",
            json!({
                "context": context,
                "actions": [{ "type": "key", "id": "rover-keys", "actions": actions }],
            }),
            Duration::from_secs(20),
        )
        .await?;
    Ok(())
}

/// Click a point in a browsing context with the pointer.
pub async fn bidi_click(
    client: &WsClient,
    context: &str,
    x: f64,
    y: f64,
) -> Result<(), RoverError> {
    client
        .call(
            "input.performActions",
            json!({
                "context": context,
                "actions": [{
                    "type": "pointer",
                    "id": "rover-mouse",
                    "parameters": { "pointerType": "mouse" },
                    "actions": [
                        { "type": "pointerMove", "x": x.round() as i64, "y": y.round() as i64, "origin": "viewport" },
                        { "type": "pointerDown", "button": 0 },
                        { "type": "pointerUp", "button": 0 },
                    ],
                }],
            }),
            CALL_LIMIT,
        )
        .await?;
    Ok(())
}

/// Move the pointer to a point in a browsing context.
pub async fn bidi_hover(
    client: &WsClient,
    context: &str,
    x: f64,
    y: f64,
) -> Result<(), RoverError> {
    client
        .call(
            "input.performActions",
            json!({
                "context": context,
                "actions": [{
                    "type": "pointer",
                    "id": "rover-mouse",
                    "parameters": { "pointerType": "mouse" },
                    "actions": [
                        { "type": "pointerMove", "x": x.round() as i64, "y": y.round() as i64, "origin": "viewport" },
                    ],
                }],
            }),
            CALL_LIMIT,
        )
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_carries_text_and_letters_with_ctrl_carry_a_command() {
        let events = cdp_key_events(&PageKey::plain(Key::Enter));
        assert_eq!(events[0]["type"], "keyDown");
        assert_eq!(events[0]["text"], "\r");
        assert_eq!(events[1]["type"], "keyUp");

        let mut select_all = PageKey::plain(Key::Char('a'));
        select_all.ctrl = true;
        let events = cdp_key_events(&select_all);
        assert_eq!(events[0]["type"], "rawKeyDown");
        assert_eq!(events[0]["modifiers"], 2);
        assert_eq!(events[0]["commands"][0], "selectAll");
        assert!(events[0].get("text").is_none());
    }

    #[test]
    fn click_is_move_press_release() {
        let kinds: Vec<_> = cdp_click_events(1.0, 2.0)
            .iter()
            .map(|event| event["type"].as_str().unwrap_or("").to_string())
            .collect();
        assert_eq!(kinds, ["mouseMoved", "mousePressed", "mouseReleased"]);
    }

    #[test]
    fn webdriver_modifiers_wrap_the_key() {
        let mut key = PageKey::plain(Key::Char('A'));
        key.ctrl = true;
        let actions = bidi_key_actions(&key);
        assert_eq!(actions.len(), 4);
        assert_eq!(actions[0]["value"], "\u{e009}");
        assert_eq!(actions[1]["value"], "a");
        assert_eq!(actions[3]["value"], "\u{e009}");
        let plain = bidi_key_actions(&PageKey::plain(Key::Tab));
        assert_eq!(plain.len(), 2);
        assert_eq!(plain[0]["value"], "\u{e004}");
    }

    #[test]
    fn text_types_every_character() {
        assert_eq!(bidi_text_actions("hé").len(), 4);
        assert_eq!(bidi_text_actions("\n")[0]["value"], "\u{e006}");
    }
}
