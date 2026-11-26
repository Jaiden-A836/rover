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
use crate::browser::protocols::input;
use crate::browser::protocols::ws::WsClient;
use crate::browser::types::{BrowserRecord, ConnectionInfo, LaunchRequest, PageState, TabInfo};
use crate::content::PageContent;
use crate::content::extract::{
    ImagePayload, extraction_script, image_script, parse_extraction, parse_image_payload,
};
use crate::downloads::DownloadUpdate;
use crate::error::RoverError;
use crate::interaction::{
    InputEvent, InputOutcome, Interaction, activation_script, blur_script, focus_element_script,
    focus_script, parse_viewport_point, scroll_script, select_step_script, set_value_script,
    state_script, submit_script, viewport_point_script,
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
        let (mut args, rejected) = chromium_args(
            port,
            &request.profile_dir,
            request.headless,
            &request.extra_args,
        );
        if request.mute_audio {
            args.push("--mute-audio".into());
        }
        if !request.protected_video {
            args.push("--disable-component-update".into());
        }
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
        page.drain();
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
        page.drain();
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

    async fn frame_scene(
        &mut self,
        _target: &str,
        src: &str,
    ) -> Result<Option<String>, RoverError> {
        // Frames from another site run in their own process and are separate
        // targets. Reading one needs no second download of the frame.
        let infos = self
            .browser()?
            .call("Target.getTargets", json!({}), Duration::from_secs(5))
            .await?;
        let wanted = src.split('#').next().unwrap_or(src);
        let id = infos
            .get("targetInfos")
            .and_then(Value::as_array)
            .and_then(|list| {
                list.iter().find_map(|info| {
                    let kind = info.get("type").and_then(Value::as_str)?;
                    let url = info.get("url").and_then(Value::as_str)?;
                    (kind == "iframe" && url.split('#').next() == Some(wanted))
                        .then(|| info.get("targetId").and_then(Value::as_str))
                        .flatten()
                })
            });
        let Some(id) = id else {
            return Ok(None);
        };
        let socket = format!("ws://127.0.0.1:{}/devtools/page/{id}", self.port);
        ensure_loopback_ws(&socket)?;
        let client = WsClient::connect(&socket).await?;
        let text = cdp::evaluate(&client, crate::render::script::scene_script()).await?;
        Ok(Some(text))
    }

    async fn page_script(
        &mut self,
        target: &str,
        script: &str,
        user_action: bool,
    ) -> Result<String, RoverError> {
        cdp::evaluate_as(self.page_mut(target)?, script, user_action).await
    }

    async fn capture_region(
        &mut self,
        target: &str,
        region: [f64; 4],
        max_width: u32,
        quality: u8,
    ) -> Result<Vec<u8>, RoverError> {
        let [x, y, width, height] = region;
        let scale = (f64::from(max_width) / width.max(1.0)).clamp(0.1, 4.0);
        let result = self
            .page_mut(target)?
            .call(
                "Page.captureScreenshot",
                json!({
                    "format": "jpeg",
                    "quality": quality,
                    "captureBeyondViewport": true,
                    "clip": { "x": x, "y": y, "width": width, "height": height, "scale": scale },
                }),
                Duration::from_secs(10),
            )
            .await?;
        let data = result
            .get("data")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| RoverError::Protocol("the browser sent no picture".into()))?;
        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data)
            .map_err(|_| RoverError::Protocol("the picture was not readable".into()))
    }

    async fn page_probe(&mut self, target: &str) -> Result<String, RoverError> {
        cdp::evaluate(
            self.page_mut(target)?,
            crate::render::script::probe_script(),
        )
        .await
    }

    async fn page_scene(
        &mut self,
        target: &str,
        width: u32,
        height: u32,
    ) -> Result<String, RoverError> {
        let page = self.page_mut(target)?;
        page.call(
            "Emulation.setDeviceMetricsOverride",
            json!({
                "width": width,
                "height": height,
                "deviceScaleFactor": 1,
                "mobile": false
            }),
            Duration::from_secs(5),
        )
        .await?;
        cdp::evaluate(
            self.page_mut(target)?,
            crate::render::script::scene_script(),
        )
        .await
    }

    async fn interact(
        &mut self,
        target: &str,
        action: &Interaction,
    ) -> Result<PageState, RoverError> {
        let script = interaction_script(action)?;
        let page = self.page_mut(target)?;
        page.drain();
        let _ = cdp::evaluate(page, &script).await?;
        cdp::wait_for_navigation(page).await;
        self.read_state(target, None).await
    }

    async fn input(
        &mut self,
        target: &str,
        event: &InputEvent,
    ) -> Result<InputOutcome, RoverError> {
        let page = self.page_mut(target)?;
        page.drain();
        match event {
            InputEvent::Click { x, y } => {
                let point = cdp::evaluate(page, &viewport_point_script(*x, *y)).await?;
                let (px, py) = parse_viewport_point(&point)
                    .ok_or_else(|| RoverError::Protocol("the page point was unreadable".into()))?;
                input::cdp_click(page, px, py).await?;
                cdp::wait_for_navigation(page).await;
            }
            InputEvent::Hover { x, y } => {
                let point = cdp::evaluate(page, &viewport_point_script(*x, *y)).await?;
                if let Some((px, py)) = parse_viewport_point(&point) {
                    input::cdp_hover(page, px, py).await?;
                }
            }
            InputEvent::Focus { element_id } => {
                cdp::evaluate(page, &focus_element_script(element_id)?).await?;
            }
            InputEvent::Blur => {
                cdp::evaluate(page, blur_script()).await?;
            }
            InputEvent::SelectStep(delta) => {
                cdp::evaluate(page, &select_step_script(*delta)).await?;
            }
            InputEvent::Key(key) => {
                input::cdp_press(page, key).await?;
                if event.may_navigate() {
                    cdp::wait_for_navigation(page).await;
                }
            }
            InputEvent::Text(text) => input::cdp_insert(page, text).await?,
        }
        if !event.may_move_focus() {
            return Ok(InputOutcome {
                editable: true,
                focused: true,
                select: false,
            });
        }
        let focus = cdp::evaluate(page, focus_script()).await?;
        Ok(InputOutcome::parse(&focus))
    }

    async fn settle(&mut self, target: &str, limit: Duration) -> bool {
        let Ok(page) = self.page_mut(target) else {
            return false;
        };
        // Already complete: the read before this one saw the finished page.
        match cdp::evaluate(page, "document.readyState").await {
            Ok(state) if state.trim_matches('"') == "complete" => false,
            _ => cdp::wait_for_finish(page, limit).await,
        }
    }

    async fn scroll(&mut self, target: &str, delta_y: i32) -> Result<(), RoverError> {
        let _ = cdp::evaluate(self.page_mut(target)?, &scroll_script(delta_y)).await?;
        Ok(())
    }

    async fn read_image(
        &mut self,
        target: &str,
        id: &str,
        src: &str,
    ) -> Result<Vec<u8>, RoverError> {
        read_image_from(self.page_mut(target)?, id, src).await
    }

    async fn read_images(
        &mut self,
        target: &str,
        jobs: Vec<(String, String)>,
    ) -> Vec<(String, Result<Vec<u8>, RoverError>)> {
        let Some(page) = self.pages.get(target) else {
            return jobs
                .into_iter()
                .map(|(_, src)| {
                    (
                        src,
                        Err(RoverError::Connection(
                            "that tab is no longer connected".into(),
                        )),
                    )
                })
                .collect();
        };
        futures_util::future::join_all(jobs.into_iter().map(|(id, src)| async move {
            let mut result = read_image_from(page, &id, &src).await;
            if matches!(&result, Err(err) if err.to_string().contains("still loading")) {
                tokio::time::sleep(Duration::from_millis(500)).await;
                result = read_image_from(page, &id, &src).await;
            }
            (src, result)
        }))
        .await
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
        page.drain();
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
        Interaction::ClickAt { x, y } => Ok(crate::interaction::click_at_script(*x, *y)),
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

async fn read_image_from(page: &WsClient, id: &str, src: &str) -> Result<Vec<u8>, RoverError> {
    if let Some(bytes) = crate::media::data_url_bytes(src) {
        return Ok(bytes);
    }
    if id.is_empty() {
        // The element belongs to a frame from another site, so only its
        // address can be fetched.
        return decode_or_download(page, src).await;
    }
    let text = cdp::evaluate(page, &image_script(id)).await?;
    match parse_image_payload(&text)? {
        ImagePayload::Bytes(bytes) => Ok(bytes),
        ImagePayload::Pending => Err(RoverError::InvalidInput("image is still loading".into())),
        ImagePayload::Error(message) => Err(RoverError::Protocol(message)),
        ImagePayload::Tainted { src: page_src } => {
            let url = if page_src.is_empty() {
                src
            } else {
                page_src.as_str()
            };
            decode_or_download(page, url).await
        }
    }
}

/// Let the browser decode a picture the page cannot read directly. Its answer
/// covers formats Rover cannot open, such as AVIF; the plain download is the
/// fallback for hosts that refuse cross-origin reads.
async fn decode_or_download(page: &WsClient, url: &str) -> Result<Vec<u8>, RoverError> {
    if url.starts_with("http") {
        let text = cdp::evaluate_promise(page, &crate::content::extract::decode_script(url)).await;
        if let Ok(ImagePayload::Bytes(bytes)) = text.and_then(|text| parse_image_payload(&text)) {
            return Ok(bytes);
        }
    }
    cdp::load_resource(page, url).await
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::browser::types::{BrowserFamily, BrowserSource};
    use crate::content::Block;
    use crate::media;

    #[tokio::test]
    #[ignore = "launches Chrome"]
    async fn chrome_extracts_and_decodes_an_inline_png() {
        let executable =
            PathBuf::from("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome");
        if !executable.exists() {
            return;
        }
        let root = std::env::temp_dir().join(format!("rover-image-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(12, 8, image::Rgba([20, 40, 200, 255]))
            .write_with_encoder(image::codecs::png::PngEncoder::new(&mut png))
            .unwrap();
        let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &png);
        let html = format!(
            "<html><body><p>Before</p><img alt=\"Swatch\" src=\"data:image/png;base64,{encoded}\"><p>After</p></body></html>"
        );
        let page_path = root.join("page.html");
        fs::write(&page_path, html).unwrap();
        let url = format!("file://{}", page_path.display());
        let mut adapter = ChromiumAdapter::new(BrowserRecord {
            id: "chrome".into(),
            name: "Chrome".into(),
            family: BrowserFamily::Chromium,
            executable,
            profile_dir: None,
            extra_args: Vec::new(),
            source: BrowserSource::Manual,
        });
        let launched = adapter
            .launch(LaunchRequest {
                profile_dir: root.join("profile"),
                headless: true,
                download_dir: root.join("downloads"),
                extra_args: Vec::new(),
                private_session: true,
                block_third_party_cookies: false,
                mute_audio: false,
                protected_video: false,
            })
            .await;
        if let Err(err) = launched {
            let _ = adapter.disconnect().await;
            let _ = fs::remove_dir_all(&root);
            panic!("chrome did not launch: {err}");
        }
        let outcome = async {
            let tab = adapter.create_tab(Some(&url)).await?;
            let content = adapter.page_content(&tab.target_id).await?;
            let image = content.blocks.iter().find_map(|block| match block {
                Block::Image { id, src, alt, .. } => Some((id.clone(), src.clone(), alt.clone())),
                _ => None,
            });
            let Some((id, src, alt)) = image else {
                return Err(RoverError::Protocol(format!(
                    "no image in {:?}",
                    content.blocks
                )));
            };
            assert_eq!(alt, "Swatch");
            let bytes = adapter.read_image(&tab.target_id, &id, &src).await?;
            let decoded = media::decode(&bytes).map_err(RoverError::Protocol)?;
            assert_eq!(decoded.width(), 12);
            assert_eq!(decoded.height(), 8);
            Ok::<(), RoverError>(())
        }
        .await;
        let _ = adapter.disconnect().await;
        let _ = fs::remove_dir_all(&root);
        outcome.expect("chrome image round trip");
    }
}
