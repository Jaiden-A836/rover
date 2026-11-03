//! Construct the adapter for a browser family.
//!
//! This is the only place that selects a concrete adapter. The rest of Rover
//! works with [`BrowserAdapter`].

use crate::browser::adapter::BrowserAdapter;
use crate::browser::adapters::chromium::ChromiumAdapter;
use crate::browser::adapters::firefox::FirefoxAdapter;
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
    };
    let html = "<!DOCTYPE html><html><head><title>Rover Test</title></head><body><h1>Hello Rover</h1><p>Readable paragraph.</p><a href=\"https://example.com/next\">Example link</a></body></html>";
    let url = format!("data:text/html,{}", urlencoding::encode(html));
    let mut launched = launch(browser, request).await?;
    let tab = launched.adapter.create_tab(Some(&url)).await?;
    let content = launched.adapter.page_content(&tab.target_id).await?;
    let _ = launched.adapter.disconnect().await;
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
        BrowserFamily::Safari => Err(RoverError::UnsupportedBrowser {
            name: browser.name.clone(),
            reason: "Safari has no supported local control protocol Rover can use without a private WebKit embedding".into(),
        }),
        BrowserFamily::Unknown => Err(RoverError::UnsupportedBrowser {
            name: browser.name.clone(),
            reason: "Rover does not know which control protocol this executable speaks. Add a browser from the Chromium family or Firefox".into(),
        }),
    }
}
