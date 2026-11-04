//! WebDriver BiDi helpers for Firefox.
//!
//! Firefox is launched with its built-in remote agent. GeckoDriver is not
//! required. A Firefox build that does not enable BiDi fails the session with
//! a protocol error, which Rover reports instead of pretending the browser works.

use crate::browser::protocols::json_string;
use crate::browser::protocols::ws::WsClient;
use crate::error::RoverError;
use base64::Engine;
use serde_json::{Value, json};
use std::time::Duration;

/// Start a BiDi session. Reconnect when Firefox returns a new loopback socket.
pub async fn start_session(mut client: WsClient) -> Result<(WsClient, String), RoverError> {
    let result = client
        .call(
            "session.new",
            json!({
                "capabilities": {
                    "alwaysMatch": {
                        "acceptInsecureCerts": false,
                        "webSocketUrl": true
                    }
                }
            }),
            Duration::from_secs(20),
        )
        .await?;
    let version = result
        .get("capabilities")
        .and_then(|caps| caps.get("browserVersion"))
        .and_then(Value::as_str)
        .unwrap_or("Firefox")
        .to_string();
    if let Some(url) = result
        .get("capabilities")
        .and_then(|caps| caps.get("webSocketUrl"))
        .and_then(Value::as_str)
    {
        crate::security::ensure_loopback_ws(url)?;
        client = WsClient::connect(url).await?;
    }
    Ok((client, version))
}

/// Return an existing browsing context or create a tab.
pub async fn ensure_context(client: &WsClient) -> Result<String, RoverError> {
    let tree = client
        .call(
            "browsingContext.getTree",
            json!({}),
            Duration::from_secs(15),
        )
        .await?;
    if let Some(context) = tree
        .get("contexts")
        .and_then(Value::as_array)
        .and_then(|contexts| contexts.first())
        .and_then(|context| context.get("context"))
        .and_then(Value::as_str)
    {
        return Ok(context.to_string());
    }
    let created = client
        .call(
            "browsingContext.create",
            json!({ "type": "tab" }),
            Duration::from_secs(15),
        )
        .await?;
    created
        .get("context")
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .ok_or_else(|| RoverError::Protocol("Firefox did not return a browsing context".into()))
}

/// Create a new tab and return its context id.
pub async fn create_tab(client: &WsClient, url: Option<&str>) -> Result<String, RoverError> {
    let mut params = json!({ "type": "tab" });
    if let Some(url) = url {
        params["background"] = Value::Bool(false);
        let _ = url;
    }
    let created = client
        .call("browsingContext.create", params, Duration::from_secs(15))
        .await?;
    let context = created
        .get("context")
        .and_then(Value::as_str)
        .ok_or_else(|| RoverError::Protocol("Firefox did not create a tab".into()))?
        .to_string();
    if let Some(url) = url {
        navigate(client, &context, url).await?;
    }
    Ok(context)
}

/// Navigate a context and wait until BiDi reports completion.
pub async fn navigate(client: &WsClient, context: &str, url: &str) -> Result<(), RoverError> {
    client
        .call(
            "browsingContext.navigate",
            json!({
                "context": context,
                "url": url,
                "wait": "complete"
            }),
            Duration::from_secs(45),
        )
        .await?;
    Ok(())
}

/// Evaluate a script in a browsing context and return its string result.
pub async fn evaluate(
    client: &WsClient,
    context: &str,
    expression: &str,
) -> Result<String, RoverError> {
    let result = client
        .call(
            "script.evaluate",
            json!({
                "expression": expression,
                "target": { "context": context },
                "awaitPromise": false,
                "resultOwnership": "none"
            }),
            Duration::from_secs(20),
        )
        .await?;
    json_string(&result)
        .ok_or_else(|| RoverError::Protocol("Firefox did not return text Rover can read".into()))
}

/// Ask Firefox to show this browsing context.
pub async fn activate(client: &WsClient, context: &str) -> Result<(), RoverError> {
    client
        .call(
            "browsingContext.activate",
            json!({ "context": context }),
            Duration::from_secs(5),
        )
        .await?;
    Ok(())
}

/// Move through session history.
pub async fn traverse(client: &WsClient, context: &str, delta: i32) -> Result<(), RoverError> {
    client
        .call(
            "browsingContext.traverseHistory",
            json!({ "context": context, "delta": delta }),
            Duration::from_secs(20),
        )
        .await?;
    Ok(())
}

/// Reload a context.
pub async fn reload(client: &WsClient, context: &str) -> Result<(), RoverError> {
    client
        .call(
            "browsingContext.reload",
            json!({ "context": context, "ignoreCache": false, "wait": "complete" }),
            Duration::from_secs(45),
        )
        .await?;
    Ok(())
}

/// Close a context.
pub async fn close(client: &WsClient, context: &str) -> Result<(), RoverError> {
    client
        .call(
            "browsingContext.close",
            json!({ "context": context }),
            Duration::from_secs(15),
        )
        .await?;
    Ok(())
}

/// Decode a BiDi screenshot payload.
pub async fn screenshot(client: &WsClient, context: &str) -> Result<Vec<u8>, RoverError> {
    let result = client
        .call(
            "browsingContext.captureScreenshot",
            json!({
                "context": context,
                "format": { "type": "image/png" }
            }),
            Duration::from_secs(20),
        )
        .await?;
    let data = result
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| RoverError::Protocol("Firefox did not return a screenshot".into()))?;
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|err| RoverError::Protocol(format!("screenshot data was invalid: {err}")))
}
