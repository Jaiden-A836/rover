//! Home screen content.
//!
//! The wordmark is the word Rover. It is not drawn as a block-letter picture.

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
        body.push(paint(
            &center("Rover", width),
            LineStyle::Heading(1),
            None,
            None,
        ));
        body.push(blank());
    }
    if page.show_welcome && !minimal {
        body.push(paint(
            &center("Search the web, or open a page you already know.", width),
            LineStyle::Muted,
            None,
            None,
        ));
        body.push(blank());
    }
    let status = if page.connected {
        format!("{} is connected", page.browser)
    } else if page.browser.is_empty() {
        "No browser is connected".to_string()
    } else {
        format!("{} is not connected", page.browser)
    };
    if !minimal {
        body.push(paint(&center(&status, width), LineStyle::Muted, None, None));
        body.push(blank());
    }
    body.push(action(
        width,
        "Search or enter a URL",
        "welcome-search",
        "rover://location",
    ));
    body.push(blank());
    body.push(action(
        width,
        "Browsers",
        "welcome-browsers",
        "rover://browsers",
    ));
    body.push(action(
        width,
        "Settings",
        "welcome-settings",
        "rover://settings",
    ));
    body.push(action(width, "Help", "welcome-help", "rover://help"));
    if !minimal && !page.shortcuts.is_empty() {
        body.push(blank());
        body.push(paint(
            &center("Shortcuts", width),
            LineStyle::Heading(2),
            None,
            None,
        ));
        for (index, (title, url)) in page.shortcuts.iter().take(4).enumerate() {
            let label = if title.is_empty() {
                url.as_str()
            } else {
                title.as_str()
            };
            body.push(action(
                width,
                label,
                &format!("welcome-shortcut-{index}"),
                url,
            ));
        }
    }
    let pad = page.height.saturating_sub(body.len()) / 5;
    let mut lines = Vec::with_capacity(pad + body.len());
    for _ in 0..pad {
        lines.push(blank());
    }
    lines.extend(body);
    lines
}

fn action(width: usize, label: &str, id: &str, href: &str) -> VisualLine {
    paint(
        &center(&format!("[ {label} ]"), width),
        LineStyle::Link,
        Some(id),
        Some(href),
    )
}

fn paint(text: &str, style: LineStyle, element_id: Option<&str>, href: Option<&str>) -> VisualLine {
    VisualLine {
        text: text.to_string(),
        style,
        element_id: element_id.map(str::to_string),
        href: href.map(str::to_string),
        kind: element_id.map(|_| InteractiveKind::Link),
    }
}

fn blank() -> VisualLine {
    paint("", LineStyle::Body, None, None)
}

fn center(text: &str, width: usize) -> String {
    let count = text.chars().count();
    if count >= width {
        return text.chars().take(width).collect();
    }
    let pad = (width - count) / 2;
    format!("{empty:pad$}{text}", empty = "", pad = pad)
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
                .any(|line| line.text.contains("Search or enter a URL"))
        );
    }
}
