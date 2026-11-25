//! Debug tools, compiled only into builds with debug assertions.
//!
//! - `F12` shows or hides one line of stats (frames per second, draw time,
//!   event rates per second, memory, window size, graphics path, mode).
//! - `F10` or `ctrl+\` force quits at once, even when the main loop is stuck:
//!   it restores the terminal, kills every browser Rover started, and exits.
//! - A watchdog thread notices a main loop that stops responding.
//! - `ROVER_DEBUG_LOG=<file>` appends one stats line per second and any stall
//!   notice, so a live test can be read afterwards. `ROVER_DEBUG=1` starts
//!   with the stats box visible.
//!
//! None of this exists in release builds.

use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

static PIDS: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static BEAT: AtomicU64 = AtomicU64::new(0);
static START: OnceLock<Instant> = OnceLock::new();
static LOG: OnceLock<Option<PathBuf>> = OnceLock::new();

/// A loop that has not beaten for this long is reported as stalled.
const STALL: Duration = Duration::from_secs(3);

fn started() -> Instant {
    *START.get_or_init(Instant::now)
}

fn millis() -> u64 {
    u64::try_from(started().elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Remember a browser process so a force quit can kill it.
pub fn track(pid: u32) {
    if let Ok(mut pids) = PIDS.lock() {
        pids.push(pid);
    }
}

/// Forget a browser process that has been shut down.
pub fn untrack(pid: u32) {
    if let Ok(mut pids) = PIDS.lock() {
        pids.retain(|known| *known != pid);
    }
}

fn tracked() -> Vec<u32> {
    PIDS.lock().map(|pids| pids.clone()).unwrap_or_default()
}

/// Restore the terminal, kill every tracked browser, and exit immediately.
pub fn force_quit() -> ! {
    use crossterm::event::{DisableBracketedPaste, DisableMouseCapture};
    use crossterm::execute;
    use crossterm::terminal::{LeaveAlternateScreen, disable_raw_mode};
    let _ = disable_raw_mode();
    let _ = execute!(
        std::io::stdout(),
        LeaveAlternateScreen,
        DisableMouseCapture,
        DisableBracketedPaste,
        crossterm::cursor::Show
    );
    for pid in tracked() {
        crate::browser::process::terminate_tree(pid);
        #[cfg(unix)]
        // SAFETY: the pid is a browser Rover started in its own process group.
        // The call is ignored when the group is already gone.
        unsafe {
            libc::kill(-(pid as i32), libc::SIGKILL);
        }
    }
    log_line("force quit");
    eprintln!("rover: force quit (debug build)");
    std::process::exit(130);
}

/// True for the keys that force a quit.
pub fn is_force_quit(key: &crossterm::event::KeyEvent) -> bool {
    use crossterm::event::{KeyCode, KeyModifiers};
    match key.code {
        KeyCode::F(10) => true,
        // Raw mode reports ctrl+\ as ctrl+4.
        KeyCode::Char('\\') | KeyCode::Char('4') => key.modifiers.contains(KeyModifiers::CONTROL),
        _ => false,
    }
}

/// Mark the main loop as alive.
pub fn beat() {
    BEAT.store(millis(), Ordering::Relaxed);
}

/// Start the watchdog thread and read the environment switches.
pub fn start() {
    started();
    LOG.get_or_init(|| std::env::var_os("ROVER_DEBUG_LOG").map(PathBuf::from));
    beat();
    let _ = std::thread::Builder::new()
        .name("rover-watchdog".into())
        .spawn(|| {
            let mut reported = false;
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let idle =
                    Duration::from_millis(millis().saturating_sub(BEAT.load(Ordering::Relaxed)));
                if idle >= STALL {
                    if !reported {
                        log_line(&format!(
                            "main loop stalled for {:.1}s (F10 force quits)",
                            idle.as_secs_f32()
                        ));
                    }
                    reported = true;
                } else {
                    if reported {
                        log_line("main loop recovered");
                    }
                    reported = false;
                }
            }
        });
}

/// Append a line to the debug log when `ROVER_DEBUG_LOG` is set.
pub fn log_line(text: &str) {
    let Some(Some(path)) = LOG.get() else {
        return;
    };
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{:>8.2}s {text}", started().elapsed().as_secs_f32());
    }
}

/// What woke the main loop, for the event rates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Terminal,
    Engine,
    Raster,
    Tick,
    Other,
}

/// Counters and timings the stats box shows.
#[derive(Debug)]
pub struct Debug {
    pub shown: bool,
    frames: VecDeque<Instant>,
    draw_last: Duration,
    draw_worst: Duration,
    window_start: Instant,
    counts: [u32; 4],
    rates: [u32; 4],
    memory_kb: Option<u64>,
}

impl Default for Debug {
    fn default() -> Self {
        Self::new()
    }
}

