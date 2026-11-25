//! Loopback HTTP used only to talk to a browser Rover launched.

use crate::error::RoverError;
use crate::security::LOOPBACK;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Send one HTTP/1.1 request to `127.0.0.1` and return the status and body.
pub async fn loopback(port: u16, method: &str, path: &str) -> Result<(u16, String), RoverError> {
    request(port, method, path, None, Duration::from_secs(5)).await
}

/// Send a request with an optional JSON body and wait up to `limit` for the
/// answer. Used for WebDriver, whose commands are JSON posts.
pub async fn request(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&str>,
    limit: Duration,
) -> Result<(u16, String), RoverError> {
    if !path.starts_with('/') || path.contains("://") || path.contains('\r') || path.contains('\n')
    {
        return Err(RoverError::Connection(
            "refusing a browser control request that is not a loopback path".into(),
        ));
    }
    let mut stream = TcpStream::connect((LOOPBACK, port)).await.map_err(|err| {
        RoverError::Connection(format!(
            "could not connect to the browser on {LOOPBACK}:{port}: {err}"
        ))
    })?;
    let payload = body.unwrap_or("");
    let framing = if body.is_some() {
        format!(
            "Content-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\n",
            payload.len()
        )
    } else {
        String::new()
    };
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {LOOPBACK}:{port}\r\nConnection: close\r\nAccept: application/json\r\n{framing}\r\n{payload}"
    );
    stream.write_all(request.as_bytes()).await?;
    let bytes = read_response(&mut stream, limit).await?;
    let text = String::from_utf8_lossy(&bytes);
    let (head, body) = text.split_once("\r\n\r\n").ok_or_else(|| {
        RoverError::Connection("the browser sent an incomplete HTTP response".into())
    })?;
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    Ok((status, body.to_string()))
}

async fn read_response(stream: &mut TcpStream, limit: Duration) -> Result<Vec<u8>, RoverError> {
    let mut bytes = Vec::new();
    let mut buf = [0u8; 8192];
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let read = tokio::time::timeout(remaining, stream.read(&mut buf)).await;
        let count = match read {
            Ok(Ok(0)) | Err(_) => break,
            Ok(Ok(count)) => count,
            Ok(Err(err)) => return Err(err.into()),
        };
        bytes.extend_from_slice(&buf[..count]);
        if response_complete(&bytes) {
            break;
        }
    }
    if bytes.is_empty() {
        return Err(RoverError::Connection(
            "the browser closed the control connection without a response".into(),
        ));
    }
    Ok(bytes)
}

fn response_complete(bytes: &[u8]) -> bool {
    let Some(split) = bytes.windows(4).position(|window| window == b"\r\n\r\n") else {
        return false;
    };
    let header = String::from_utf8_lossy(&bytes[..split]);
    let length = header.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name.eq_ignore_ascii_case("content-length") {
            value.trim().parse::<usize>().ok()
        } else {
            None
        }
    });
    match length {
        Some(length) => bytes.len() >= split + 4 + length,
        None => header.to_ascii_lowercase().contains("content-length: 0"),
    }
}
