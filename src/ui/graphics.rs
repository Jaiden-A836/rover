//! Terminal graphics selection.
//!
//! [`ratatui_image`] queries the terminal and draws through Kitty, Sixel, or
//! iTerm2 when one of those protocols answers. Otherwise it uses Unicode half
//! blocks. Rover does not require a particular emulator.

use image::DynamicImage;
use image::imageops::FilterType;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui_image::picker::{Picker, ProtocolType};
use ratatui_image::protocol::StatefulProtocol;
use ratatui_image::sliced::{SignedPosition, SlicedImage, SlicedProtocol};
use ratatui_image::{Resize, StatefulImage};
use std::collections::HashMap;
use std::io::IsTerminal;

/// Draw a test card with the same path the page view uses and wait for a key.
///
/// This is how a person checks a terminal by eye: `rover --check-graphics`.
/// It returns the protocol label it detected.
pub fn check_card() -> std::io::Result<&'static str> {
    use ratatui::layout::{Constraint, Layout};
    use ratatui::text::Line;
    use ratatui::widgets::Paragraph;

    let mut terminal = ratatui::try_init()?;
    let mut graphics = Graphics::detect(true);
    let label = graphics.label();
    let mut card = image::RgbaImage::new(480, 240);
    for (x, y, pixel) in card.enumerate_pixels_mut() {
        let edge = x < 4 || y < 4 || x >= 476 || y >= 236;
        let shade = 120 + (x % 120) as u8;
        *pixel = image::Rgba(if edge {
            [255, 255, 255, 255]
        } else {
            match (x < 240, y < 120) {
                (true, true) => [shade, 30, 30, 255],
                (false, true) => [30, shade, 30, 255],
                (true, false) => [30, 30, shade, 255],
                (false, false) => [shade, shade, 30, 255],
            }
        });
    }
    let card = DynamicImage::ImageRgba8(card);
    let result = loop {
        let drawn = terminal.draw(|frame| {
            let [top, rest] =
                Layout::vertical([Constraint::Length(4), Constraint::Min(4)]).areas(frame.area());
            let help = format!(
                "Graphics protocol detected: {} (cell {}x{} px, {}x{} cells)\nExpected: red top-left, green top-right, blue bottom-left, yellow bottom-right, white border, no gaps or tearing.\nResize the window: the card should rescale. Press any key to quit.",
                graphics.label(),
                graphics.cell_size().map_or(0, |c| c.0),
                graphics.cell_size().map_or(0, |c| c.1),
                frame.area().width,
                frame.area().height
            );
            frame.render_widget(Paragraph::new(help), top);
            if !graphics.paint(frame, rest, "card", &card) {
                frame.render_widget(
                    Paragraph::new(Line::from(
                        format!(
                            "This terminal answered no graphics protocol, so Rover uses its text view. Terminal: {} {}{}. Try `rover --graphics sixel|kitty|iterm2|halfblocks` if it supports one.",
                            std::env::var("TERM_PROGRAM").unwrap_or_else(|_| "unknown".into()),
                            std::env::var("TERM").unwrap_or_default(),
                            if std::env::var_os("TMUX").is_some() { ", inside tmux (graphics need passthrough)" } else { "" },
                        ),
                    )),
                    rest,
                );
            }
        });
        if let Err(err) = drawn {
            break Err(err);
        }
        match crossterm::event::read() {
            Ok(crossterm::event::Event::Key(key))
                if key.kind == crossterm::event::KeyEventKind::Press =>
            {
                break Ok(label);
            }
            Ok(_) => {}
            Err(err) => break Err(err),
        }
    };
    ratatui::restore();
    result
}

/// Which graphics path the person asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Preference {
    /// Ask the terminal and use what it answers for.
    #[default]
    Auto,
    Kitty,
    Iterm2,
    Sixel,
    /// Unicode half blocks: two pixels per cell, works in any true-color terminal.
    Halfblocks,
    /// Never draw pixels.
    Text,
}

impl std::str::FromStr for Preference {
    type Err = String;
    fn from_str(text: &str) -> Result<Self, String> {
        match text.to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "kitty" => Ok(Self::Kitty),
            "iterm2" | "iterm" => Ok(Self::Iterm2),
            "sixel" => Ok(Self::Sixel),
            "halfblocks" | "half-blocks" | "blocks" => Ok(Self::Halfblocks),
            "text" | "off" | "none" => Ok(Self::Text),
            other => Err(format!(
                "unknown graphics mode `{other}`; use auto, kitty, iterm2, sixel, halfblocks, or text"
            )),
        }
    }
}

