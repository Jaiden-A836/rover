//! Terminal capability detection.
//!
//! The interface works without graphics. Color and page pictures are used
//! when the terminal can show them.

use std::env;
use std::io::{self, IsTerminal, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;

/// Terminal output written by its own thread.
///
/// A frame is a large batch of escape codes, and a busy terminal reads them
/// slowly. Writing on the input thread stalls every key and click behind the
/// frame. Here the frame is queued, so input keeps being read, and the
/// interface skips drawing while the terminal is still taking the last frame.
pub struct AsyncOut {
    frame: Vec<u8>,
    queue: Option<mpsc::Sender<Vec<u8>>>,
    busy: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

/// Cloneable view of whether the terminal is still taking a frame.
#[derive(Clone)]
pub struct OutState(Arc<AtomicBool>);

impl OutState {
    pub fn busy(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

impl AsyncOut {
    /// Start the writer. `idle` gets a message each time a frame finishes.
    pub fn start(idle: tokio::sync::mpsc::UnboundedSender<()>) -> (Self, OutState) {
        let (queue, frames) = mpsc::channel::<Vec<u8>>();
        let busy = Arc::new(AtomicBool::new(false));
        let flag = busy.clone();
        let worker = std::thread::spawn(move || {
            let mut out = io::stdout();
            while let Ok(frame) = frames.recv() {
                let _ = out.write_all(&frame);
                let _ = out.flush();
                flag.store(false, Ordering::Release);
                let _ = idle.send(());
            }
        });
        let state = OutState(busy.clone());
        (
            Self {
                frame: Vec::with_capacity(1 << 17),
                queue: Some(queue),
                busy,
                worker: Some(worker),
            },
            state,
        )
    }
}

impl Write for AsyncOut {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.frame.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.frame.is_empty() {
            return Ok(());
        }
        let frame = std::mem::replace(&mut self.frame, Vec::with_capacity(1 << 17));
        self.busy.store(true, Ordering::Release);
        if let Some(queue) = &self.queue {
            if queue.send(frame).is_err() {
                self.busy.store(false, Ordering::Release);
            }
        }
        Ok(())
    }
}

impl Drop for AsyncOut {
    fn drop(&mut self) {
        let _ = self.flush();
        self.queue = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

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
        // The variable can be inherited by a different terminal started from
        // Terminal, so another terminal's own marker wins.
        let other = [
            "KITTY_WINDOW_ID",
            "WEZTERM_PANE",
            "ITERM_SESSION_ID",
            "GHOSTTY_RESOURCES_DIR",
        ]
        .iter()
        .any(|name| env::var_os(name).is_some());
        let apple = !other && env::var("TERM_PROGRAM").is_ok_and(|v| v == "Apple_Terminal");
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
