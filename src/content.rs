//! Terminal-friendly representation of a page.
//!
//! The browser executes the site. These types describe what Rover can show
//! and activate. They are not a DOM or a layout engine.

pub mod extract;
pub mod present;

use crate::interaction::InteractiveKind;
use serde::{Deserialize, Serialize};

/// A block extracted from a page, in reading order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    /// A heading.
    Heading { level: u8, text: String },
    /// A paragraph or quotation.
    Paragraph { text: String },
    /// A link the user can activate.
    Link {
        text: String,
        href: String,
        id: String,
    },
    /// A list.
    List { ordered: bool, items: Vec<String> },
    /// A table reduced to text cells.
    Table { rows: Vec<Vec<String>> },
    /// An image in document order.
    ///
    /// Pixel data is loaded separately. `src` is the cache key.
    Image {
        /// Alternative text.
        alt: String,
        /// URL, data URL, or `rover-image:` / `rover-svg:` key.
        src: String,
        /// DOM id used to ask the browser for pixels.
        #[serde(default)]
        id: String,
        /// Intrinsic width in pixels. Zero when the browser has not loaded it.
        #[serde(default)]
        width: u32,
        /// Intrinsic height in pixels.
        #[serde(default)]
        height: u32,
        /// Caption from a parent figure, when one exists.
        #[serde(default)]
        caption: String,
    },
    /// Preformatted text.
    Code { text: String },
    /// A form field.
    Field {
        id: String,
        name: String,
        field: String,
        value: String,
    },
    /// A button.
    Button { id: String, text: String },
}

/// Extracted page content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PageContent {
    /// Document title.
    pub title: String,
    /// Document URL.
    pub url: String,
    /// Blocks in reading order.
    pub blocks: Vec<Block>,
    /// Extraction or navigation error, when the browser still returned a page.
    pub error: Option<String>,
}

impl PageContent {
    /// An empty document for a URL.
    pub fn empty(url: impl Into<String>) -> Self {
        Self {
            title: String::new(),
            url: url.into(),
            blocks: Vec::new(),
            error: None,
        }
    }

    /// The local page shown before a site is opened.
    pub fn welcome(browser_count: usize) -> Self {
        let status = if browser_count == 0 {
            "No supported browser was found. Press o to add a browser executable."
        } else {
            "A supported browser is available. Enter a URL or a search."
        };
        Self {
            title: "Rover".into(),
            url: "rover://welcome".into(),
            blocks: vec![
                Block::Heading {
                    level: 1,
                    text: "Rover".into(),
                },
                Block::Paragraph {
                    text: "A terminal browser. Rover draws this interface. The browser you choose loads the web.".into(),
                },
                Block::Paragraph {
                    text: status.into(),
                },
                Block::Heading {
                    level: 2,
                    text: "Start".into(),
                },
                Block::Link {
                    text: "Choose a browser".into(),
                    href: "rover://browsers".into(),
                    id: "welcome-browsers".into(),
                },
                Block::Link {
                    text: "Open settings".into(),
                    href: "rover://settings".into(),
                    id: "welcome-settings".into(),
                },
                Block::Link {
                    text: "Show keyboard shortcuts".into(),
                    href: "rover://help".into(),
                    id: "welcome-help".into(),
                },
                Block::Paragraph {
                    text: "Location: ctrl+l. Help: ?. Quit: q.".into(),
                },
            ],
            error: None,
        }
    }
}

/// One visual row after wrapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisualLine {
    /// Text without terminal control sequences.
    pub text: String,
    /// How to paint the row.
    pub style: LineStyle,
    /// Element id when the row can be activated.
    pub element_id: Option<String>,
    /// Link target when the row is a link.
    pub href: Option<String>,
    /// Interaction kind.
    pub kind: Option<InteractiveKind>,
    /// Center this row in the content width. The text itself is not space-padded.
    pub centered: bool,
    /// Cache key when this row belongs to an image.
    pub image_id: Option<String>,
}

/// Paint hint for a visual row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineStyle {
    /// Body text.
    Body,
    /// A heading.
    Heading(u8),
    /// A link.
    Link,
    /// Preformatted text.
    Code,
    /// Secondary text.
    Muted,
    /// A form control.
    Control,
}

/// Two stacked pixels rendered as one terminal cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HalfCell {
    /// Upper pixel RGB.
    pub top: [u8; 3],
    /// Lower pixel RGB.
    pub bottom: [u8; 3],
}

/// A downsampled screenshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImagePreview {
    /// Width in terminal cells.
    pub cols: u16,
    /// Height in terminal cells.
    pub rows: u16,
    /// Cells, row-major.
    pub cells: Vec<HalfCell>,
}

/// An interactive row produced while laying out a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InteractiveRef {
    /// Index into the visual lines.
    pub line: usize,
    /// Element id.
    pub element_id: String,
    /// Link URL, for links.
    pub href: Option<String>,
    /// Kind.
    pub kind: InteractiveKind,
    /// Label used when copying.
    pub label: String,
}