static PREFERENCE: std::sync::OnceLock<Preference> = std::sync::OnceLock::new();

/// Set the graphics path for this process. Only the first call counts.
pub fn set_preference(preference: Preference) {
    let _ = PREFERENCE.set(preference);
}

fn preference() -> Preference {
    PREFERENCE.get().copied().unwrap_or_default()
}

/// A picker for a protocol the terminal did not announce. The size query
/// falls back to the window's pixel size when the terminal stays silent.
fn forced_picker(protocol: ProtocolType) -> Picker {
    let mut picker = Picker::from_query_stdio().unwrap_or_else(|_| Picker::halfblocks());
    picker.set_protocol_type(protocol);
    picker
}

/// The protocol a terminal is known to implement, from the environment it
/// sets. Used only when its answer to the capability query was missing or
/// late, for example over a slow link.
fn announced_protocol() -> Option<ProtocolType> {
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    protocol_for(
        &var("TERM_PROGRAM"),
        &var("TERM"),
        std::env::var_os("KITTY_WINDOW_ID").is_some(),
        std::env::var_os("WT_SESSION").is_some(),
        std::env::var_os("TMUX").is_some() || std::env::var_os("STY").is_some(),
    )
}

fn protocol_for(
    program: &str,
    term: &str,
    kitty_window: bool,
    windows_terminal: bool,
    multiplexed: bool,
) -> Option<ProtocolType> {
    // A multiplexer swallows graphics sequences unless it passes them through.
    if multiplexed {
        return None;
    }
    let program = program.to_ascii_lowercase();
    if kitty_window || term.contains("kitty") || program == "ghostty" || term.contains("ghostty") {
        return Some(ProtocolType::Kitty);
    }
    match program.as_str() {
        "iterm.app" | "wezterm" | "mintty" => Some(ProtocolType::Iterm2),
        _ if term.contains("foot") || term.contains("mlterm") || term.contains("contour") => {
            Some(ProtocolType::Sixel)
        }
        _ if windows_terminal => Some(ProtocolType::Sixel),
        _ => None,
    }
}

/// Drawing size of one cell on the half-block path. The page is painted at
/// twice the two-by-four samples a cell shows, then reduced, so text is smooth.
pub const HALFBLOCK_CELL: (u16, u16) = (8, 16);

/// The graphics path chosen for this process.
pub struct Graphics {
    picker: Option<Picker>,
    label: &'static str,
    protocols: HashMap<String, StatefulProtocol>,
    grids: HashMap<String, super::dots::Grid>,
    /// A whole painted band sent to a Kitty terminal once, and the key it was made for.
    band: Option<(String, SlicedProtocol)>,
}

impl Graphics {
    /// Text placeholders only. Used before detection and in tests.
    pub fn text() -> Self {
        Self {
            picker: None,
            label: "text",
            protocols: HashMap::new(),
            grids: HashMap::new(),
            band: None,
        }
    }

    /// Half-block rendering without querying the terminal.
    #[cfg(test)]
    pub fn halfblocks() -> Self {
        Self {
            picker: Some(Picker::halfblocks()),
            label: "half blocks",
            protocols: HashMap::new(),
            grids: HashMap::new(),
            band: None,
        }
    }

    /// Kitty graphics without querying the terminal.
    #[cfg(test)]
    pub fn kitty() -> Self {
        let mut picker = Picker::halfblocks();
        picker.set_protocol_type(ProtocolType::Kitty);
        Self {
            picker: Some(picker),
            label: "kitty",
            protocols: HashMap::new(),
            grids: HashMap::new(),
            band: None,
        }
    }

