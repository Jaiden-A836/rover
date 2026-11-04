//! Terminal interface.

pub(crate) mod graphics;
mod home;
mod metrics;
mod theme;
mod view;
pub(crate) mod wallpaper;

pub use home::{HomePage, home_lines};
pub use metrics::{FramePlan, Tier, layout_tabs, page_margin, plan, sidebar_width};

pub use theme::Theme;
pub use view::draw;

use crate::interaction::InteractiveKind;
use ratatui::layout::Rect;

/// Which full-height panel owns the main area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    /// Settings list.
    Settings,
    /// Browser list. `rows` is the number of browsers.
    Browsers {
        /// Clickable browser rows under the title.
        rows: usize,
    },
    /// Wallpaper file list. `rows` is the number of entries.
    Files {
        /// Clickable directory entries under the title.
        rows: usize,
    },
    /// Help text.
    Help,
}

/// Click targets from the most recent frame.
#[derive(Debug, Clone, Default)]
pub struct HitMap {
    /// Back control.
    pub back: Option<Rect>,
    /// Forward control.
    pub forward: Option<Rect>,
    /// Reload control.
    pub reload: Option<Rect>,
    /// Stop control.
    pub stop: Option<Rect>,
    /// Location field.
    pub url: Option<Rect>,
    /// Bookmark-bar links as rectangles and URLs.
    pub bookmark_links: Vec<(Rect, String)>,
    /// Browser name.
    pub browser: Option<Rect>,
    /// Tab strip, including overflow controls.
    pub tab_strip: Option<Rect>,
    /// Show the previous tabs.
    pub tab_earlier: Option<Rect>,
    /// Show the following tabs.
    pub tab_later: Option<Rect>,
    /// Tab index rectangles.
    pub tabs: Vec<(Rect, usize)>,
    /// New-tab control.
    pub new_tab: Option<Rect>,
    /// Interactive content rows.
    pub lines: Vec<LineHit>,
    /// Sidebar rows.
    pub sidebar: Vec<(Rect, usize)>,
    /// Content viewport.
    pub content: Option<Rect>,
    /// Sidebar viewport.
    pub sidebar_area: Option<Rect>,
    /// Sidebar heading.
    pub sidebar_title: Option<Rect>,
    /// Main list or help panel.
    pub panel: Option<Panel>,
    /// Area of `panel`.
    pub list_area: Option<Rect>,
    /// Clickable rows in `panel`, as indexes into that list.
    pub list_rows: Vec<(Rect, usize)>,
    /// Close control for a tab index.
    pub tab_close: Vec<(Rect, usize)>,
    /// Presentation label in the status bar.
    pub presentation: Option<Rect>,
    /// Help label in the status bar.
    pub help: Option<Rect>,
    /// Omnibox suggestion rows and the text they submit.
    pub suggestions: Vec<(Rect, String)>,
    /// Rendered page area, when visual mode is showing a capture.
    pub viewport: Option<Rect>,
    /// CSS size of `viewport`.
    pub viewport_css: (u32, u32),
    /// The location field is the open prompt.
    pub editing: bool,
    /// Columns from the left of the location field to the prompt text.
    pub prompt_origin: u16,
    /// Character index of the vertical caret. `u16::MAX` means it takes no column.
    pub prompt_caret: u16,
}

/// A clickable content row.
#[derive(Debug, Clone)]
pub struct LineHit {
    /// Terminal cell.
    pub rect: Rect,
    /// Element id.
    pub element_id: String,
    /// Link URL.
    pub href: Option<String>,
    /// Control kind.
    pub kind: InteractiveKind,
}

/// Fit `text` into `width` columns, counting Unicode scalar values.
pub fn fit(text: &str, width: usize) -> String {
    let count = text.chars().count();
    if width == 0 {
        return String::new();
    }
    if count <= width {
        return text.to_string();
    }
    if width == 1 {
        return "…".into();
    }
    let mut out: String = text.chars().take(width - 1).collect();
    out.push('…');
    out
}
