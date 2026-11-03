//! A small JSON WebSocket client for loopback browser control.

use crate::error::RoverError;
use crate::security::ensure_loopback_ws;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{WebSocketStream, connect_async};

type Pending = HashMap<u64, oneshot::Sender<Result<Value, String>>>;

/// Request/response session over one browser WebSocket.
pub struct WsClient {
    outgoing: mpsc::UnboundedSender<String>,
    events: mpsc::UnboundedReceiver<Value>,
    pending: Arc<Mutex<Pending>>,
    next_id: AtomicU64,
}

impl WsClient {
    /// Connect to a loopback WebSocket URL.
    pub async fn connect(url: &str) -> Result<Self, RoverError> {
        ensure_loopback_ws(url)?;
        let mut request = url
            .into_client_request()
            .map_err(|err| RoverError::Connection(format!("invalid browser control URL: {err}")))?;
        let origin = request
            .uri()
            .authority()
            .map(|authority| format!("http://{authority}"))
            .unwrap_or_else(|| format!("http://{}", crate::security::LOOPBACK));
        if let Ok(value) = origin.parse() {
            request.headers_mut().insert("Origin", value);
        }
        let socket = tokio::time::timeout(Duration::from_secs(10), connect_async(request))
            .await
            .map_err(|_| {
                RoverError::Connection("timed out opening the browser control socket".into())
            })?
            .map_err(|err| {
                RoverError::Connection(format!("browser control handshake failed: {err}"))
            })?
            .0;
        let (outgoing, incoming) = mpsc::unbounded_channel();
        let (event_tx, events) = mpsc::unbounded_channel();
        let pending = Arc::new(Mutex::new(HashMap::new()));
        let pending_task = Arc::clone(&pending);
        tokio::spawn(async move {
            pump(socket, incoming, pending_task, event_tx).await;
        });
        Ok(Self {
            outgoing,
            events,
            pending,
            next_id: AtomicU64::new(1),
        })
    }

    /// Send a command and wait for the matching response.
    pub async fn call(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, RoverError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).insert(id, tx);
        let text = serde_json::json!({
            "id": id,
            "method": method,
            "params": params,
        })
        .to_string();
        self.outgoing
            .send(text)
            .map_err(|_| RoverError::Connection("the browser connection is closed".into()))?;
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(Ok(value))) => Ok(value),
            Ok(Ok(Err(err))) => Err(RoverError::Protocol(err)),
            Ok(Err(_)) => Err(RoverError::Connection(
                "the browser connection is closed".into(),
            )),
            Err(_) => {
                lock(&self.pending).remove(&id);
                Err(RoverError::Connection(format!(
                    "timed out waiting for {method}"
                )))
            }
        }
    }

    /// Wait until an event matches. Returns `None` on timeout.
    pub async fn wait_for(
        &mut self,
        mut predicate: impl FnMut(&Value) -> bool,
        timeout: Duration,
    ) -> Option<Value> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return None;
            }
            match tokio::time::timeout(remaining, self.events.recv()).await {
                Ok(Some(value)) if predicate(&value) => return Some(value),
                Ok(Some(_)) => continue,
                _ => return None,
            }
        }
    }

    /// Events already queued.
    pub fn drain(&mut self) -> Vec<Value> {
        let mut events = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            events.push(event);
        }
        events
    }
}

fn lock(pending: &Mutex<Pending>) -> std::sync::MutexGuard<'_, Pending> {
    pending
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

async fn pump<S>(
    socket: WebSocketStream<S>,
    mut incoming: mpsc::UnboundedReceiver<String>,
    pending: Arc<Mutex<Pending>>,
    events: mpsc::UnboundedSender<Value>,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let (mut sink, mut stream) = socket.split();
    loop {
        tokio::select! {
            command = incoming.recv() => {
                let Some(text) = command else { break };
                if sink.send(Message::Text(text.into())).await.is_err() {
                    break;
                }
            }
            message = stream.next() => {
                match message {
                    Some(Ok(Message::Text(text))) => dispatch(text.as_ref(), &pending, &events),
                    Some(Ok(Message::Ping(payload))) => {
                        if sink.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(_)) => {}
                }
            }
        }
    }
    for (_, sender) in lock(&pending).drain() {
        let _ = sender.send(Err("the browser connection is closed".into()));
    }
}

fn dispatch(text: &str, pending: &Mutex<Pending>, events: &mpsc::UnboundedSender<Value>) {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return;
    };
    if let Some(id) = value.get("id").and_then(Value::as_u64) {
        if let Some(sender) = lock(pending).remove(&id) {
            let _ = sender.send(interpret(&value));
            return;
        }
    }
    let _ = events.send(value);
}

fn interpret(message: &Value) -> Result<Value, String> {
    if message.get("type").and_then(Value::as_str) == Some("error") {
        let text = message
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("the browser rejected a command");
        return Err(text.to_string());
    }
    if let Some(error) = message.get("error") {
        if message.get("result").is_none() {
            return Err(error.to_string());
        }
    }
    Ok(message.get("result").cloned().unwrap_or(Value::Null))
}
