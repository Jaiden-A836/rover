//! Construct the adapter for a browser family.
//!
//! This is the only place that selects a concrete adapter. The rest of Rover
//! works with [`BrowserAdapter`].

use crate::browser::adapter::BrowserAdapter;
use crate::browser::adapters::chromium::ChromiumAdapter;
use crate::browser::adapters::firefox::FirefoxAdapter;
use crate::browser::adapters::safari::SafariAdapter;
use crate::browser::types::{BrowserFamily, BrowserRecord, ConnectionInfo, LaunchRequest};
use crate::error::RoverError;

/// A launched adapter and the connection it opened.
pub struct Launched {
    /// The running adapter.
    pub adapter: Box<dyn BrowserAdapter>,
    /// Loopback connection details. The socket URL is not included.
    pub info: ConnectionInfo,
}

/// Launch a browser, open a local test page, and return the reported version.
///
/// The profile is temporary and removed on disconnect. This is the check used
/// by `rover --check-browser` and the live integration test.
pub async fn probe(browser: &BrowserRecord) -> Result<String, RoverError> {
    let profile = std::env::temp_dir().join(format!("rover-probe-{}", uuid::Uuid::new_v4()));
    let request = LaunchRequest {
        profile_dir: profile.clone(),
        headless: true,
        download_dir: profile.join("downloads"),
        extra_args: Vec::new(),
        private_session: true,
        block_third_party_cookies: false,
        mute_audio: false,
        protected_video: false,
    };
    let html = "<!DOCTYPE html><html><head><title>Rover Test</title></head><body><h1>Hello Rover</h1><p>Readable paragraph.</p><a href=\"https://example.com/next\">Example link</a></body></html>";
    // Served from loopback because Firefox refuses to open a data: address
    // as a whole page when it is told to by a program.
    let (url, server) = serve_test_page(html).await?;
    let mut launched = launch(browser, request).await?;
    let tab = launched.adapter.create_tab(Some(&url)).await;
    let tab = match tab {
        Ok(tab) => tab,
        Err(err) => {
            server.abort();
            return Err(err);
        }
    };
    let content = launched.adapter.page_content(&tab.target_id).await?;
    let _ = launched.adapter.disconnect().await;
    server.abort();
    let heading = content.blocks.iter().any(|block| {
        matches!(block, crate::content::Block::Heading { text, .. } if text.contains("Hello Rover"))
    });
    if !heading {
        return Err(RoverError::Navigation(format!(
            "the test page did not expose its heading (title: {})",
            content.title
        )));
    }
    Ok(format!("{} — {}", launched.info.version, content.title))
}

/// Serve one page on a loopback port until the returned task is aborted.
async fn serve_test_page(
    html: &'static str,
) -> Result<(String, tokio::task::JoinHandle<()>), RoverError> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind((crate::security::LOOPBACK, 0)).await?;
    let port = listener.local_addr()?.port();
    let task = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).await;
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                    html.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            });
        }
    });
    Ok((
        format!("http://{}:{port}/", crate::security::LOOPBACK),
        task,
    ))
}

/// Launch the adapter that matches `browser.family`.
pub async fn launch(
    browser: &BrowserRecord,
    request: LaunchRequest,
) -> Result<Launched, RoverError> {
    match browser.family {
        BrowserFamily::Chromium => {
            let mut adapter = ChromiumAdapter::new(browser.clone());
            let info = adapter.launch(request).await?;
            Ok(Launched {
                adapter: Box::new(adapter),
                info,
            })
        }
        BrowserFamily::Firefox => {
            let mut adapter = FirefoxAdapter::new(browser.clone());
            let info = adapter.launch(request).await?;
            Ok(Launched {
                adapter: Box::new(adapter),
                info,
            })
        }
        BrowserFamily::Safari => {
            let mut adapter = SafariAdapter::new(browser.clone());
            let info = adapter.launch(request).await?;
            Ok(Launched {
                adapter: Box::new(adapter),
                info,
            })
        }
        BrowserFamily::Unknown => Err(RoverError::UnsupportedBrowser {
            name: browser.name.clone(),
            reason: "Rover does not know which control protocol this executable speaks. Add a browser from the Chromium family or Firefox".into(),
        }),
    }
}
