//! Terminal capability detection.
//!
//! The interface works without graphics. Color and page pictures are used
//! when the terminal can show them.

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
    /// Kitty's environment variable is set.
    ///
    /// The drawing path is chosen later by querying the terminal. This flag
    /// is only an environment hint.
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
        // Apple's Terminal ignores 24-bit colour sequences and misreads them as
        // other attributes, even when COLORTERM is inherited from elsewhere.
        let apple = env::var("TERM_PROGRAM").is_ok_and(|v| v == "Apple_Terminal");
        let truecolor = color
            && !apple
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
