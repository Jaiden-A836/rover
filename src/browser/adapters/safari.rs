//! Safari adapter using Apple's `safaridriver` (classic WebDriver).
//!
//! Safari has no DevTools or BiDi port, so Rover starts `safaridriver` on a
//! loopback port and drives one Safari automation window through it. Safari
//! must be allowed to be automated first; when it is not, launch fails with
//! the exact steps to turn that on. Safari cannot run without a window and
//! only allows one automation session at a time.

use crate::browser::adapter::BrowserAdapter;
use crate::browser::capabilities::Capabilities;
use crate::browser::process::{ManagedProcess, free_loopback_port, wait_for_port};
use crate::browser::protocols::input;
use crate::browser::protocols::webdriver::{Session, click_source, hover_source, key_source};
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
use async_trait::async_trait;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

/// Where Apple installs the driver. Safari exists only on macOS.
fn driver_path(name: &str) -> Result<&'static Path, RoverError> {
    if !cfg!(target_os = "macos") {
        return Err(RoverError::UnsupportedBrowser {
            name: name.to_string(),
            reason: "Safari can only be controlled on macOS".into(),
        });
    }
    let path = Path::new("/usr/bin/safaridriver");
    if path.exists() {
        Ok(path)
    } else {
        Err(RoverError::Launch(
            "/usr/bin/safaridriver is missing. It ships with macOS; update macOS or reinstall Safari".into(),
        ))
    }
}

/// Pages a tab has been to, so back, forward and their buttons are accurate.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Trail {
    entries: Vec<String>,
    at: usize,
}

impl Trail {
    /// Note the address the tab is showing. A new address drops anything
    /// that was ahead of the current entry.
    pub fn visit(&mut self, url: &str) {
        if url.is_empty() || self.entries.get(self.at).is_some_and(|now| now == url) {
            return;
        }
        if !self.entries.is_empty() {
            self.entries.truncate(self.at + 1);
        }
        self.entries.push(url.to_string());
        self.at = self.entries.len() - 1;
    }

    /// Whether there is an earlier entry.
    pub fn can_go_back(&self) -> bool {
        self.at > 0
    }

    /// Whether there is a later entry.
    pub fn can_go_forward(&self) -> bool {
        self.at + 1 < self.entries.len()
    }

    /// Step back, when possible.
    pub fn back(&mut self) -> bool {
        if self.can_go_back() {
            self.at -= 1;
            true
        } else {
            false
        }
    }

    /// Step forward, when possible.
    pub fn forward(&mut self) -> bool {
        if self.can_go_forward() {
            self.at += 1;
            true
        } else {
            false
        }
    }
}

/// WebDriver session for one Safari automation window set.
pub struct SafariAdapter {
    record: BrowserRecord,
    capabilities: Capabilities,
    driver: Option<ManagedProcess>,
    session: Option<Session>,
    /// Open tabs, by window handle.
    tabs: HashMap<String, Trail>,
    /// The handle commands currently go to.
    current: Option<String>,
    /// The window the session opened with, until a tab takes it over.
    unused: Option<String>,
    /// The viewport size last asked for.
    viewport: Option<(u32, u32)>,
}

impl SafariAdapter {
    /// Create an adapter that has not started the driver yet.
    pub fn new(record: BrowserRecord) -> Self {
        Self {
            record,
            capabilities: Capabilities::safari(),
            driver: None,
            session: None,
            tabs: HashMap::new(),
            current: None,
            unused: None,
            viewport: None,
        }
    }

    fn session(&self) -> Result<&Session, RoverError> {
        self.session
            .as_ref()
            .ok_or_else(|| RoverError::Connection("Safari is not connected".into()))
    }

