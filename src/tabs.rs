//! Tab state owned by the interface.
//!
//! Tabs are Rover's concept. Each connected tab also has a target id inside
//! the selected browser, but the rest of the application does not need that id.

use crate::content::{ImagePreview, PageContent};
use crate::render::paint::Band;
use crate::render::scene::Scene;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// One open tab.
#[derive(Debug, Clone)]
pub struct Tab {
    /// Rover tab id. Ids starting with `local:` are not attached to a browser.
    pub id: String,
    /// Page title.
    pub title: String,
    /// Current URL.
    pub url: String,
    /// Whether a navigation is in progress.
    pub loading: bool,
    /// Browser history can move backward.
    pub can_back: bool,
    /// Browser history can move forward.
    pub can_forward: bool,
    /// Extracted page.
    pub content: PageContent,
    /// First visible content line.
    pub scroll: u16,
    /// Index into the interactive elements of the laid-out page.
    pub selected: usize,
    /// Screenshot preview, when one has been captured.
    pub preview: Option<ImagePreview>,
    /// Last page error.
    pub error: Option<String>,
    /// Layout Rover paints the page from.
    pub scene: Option<Arc<Scene>>,
    /// Top of the visible part of the page in CSS pixels.
    pub view_y: f32,
    /// Painted pixels near the viewport.
    pub band: Option<Band>,
    /// The band reduced to terminal cells, when the page is drawn as half blocks.
    pub grid: Option<Arc<crate::ui::dots::Grid>>,
}

impl Tab {
    /// A local page that does not require a browser target.
    pub fn local(id: &str, title: &str, url: &str, content: PageContent) -> Self {
        Self {
            id: format!("local:{id}"),
            title: title.to_string(),
            url: url.to_string(),
            loading: false,
            can_back: false,
            can_forward: false,
            content,
            scroll: 0,
            selected: 0,
            preview: None,
            error: None,
            scene: None,
            view_y: 0.0,
            band: None,
            grid: None,
        }
    }

    /// Whether this tab is rendered entirely inside Rover.
    pub fn is_local(&self) -> bool {
        self.id.starts_with("local:")
    }
}

/// The open tab list.
#[derive(Debug, Clone)]
pub struct TabSet {
    /// Tabs from left to right.
    pub tabs: Vec<Tab>,
    /// Active index.
    pub active: usize,
}

impl TabSet {
    /// One local welcome tab.
    pub fn with_welcome(content: PageContent) -> Self {
        Self {
            tabs: vec![Tab::local("welcome", "Rover", "rover://welcome", content)],
            active: 0,
        }
    }

    /// The active tab, if any.
    pub fn current(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    /// The active tab, mutably.
    pub fn current_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active)
    }

    /// Replace a local tab or append a browser tab.
    pub fn open_browser_tab(&mut self, tab: Tab) {
        if self.current().is_some_and(Tab::is_local) && self.tabs.len() == 1 {
            self.tabs[0] = tab;
            self.active = 0;
            return;
        }
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
    }

    /// Close a tab by id. Returns false when the id is unknown.
    pub fn close(&mut self, id: &str) -> bool {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return false;
        };
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.active = 0;
        } else if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        } else if index < self.active {
            self.active -= 1;
        }
        true
    }

    /// Select a tab index.
    pub fn select(&mut self, index: usize) -> bool {
        if index < self.tabs.len() {
            self.active = index;
            true
        } else {
            false
        }
    }
}

/// Tab URLs saved so a session can be restored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SessionState {
    /// Saved tabs.
    pub tabs: Vec<SessionTab>,
    /// Active index.
    pub active: usize,
}

/// One saved tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionTab {
    /// URL.
    pub url: String,
    /// Title.
    pub title: String,
}

impl TabSet {
    /// Snapshot http(s) tabs for the next launch.
    pub fn session_snapshot(&self) -> SessionState {
        let tabs = self
            .tabs
            .iter()
            .filter(|tab| tab.url.starts_with("http://") || tab.url.starts_with("https://"))
            .map(|tab| SessionTab {
                url: tab.url.clone(),
                title: tab.title.clone(),
            })
            .collect();
        SessionState {
            tabs,
            active: self.active,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::content::PageContent;

    #[test]
    fn replaces_the_welcome_tab_and_keeps_a_later_tab() {
        let mut tabs = TabSet::with_welcome(PageContent::empty("rover://welcome"));
        let mut first = Tab::local(
            "x",
            "One",
            "https://example.com",
            PageContent::empty("https://example.com"),
        );
        first.id = "tab-1".into();
        tabs.open_browser_tab(first);
        assert_eq!(tabs.tabs.len(), 1);
        let mut second = Tab::local(
            "y",
            "Two",
            "https://example.org",
            PageContent::empty("https://example.org"),
        );
        second.id = "tab-2".into();
        tabs.open_browser_tab(second);
        assert_eq!(tabs.tabs.len(), 2);
        let id = tabs.tabs[0].id.clone();
        assert!(tabs.close(&id));
        assert_eq!(tabs.tabs.len(), 1);
    }
}
