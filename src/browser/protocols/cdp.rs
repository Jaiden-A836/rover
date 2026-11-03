//! Chrome DevTools Protocol helpers.
//!
//! Only the Chromium adapter should use this module.

use crate::browser::protocols::json_string;
use crate::browser::protocols::ws::WsClient;
use crate::downloads::{DownloadState, DownloadUpdate};
use crate::error::RoverError;
use base64::Engine;
use serde_json::{Value, json};
use std::time::Duration;

/// Evaluate a script and return its JSON or string result.
pub async fn evaluate(page: &WsClient, expression: &str) -> Result<String, RoverError> {
    let result = page
        .call(
            "Runtime.evaluate",
            json!({
                "expression": expression,
                "returnByValue": true,
                "awaitPromise": false,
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

/// Wait for a load event. A timeout is not a failure; the page may still be usable.
pub async fn wait_for_load(page: &mut WsClient) {
    let _ = page
        .wait_for(
            |event| {
                matches!(
                    event.get("method").and_then(Value::as_str),
                    Some("Page.loadEventFired" | "Page.frameStoppedLoading")
                )
            },
            Duration::from_secs(12),
        )
        .await;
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

/// Decode a `Page.captureScreenshot` result.
pub fn screenshot_png(value: &Value) -> Result<Vec<u8>, RoverError> {
    let data = value
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| RoverError::Protocol("the browser did not return a screenshot".into()))?;
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|err| RoverError::Protocol(format!("screenshot data was invalid: {err}")))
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
