//! Firefox adapter using the browser's built-in WebDriver BiDi agent.
//!
//! No separate driver is installed or downloaded. If the installed Firefox
//! cannot start a BiDi session, launch fails with the browser's error.

use crate::browser::adapter::BrowserAdapter;
use crate::browser::capabilities::Capabilities;
use crate::browser::process::{ManagedProcess, firefox_args, free_loopback_port, wait_for_port};
use crate::browser::profile::remove_private_profile;
use crate::browser::protocols::bidi;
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
    focus_script, insert_text_script, parse_viewport_point, scroll_script, select_step_script,
    set_value_script, state_script, submit_script, viewport_point_script,
};
use crate::security::LOOPBACK;
use crate::security::validate_profile_dir;
use async_trait::async_trait;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// BiDi session for one Firefox process.
pub struct FirefoxAdapter {
    record: BrowserRecord,
    capabilities: Capabilities,
    process: Option<ManagedProcess>,
    profile_dir: PathBuf,
    private_profile: bool,
    client: Option<WsClient>,
    contexts: HashSet<String>,
    /// Entries Rover has asked this tab to visit, used because this BiDi subset
    /// does not report the session history index.
    history: HashMap<String, Vec<String>>,
}

impl FirefoxAdapter {
    /// Create an adapter that has not launched Firefox yet.
    pub fn new(record: BrowserRecord) -> Self {
        Self {
            record,
            capabilities: Capabilities::firefox(),
            process: None,
            profile_dir: PathBuf::new(),
            private_profile: false,
            client: None,
            contexts: HashSet::new(),
            history: HashMap::new(),
        }
    }

    fn client(&self) -> Result<&WsClient, RoverError> {
        self.client
            .as_ref()
            .ok_or_else(|| RoverError::Connection("Firefox is not connected".into()))
    }

    fn require_context(&self, target: &str) -> Result<(), RoverError> {
        if self.contexts.contains(target) {
            Ok(())
        } else {
            Err(RoverError::Connection(
                "that Firefox tab is no longer open".into(),
            ))
        }
    }

    async fn read_state(&self, target: &str) -> Result<PageState, RoverError> {
        self.require_context(target)?;
        let text = bidi::evaluate(self.client()?, target, state_script()).await?;
        let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let ready = value.get("ready").and_then(Value::as_str).unwrap_or("");
        let stack = self.history.get(target).map(Vec::len).unwrap_or(0);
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
            can_go_back: stack > 1,
            can_go_forward: false,
            error: None,
        })
    }

    fn remember(&mut self, target: &str, url: &str) {
        let stack = self.history.entry(target.to_string()).or_default();
        if stack.last().is_some_and(|current| current == url) {
            return;
        }
        stack.push(url.to_string());
    }
}