impl Debug {
    pub fn new() -> Self {
        Self {
            shown: std::env::var_os("ROVER_DEBUG").is_some(),
            frames: VecDeque::new(),
            draw_last: Duration::ZERO,
            draw_worst: Duration::ZERO,
            window_start: Instant::now(),
            counts: [0; 4],
            rates: [0; 4],
            memory_kb: None,
        }
    }

    /// Count a wake-up.
    pub fn wake(&mut self, source: Source) {
        let slot = match source {
            Source::Terminal => 0,
            Source::Engine => 1,
            Source::Raster => 2,
            Source::Tick => 3,
            Source::Other => return,
        };
        self.counts[slot] += 1;
    }

    /// Record one finished frame and how long the draw took.
    pub fn frame(&mut self, took: Duration, now: Instant) {
        self.frames.push_back(now);
        self.draw_last = took;
        self.draw_worst = self.draw_worst.max(took);
        self.prune(now);
    }

    fn prune(&mut self, now: Instant) {
        while self
            .frames
            .front()
            .is_some_and(|first| now.duration_since(*first) > Duration::from_secs(1))
        {
            self.frames.pop_front();
        }
    }

    /// Frames drawn in the last second.
    pub fn fps(&self) -> usize {
        self.frames.len()
    }

    /// Roll the one-second window: event rates, memory, and the log line.
    pub fn roll(&mut self, now: Instant, summary: &str) {
        if now.duration_since(self.window_start) < Duration::from_secs(1) {
            return;
        }
        self.prune(now);
        self.rates = self.counts;
        self.counts = [0; 4];
        self.window_start = now;
        self.memory_kb = resident_kb();
        log_line(&format!("{} {summary}", self.line()));
        self.draw_worst = Duration::ZERO;
    }

    /// One line of the numbers, for the log.
    pub fn line(&self) -> String {
        format!(
            "fps {} draw {:.1}ms worst {:.1}ms wakes/s key {} engine {} raster {} tick {} mem {}",
            self.fps(),
            ms(self.draw_last),
            ms(self.draw_worst),
            self.rates[0],
            self.rates[1],
            self.rates[2],
            self.rates[3],
            self.memory_kb
                .map_or_else(|| "?".into(), |kb| format!("{}MB", kb / 1024)),
        )
    }

    /// The numbers on one short line, for the on-screen stats.
    pub fn line_short(&self) -> String {
        format!(
            "fps {} draw {:.1}ms k{} e{} r{} t{} {}",
            self.fps(),
            ms(self.draw_last),
            self.rates[0],
            self.rates[1],
            self.rates[2],
            self.rates[3],
            self.memory_kb
                .map_or_else(|| "?".into(), |kb| format!("{}MB", kb / 1024)),
        )
    }
}

fn ms(duration: Duration) -> f32 {
    duration.as_secs_f32() * 1000.0
}

/// Resident memory of this process in kilobytes.
fn resident_kb() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let text = std::fs::read_to_string("/proc/self/statm").ok()?;
        let pages: u64 = text.split_whitespace().nth(1)?.parse().ok()?;
        Some(pages * 4)
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let out = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &std::process::id().to_string()])
            .output()
            .ok()?;
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
    }
    #[cfg(not(unix))]
    {
        None
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn fps_counts_only_the_last_second() {
        let mut debug = Debug::new();
        let start = Instant::now();
        for step in 0..10u64 {
            debug.frame(
                Duration::from_millis(2),
                start + Duration::from_millis(step * 300),
            );
        }
        // Frames at 0.0..2.7s: those within one second of the last (2.7s).
        assert_eq!(debug.fps(), 4);
    }

    #[test]
    fn rates_roll_each_second() {
        let mut debug = Debug::new();
        debug.wake(Source::Terminal);
        debug.wake(Source::Terminal);
        debug.wake(Source::Engine);
        debug.wake(Source::Other);
        let later = debug.window_start + Duration::from_millis(1100);
        debug.roll(later, "");
        assert_eq!(debug.rates, [2, 1, 0, 0]);
        assert_eq!(debug.counts, [0; 4]);
    }

    #[test]
    fn force_quit_keys() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        assert!(is_force_quit(&KeyEvent::new(
            KeyCode::F(10),
            KeyModifiers::NONE
        )));
        assert!(is_force_quit(&KeyEvent::new(
            KeyCode::Char('\\'),
            KeyModifiers::CONTROL
        )));
        assert!(!is_force_quit(&KeyEvent::new(
            KeyCode::Char('\\'),
            KeyModifiers::NONE
        )));
        assert!(!is_force_quit(&KeyEvent::new(
            KeyCode::F(12),
            KeyModifiers::NONE
        )));
    }

    #[test]
    fn pids_are_tracked() {
        track(4_000_001);
        assert!(tracked().contains(&4_000_001));
        untrack(4_000_001);
        assert!(!tracked().contains(&4_000_001));
    }
}
