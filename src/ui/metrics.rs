//! Responsive frame geometry.
//!
//! Sizes come from the current terminal area. Nothing here assumes one
//! screenshot resolution.

use ratatui::layout::Rect;

/// How much room the terminal is giving the interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// Wide and tall.
    Expanded,
    /// A normal desktop terminal.
    Comfortable,
    /// Usable, with shorter labels.
    Compact,
    /// Essential controls only.
    Tight,
}

/// Regions for one frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FramePlan {
    /// Tab strip.
    pub tabs: Rect,
    /// Back, forward, reload, and the address field.
    pub tools: Rect,
    /// Dedicated address row. Absent when the address sits in the toolbar.
    pub address: Option<Rect>,
    /// Bookmark strip directly under the address field.
    pub bookmarks: Rect,
    /// Page, home screen, or overlay.
    pub body: Rect,
    /// Compact status row.
    pub status: Rect,
    /// Spacing tier for the full terminal width.
    pub tier: Tier,
}

/// One visible tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TabSlot {
    /// Index into the open tab list.
    pub index: usize,
    /// Column.
    pub x: u16,
    /// Width in columns.
    pub width: u16,
}

/// Tab strip geometry for the current width and scroll position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabPlan {
    /// Scroll offset after keeping the active tab visible.
    pub offset: usize,
    /// Visible tabs.
    pub slots: Vec<TabSlot>,
    /// A previous-tabs control is required.
    pub more_before: bool,
    /// A next-tabs control is required.
    pub more_after: bool,
}

/// Build the frame from the terminal area.
pub fn plan(area: Rect) -> Option<FramePlan> {
    if area.width < 24 || area.height < 8 {
        return None;
    }
    let tier = tier_for(area.width, area.height);
    // Tabs, then the address bar, then the bookmark strip.
    let chrome = 3;
    let status_h = 1;
    let body_h = area.height.saturating_sub(chrome + status_h);
    if body_h == 0 {
        return None;
    }
    let tabs = Rect {
        x: area.x,
        y: area.y,
        width: area.width,
        height: 1,
    };
    let tools = Rect {
        x: area.x,
        y: area.y + 1,
        width: area.width,
        height: 1,
    };
    let address = None;
    let bookmarks = Rect {
        x: area.x,
        y: area.y + 2,
        width: area.width,
        height: 1,
    };
    let body_y = area.y + chrome;
    Some(FramePlan {
        tabs,
        tools,
        address,
        bookmarks,
        body: Rect {
            x: area.x,
            y: body_y,
            width: area.width,
            height: body_h,
        },
        status: Rect {
            x: area.x,
            y: area.y + area.height - 1,
            width: area.width,
            height: 1,
        },
        tier,
    })
}

/// Horizontal page inset for a content width.
pub fn page_margin(width: u16) -> u16 {
    if width >= 140 {
        8
    } else if width >= 100 {
        4
    } else if width >= 72 {
        2
    } else {
        0
    }
}

/// Sidebar width, or zero when the terminal is too narrow to spare it.
pub fn sidebar_width(width: u16) -> u16 {
    if width < 72 {
        0
    } else if width >= 140 {
        32
    } else if width >= 100 {
        28
    } else {
        22
    }
}

fn tier_for(width: u16, height: u16) -> Tier {
    if width >= 140 && height >= 36 {
        Tier::Expanded
    } else if width >= 100 && height >= 28 {
        Tier::Comfortable
    } else if width >= 64 {
        Tier::Compact
    } else {
        Tier::Tight
    }
}

/// Place as many tabs as fit, keeping `active` on screen.
pub fn layout_tabs(width: u16, count: usize, active: usize, scroll: usize) -> TabPlan {
    if count == 0 || width < 8 {
        return TabPlan {
            offset: 0,
            slots: Vec::new(),
            more_before: false,
            more_after: false,
        };
    }
    let brand = 1;
    let newer = 5;
    let min_w: u16 = if width < 64 { 10 } else { 16 };
    let max_w: u16 = if width >= 120 { 28 } else { 22 };
    let mut reserved = brand + newer;
    let mut available = width.saturating_sub(reserved);
    let mut visible = usize::from(available / min_w.max(1)).max(1);
    let overflow = count > visible;
    if overflow {
        reserved = reserved.saturating_add(4);
        available = width.saturating_sub(reserved);
        visible = usize::from(available / min_w.max(1)).max(1);
    }
    let visible = visible.min(count);
    let active = active.min(count - 1);
    let mut offset = scroll.min(count.saturating_sub(visible));
    if active < offset {
        offset = active;
    } else if active >= offset + visible {
        offset = active + 1 - visible;
    }
    let slot_w = if overflow {
        min_w
    } else {
        (available / visible as u16).clamp(min_w, max_w)
    };
    let mut x = brand;
    if offset > 0 {
        x = x.saturating_add(2);
    }
    let mut slots = Vec::new();
    for index in offset..offset + visible {
        if x.saturating_add(slot_w) > width.saturating_sub(newer) {
            break;
        }
        slots.push(TabSlot {
            index,
            x,
            width: slot_w,
        });
        x = x.saturating_add(slot_w);
    }
    TabPlan {
        offset,
        more_before: offset > 0,
        more_after: offset + slots.len() < count,
        slots,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn area(width: u16, height: u16) -> Rect {
        Rect {
            x: 0,
            y: 0,
            width,
            height,
        }
    }

    #[test]
    fn representative_terminals_keep_a_content_area() {
        for (width, height) in [(60, 18), (80, 24), (120, 40), (160, 50)] {
            let plan = plan(area(width, height)).expect("plan");
            assert!(plan.body.height > plan.tabs.height);
            assert_eq!(plan.tabs.width, width);
            assert!(plan.tabs.bottom() <= plan.tools.y);
            assert_eq!(plan.bookmarks.y, plan.tools.bottom());
            assert_eq!(plan.body.y, plan.bookmarks.bottom());
            assert_eq!(plan.status.y + 1, height);
            assert!(plan.body.bottom() <= plan.status.y);
        }
    }

    #[test]
    fn small_terminal_combines_the_address_row() {
        let plan = plan(area(40, 12)).expect("plan");
        assert!(plan.address.is_none());
        assert_eq!(plan.tier, Tier::Tight);
    }

    #[test]
    fn many_tabs_keep_the_active_one_visible() {
        let tabs = layout_tabs(80, 12, 9, 0);
        assert!(tabs.slots.iter().any(|slot| slot.index == 9));
        assert!(tabs.more_before || tabs.offset > 0);
        assert!(tabs.slots.len() < 12);
    }
}