    /// Ask the terminal which graphics protocol it implements.
    ///
    /// Call this after the alternate screen is active and before event polling.
    pub fn detect(color: bool) -> Self {
        if !std::io::stdout().is_terminal() {
            return Self::text();
        }
        match preference() {
            Preference::Text => return Self::text(),
            Preference::Kitty => return Self::from_picker(forced_picker(ProtocolType::Kitty)),
            Preference::Iterm2 => return Self::from_picker(forced_picker(ProtocolType::Iterm2)),
            Preference::Sixel => return Self::from_picker(forced_picker(ProtocolType::Sixel)),
            Preference::Halfblocks => {
                return Self::from_picker(forced_picker(ProtocolType::Halfblocks));
            }
            Preference::Auto => {}
        }
        if !color {
            return Self::text();
        }
        // A protocol the terminal answered for wins. Otherwise colour cells
        // carry the page as half blocks, which the colour reduction keeps
        // readable on terminals without 24-bit colour.
        let announced = announced_protocol();
        match Picker::from_query_stdio() {
            // iTerm2 and WezTerm answer the Kitty query but cannot draw
            // Kitty's placeholder images, so the terminal's own protocol wins.
            Ok(picker)
                if announced == Some(ProtocolType::Iterm2)
                    && matches!(picker.protocol_type(), ProtocolType::Kitty) =>
            {
                Self::from_picker(forced_picker(ProtocolType::Iterm2))
            }
            Ok(picker) if !matches!(picker.protocol_type(), ProtocolType::Halfblocks) => {
                Self::from_picker(picker)
            }
            _ => match announced {
                Some(protocol) => Self::from_picker(forced_picker(protocol)),
                None => Self::from_picker(forced_picker(ProtocolType::Halfblocks)),
            },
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

    /// Pixel size of one terminal cell, when the terminal reports it.
    pub fn cell_size(&self) -> Option<(u16, u16)> {
        self.picker.as_ref().map(|picker| {
            if self.is_halfblocks() {
                return HALFBLOCK_CELL;
            }
            let size = picker.font_size();
            (size.width.max(1), size.height.max(1))
        })
    }

    /// Whether the page is drawn once per painted band and scrolled by
    /// choosing which rows of it show, instead of sending every view again.
    ///
    /// Only Kitty. Checked in Kitty 0.51 on real pages; `ROVER_KITTY_REUSE=0`
    /// turns it off.
    pub fn reuses_bands(&self) -> bool {
        static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let off =
            *OFF.get_or_init(|| std::env::var_os("ROVER_KITTY_REUSE").is_some_and(|v| v == "0"));
        !off && self
            .picker
            .as_ref()
            .is_some_and(|picker| matches!(picker.protocol_type(), ProtocolType::Kitty))
    }

    /// Show `rows` terminal rows of a painted band starting at row `first`.
    ///
    /// The band is encoded and transmitted the first time `key` is seen, and
    /// later calls with the same key only place rows of it. Returns false when
    /// the band cannot be drawn this way (too tall for Kitty's row numbering,
    /// or encoding failed), so the caller can use the ordinary path.
    pub fn paint_band_rows(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        key: &str,
        band: &DynamicImage,
        total_rows: u16,
        first: u16,
    ) -> bool {
        // Kitty names rows with a fixed table of 297 marks.
        if total_rows > 297 || u32::from(first) + u32::from(area.height) > u32::from(total_rows) {
            return false;
        }
        let Some(picker) = &self.picker else {
            return false;
        };
        if self.band.as_ref().is_none_or(|(have, _)| have != key) {
            let size = ratatui::layout::Size::new(area.width, total_rows);
            match SlicedProtocol::new_with_resize(
                picker,
                band.clone(),
                size,
                Resize::Scale(Some(FilterType::Triangle)),
            ) {
                Ok(protocol) => self.band = Some((key.to_string(), protocol)),
                Err(_) => return false,
            }
        }
        let Some((_, protocol)) = &self.band else {
            return false;
        };
        let position = SignedPosition {
            x: 0,
            y: -(first as i16),
        };
        frame.render_widget(SlicedImage::new(protocol, position), area);
        true
    }

    /// Whether the page is carried by coloured half-block cells.
    pub fn is_halfblocks(&self) -> bool {
        self.picker
            .as_ref()
            .is_some_and(|picker| matches!(picker.protocol_type(), ProtocolType::Halfblocks))
    }

    /// Whether a drawing for `key` is already prepared.
    pub fn has(&self, key: &str) -> bool {
        self.protocols.contains_key(key) || self.grids.contains_key(key)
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
        if self.is_halfblocks() {
            if !self.grids.get(key).is_some_and(|grid| grid.fits(area)) {
                if self.grids.len() > 8 {
                    self.grids.clear();
                }
                let grid = super::dots::Grid::build(image, area.width, area.height);
                self.grids.insert(key.to_string(), grid);
            }
            if let Some(grid) = self.grids.get(key) {
                grid.draw(frame.buffer_mut(), area);
            }
            return true;
        }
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
        let filter = if self.is_halfblocks() {
            FilterType::Lanczos3
        } else {
            FilterType::Triangle
        };
        let Some(protocol) = self.protocols.get_mut(key) else {
            return false;
        };
        frame.render_stateful_widget(
            StatefulImage::new().resize(Resize::Scale(Some(filter))),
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
            grids: HashMap::new(),
            band: None,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    #[test]
    fn graphics_preference_names_parse() {
        assert_eq!("sixel".parse(), Ok(Preference::Sixel));
        assert_eq!("Kitty".parse(), Ok(Preference::Kitty));
        assert_eq!("iterm2".parse(), Ok(Preference::Iterm2));
        assert_eq!("halfblocks".parse(), Ok(Preference::Halfblocks));
        assert_eq!("off".parse(), Ok(Preference::Text));
        assert_eq!("auto".parse(), Ok(Preference::Auto));
        assert!("png".parse::<Preference>().is_err());
    }

    use super::*;
    use image::{ImageBuffer, Rgba};

    #[test]
    fn known_terminals_map_to_their_protocol() {
        let kitty = protocol_for("", "xterm-kitty", false, false, false);
        assert_eq!(kitty, Some(ProtocolType::Kitty));
        let iterm = protocol_for("iTerm.app", "xterm-256color", false, false, false);
        assert_eq!(iterm, Some(ProtocolType::Iterm2));
        let wez = protocol_for("WezTerm", "xterm-256color", false, false, false);
        assert_eq!(wez, Some(ProtocolType::Iterm2));
        let foot = protocol_for("", "foot", false, false, false);
        assert_eq!(foot, Some(ProtocolType::Sixel));
        let apple = protocol_for("Apple_Terminal", "xterm-256color", false, false, false);
        assert_eq!(apple, None);
    }

    #[test]
    fn multiplexers_get_no_protocol_hint() {
        assert_eq!(
            protocol_for("iTerm.app", "screen", false, false, true),
            None
        );
    }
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
    fn text_mode_does_not_claim_pixels() {
        let graphics = Graphics::text();
        assert!(!graphics.draws_pixels());
        assert_eq!(graphics.label(), "text");
    }

    /// Paint one image through a protocol and return the escape text it wrote
    /// into the terminal buffer. This checks the encoder, not a real terminal.
    fn escapes(protocol: ProtocolType) -> String {
        let mut picker = Picker::halfblocks();
        picker.set_protocol_type(protocol);
        let mut graphics = Graphics::from_picker(picker);
        let image = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            64,
            64,
            image::Rgba([200, 30, 30, 255]),
        ));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(20, 8)).unwrap();
        terminal
            .draw(|frame| {
                assert!(graphics.paint(frame, Rect::new(0, 0, 10, 4), "k", &image));
            })
            .unwrap();
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol().to_string())
            .collect()
    }

