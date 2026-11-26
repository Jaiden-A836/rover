//! The boundary between Rover and a browser engine.
//!
//! UI, tabs, bookmarks, history, and settings talk to this trait. They do not
//! construct CDP or WebDriver messages.

use crate::browser::capabilities::Capabilities;
use crate::browser::types::{BrowserRecord, ConnectionInfo, LaunchRequest, PageState, TabInfo};
use crate::content::PageContent;
use crate::downloads::DownloadUpdate;
use crate::error::RoverError;
use crate::interaction::{InputEvent, InputOutcome, Interaction};
use async_trait::async_trait;
use std::path::Path;

/// A connection to one browser process.
///
/// Implementations live under [`crate::browser::adapters`]. Adding a browser
/// means adding an implementation and registering it in
/// [`crate::browser::factory`], not changing the interface.
#[async_trait]
pub trait BrowserAdapter: Send {
    /// The browser record used to launch this adapter.
    fn identity(&self) -> &BrowserRecord;

    /// Operations this adapter implements.
    fn capabilities(&self) -> &Capabilities;

    /// Start the browser and connect over loopback.
    async fn launch(&mut self, request: LaunchRequest) -> Result<ConnectionInfo, RoverError>;

    /// Close the control connection and the browser process Rover started.
    async fn disconnect(&mut self) -> Result<(), RoverError>;

    /// Open a tab. `url` is `None` for a blank tab.
    async fn create_tab(&mut self, url: Option<&str>) -> Result<TabInfo, RoverError>;

    /// Wait up to `limit` for the page to finish loading. Returns whether it did.
    /// Adapters that cannot tell report `false`, which skips the follow-up read.
    async fn settle(&mut self, _target: &str, _limit: std::time::Duration) -> bool {
        false
    }

    /// Close a tab.
    async fn close_tab(&mut self, target: &str) -> Result<(), RoverError>;

    /// Make a tab the browser's active tab.
    async fn activate_tab(&mut self, target: &str) -> Result<(), RoverError>;

    /// Navigate a tab.
    async fn open_url(&mut self, target: &str, url: &str) -> Result<PageState, RoverError>;

    /// Go back, when the browser has history.
    async fn back(&mut self, target: &str) -> Result<PageState, RoverError>;

    /// Go forward, when the browser has history.
    async fn forward(&mut self, target: &str) -> Result<PageState, RoverError>;

    /// Reload a tab.
    async fn reload(&mut self, target: &str) -> Result<PageState, RoverError>;

    /// Stop loading.
    async fn stop(&mut self, target: &str) -> Result<(), RoverError>;

    /// Read the title, URL, and history flags.
    async fn page_state(&mut self, target: &str) -> Result<PageState, RoverError>;

    /// Extract a terminal representation of the page.
    async fn page_content(&mut self, target: &str) -> Result<PageContent, RoverError>;

    /// Read the page's layout for Rover's renderer, as JSON text.
    ///
    /// The browser lays the page out at `width` by `height` CSS pixels. It does
    /// not draw anything Rover shows.
    async fn page_scene(
        &mut self,
        target: &str,
        width: u32,
        height: u32,
    ) -> Result<String, RoverError>;

    /// Read the layout of a frame that belongs to another site, as JSON text.
    ///
    /// `src` is the frame's address. Browsers that cannot reach such a frame
    /// return `None`, and Rover leaves the frame empty.
    async fn frame_scene(
        &mut self,
        _target: &str,
        _src: &str,
    ) -> Result<Option<String>, RoverError> {
        Ok(None)
    }

    /// Ask whether the page changed since the last scene, as JSON text.
    ///
    /// This is a few bytes of counters, not a layout read.
    async fn page_probe(&mut self, target: &str) -> Result<String, RoverError>;

    /// Perform a user action in the page.
    async fn interact(
        &mut self,
        target: &str,
        action: &Interaction,
    ) -> Result<PageState, RoverError>;

    /// Send a real key press, text or mouse click to the page and report
    /// where the keyboard focus is afterwards.
    async fn input(
        &mut self,
        _target: &str,
        _event: &InputEvent,
    ) -> Result<InputOutcome, RoverError> {
        Err(RoverError::Unsupported("typing into pages"))
    }

    /// Run one page script and return its text result. Used to control the
    /// media a page holds.
    ///
    /// `user_action` marks a script that does what the user just asked, so the
    /// browser lets it start sound.
    async fn page_script(
        &mut self,
        _target: &str,
        _script: &str,
        _user_action: bool,
    ) -> Result<String, RoverError> {
        Err(RoverError::Unsupported("playing media"))
    }

    /// Picture of a region of the page, as JPEG bytes, `max_width` pixels wide
    /// where the browser can scale it. `quality` is 1 to 100.
    ///
    /// The region is in page pixels. Used for pages shown as the browser draws
    /// them, and for video the page does not let script read.
    async fn capture_region(
        &mut self,
        _target: &str,
        _region: [f64; 4],
        _max_width: u32,
        _quality: u8,
    ) -> Result<Vec<u8>, RoverError> {
        Err(RoverError::Unsupported("capturing a picture"))
    }

    /// Scroll the browser window. The terminal view also scrolls locally.
    async fn scroll(&mut self, target: &str, delta_y: i32) -> Result<(), RoverError>;

    /// Read one image the page has already extracted.
    ///
    /// `id` is the `data-rover-id` on the element. `src` is the document URL,
    /// used only when the page cannot hand over pixels directly.
    async fn read_image(
        &mut self,
        target: &str,
        id: &str,
        src: &str,
    ) -> Result<Vec<u8>, RoverError>;

    /// Read several images, ideally at the same time. Each result is paired
    /// with its `src`. The default reads them one after another.
    async fn read_images(
        &mut self,
        target: &str,
        jobs: Vec<(String, String)>,
    ) -> Vec<(String, Result<Vec<u8>, RoverError>)> {
        let mut out = Vec::with_capacity(jobs.len());
        for (id, src) in jobs {
            let result = self.read_image(target, &id, &src).await;
            out.push((src, result));
        }
        out
    }

    /// Tell the browser where to save downloads.
    async fn set_download_dir(&mut self, path: &Path) -> Result<(), RoverError>;

    /// Drain download events observed since the last call.
    async fn poll_downloads(&mut self) -> Result<Vec<DownloadUpdate>, RoverError>;

    /// Ask the browser to clear its cookies for this profile.
    async fn clear_cookies(&mut self) -> Result<(), RoverError>;

    /// Whether the launched process is still running.
    async fn is_running(&mut self) -> bool;
}
