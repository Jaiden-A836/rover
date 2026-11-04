//! Home screen content.
//!
//! The wordmark is the word Rover. It is not drawn as a block-letter picture.
//! Rows are centered by the painter. They are not padded with spaces, because a
//! background on those spaces becomes a bar from the left edge to mid-screen.

use crate::content::{LineStyle, VisualLine};
use crate::interaction::InteractiveKind;
use crate::settings::HomeLayout;

/// Values the home screen needs from the rest of the app.
pub struct HomePage<'a> {
    /// Content width in columns.
    pub width: usize,
    /// Content height in rows.
    pub height: usize,
    /// Show the wordmark.
    pub show_logo: bool,
    /// Show the welcome sentence.
    pub show_welcome: bool,
    /// Standard or minimal composition.
    pub layout: HomeLayout,
    /// A browser control session is up.
    pub connected: bool,
    /// Browser name.
    pub browser: &'a str,
    /// Recent pages and bookmarks as title, url.
    pub shortcuts: &'a [(String, String)],
}

/// Lines for `rover://welcome`.
pub fn home_lines(page: HomePage<'_>) -> Vec<VisualLine> {
    let width = page.width.max(8);
    let minimal = page.layout == HomeLayout::Minimal;
    let mut body = Vec::new();
    if page.show_logo && !minimal {
        body.push(centered("Rover", LineStyle::Heading(1), None, None));
    }
    if page.show_welcome && !minimal {
        body.push(centered(
            "Search the web, or open a page you already know.",
            LineStyle::Muted,
            None,
            None,
        ));
    }
    if !minimal && !page.connected {
        let status = if page.browser.is_empty() {
            "No browser is connected".to_string()
        } else {
            format!("{} is not connected", page.browser)
        };
        body.push(centered(&status, LineStyle::Muted, None, None));
    }
    body.push(blank());
    body.push(search_pill(width));
    body.push(blank());
    body.push(action("Browsers", "welcome-browsers", "rover://browsers"));
    body.push(action("Settings", "welcome-settings", "rover://settings"));
    body.push(action("Help", "welcome-help", "rover://help"));
    if !minimal && !page.shortcuts.is_empty() {
        body.push(blank());
        body.push(centered("Shortcuts", LineStyle::Heading(2), None, None));
        for (index, (title, url)) in page.shortcuts.iter().take(4).enumerate() {
            let label = if title.is_empty() {
                url.as_str()
            } else {
                title.as_str()
            };
            body.push(action(label, &format!("welcome-shortcut-{index}"), url));
        }
    }
    let pad = page.height.saturating_sub(body.len()) / 3;
    let mut lines = Vec::with_capacity(pad + body.len());
    for _ in 0..pad {
        lines.push(blank());
    }
    lines.extend(body);
    lines
}

fn search_field_width(width: usize) -> usize {
    let room = width.saturating_sub(4).max(8);
    let goal = if width >= 90 { 54 } else { 40 };
    goal.min(room).max(8).min(width.max(8))
}

fn search_pill(width: usize) -> VisualLine {
    let field = search_field_width(width);
    let label = "Search or type a URL";
    let mut body = format!(" {label}");
    if body.chars().count() > field {
        body = body.chars().take(field).collect();
    }
    while body.chars().count() < field {
        body.push(' ');
    }
    centered(
        &body,
        LineStyle::Control,
        Some("welcome-search"),
        Some("rover://location"),
    )
}

fn action(label: &str, id: &str, href: &str) -> VisualLine {
    centered(label, LineStyle::Link, Some(id), Some(href))
}

fn centered(
    text: &str,
    style: LineStyle,
    element_id: Option<&str>,
    href: Option<&str>,
) -> VisualLine {
    VisualLine {
        text: text.to_string(),
        style,
        element_id: element_id.map(str::to_string),
        href: href.map(str::to_string),
        kind: element_id.map(|_| InteractiveKind::Link),
        centered: true,
        image_id: None,
    }
}

fn blank() -> VisualLine {
    VisualLine {
        text: String::new(),
        style: LineStyle::Body,
        element_id: None,
        href: None,
        kind: None,
        centered: false,
        image_id: None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn wordmark_is_the_name_rover() {
        let lines = home_lines(HomePage {
            width: 80,
            height: 24,
            show_logo: true,
            show_welcome: true,
            layout: HomeLayout::Standard,
            connected: true,
            browser: "Brave",
            shortcuts: &[],
        });
        let text = lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("Rover"));
        assert!(!text.contains('█'));
        assert!(
            lines
                .iter()
                .any(|line| line.href.as_deref() == Some("rover://location"))
        );
    }

    #[test]
    fn minimal_home_skips_the_wordmark() {
        let lines = home_lines(HomePage {
            width: 60,
            height: 18,
            show_logo: true,
            show_welcome: true,
            layout: HomeLayout::Minimal,
            connected: false,
            browser: "Firefox",
            shortcuts: &[],
        });
        assert!(lines.iter().all(|line| !line.text.contains("Rover")));
        assert!(
            lines
                .iter()
                .any(|line| line.text.contains("Search or type a URL"))
        );
    }

    #[test]
    fn search_field_stays_narrower_than_the_terminal() {
        let lines = home_lines(HomePage {
            width: 160,
            height: 40,
            show_logo: true,
            show_welcome: true,
            layout: HomeLayout::Standard,
            connected: true,
            browser: "Brave",
            shortcuts: &[],
        });
        let search = lines
            .iter()
            .find(|line| line.href.as_deref() == Some("rover://location"))
            .expect("search field");
        assert!(search.centered);
        assert!(!search.text.contains('╭'));
        assert!(search.text.contains("Search or type a URL"));
        assert_eq!(search.text.chars().count(), search_field_width(160));
        assert!(search.text.chars().count() < 80);
    }
}
