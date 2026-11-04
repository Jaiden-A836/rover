//! Terminal graphics selection.
//!
//! [`ratatui_image`] queries the terminal and draws through Kitty, Sixel, or
//! iTerm2 when one of those protocols answers. Otherwise it uses Unicode half
//! blocks. Rover does not require a particular emulator.

use image::DynamicImage;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui_image::picker::{Picker, ProtocolType};
use ratatui_image::protocol::StatefulProtocol;
use ratatui_image::{Resize, StatefulImage};
use std::collections::HashMap;
use std::io::IsTerminal;

/// The graphics path chosen for this process.
pub struct Graphics {
    picker: Option<Picker>,
    label: &'static str,
    protocols: HashMap<String, StatefulProtocol>,
    shown: HashMap<String, (u64, StatefulProtocol)>,
}

impl Graphics {
    /// Text placeholders only. Used before detection and in tests.
    pub fn text() -> Self {
        Self {
            picker: None,
            label: "text",
            protocols: HashMap::new(),
            shown: HashMap::new(),
        }
    }

    /// Half-block rendering without querying the terminal.
    #[cfg(test)]
    pub fn halfblocks() -> Self {
        Self {
            picker: Some(Picker::halfblocks()),
            label: "half blocks",
            protocols: HashMap::new(),
            shown: HashMap::new(),
        }
    }

    /// Ask the terminal which graphics protocol it implements.
    ///
    /// Call this after the alternate screen is active and before event polling.
    pub fn detect(color: bool) -> Self {
        if !color || !std::io::stdout().is_terminal() {
            return Self::text();
        }
        // Half-blocks and a false protocol match turn the terminal into colored
        // noise. Only a protocol the terminal actually answered for is used.
        match Picker::from_query_stdio() {
            Ok(picker) if !matches!(picker.protocol_type(), ProtocolType::Halfblocks) => {
                Self::from_picker(picker)
            }
            _ => Self::text(),
        }
    }

    /// Name of the active path: `kitty`, `sixel`, `iterm2`, `half blocks`, or `text`.
    pub fn label(&self) -> &'static str {
        self.label
    }

    /// Whether this session can draw image pixels rather than a text placeholder.
    pub fn draws_pixels(&self) -> bool {
        self.picker.is_some()
    }

    /// Draw `image` into `area`, scaled to the cells without stretching.
    pub fn paint(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        key: &str,
        image: &DynamicImage,
    ) -> bool {
        if area.width < 2 || area.height < 2 {
            return false;
        }
        let Some(picker) = &self.picker else {
            return false;
        };
        if !self.protocols.contains_key(key) {
            let protocol = picker.new_resize_protocol(image.clone());
            self.protocols.insert(key.to_string(), protocol);
            if self.protocols.len() > 16 {
                if let Some(old) = self.protocols.keys().next().cloned() {
                    if old != key {
                        self.protocols.remove(&old);
                    }
                }
            }
        }
        let Some(protocol) = self.protocols.get_mut(key) else {
            return false;
        };
        frame.render_stateful_widget(
            StatefulImage::new().resize(Resize::Fit(None)),
            area,
            protocol,
        );
        true
    }

    /// Draw a browser viewport, replacing the previous capture when `generation` changes.
    pub fn show(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        key: &str,
        generation: u64,
        image: &DynamicImage,
    ) -> bool {
        if !self.draws_pixels() || area.width < 2 || area.height < 2 {
            return false;
        }
        let stale = self
            .shown
            .get(key)
            .is_none_or(|(current, _)| *current != generation);
        if stale {
            let Some(picker) = &self.picker else {
                return false;
            };
            let protocol = picker.new_resize_protocol(image.clone());
            self.shown.insert(key.to_string(), (generation, protocol));
        }
        let Some((_, protocol)) = self.shown.get_mut(key) else {
            return false;
        };
        frame.render_stateful_widget(
            StatefulImage::new().resize(Resize::Fit(None)),
            area,
            protocol,
        );
        true
    }

    fn from_picker(picker: Picker) -> Self {
        let label = match picker.protocol_type() {
            ProtocolType::Kitty => "kitty",
            ProtocolType::Sixel => "sixel",
            ProtocolType::Iterm2 => "iterm2",
            ProtocolType::Halfblocks => "half blocks",
        };
        Self {
            picker: Some(picker),
            label,
            protocols: HashMap::new(),
            shown: HashMap::new(),
        }
    }
}

/// Map a terminal cell inside `area` to CSS pixels in the captured viewport.
pub fn cell_to_css(
    area: Rect,
    column: u16,
    row: u16,
    css_width: u32,
    css_height: u32,
) -> (u32, u32) {
    let width = u32::from(area.width.max(1));
    let height = u32::from(area.height.max(1));
    let x = u32::from(column.saturating_sub(area.x)).min(width - 1) * css_width / width;
    let y = u32::from(row.saturating_sub(area.y)).min(height - 1) * css_height / height;
    (x, y.min(css_height.saturating_sub(1)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    #[test]
    fn halfblocks_paint_real_pixels_into_the_buffer() {
        let mut graphics = Graphics::halfblocks();
        let image =
            DynamicImage::ImageRgba8(ImageBuffer::from_pixel(8, 8, Rgba([200, 10, 10, 255])));
        let backend = TestBackend::new(20, 8);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| {
                let area = Rect::new(0, 0, 10, 4);
                assert!(graphics.paint(frame, area, "red", &image));
            })
            .unwrap();
        let buffer = terminal.backend().buffer().clone();
        let painted = buffer
            .content
            .iter()
            .any(|cell| cell.fg != ratatui::style::Color::Reset || cell.symbol() != " ");
        assert!(painted);
        assert_eq!(graphics.label(), "half blocks");
    }

    #[test]
    fn cell_maps_into_the_css_viewport() {
        let area = Rect::new(2, 3, 10, 10);
        assert_eq!(cell_to_css(area, 2, 3, 100, 200), (0, 0));
        assert_eq!(cell_to_css(area, 7, 8, 100, 200), (50, 100));
    }

    #[test]
    fn text_mode_does_not_claim_pixels() {
        let graphics = Graphics::text();
        assert!(!graphics.draws_pixels());
        assert_eq!(graphics.label(), "text");
    }
}