#[async_trait]
impl BrowserAdapter for FirefoxAdapter {
    fn identity(&self) -> &BrowserRecord {
        &self.record
    }

    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    async fn launch(&mut self, request: LaunchRequest) -> Result<ConnectionInfo, RoverError> {
        let _ = self.disconnect().await;
        validate_profile_dir(&request.profile_dir)?;
        fs::create_dir_all(&request.profile_dir)?;
        fs::create_dir_all(&request.download_dir)?;
        write_prefs(&request.profile_dir, request.mute_audio)?;
        let port = free_loopback_port()?;
        let (args, rejected) = firefox_args(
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
        let socket = format!("ws://{LOOPBACK}:{port}/session");
        let client = WsClient::connect(&socket).await?;
        let (client, version) = bidi::start_session(client).await?;
        self.process = Some(process);
        self.profile_dir = request.profile_dir;
        self.private_profile = request.private_session;
        self.client = Some(client);
        Ok(ConnectionInfo { port, version })
    }

    async fn disconnect(&mut self) -> Result<(), RoverError> {
        self.client = None;
        self.contexts.clear();
        self.history.clear();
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
        let context = if self.contexts.is_empty() {
            bidi::ensure_context(self.client()?).await?
        } else {
            bidi::create_tab(self.client()?, None).await?
        };
        self.contexts.insert(context.clone());
        if let Some(url) = url {
            bidi::navigate(self.client()?, &context, url).await?;
            self.remember(&context, url);
        }
        let state = self
            .read_state(&context)
            .await
            .unwrap_or_else(|_| PageState {
                url: url.unwrap_or("about:blank").to_string(),
                ..PageState::blank()
            });
        Ok(TabInfo {
            target_id: context,
            url: state.url,
            title: state.title,
        })
    }

    async fn close_tab(&mut self, target: &str) -> Result<(), RoverError> {
        if self.contexts.contains(target) {
            let _ = bidi::close(self.client()?, target).await;
            self.contexts.remove(target);
        }
        Ok(())
    }

    async fn activate_tab(&mut self, target: &str) -> Result<(), RoverError> {
        self.require_context(target)?;
        let _ = self
            .client()?
            .call(
                "browsingContext.activate",
                serde_json::json!({ "context": target }),
                Duration::from_secs(5),
            )
            .await;
        Ok(())
    }

    async fn open_url(&mut self, target: &str, url: &str) -> Result<PageState, RoverError> {
        self.require_context(target)?;
        bidi::navigate(self.client()?, target, url).await?;
        self.remember(target, url);
        self.read_state(target).await
    }

    async fn back(&mut self, target: &str) -> Result<PageState, RoverError> {
        self.require_context(target)?;
        let depth = self.history.get(target).map(Vec::len).unwrap_or(0);
        if depth <= 1 {
            return Err(RoverError::Navigation(
                "there is no previous page in this Firefox tab".into(),
            ));
        }
        if let Some(stack) = self.history.get_mut(target) {
            stack.pop();
        }
        bidi::traverse(self.client()?, target, -1).await?;
        self.read_state(target).await
    }

    async fn forward(&mut self, target: &str) -> Result<PageState, RoverError> {
        self.require_context(target)?;
        Err(RoverError::Unsupported(
            "move forward. This Firefox adapter does not keep a forward history stack",
        ))
    }

    async fn reload(&mut self, target: &str) -> Result<PageState, RoverError> {
        self.require_context(target)?;
        bidi::reload(self.client()?, target).await?;
        self.read_state(target).await
    }

    async fn stop(&mut self, target: &str) -> Result<(), RoverError> {
        self.require_context(target)?;
        let _ = bidi::evaluate(self.client()?, target, crate::interaction::stop_script()).await?;
        Ok(())
    }

    async fn page_state(&mut self, target: &str) -> Result<PageState, RoverError> {
        self.read_state(target).await
    }

    async fn page_content(&mut self, target: &str) -> Result<PageContent, RoverError> {
        self.require_context(target)?;
        let text = bidi::evaluate(self.client()?, target, extraction_script()).await?;
        parse_extraction(&text)
    }

    async fn page_script(
        &mut self,
        target: &str,
        script: &str,
        user_action: bool,
    ) -> Result<String, RoverError> {
        self.require_context(target)?;
        bidi::evaluate_as(self.client()?, target, script, user_action).await
    }

    async fn capture_region(
        &mut self,
        target: &str,
        region: [f64; 4],
        _max_width: u32,
        quality: u8,
    ) -> Result<Vec<u8>, RoverError> {
        self.require_context(target)?;
        let [x, y, width, height] = region;
        let result = self
            .client()?
            .call(
                "browsingContext.captureScreenshot",
                serde_json::json!({
                    "context": target,
                    "origin": "document",
                    "format": { "type": "image/jpeg", "quality": f64::from(quality) / 100.0 },
                    "clip": { "type": "box", "x": x, "y": y, "width": width, "height": height },
                }),
                std::time::Duration::from_secs(10),
            )
            .await?;
        let data = result
            .get("data")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| RoverError::Protocol("Firefox sent no picture".into()))?;
        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data)
            .map_err(|_| RoverError::Protocol("the picture was not readable".into()))
    }

    async fn page_probe(&mut self, target: &str) -> Result<String, RoverError> {
        self.require_context(target)?;
        bidi::evaluate(
            self.client()?,
            target,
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
        self.require_context(target)?;
        self.client()?
            .call(
                "browsingContext.setViewport",
                serde_json::json!({
                    "context": target,
                    "viewport": { "width": width, "height": height }
                }),
                std::time::Duration::from_secs(5),
            )
            .await?;
        bidi::evaluate(
            self.client()?,
            target,
            crate::render::script::scene_script(),
        )
        .await
    }

    async fn interact(
        &mut self,
        target: &str,
        action: &Interaction,
    ) -> Result<PageState, RoverError> {
        self.require_context(target)?;
        let script = match action {
            Interaction::Activate { element_id } => activation_script(element_id)?,
            Interaction::SetValue { element_id, value } => set_value_script(element_id, value)?,
            Interaction::Submit { element_id } => submit_script(element_id)?,
            Interaction::ClickAt { x, y } => crate::interaction::click_at_script(*x, *y),
        };
        let _ = bidi::evaluate(self.client()?, target, &script).await?;
        self.read_state(target).await
    }

    async fn input(
        &mut self,
        target: &str,
        event: &InputEvent,
    ) -> Result<InputOutcome, RoverError> {
        self.require_context(target)?;
        let client = self.client()?;
        match event {
            InputEvent::Click { x, y } => {
                let point = bidi::evaluate(client, target, &viewport_point_script(*x, *y)).await?;
                let (px, py) = parse_viewport_point(&point)
                    .ok_or_else(|| RoverError::Protocol("the page point was unreadable".into()))?;
                input::bidi_click(client, target, px, py).await?;
            }
            InputEvent::Hover { x, y } => {
                let point = bidi::evaluate(client, target, &viewport_point_script(*x, *y)).await?;
                if let Some((px, py)) = parse_viewport_point(&point) {
                    input::bidi_hover(client, target, px, py).await?;
                }
            }
            InputEvent::Focus { element_id } => {
                bidi::evaluate(client, target, &focus_element_script(element_id)?).await?;
            }
            InputEvent::Blur => {
                bidi::evaluate(client, target, blur_script()).await?;
            }
            InputEvent::SelectStep(delta) => {
                bidi::evaluate(client, target, &select_step_script(*delta)).await?;
            }
            InputEvent::Key(key) => {
                input::bidi_keys(client, target, input::bidi_key_actions(key)).await?;
            }
            InputEvent::Text(text) => {
                let done = if text.chars().count() > 1 {
                    bidi::evaluate(client, target, &insert_text_script(text)?)
                        .await
                        .is_ok_and(|reply| reply.contains("true"))
                } else {
                    false
                };
                if !done {
                    input::bidi_keys(client, target, input::bidi_text_actions(text)).await?;
                }
            }
        }
        if !event.may_move_focus() {
            return Ok(InputOutcome {
                editable: true,
                focused: true,
                select: false,
            });
        }
        let focus = bidi::evaluate(client, target, focus_script()).await?;
        Ok(InputOutcome::parse(&focus))
    }

    async fn scroll(&mut self, target: &str, delta_y: i32) -> Result<(), RoverError> {
        self.require_context(target)?;
        let _ = bidi::evaluate(self.client()?, target, &scroll_script(delta_y)).await?;
        Ok(())
    }

    async fn read_image(
        &mut self,
        target: &str,
        id: &str,
        src: &str,
    ) -> Result<Vec<u8>, RoverError> {
        self.require_context(target)?;
        if let Some(bytes) = crate::media::data_url_bytes(src) {
            return Ok(bytes);
        }
        let text = bidi::evaluate(self.client()?, target, &image_script(id)).await?;
        match parse_image_payload(&text)? {
            ImagePayload::Bytes(bytes) => Ok(bytes),
            ImagePayload::Pending => Err(RoverError::InvalidInput("image is still loading".into())),
            ImagePayload::Tainted { .. } => Err(RoverError::Protocol(
                "this image is on another site and Firefox would not expose its pixels".into(),
            )),
            ImagePayload::Error(message) => Err(RoverError::Protocol(message)),
        }
    }

    async fn set_download_dir(&mut self, _path: &Path) -> Result<(), RoverError> {
        Err(RoverError::Unsupported("manage downloads"))
    }

    async fn poll_downloads(&mut self) -> Result<Vec<DownloadUpdate>, RoverError> {
        Ok(Vec::new())
    }

    async fn clear_cookies(&mut self) -> Result<(), RoverError> {
        Err(RoverError::Unsupported("clear cookies"))
    }

    async fn is_running(&mut self) -> bool {
        match self.process.as_mut() {
            Some(process) => matches!(process.try_wait(), Ok(false)),
            None => false,
        }
    }
}

