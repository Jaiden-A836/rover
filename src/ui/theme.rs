//! Industrial Forge colors, with a plain fallback when color is unavailable.
//!
//! Graphite is the background. Slate is for raised rows. Burnt orange is
//! limited to active controls and links. Body text stays warm light.

use crate::settings::ThemeChoice;
use crate::terminal::TerminalCaps;
use forge_tui::theme::{ColorMode, Palette, adapt};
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
    fn from_palette(p: Palette, truecolor: bool) -> Self {
        Self {
            colored: true,
            truecolor,
            bg: p.background,
            panel: p.surface_raised,
            field: p.surface,
            border: p.border,
            text: p.text_primary,
            muted: p.muted,
            steel: p.code,
            accent: p.accent,
            rust: p.accent2,
            danger: p.err,
            ok: p.ok,
            warn: p.warn,
        }
    }

    /// Resolve the configured theme against the terminal.
    pub fn resolve(choice: ThemeChoice, caps: &TerminalCaps) -> Self {
        if !caps.color || choice == ThemeChoice::Terminal {
            return Self::plain();
        }
        if caps.truecolor {
            Self::from_palette(Palette::default(), true)
        } else {
            Self::from_palette(adapt(Palette::default(), ColorMode::Ansi256), false)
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
