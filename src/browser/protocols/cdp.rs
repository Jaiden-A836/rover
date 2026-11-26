//! Chrome DevTools Protocol helpers.
//!
//! Only the Chromium adapter should use this module.

use crate::browser::protocols::json_string;
use crate::browser::protocols::ws::WsClient;
use crate::downloads::{DownloadState, DownloadUpdate};
use crate::error::RoverError;
use serde_json::{Value, json};
use std::time::Duration;

/// Evaluate a script and return its JSON or string result.
pub async fn evaluate(page: &WsClient, expression: &str) -> Result<String, RoverError> {
    evaluate_as(page, expression, false).await
}

/// Evaluate an expression that returns a promise and wait for its text result.
pub async fn evaluate_promise(page: &WsClient, expression: &str) -> Result<String, RoverError> {
    let result = page
        .call(
            "Runtime.evaluate",
            json!({
                "expression": expression,
                "returnByValue": true,
                "awaitPromise": true,
            }),
            Duration::from_secs(20),
        )
        .await?;
    if let Some(details) = result.get("exceptionDetails") {
        return Err(RoverError::Protocol(format!(
            "the page script failed: {details}"
        )));
    }
    json_string(&result)
        .ok_or_else(|| RoverError::Protocol("the page did not return text Rover can read".into()))
}

/// Evaluate a script as the user's own action, which lets the page start
/// sound it would otherwise block.
pub async fn evaluate_as(
    page: &WsClient,
    expression: &str,
    user_gesture: bool,
) -> Result<String, RoverError> {
    let result = page
        .call(
            "Runtime.evaluate",
            json!({
                "expression": expression,
                "returnByValue": true,
                "awaitPromise": false,
                "userGesture": user_gesture,
            }),
            Duration::from_secs(20),
        )
        .await?;
    if let Some(details) = result.get("exceptionDetails") {
        return Err(RoverError::Protocol(format!(
            "the page script failed: {details}"
        )));
    }
    json_string(&result)
        .ok_or_else(|| RoverError::Protocol("the page did not return text Rover can read".into()))
}

/// Navigate and return a browser error string when the browser reported one.
pub async fn navigate(page: &WsClient, url: &str) -> Result<Option<String>, RoverError> {
    let result = page
        .call(
            "Page.navigate",
            json!({ "url": url }),
            Duration::from_secs(30),
        )
        .await?;
    Ok(result
        .get("errorText")
        .and_then(Value::as_str)
        .map(ToString::to_string))
}

fn method_of(event: &Value) -> Option<&str> {
    event.get("method").and_then(Value::as_str)
}

/// Wait until a navigation is readable: the document has parsed, or the page
/// finished loading. Pictures and scripts that are still arriving are picked
/// up later, so a slow page never holds the first view back. A timeout is not
/// a failure; the page may still be usable. Returns whether `load` fired.
pub async fn wait_for_load(page: &mut WsClient) -> bool {
    let first = page
        .wait_for(
            |event| {
                matches!(
                    method_of(event),
                    Some("Page.domContentEventFired" | "Page.loadEventFired")
                )
            },
            Duration::from_secs(10),
        )
        .await;
    match first {
        Some(event) if method_of(&event) == Some("Page.loadEventFired") => true,
        // Quick pages finish right after parsing; give them a moment.
        Some(_) => wait_for_finish(page, Duration::from_millis(250)).await,
        None => false,
    }
}

/// Wait up to `limit` for the `load` event.
pub async fn wait_for_finish(page: &mut WsClient, limit: Duration) -> bool {
    page.wait_for(
        |event| method_of(event) == Some("Page.loadEventFired"),
        limit,
    )
    .await
    .is_some()
}

/// After a script ran, wait only if it started a navigation.
pub async fn wait_for_navigation(page: &mut WsClient) {
    let started = page
        .wait_for(
            |event| {
                matches!(
                    method_of(event),
                    Some("Page.frameStartedLoading" | "Page.frameRequestedNavigation")
                )
            },
            Duration::from_millis(150),
        )
        .await;
    if started.is_some() {
        wait_for_load(page).await;
    }
}

