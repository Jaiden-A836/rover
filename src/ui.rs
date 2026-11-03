//! Terminal interface.

mod theme;
mod view;

pub use theme::Theme;
pub use view::draw;

use crate::interaction::InteractiveKind;
use ratatui::layout::Rect;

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
    /// Browser name.
    pub browser: Option<Rect>,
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
}

/// A clickable content row.
#[derive(Debug, Clone)]
pub struct LineHit {
    /// Terminal row.
    pub y: u16,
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
