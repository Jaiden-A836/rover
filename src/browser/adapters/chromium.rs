//! Chromium-family adapter.
//!
//! Brave, Chrome, Chromium, and Edge share this implementation. The control
//! port is bound to loopback. Rover uses a dedicated profile and does not
//! attach to a browser the user already has open.

use crate::browser::adapter::BrowserAdapter;
use crate::browser::capabilities::Capabilities;
use crate::browser::process::{ManagedProcess, chromium_args, free_loopback_port, wait_for_port};
use crate::browser::profile::remove_private_profile;
use crate::browser::protocols::cdp;
use crate::browser::protocols::http;
use crate::browser::protocols::ws::WsClient;
use crate::browser::types::{BrowserRecord, ConnectionInfo, LaunchRequest, PageState, TabInfo};
use crate::content::PageContent;
use crate::content::extract::{extraction_script, parse_extraction};
use crate::downloads::DownloadUpdate;
use crate::error::RoverError;
use crate::interaction::{
    Interaction, activation_script, scroll_script, set_value_script, state_script, submit_script,
};
use crate::security::{ensure_loopback_ws, validate_profile_dir};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::time::{Instant, sleep};

/// CDP session for one Chromium-family browser.
pub struct ChromiumAdapter {
    record: BrowserRecord,
    capabilities: Capabilities,
    process: Option<ManagedProcess>,
    port: u16,
    profile_dir: PathBuf,
    private_profile: bool,
    download_dir: PathBuf,
    browser: Option<WsClient>,
    pages: HashMap<String, WsClient>,
}

impl ChromiumAdapter {
    /// Create an adapter that has not launched a browser yet.
    pub fn new(record: BrowserRecord) -> Self {
        Self {
            record,
            capabilities: Capabilities::chromium(),
            process: None,
            port: 0,
            profile_dir: PathBuf::new(),
            private_profile: false,
            download_dir: PathBuf::new(),
            browser: None,
            pages: HashMap::new(),
        }
    }

    fn browser(&self) -> Result<&WsClient, RoverError> {
        self.browser
            .as_ref()
            .ok_or_else(|| RoverError::Connection("the browser is not connected".into()))
    }

    fn page_mut(&mut self, target: &str) -> Result<&mut WsClient, RoverError> {
        self.pages
            .get_mut(target)
            .ok_or_else(|| RoverError::Connection("that tab is no longer connected".into()))
    }

    async fn read_state(
        &mut self,
        target: &str,
        error: Option<String>,
    ) -> Result<PageState, RoverError> {
        let page = self.page_mut(target)?;
        let text = cdp::evaluate(page, state_script()).await?;
        let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let history = page
            .call(
                "Page.getNavigationHistory",
                json!({}),
                Duration::from_secs(5),
            )
            .await
            .unwrap_or(Value::Null);
        let (can_go_back, can_go_forward, _, _) = cdp::history_position(&history);
        let ready = value.get("ready").and_then(Value::as_str).unwrap_or("");
        Ok(PageState {
            url: value
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            title: value
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            loading: ready != "complete" && ready != "interactive",
            can_go_back,
            can_go_forward,
            error,
        })
    }

    async fn lookup_page_socket(&self, target_id: &str) -> Result<String, RoverError> {
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if let Ok((_status, body)) = http::loopback(self.port, "GET", "/json/list").await {
                if let Ok(list) = serde_json::from_str::<Vec<Value>>(&body) {
                    if let Some(url) = list.iter().find_map(|item| {
                        let id = item.get("id").and_then(Value::as_str)?;
                        if id == target_id {
                            item.get("webSocketDebuggerUrl")
                                .and_then(Value::as_str)
                                .map(ToString::to_string)
                        } else {
                            None
                        }
                    }) {
                        ensure_loopback_ws(&url)?;
                        return Ok(url);
                    }
                }
            }
            sleep(Duration::from_millis(50)).await;
        }
        Err(RoverError::Connection(
            "the browser did not publish a page socket".into(),
        ))
    }
}

#[async_trait]
impl BrowserAdapter for ChromiumAdapter {
    fn identity(&self) -> &BrowserRecord {
        &self.record
    }

    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    async fn launch(&mut self, request: LaunchRequest) -> Result<ConnectionInfo, RoverError> {
        let _ = self.disconnect().await;
        validate_profile_dir(&request.profile_dir)?;
        prepare_profile(&request)?;
        let port = free_loopback_port()?;
        let (args, rejected) = chromium_args(
            port,
            &request.profile_dir,
            request.headless,
            &request.extra_args,
        );
        if !rejected.is_empty() {
            tracing::warn!(
                count = rejected.len(),
                "dropped browser arguments that would weaken security"
            );
        }
        let mut process = ManagedProcess::spawn(&self.record.executable, &args)?;
        wait_for_port(port, &mut process).await?;
        let (socket, version) = browser_socket(port).await?;
        let browser = WsClient::connect(&socket).await?;
        self.process = Some(process);
        self.port = port;
        self.profile_dir = request.profile_dir;
        self.private_profile = request.private_session;
        self.download_dir = request.download_dir.clone();
        self.browser = Some(browser);
        if self.set_download_dir(&request.download_dir).await.is_err() {
            self.capabilities.downloads = false;
        }
        Ok(ConnectionInfo { port, version })
    }

