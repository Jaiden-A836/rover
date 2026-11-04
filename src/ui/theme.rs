//! Industrial Forge colors, with a plain fallback when color is unavailable.
//!
//! Graphite is the background. Slate is for raised rows. Burnt orange is
//! limited to active controls and links. Body text stays warm light.

use crate::settings::ThemeChoice;
use crate::terminal::TerminalCaps;
use ratatui::style::Color;

/// Colors for one frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    /// Whether foreground and background colors should be painted.
    pub colored: bool,
    /// Whether 24-bit colors are in use.
    pub truecolor: bool,
    /// Graphite background.
    pub bg: Color,
    /// Dark slate for selected and raised rows.
    pub panel: Color,
    /// Deep surface for the location field.
    pub field: Color,
    /// Soft steel for dividers.
    pub border: Color,
    /// Warm-light primary text.
    pub text: Color,
    /// Metadata and hints.
    pub muted: Color,
    /// Steel blue-gray for secondary labels.
    pub steel: Color,
    /// Burnt orange for active controls and links.
    pub accent: Color,
    /// Rust red for a few industrial controls.
    pub rust: Color,
    /// Failures.
    pub danger: Color,
    /// Completed or connected status.
    pub ok: Color,
    /// In-progress status.
    pub warn: Color,
}

impl Theme {
    /// Resolve the configured theme against the terminal.
    pub fn resolve(choice: ThemeChoice, caps: &TerminalCaps) -> Self {
        if !caps.color || choice == ThemeChoice::Terminal {
            return Self::plain();
        }
        if caps.truecolor {
            Self {
                colored: true,
                truecolor: true,
                bg: Color::Rgb(0x17, 0x1B, 0x21),
                panel: Color::Rgb(0x34, 0x3B, 0x46),
                field: Color::Rgb(0x22, 0x27, 0x2F),
                border: Color::Rgb(0x48, 0x51, 0x5D),
                text: Color::Rgb(0xE5, 0xE8, 0xEE),
                muted: Color::Rgb(0xA5, 0xAD, 0xB9),
                steel: Color::Rgb(0x8F, 0x9C, 0xAC),
                accent: Color::Rgb(0xD9, 0x78, 0x39),
                rust: Color::Rgb(0xA9, 0x4E, 0x3B),
                danger: Color::Rgb(0xD1, 0x7B, 0x70),
                ok: Color::Rgb(0x79, 0xB8, 0x9B),
                warn: Color::Rgb(0xD5, 0xA1, 0x5F),
            }
        } else {
            Self {
                colored: true,
                truecolor: false,
                bg: Color::Indexed(234),
                panel: Color::Indexed(238),
                field: Color::Indexed(236),
                border: Color::Indexed(240),
                text: Color::Indexed(255),
                muted: Color::Indexed(248),
                steel: Color::Indexed(246),
                accent: Color::Indexed(172),
                rust: Color::Indexed(131),
                danger: Color::Indexed(174),
                ok: Color::Indexed(108),
                warn: Color::Indexed(179),
            }
        }
    }

    fn plain() -> Self {
        Self {
            colored: false,
            truecolor: false,
            bg: Color::Reset,
            panel: Color::Reset,
            field: Color::Reset,
            border: Color::Reset,
            text: Color::Reset,
            muted: Color::Reset,
            steel: Color::Reset,
            accent: Color::Reset,
            rust: Color::Reset,
            danger: Color::Reset,
            ok: Color::Reset,
            warn: Color::Reset,
        }
    }
}
