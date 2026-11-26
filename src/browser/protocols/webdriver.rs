//! Classic WebDriver over loopback HTTP, used for Safari.
//!
//! Safari is controlled through Apple's `safaridriver`, which speaks the W3C
//! WebDriver protocol (not CDP and not BiDi). Every command is one HTTP
//! request to a driver Rover started on a loopback port.

use crate::browser::protocols::http;
use crate::error::RoverError;
use serde_json::{Value, json};
use std::time::Duration;

const SHORT: Duration = Duration::from_secs(20);
const LONG: Duration = Duration::from_secs(60);

/// Steps that turn Safari automation on. Shown whenever a session is refused.
pub const SAFARI_SETUP: &str = "To turn it on once: \
1) Open Safari > Settings > Developer and tick \"Allow remote automation\" \
(older macOS: Settings > Advanced > \"Show features for web developers\", then Develop menu > \"Allow Remote Automation\"). \
2) In a terminal run `sudo safaridriver --enable` and enter your password. \
3) Try again. Safari opens its own window while Rover controls it.";

/// A WebDriver session on a driver listening at `port`.
#[derive(Debug, Clone)]
pub struct Session {
    port: u16,
    id: String,
}

impl Session {
    /// Open a session and return it with the browser version.
    pub async fn open(port: u16, browser_name: &str) -> Result<(Self, String), RoverError> {
        let body = json!({
            "capabilities": { "alwaysMatch": { "browserName": browser_name } }
        });
        let (status, text) = http::request(
            port,
            "POST",
            "/session",
            Some(&body.to_string()),
            Duration::from_secs(45),
        )
        .await?;
        let value = reply_value(status, &text)?;
        let id = value
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| RoverError::Protocol("the driver did not return a session id".into()))?
            .to_string();
        let version = value
            .get("capabilities")
            .and_then(|caps| caps.get("browserVersion"))
            .and_then(Value::as_str)
            .unwrap_or("Safari")
            .to_string();
        Ok((Self { port, id }, version))
    }

    async fn send(
        &self,
        method: &str,
        suffix: &str,
        body: Option<Value>,
        limit: Duration,
    ) -> Result<Value, RoverError> {
        let path = format!("/session/{}{suffix}", self.id);
        let text = body.map(|body| body.to_string());
        let (status, text) =
            http::request(self.port, method, &path, text.as_deref(), limit).await?;
        reply_value(status, &text)
    }

    /// End the session. The driver closes the automation window.
    pub async fn close(&self) -> Result<(), RoverError> {
        self.send("DELETE", "", None, Duration::from_secs(5))
            .await
            .map(|_| ())
    }

    /// Run a script expression and return its string result.
    ///
    /// The expression is wrapped as a return statement, so it must be one
    /// expression, which is how every Rover page script is written.
    pub async fn evaluate(&self, expression: &str) -> Result<String, RoverError> {
        let script = wrap_expression(expression);
        let value = self
            .send(
                "POST",
                "/execute/sync",
                Some(json!({ "script": script, "args": [] })),
                SHORT,
            )
            .await?;
        match value {
            Value::String(text) => Ok(text),
            Value::Null => Ok(String::new()),
            other => Ok(other.to_string()),
        }
    }

    /// Navigate the current window and wait for the load.
    pub async fn navigate(&self, url: &str) -> Result<(), RoverError> {
        self.send("POST", "/url", Some(json!({ "url": url })), LONG)
            .await
            .map(|_| ())
    }

    /// Step through session history.
    pub async fn traverse(&self, delta: i32) -> Result<(), RoverError> {
        let path = if delta < 0 { "/back" } else { "/forward" };
        self.send("POST", path, Some(json!({})), LONG)
            .await
            .map(|_| ())
    }

    /// Reload the current window.
    pub async fn reload(&self) -> Result<(), RoverError> {
        self.send("POST", "/refresh", Some(json!({})), LONG)
            .await
            .map(|_| ())
    }

    /// The handle of the window commands currently go to.
    pub async fn current_handle(&self) -> Result<String, RoverError> {
        let value = self.send("GET", "/window", None, SHORT).await?;
        value
            .as_str()
            .map(ToString::to_string)
            .ok_or_else(|| RoverError::Protocol("the driver did not name its window".into()))
    }

    /// Every open window handle.
    pub async fn handles(&self) -> Result<Vec<String>, RoverError> {
        let value = self.send("GET", "/window/handles", None, SHORT).await?;
        Ok(value
            .as_array()
            .map(|list| {
                list.iter()
                    .filter_map(|item| item.as_str().map(ToString::to_string))
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Send later commands to a window.
    pub async fn switch_to(&self, handle: &str) -> Result<(), RoverError> {
        self.send("POST", "/window", Some(json!({ "handle": handle })), SHORT)
            .await
            .map(|_| ())
    }

    /// Open a new tab and return its handle. Commands still go to the old one.
    pub async fn new_tab(&self) -> Result<String, RoverError> {
        let value = self
            .send("POST", "/window/new", Some(json!({ "type": "tab" })), SHORT)
            .await?;
        value
            .get("handle")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .ok_or_else(|| RoverError::Protocol("the driver did not open a tab".into()))
    }

    /// Close the current window.
    pub async fn close_window(&self) -> Result<(), RoverError> {
        self.send("DELETE", "/window", None, SHORT)
            .await
            .map(|_| ())
    }

    /// Resize the current window.
    pub async fn set_window_size(&self, width: u32, height: u32) -> Result<(), RoverError> {
        self.send(
            "POST",
            "/window/rect",
            Some(json!({ "width": width, "height": height })),
            SHORT,
        )
        .await
        .map(|_| ())
    }

    /// Delete the cookies of the current page's site.
    pub async fn delete_cookies(&self) -> Result<(), RoverError> {
        self.send("DELETE", "/cookie", None, SHORT)
            .await
            .map(|_| ())
    }

    /// Perform input sources, such as one key source or one pointer source.
    pub async fn perform(&self, sources: Vec<Value>) -> Result<(), RoverError> {
        if sources.is_empty() {
            return Ok(());
        }
        self.send(
            "POST",
            "/actions",
            Some(json!({ "actions": sources })),
            SHORT,
        )
        .await?;
        let _ = self.send("DELETE", "/actions", None, SHORT).await;
        Ok(())
    }
}

/// Wrap one page-script expression so `execute/sync` returns its value.
pub fn wrap_expression(expression: &str) -> String {
    let body = expression.trim().trim_end_matches(';').trim_end();
    format!("return ({body});")
}

/// The key source for a list of key actions.
pub fn key_source(actions: Vec<Value>) -> Value {
    json!({ "type": "key", "id": "rover-keys", "actions": actions })
}

/// The pointer source for a left click at a viewport point. WebDriver wants
/// whole numbers, so the point is rounded.
pub fn click_source(x: f64, y: f64) -> Value {
    let (x, y) = (x.round() as i64, y.round() as i64);
    json!({
        "type": "pointer",
        "id": "rover-mouse",
        "parameters": { "pointerType": "mouse" },
        "actions": [
            { "type": "pointerMove", "duration": 0, "x": x, "y": y, "origin": "viewport" },
            { "type": "pointerDown", "button": 0 },
            { "type": "pointerUp", "button": 0 },
        ],
    })
}

/// Pointer actions that only move the mouse to a point in the window.
pub fn hover_source(x: f64, y: f64) -> Value {
    let (x, y) = (x.round() as i64, y.round() as i64);
    json!({
        "type": "pointer",
        "id": "rover-mouse",
        "parameters": { "pointerType": "mouse" },
        "actions": [
            { "type": "pointerMove", "duration": 0, "x": x, "y": y, "origin": "viewport" },
        ],
    })
}

/// Read a driver reply: the `value` on success, a readable error otherwise.
pub fn reply_value(status: u16, text: &str) -> Result<Value, RoverError> {
    let parsed: Value = serde_json::from_str(text).map_err(|_| {
        RoverError::Protocol(format!(
            "the driver sent a reply Rover cannot read (HTTP {status})"
        ))
    })?;
    let value = parsed.get("value").cloned().unwrap_or(Value::Null);
    if let Some(code) = value.get("error").and_then(Value::as_str) {
        let message = value
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("no details");
        return Err(explain(code, message));
    }
    if status >= 400 {
        return Err(RoverError::Protocol(format!(
            "the driver refused the request (HTTP {status})"
        )));
    }
    Ok(value)
}

/// Turn a WebDriver error into text that tells the user what to do.
fn explain(code: &str, message: &str) -> RoverError {
    let lower = message.to_ascii_lowercase();
    if lower.contains("remote automation") || lower.contains("not enabled") {
        return RoverError::Launch(format!("{message} {SAFARI_SETUP}"));
    }
    if code == "session not created" {
        if lower.contains("already") || lower.contains("in use") {
            return RoverError::Launch(format!(
                "Safari is already being controlled by another session. Close that session, quit Safari, and try again. ({message})"
            ));
        }
        return RoverError::Launch(format!("Safari refused the session: {message}"));
    }
    match code {
        "no such window" | "invalid session id" => {
            RoverError::Connection(format!("Safari closed that window ({message})"))
        }
        "timeout" | "script timeout" => RoverError::Navigation(format!("timed out: {message}")),
        _ => RoverError::Protocol(format!("{code}: {message}")),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn expressions_become_return_statements() {
        assert_eq!(
            wrap_expression("(function(){ return 1; })()"),
            "return ((function(){ return 1; })());"
        );
        assert_eq!(
            wrap_expression("  document.title ;\n"),
            "return (document.title);"
        );
    }

    #[test]
    fn replies_return_the_value_or_a_clear_error() {
        let ok = reply_value(200, r#"{"value":"hi"}"#).unwrap();
        assert_eq!(ok, json!("hi"));
        let err = reply_value(
            500,
            r#"{"value":{"error":"session not created","message":"You must enable 'Allow remote automation' in the Developer section of Safari Settings"}}"#,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("sudo safaridriver --enable"), "{err}");
        assert!(err.contains("Allow remote automation"), "{err}");
        assert!(reply_value(200, "not json").is_err());
        assert!(reply_value(404, r#"{"value":null}"#).is_err());
    }

    #[test]
    fn busy_safari_is_explained() {
        let err = reply_value(
            500,
            r#"{"value":{"error":"session not created","message":"Could not create a session: A session is already in progress"}}"#,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("already being controlled"), "{err}");
    }

    #[test]
    fn click_uses_whole_numbers() {
        let source = click_source(10.6, 20.4);
        assert_eq!(source["actions"][0]["x"], 11);
        assert_eq!(source["actions"][0]["y"], 20);
        assert_eq!(source["actions"][0]["origin"], "viewport");
        assert_eq!(source["parameters"]["pointerType"], "mouse");
    }

    #[test]
    fn key_source_wraps_actions() {
        let source = key_source(vec![json!({ "type": "keyDown", "value": "a" })]);
        assert_eq!(source["type"], "key");
        assert_eq!(source["actions"][0]["value"], "a");
    }
}