impl Drop for FirefoxAdapter {
    fn drop(&mut self) {
        if self.private_profile {
            let _ = remove_private_profile(&self.profile_dir);
        }
    }
}

fn write_prefs(profile: &Path, mute_audio: bool) -> Result<(), RoverError> {
    let path = profile.join("prefs.js");
    let mut existing = fs::read_to_string(&path).unwrap_or_default();
    // The sound level follows the setting on every launch.
    existing = existing
        .lines()
        .filter(|line| !line.contains("media.volume_scale"))
        .map(|line| format!("{line}\n"))
        .collect();
    if mute_audio {
        existing.push_str("user_pref(\"media.volume_scale\", \"0.0\");\n");
    }
    const PREFS: &[(&str, &str)] = &[
        ("remote.active-protocols", "2"),
        ("browser.shell.checkDefaultBrowser", "false"),
        ("datareporting.policy.dataSubmissionEnabled", "false"),
        ("toolkit.telemetry.reportingpolicy.firstRun", "false"),
        ("app.update.auto", "false"),
    ];
    for (key, value) in PREFS {
        if !existing.contains(key) {
            existing.push_str(&format!("user_pref(\"{key}\", {value});\n"));
        }
    }
    fs::write(path, existing)?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn sound_follows_the_setting_on_every_launch() {
        let dir = std::env::temp_dir().join(format!("rover-prefs-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        write_prefs(&dir, true).unwrap();
        let muted = fs::read_to_string(dir.join("prefs.js")).unwrap();
        assert!(muted.contains("media.volume_scale"));
        assert!(muted.contains("remote.active-protocols"));
        write_prefs(&dir, false).unwrap();
        let loud = fs::read_to_string(dir.join("prefs.js")).unwrap();
        assert!(!loud.contains("media.volume_scale"));
        assert_eq!(loud.matches("remote.active-protocols").count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