    async fn disconnect(&mut self) -> Result<(), RoverError> {
        if let Some(browser) = self.browser.as_ref() {
            let _ = browser
                .call("Browser.close", json!({}), Duration::from_secs(2))
                .await;
        }
        self.pages.clear();
        self.browser = None;
        let private = self.private_profile;
        let profile = self.profile_dir.clone();
        self.process = None;
        self.private_profile = false;
        if private {
            let _ = remove_private_profile(&profile);
        }
        Ok(())
    }

    async fn create_tab(&mut self, url: Option<&str>) -> Result<TabInfo, RoverError> {
        let created = self
            .browser()?
            .call(
                "Target.createTarget",
                json!({ "url": "about:blank" }),
                Duration::from_secs(20),
            )
            .await?;
        let target_id = created
            .get("targetId")
            .and_then(Value::as_str)
            .ok_or_else(|| RoverError::Protocol("the browser did not create a tab".into()))?
            .to_string();
        let socket = self.lookup_page_socket(&target_id).await?;
        let page = WsClient::connect(&socket).await?;
        let _ = page
            .call("Page.enable", json!({}), Duration::from_secs(5))
            .await;
        let _ = page
            .call("Runtime.enable", json!({}), Duration::from_secs(5))
            .await;
        self.pages.insert(target_id.clone(), page);
        if let Some(url) = url {
            let state = self.open_url(&target_id, url).await?;
            return Ok(TabInfo {
                target_id,
                url: state.url,
                title: state.title,
            });
        }
        Ok(TabInfo {
            target_id,
            url: "about:blank".into(),
            title: String::new(),
        })
    }

    async fn close_tab(&mut self, target: &str) -> Result<(), RoverError> {
        if let Some(browser) = self.browser.as_ref() {
            let _ = browser
                .call(
                    "Target.closeTarget",
                    json!({ "targetId": target }),
                    Duration::from_secs(5),
                )
                .await;
        }
        self.pages.remove(target);
        Ok(())
    }

    async fn activate_tab(&mut self, target: &str) -> Result<(), RoverError> {
        self.browser()?
            .call(
                "Target.activateTarget",
                json!({ "targetId": target }),
                Duration::from_secs(5),
            )
            .await?;
        Ok(())
    }

    async fn open_url(&mut self, target: &str, url: &str) -> Result<PageState, RoverError> {
        let page = self.page_mut(target)?;
        let _ = page
            .call("Page.enable", json!({}), Duration::from_secs(5))
            .await;
        let error = cdp::navigate(page, url).await?;
        cdp::wait_for_load(page).await;
        self.read_state(target, error).await
    }

    async fn back(&mut self, target: &str) -> Result<PageState, RoverError> {
        self.history_step(target, true).await
    }

    async fn forward(&mut self, target: &str) -> Result<PageState, RoverError> {
        self.history_step(target, false).await
    }

    async fn reload(&mut self, target: &str) -> Result<PageState, RoverError> {
        let page = self.page_mut(target)?;
        page.call(
            "Page.reload",
            json!({ "ignoreCache": false }),
            Duration::from_secs(15),
        )
        .await?;
        cdp::wait_for_load(page).await;
        self.read_state(target, None).await
    }

    async fn stop(&mut self, target: &str) -> Result<(), RoverError> {
        self.page_mut(target)?
            .call("Page.stopLoading", json!({}), Duration::from_secs(5))
            .await?;
        Ok(())
    }

    async fn page_state(&mut self, target: &str) -> Result<PageState, RoverError> {
        self.read_state(target, None).await
    }

    async fn page_content(&mut self, target: &str) -> Result<PageContent, RoverError> {
        let text = cdp::evaluate(self.page_mut(target)?, extraction_script()).await?;
        parse_extraction(&text)
    }

    async fn interact(
        &mut self,
        target: &str,
        action: &Interaction,
    ) -> Result<PageState, RoverError> {
        let script = interaction_script(action)?;
        let page = self.page_mut(target)?;
        let _ = cdp::evaluate(page, &script).await?;
        cdp::wait_for_load(page).await;
        self.read_state(target, None).await
    }

    async fn scroll(&mut self, target: &str, delta_y: i32) -> Result<(), RoverError> {
        let _ = cdp::evaluate(self.page_mut(target)?, &scroll_script(delta_y)).await?;
        Ok(())
    }