    /// Point later commands at `target`.
    async fn select(&mut self, target: &str) -> Result<(), RoverError> {
        if !self.tabs.contains_key(target) {
            return Err(RoverError::Connection(
                "that Safari tab is no longer open".into(),
            ));
        }
        if self.current.as_deref() != Some(target) {
            self.session()?.switch_to(target).await?;
            self.current = Some(target.to_string());
        }
        Ok(())
    }

    async fn read_state(&mut self, target: &str) -> Result<PageState, RoverError> {
        self.select(target).await?;
        let text = self.session()?.evaluate(state_script()).await?;
        let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let ready = value.get("ready").and_then(Value::as_str).unwrap_or("");
        let url = value
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let trail = self.tabs.entry(target.to_string()).or_default();
        trail.visit(&url);
        Ok(PageState {
            url,
            title: value
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            loading: ready != "complete" && ready != "interactive",
            can_go_back: trail.can_go_back(),
            can_go_forward: trail.can_go_forward(),
            error: None,
        })
    }

    async fn run(&mut self, target: &str, script: &str) -> Result<String, RoverError> {
        self.select(target).await?;
        self.session()?.evaluate(script).await
    }
}

#[async_trait]
impl BrowserAdapter for SafariAdapter {
    fn identity(&self) -> &BrowserRecord {
        &self.record
    }

    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    async fn launch(&mut self, _request: LaunchRequest) -> Result<ConnectionInfo, RoverError> {
        let _ = self.disconnect().await;
        let driver = driver_path(&self.record.name)?;
        let port = free_loopback_port()?;
        let mut process = ManagedProcess::spawn(driver, &["-p".to_string(), port.to_string()])?;
        wait_for_port(port, &mut process).await?;
        let (session, version) = Session::open(port, "safari").await?;
        let handle = session.current_handle().await?;
        self.tabs.insert(handle.clone(), Trail::default());
        self.unused = Some(handle.clone());
        self.current = Some(handle);
        self.driver = Some(process);
        self.session = Some(session);
        Ok(ConnectionInfo {
            port,
            version: format!("Safari {version}"),
        })
    }

    async fn disconnect(&mut self) -> Result<(), RoverError> {
        if let Some(session) = self.session.take() {
            let _ = session.close().await;
        }
        self.driver = None;
        self.tabs.clear();
        self.current = None;
        self.unused = None;
        self.viewport = None;
        Ok(())
    }

    async fn create_tab(&mut self, url: Option<&str>) -> Result<TabInfo, RoverError> {
        // The session opens with one window. The first tab Rover asks for
        // takes it over instead of leaving it empty.
        let handle = match self.unused.take() {
            Some(handle) if self.tabs.contains_key(&handle) => handle,
            _ => {
                let handle = self.session()?.new_tab().await?;
                self.tabs.insert(handle.clone(), Trail::default());
                handle
            }
        };
        self.select(&handle).await?;
        if let Some(url) = url {
            self.session()?.navigate(url).await?;
        }
        let state = self
            .read_state(&handle)
            .await
            .unwrap_or_else(|_| PageState {
                url: url.unwrap_or("about:blank").to_string(),
                ..PageState::blank()
            });
        Ok(TabInfo {
            target_id: handle,
            url: state.url,
            title: state.title,
        })
    }

    async fn close_tab(&mut self, target: &str) -> Result<(), RoverError> {
        if self.tabs.contains_key(target) {
            self.select(target).await?;
            let _ = self.session()?.close_window().await;
            self.tabs.remove(target);
            self.current = None;
        }
        Ok(())
    }

    async fn activate_tab(&mut self, target: &str) -> Result<(), RoverError> {
        self.select(target).await
    }

    async fn open_url(&mut self, target: &str, url: &str) -> Result<PageState, RoverError> {
        self.select(target).await?;
        self.session()?.navigate(url).await?;
        self.read_state(target).await
    }

    async fn back(&mut self, target: &str) -> Result<PageState, RoverError> {
        self.select(target).await?;
        let trail = self.tabs.entry(target.to_string()).or_default();
        if !trail.back() {
            return Err(RoverError::Navigation(
                "there is no previous page in this Safari tab".into(),
            ));
        }
        self.session()?.traverse(-1).await?;
        self.read_state(target).await
    }