/// Read history flags and the entry ids for back and forward.
pub fn history_position(value: &Value) -> (bool, bool, Option<i64>, Option<i64>) {
    let index = value
        .get("currentIndex")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let entries = value
        .get("entries")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let back = index
        .checked_sub(1)
        .and_then(|index| entry_id(&entries, index));
    let forward = entry_id(&entries, index + 1);
    (
        !entries.is_empty() && index > 0,
        forward.is_some(),
        back,
        forward,
    )
}

fn entry_id(entries: &[Value], index: usize) -> Option<i64> {
    entries
        .get(index)
        .and_then(|entry| entry.get("id"))
        .and_then(Value::as_i64)
}

/// Convert a browser download event into a Rover update.
pub fn download_update(event: &Value) -> Option<DownloadUpdate> {
    let method = event.get("method").and_then(Value::as_str)?;
    let params = event.get("params")?;
    match method {
        "Browser.downloadWillBegin" => Some(DownloadUpdate {
            id: params.get("guid")?.as_str()?.to_string(),
            url: params
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            filename: params
                .get("suggestedFilename")
                .and_then(Value::as_str)
                .unwrap_or("download")
                .to_string(),
            path: None,
            received: 0,
            total: None,
            state: DownloadState::InProgress,
            error: None,
        }),
        "Browser.downloadProgress" => {
            let state = match params.get("state").and_then(Value::as_str) {
                Some("completed") => DownloadState::Completed,
                Some("canceled") => DownloadState::Canceled,
                _ => DownloadState::InProgress,
            };
            let total = params.get("totalBytes").and_then(Value::as_u64);
            Some(DownloadUpdate {
                id: params.get("guid")?.as_str()?.to_string(),
                url: String::new(),
                filename: String::new(),
                path: None,
                received: params
                    .get("receivedBytes")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                total: total.filter(|value| *value > 0),
                state,
                error: None,
            })
        }
        _ => None,
    }
}

/// Download an image through the browser network stack.
///
/// This is used when a canvas read fails because the image is cross-origin.
/// The bytes stay in Rover. They are not sent anywhere else.
pub async fn load_resource(page: &WsClient, url: &str) -> Result<Vec<u8>, RoverError> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(RoverError::Navigation(
            "Rover will not download that image URL".into(),
        ));
    }
    let tree = page
        .call("Page.getFrameTree", json!({}), Duration::from_secs(5))
        .await?;
    let frame_id = tree
        .pointer("/frameTree/frame/id")
        .and_then(Value::as_str)
        .ok_or_else(|| RoverError::Protocol("the page frame was not available".into()))?;
    let loaded = page
        .call(
            "Network.loadNetworkResource",
            json!({
                "frameId": frame_id,
                "url": url,
                "options": { "disableCache": false, "includeCredentials": true }
            }),
            Duration::from_secs(15),
        )
        .await?;
    let resource = loaded.get("resource").unwrap_or(&loaded);
    if !resource
        .get("success")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        let status = resource
            .get("httpStatusCode")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        return Err(RoverError::Protocol(format!(
            "the image download failed ({status})"
        )));
    }
    let handle = resource
        .get("stream")
        .and_then(Value::as_str)
        .ok_or_else(|| RoverError::Protocol("the image stream was missing".into()))?;
    let mut bytes = Vec::new();
    loop {
        let chunk = page
            .call(
                "IO.read",
                json!({ "handle": handle, "size": 65536 }),
                Duration::from_secs(10),
            )
            .await?;
        let data = chunk
            .get("data")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        if chunk
            .get("base64Encoded")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            let decoded = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data)
                .map_err(|_| RoverError::Protocol("image stream was not valid base64".into()))?;
            bytes.extend(decoded);
        } else {
            bytes.extend(data.as_bytes());
        }
        if bytes.len() > crate::media::MAX_BYTES {
            let _ = page
                .call(
                    "IO.close",
                    json!({ "handle": handle }),
                    Duration::from_secs(2),
                )
                .await;
            return Err(RoverError::Protocol("the image is too large".into()));
        }
        if chunk.get("eof").and_then(Value::as_bool).unwrap_or(false) {
            break;
        }
    }
    let _ = page
        .call(
            "IO.close",
            json!({ "handle": handle }),
            Duration::from_secs(2),
        )
        .await;
    Ok(bytes)
}
