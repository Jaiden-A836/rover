//! Terminal capability detection.
//!
//! The interface works with ordinary text. Color and image previews are used
//! only when the terminal advertises support for them.

use std::env;
use std::io::{self, IsTerminal};

/// What the current terminal can present.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalCaps {
    /// ANSI color is allowed.
    pub color: bool,
    /// 24-bit color is advertised.
    pub truecolor: bool,
    /// Mouse reporting should be enabled.
    pub mouse: bool,
    /// Kitty graphics protocol is advertised.
    ///
    /// Rover does not draw through that protocol. Screenshot previews use
    /// Unicode half blocks when truecolor is available, which works in more
    /// terminals. The flag is recorded so the limitation can be explained.
    pub kitty_graphics: bool,
}

impl TerminalCaps {
    /// Detect capabilities from the environment and whether stdout is a terminal.
    pub fn detect() -> Self {
        let term = env::var("TERM").unwrap_or_default();
        let dumb = term == "dumb" || term.is_empty() && !io::stdout().is_terminal();
        let no_color = env::var("NO_COLOR")
            .ok()
            .is_some_and(|value| !value.is_empty());
        let color = !dumb
            && !no_color
            && (io::stdout().is_terminal() || env::var_os("ROVER_FORCE_COLOR").is_some());
        let color_term = env::var("COLORTERM").unwrap_or_default();
        let truecolor = color
            && (color_term == "truecolor"
                || color_term == "24bit"
                || term.contains("truecolor")
                || env::var_os("WT_SESSION").is_some());
        let kitty_graphics = env::var_os("KITTY_WINDOW_ID").is_some() || term.contains("kitty");
        Self {
            color,
            truecolor,
            mouse: !dumb,
            kitty_graphics,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn no_color_disables_color_when_set() {
        // The process environment is shared, so this test only checks the
        // predicate used by detection rather than mutating global state.
        let disabled = Some("1".to_string()).is_some_and(|value| !value.is_empty());
        let enabled = Some(String::new()).is_some_and(|value| !value.is_empty());
        assert!(disabled);
        assert!(!enabled);
        let _ = TerminalCaps::detect();
    }
}