    /// Scrolling a Kitty band sends the pixels once; later views only place rows.
    #[test]
    fn kitty_band_is_sent_once_and_scrolled_by_rows() {
        let mut picker = Picker::halfblocks();
        picker.set_protocol_type(ProtocolType::Kitty);
        let mut graphics = Graphics::from_picker(picker);
        let (cw, ch) = graphics.cell_size().unwrap();
        let image = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            u32::from(cw) * 10,
            u32::from(ch) * 12,
            image::Rgba([200, 30, 30, 255]),
        ));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(20, 8)).unwrap();
        let mut view = |graphics: &mut Graphics, first: u16| -> String {
            terminal.clear().unwrap();
            terminal
                .draw(|frame| {
                    let area = Rect::new(0, 0, 10, 4);
                    assert!(graphics.paint_band_rows(frame, area, "b", &image, 12, first));
                })
                .unwrap();
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol().to_string())
                .collect()
        };
        let first = view(&mut graphics, 0);
        let second = view(&mut graphics, 5);
        assert!(first.contains("\x1b_G"), "the first view sends the image");
        assert!(
            !second.contains("\x1b_G"),
            "scrolling must not send it again"
        );
        assert!(second.contains('\u{10EEEE}'));
        assert_ne!(first.replace("\x1b_G", ""), second);
        // Rows past the band cannot be shown this way.
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(20, 8)).unwrap();
        terminal
            .draw(|frame| {
                let area = Rect::new(0, 0, 10, 4);
                assert!(!graphics.paint_band_rows(frame, area, "b", &image, 12, 10));
            })
            .unwrap();
    }

    /// A drawing smaller than its area (a small band on a very wide or
    /// high-density terminal) must be enlarged to the whole area. `Resize::Fit`
    /// left it at its own size in the top-left corner.
    #[test]
    fn small_drawings_fill_their_whole_area() {
        let mut graphics = Graphics::halfblocks();
        // The same shape as the 40x20 cell area, a tenth of its size.
        let (cell_w, cell_h) = graphics.cell_size().unwrap();
        let image = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            u32::from(cell_w) * 4,
            u32::from(cell_h) * 2,
            image::Rgba([200, 30, 30, 255]),
        ));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(40, 20)).unwrap();
        terminal
            .draw(|frame| {
                assert!(graphics.paint(frame, Rect::new(0, 0, 40, 20), "small", &image));
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let corner = &buffer[(39, 19)];
        assert_eq!(
            corner.bg,
            ratatui::style::Color::Rgb(200, 30, 30),
            "the far corner is drawn"
        );
    }

    #[test]
    fn kitty_writes_graphics_protocol_escapes() {
        assert!(escapes(ProtocolType::Kitty).contains("\x1b_G"));
    }

    #[test]
    fn iterm2_writes_inline_image_escapes() {
        assert!(escapes(ProtocolType::Iterm2).contains("\x1b]1337;File="));
    }

    #[test]
    fn sixel_writes_sixel_escapes() {
        assert!(escapes(ProtocolType::Sixel).contains("\x1bP"));
    }

    /// Decode what Rover wrote with WezTerm's escape parser, which is code
    /// separate from the encoder. This proves the sequences are well formed and
    /// carry the right image; it does not prove any terminal draws them.
    fn parsed(protocol: ProtocolType) -> Vec<termwiz::escape::Action> {
        termwiz::escape::parser::Parser::new().parse_as_vec(escapes(protocol).as_bytes())
    }

    fn data_len(data: &termwiz::escape::apc::KittyImageData) -> usize {
        match data {
            termwiz::escape::apc::KittyImageData::Direct(text) => text.len(),
            _ => 0,
        }
    }

    #[test]
    fn kitty_sequence_decodes_to_the_painted_image() {
        use termwiz::escape::Action;
        use termwiz::escape::apc::KittyImage;
        let mut width_height = None;
        let mut bytes = 0usize;
        for action in parsed(ProtocolType::Kitty) {
            if let Action::KittyImage(image) = action {
                match *image {
                    KittyImage::TransmitDataAndDisplay { transmit, .. } => {
                        width_height = Some((transmit.width, transmit.height));
                        bytes += data_len(&transmit.data);
                    }
                    KittyImage::TransmitData { transmit, .. } => {
                        bytes += data_len(&transmit.data);
                    }
                    _ => {}
                }
            }
        }
        assert_eq!(width_height, Some((Some(80), Some(80))));
        assert!(bytes >= 80 * 80 * 4, "all RGBA bytes arrive: {bytes}");
    }

    #[test]
    fn iterm2_sequence_decodes_to_the_painted_image() {
        use termwiz::escape::Action;
        use termwiz::escape::osc::{ITermDimension, ITermProprietary, OperatingSystemCommand};
        let file = parsed(ProtocolType::Iterm2)
            .into_iter()
            .find_map(|action| match action {
                Action::OperatingSystemCommand(command) => match *command {
                    OperatingSystemCommand::ITermProprietary(ITermProprietary::File(file)) => {
                        Some(file)
                    }
                    _ => None,
                },
                _ => None,
            })
            .expect("an iTerm2 inline image");
        assert_eq!(file.width, ITermDimension::Pixels(80));
        assert_eq!(file.height, ITermDimension::Pixels(80));
        let decoded = image::load_from_memory(&file.data)
            .expect("a PNG")
            .to_rgba8();
        assert_eq!(decoded.dimensions(), (80, 80));
        assert_eq!(decoded.get_pixel(30, 30).0, [200, 30, 30, 255]);
    }

    #[test]
    fn sixel_sequence_decodes_to_the_painted_image() {
        use termwiz::escape::Action;
        let sixel = parsed(ProtocolType::Sixel)
            .into_iter()
            .find_map(|action| match action {
                Action::Sixel(sixel) => Some(sixel),
                _ => None,
            })
            .expect("a sixel image");
        assert_eq!(
            (sixel.pixel_width, sixel.pixel_height),
            (Some(80), Some(80))
        );
        assert!(!sixel.data.is_empty());
    }
}
