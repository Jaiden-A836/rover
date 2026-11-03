//! Industrial Forge colors, with a plain fallback when color is unavailable.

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
    /// Background.
    pub bg: Color,
    /// Secondary surface.
    pub panel: Color,
    /// Primary text.
    pub text: Color,
    /// Secondary text.
    pub muted: Color,
    /// Active controls and links.
    pub accent: Color,
    /// Errors and destructive states.
    pub danger: Color,
}

impl Theme {
    /// Resolve the configured theme against the terminal.
    pub fn resolve(choice: ThemeChoice, caps: &TerminalCaps) -> Self {
        if !caps.color || choice == ThemeChoice::Terminal {
            return Self {
                colored: false,
                truecolor: false,
                bg: Color::Reset,
                panel: Color::Reset,
                text: Color::Reset,
                muted: Color::Reset,
                accent: Color::Reset,
                danger: Color::Reset,
            };
        }
        if caps.truecolor {
            Self {
                colored: true,
                truecolor: true,
                bg: Color::Rgb(0x17, 0x1B, 0x21),
                panel: Color::Rgb(0x34, 0x3B, 0x46),
                text: Color::Rgb(0xE5, 0xE8, 0xEE),
                muted: Color::Rgb(0x8F, 0x9C, 0xAC),
                accent: Color::Rgb(0xD9, 0x78, 0x39),
                danger: Color::Rgb(0xA9, 0x4E, 0x3B),
            }
        } else {
            Self {
                colored: true,
                truecolor: false,
                bg: Color::Black,
                panel: Color::DarkGray,
                text: Color::White,
                muted: Color::Gray,
                accent: Color::Indexed(172),
                danger: Color::Red,
            }
        }
    }
}