    async fn screenshot(&mut self, target: &str) -> Result<Vec<u8>, RoverError> {
        let result = self
            .page_mut(target)?
            .call(
                "Page.captureScreenshot",
                json!({ "format": "png" }),
                Duration::from_secs(20),
            )
            .await?;
        cdp::screenshot_png(&result)
    }

    async fn set_download_dir(&mut self, path: &Path) -> Result<(), RoverError> {
        self.download_dir = path.to_path_buf();
        if self.browser.is_none() {
            return Ok(());
        }
        self.browser()?
            .call(
                "Browser.setDownloadBehavior",
                json!({
                    "behavior": "allow",
                    "downloadPath": path.display().to_string(),
                    "eventsEnabled": true
                }),
                Duration::from_secs(5),
            )
            .await?;
        Ok(())
    }

    async fn poll_downloads(&mut self) -> Result<Vec<DownloadUpdate>, RoverError> {
        let Some(browser) = self.browser.as_mut() else {
            return Ok(Vec::new());
        };
        let mut updates = Vec::new();
        for event in browser.drain() {
            if let Some(mut update) = cdp::download_update(&event) {
                if !update.filename.is_empty() {
                    update.path = Some(self.download_dir.join(&update.filename));
                }
                updates.push(update);
            }
        }
        Ok(updates)
    }

    async fn clear_cookies(&mut self) -> Result<(), RoverError> {
        self.browser()?
            .call(
                "Network.clearBrowserCookies",
                json!({}),
                Duration::from_secs(10),
            )
            .await?;
        Ok(())
    }

    async fn is_running(&mut self) -> bool {
        match self.process.as_mut() {
            Some(process) => matches!(process.try_wait(), Ok(false)),
            None => false,
        }
    }
}

impl ChromiumAdapter {
    async fn history_step(&mut self, target: &str, back: bool) -> Result<PageState, RoverError> {
        let page = self.page_mut(target)?;
        let history = page
            .call(
                "Page.getNavigationHistory",
                json!({}),
                Duration::from_secs(5),
            )
            .await?;
        let (_, _, back_id, forward_id) = cdp::history_position(&history);
        let entry_id = if back { back_id } else { forward_id };
        let Some(entry_id) = entry_id else {
            return Err(RoverError::Navigation(
                "there is no history in that direction".into(),
            ));
        };
        page.call(
            "Page.navigateToHistoryEntry",
            json!({ "entryId": entry_id }),
            Duration::from_secs(20),
        )
        .await?;
        cdp::wait_for_load(page).await;
        self.read_state(target, None).await
    }
}

impl Drop for ChromiumAdapter {
    fn drop(&mut self) {
        if self.private_profile {
            let _ = remove_private_profile(&self.profile_dir);
        }
    }
}

fn interaction_script(action: &Interaction) -> Result<String, RoverError> {
    match action {
        Interaction::Activate { element_id } => activation_script(element_id),
        Interaction::SetValue { element_id, value } => set_value_script(element_id, value),
        Interaction::Submit { element_id } => submit_script(element_id),
    }
}

fn prepare_profile(request: &LaunchRequest) -> Result<(), RoverError> {
    fs::create_dir_all(&request.profile_dir)?;
    fs::create_dir_all(&request.download_dir)?;
    let default_dir = request.profile_dir.join("Default");
    if default_dir.exists() {
        return Ok(());
    }
    fs::create_dir_all(&default_dir)?;
    let mut prefs = json!({
        "download": {
            "default_directory": request.download_dir,
            "prompt_for_download": false
        }
    });
    if request.block_third_party_cookies {
        prefs["profile"] = json!({
            "cookie_controls_mode": 1,
            "block_third_party_cookies": true
        });
    }
    fs::write(
        default_dir.join("Preferences"),
        serde_json::to_vec_pretty(&prefs)?,
    )?;
    Ok(())
}

async fn browser_socket(port: u16) -> Result<(String, String), RoverError> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut last_error = None;
    while Instant::now() < deadline {
        match http::loopback(port, "GET", "/json/version").await {
            Ok((_status, body)) => {
                if let Ok(value) = serde_json::from_str::<Value>(&body) {
                    if let Some(url) = value.get("webSocketDebuggerUrl").and_then(Value::as_str) {
                        ensure_loopback_ws(url)?;
                        let version = value
                            .get("Browser")
                            .and_then(Value::as_str)
                            .unwrap_or("Chromium")
                            .to_string();
                        return Ok((url.to_string(), version));
                    }
                }
            }
            Err(err) => last_error = Some(err),
        }
        sleep(Duration::from_millis(50)).await;
    }
    Err(last_error.unwrap_or_else(|| {
        RoverError::Connection("the browser did not open a control endpoint".into())
    }))
}