    async fn forward(&mut self, target: &str) -> Result<PageState, RoverError> {
        self.select(target).await?;
        let trail = self.tabs.entry(target.to_string()).or_default();
        if !trail.forward() {
            return Err(RoverError::Navigation(
                "there is no next page in this Safari tab".into(),
            ));
        }
        self.session()?.traverse(1).await?;
        self.read_state(target).await
    }

    async fn reload(&mut self, target: &str) -> Result<PageState, RoverError> {
        self.select(target).await?;
        self.session()?.reload().await?;
        self.read_state(target).await
    }

    async fn stop(&mut self, target: &str) -> Result<(), RoverError> {
        let _ = self.run(target, crate::interaction::stop_script()).await?;
        Ok(())
    }

    async fn settle(&mut self, target: &str, limit: Duration) -> bool {
        if self.select(target).await.is_err() {
            return false;
        }
        let deadline = tokio::time::Instant::now() + limit;
        let mut waited = false;
        loop {
            let ready = match self.session() {
                Ok(session) => session.evaluate("document.readyState").await,
                Err(_) => return false,
            };
            if ready.is_ok_and(|state| state == "complete") {
                return waited;
            }
            waited = true;
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn page_state(&mut self, target: &str) -> Result<PageState, RoverError> {
        self.read_state(target).await
    }

    async fn page_content(&mut self, target: &str) -> Result<PageContent, RoverError> {
        let text = self.run(target, extraction_script()).await?;
        parse_extraction(&text)
    }

    async fn page_script(
        &mut self,
        target: &str,
        script: &str,
        user_action: bool,
    ) -> Result<String, RoverError> {
        if user_action {
            // Safari does not count a script as the user's action, and refuses
            // sound until the page has had real input. A Shift press is real
            // input that no page acts on.
            self.select(target).await?;
            let shift = "\u{e008}";
            let _ = self
                .session()?
                .perform(vec![key_source(vec![
                    serde_json::json!({ "type": "keyDown", "value": shift }),
                    serde_json::json!({ "type": "keyUp", "value": shift }),
                ])])
                .await;
        }
        self.run(target, script).await
    }

    async fn page_probe(&mut self, target: &str) -> Result<String, RoverError> {
        self.run(target, crate::render::script::probe_script())
            .await
    }

    async fn page_scene(
        &mut self,
        target: &str,
        width: u32,
        height: u32,
    ) -> Result<String, RoverError> {
        self.select(target).await?;
        if self.viewport != Some((width, height)) {
            // Safari sizes the window, not the page. Add its own frame so the
            // page area ends up the size Rover asked for.
            let sizes = self
                .session()?
                .evaluate(
                    "(function(){ return JSON.stringify([window.innerWidth, window.innerHeight, window.outerWidth, window.outerHeight]); })()",
                )
                .await
                .unwrap_or_default();
            let sizes: Vec<u32> = serde_json::from_str::<Vec<f64>>(&sizes)
                .map(|list| list.into_iter().map(|n| n.max(0.0) as u32).collect())
                .unwrap_or_default();
            if let [inner_w, inner_h, outer_w, outer_h] = sizes[..] {
                let wide = width + outer_w.saturating_sub(inner_w);
                let tall = height + outer_h.saturating_sub(inner_h);
                let _ = self.session()?.set_window_size(wide, tall).await;
            }
            self.viewport = Some((width, height));
        }
        self.session()?
            .evaluate(crate::render::script::scene_script())
            .await
    }

    async fn interact(
        &mut self,
        target: &str,
        action: &Interaction,
    ) -> Result<PageState, RoverError> {
        let script = match action {
            Interaction::Activate { element_id } => activation_script(element_id)?,
            Interaction::SetValue { element_id, value } => set_value_script(element_id, value)?,
            Interaction::Submit { element_id } => submit_script(element_id)?,
            Interaction::ClickAt { x, y } => crate::interaction::click_at_script(*x, *y),
        };
        let _ = self.run(target, &script).await?;
        self.read_state(target).await
    }

    async fn input(
        &mut self,
        target: &str,
        event: &InputEvent,
    ) -> Result<InputOutcome, RoverError> {
        self.select(target).await?;
        let session = self.session()?.clone();
        match event {
            InputEvent::Click { x, y } => {
                let point = session.evaluate(&viewport_point_script(*x, *y)).await?;
                let (px, py) = parse_viewport_point(&point)
                    .ok_or_else(|| RoverError::Protocol("the page point was unreadable".into()))?;
                session.perform(vec![click_source(px, py)]).await?;
            }
            InputEvent::Hover { x, y } => {
                let point = session.evaluate(&viewport_point_script(*x, *y)).await?;
                if let Some((px, py)) = parse_viewport_point(&point) {
                    session.perform(vec![hover_source(px, py)]).await?;
                }
            }
            InputEvent::Focus { element_id } => {
                session.evaluate(&focus_element_script(element_id)?).await?;
            }
            InputEvent::Blur => {
                session.evaluate(blur_script()).await?;
            }
            InputEvent::SelectStep(delta) => {
                session.evaluate(&select_step_script(*delta)).await?;
            }
            InputEvent::Key(key) => {
                session
                    .perform(vec![key_source(input::bidi_key_actions(key))])
                    .await?;
            }
            InputEvent::Text(text) => {
                let done = if text.chars().count() > 1 {
                    session
                        .evaluate(&insert_text_script(text)?)
                        .await
                        .is_ok_and(|reply| reply.contains("true"))
                } else {
                    false
                };
                if !done {
                    session
                        .perform(vec![key_source(input::bidi_text_actions(text))])
                        .await?;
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
        let focus = session.evaluate(focus_script()).await?;
        Ok(InputOutcome::parse(&focus))
    }

    async fn scroll(&mut self, target: &str, delta_y: i32) -> Result<(), RoverError> {
        let _ = self.run(target, &scroll_script(delta_y)).await?;
        Ok(())
    }

    async fn read_image(
        &mut self,
        target: &str,
        id: &str,
        src: &str,
    ) -> Result<Vec<u8>, RoverError> {
        if let Some(bytes) = crate::media::data_url_bytes(src) {
            return Ok(bytes);
        }
        let text = self.run(target, &image_script(id)).await?;
        match parse_image_payload(&text)? {
            ImagePayload::Bytes(bytes) => Ok(bytes),
            ImagePayload::Pending => Err(RoverError::InvalidInput("image is still loading".into())),
            ImagePayload::Tainted { .. } => Err(RoverError::Protocol(
                "this image is on another site and Safari would not expose its pixels".into(),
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
        self.session()?.delete_cookies().await
    }

    async fn is_running(&mut self) -> bool {
        match self.driver.as_mut() {
            Some(process) => matches!(process.try_wait(), Ok(false)),
            None => false,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn trail_tracks_back_and_forward() {
        let mut trail = Trail::default();
        assert!(!trail.can_go_back());
        trail.visit("https://a/");
        trail.visit("https://b/");
        trail.visit("https://b/");
        assert!(trail.can_go_back());
        assert!(!trail.can_go_forward());
        assert!(trail.back());
        assert!(trail.can_go_forward());
        trail.visit("https://c/");
        assert!(
            !trail.can_go_forward(),
            "a new address drops the old future"
        );
        assert!(trail.back());
        assert!(trail.can_go_forward());
    }

    #[test]
    fn blank_addresses_are_ignored() {
        let mut trail = Trail::default();
        trail.visit("");
        assert!(trail.entries.is_empty());
    }
}
