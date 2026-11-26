//! When to read a page again.
//!
//! The browser keeps a counter of page changes. Rover probes that counter and
//! reads the scene again only when it moved. This holds the timing decisions
//! so they can be tested with a fake clock.

use std::time::{Duration, Instant};

/// Probe gaps, by number of probes in a row that found nothing new.
const PROBE_GAPS_MS: [u64; 5] = [60, 60, 120, 250, 500];
/// A page this quiet is read at once.
const QUIET_MS: u64 = 120;
/// A page that never goes quiet is read after this long.
const MAX_WAIT_MS: u64 = 500;
/// Least time between reads, before busy pages stretch it.
const READ_GAP_MS: u64 = 150;
/// After this long without a read, the busy-page stretch is forgotten.
const CALM_AFTER: Duration = Duration::from_secs(5);
/// Most reads in a row that stretch the gap.
const MAX_CHURN: u32 = 3;

/// Timing state for one watched page.
#[derive(Debug, Clone)]
pub struct Refresh {
    still: u32,
    next: Instant,
    dirty_since: Option<Instant>,
    churn: u32,
    read_at: Instant,
}

impl Refresh {
    pub fn new(now: Instant) -> Self {
        Self {
            still: 0,
            next: now,
            dirty_since: None,
            churn: 0,
            read_at: now,
        }
    }

    /// True when the next probe may go out.
    pub fn due(&self, now: Instant) -> bool {
        now >= self.next
    }

    /// Time until the next probe.
    pub fn until_next(&self, now: Instant) -> Duration {
        self.next.saturating_duration_since(now)
    }

    /// Current gap between probes.
    pub fn probe_gap(&self) -> Duration {
        Duration::from_millis(PROBE_GAPS_MS[(self.still as usize).min(PROBE_GAPS_MS.len() - 1)])
    }

    /// The user did something that may change the page: check soon again.
    pub fn activity(&mut self) {
        self.still = 0;
    }

    /// A probe answered. Returns true when the scene should be read now.
    pub fn probed(&mut self, now: Instant, changed: bool, quiet_ms: u64) -> bool {
        self.still = if changed {
            0
        } else {
            self.still.saturating_add(1)
        };
        self.next = now + self.probe_gap();
        if !changed {
            self.dirty_since = None;
            return false;
        }
        let since = *self.dirty_since.get_or_insert(now);
        let settled = quiet_ms >= QUIET_MS
            || now.saturating_duration_since(since).as_millis() >= u128::from(MAX_WAIT_MS);
        settled && now.saturating_duration_since(self.read_at) >= self.read_gap(now)
    }

    /// Least time between reads now.
    fn read_gap(&self, now: Instant) -> Duration {
        let churn = if now.saturating_duration_since(self.read_at) > CALM_AFTER {
            0
        } else {
            u64::from(self.churn.min(MAX_CHURN))
        };
        Duration::from_millis(READ_GAP_MS * (1 + churn))
    }

    /// A scene arrived. `moved` is false when only the counter changed.
    pub fn installed(&mut self, now: Instant, moved: bool) {
        self.read_at = now;
        self.dirty_since = None;
        self.still = 0;
        self.churn = if moved {
            self.churn.saturating_add(1)
        } else {
            0
        };
    }

    /// A probe or read failed. Probing carries on from the shortest gap.
    pub fn failed(&mut self, now: Instant) {
        self.dirty_since = None;
        self.next = now + self.probe_gap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(base: Instant, n: u64) -> Instant {
        base + Duration::from_millis(n)
    }

    #[test]
    fn a_quiet_changed_page_is_read_after_the_read_gap() {
        let t0 = Instant::now();
        let mut r = Refresh::new(t0);
        assert!(r.probed(ms(t0, 1000), true, 200));
    }

    #[test]
    fn a_page_still_changing_waits_then_is_read_before_it_starves() {
        let t0 = Instant::now();
        let mut r = Refresh::new(t0);
        let t = ms(t0, 1000);
        assert!(!r.probed(t, true, 10));
        assert!(!r.probed(ms(t, 300), true, 10));
        assert!(r.probed(ms(t, 500), true, 10));
    }

    #[test]
    fn changes_are_coalesced_into_one_read() {
        let t0 = Instant::now();
        let mut r = Refresh::new(t0);
        let t = ms(t0, 1000);
        let reads = (0..4).filter(|i| r.probed(ms(t, i * 60), true, 10)).count();
        assert_eq!(reads, 0, "still inside the wait");
        assert!(r.probed(ms(t, 600), true, 150));
    }

    #[test]
    fn reads_are_spaced_and_busy_pages_stretch_the_gap() {
        let t0 = Instant::now();
        let mut r = Refresh::new(t0);
        let mut now = ms(t0, 1000);
        r.installed(now, true);
        assert!(!r.probed(ms(now, 100), true, 500), "inside the gap");
        assert!(r.probed(ms(now, 300), true, 500));
        r.installed(ms(now, 300), true);
        now = ms(now, 300);
        assert!(!r.probed(ms(now, 400), true, 500), "gap is now longer");
        assert!(r.probed(ms(now, 450), true, 500));
    }

    #[test]
    fn the_stretch_is_forgotten_after_calm() {
        let t0 = Instant::now();
        let mut r = Refresh::new(t0);
        for _ in 0..5 {
            r.installed(t0, true);
        }
        assert!(!r.probed(ms(t0, 400), true, 500));
        assert!(r.probed(ms(t0, 6000), true, 500));
        r.dirty_since = None;
        assert_eq!(r.read_gap(ms(t0, 6000)), Duration::from_millis(150));
    }

    #[test]
    fn unchanged_probes_back_off_and_a_change_resets() {
        let t0 = Instant::now();
        let mut r = Refresh::new(t0);
        let mut gaps = Vec::new();
        for i in 0..7 {
            r.probed(ms(t0, i), false, 100000);
            gaps.push(r.probe_gap().as_millis());
        }
        assert_eq!(gaps, [60, 120, 250, 500, 500, 500, 500]);
        r.probed(ms(t0, 10), true, 0);
        assert_eq!(r.probe_gap(), Duration::from_millis(60));
    }

    #[test]
    fn next_probe_follows_the_gap() {
        let t0 = Instant::now();
        let mut r = Refresh::new(t0);
        assert!(r.due(t0));
        r.probed(t0, false, 0);
        assert!(!r.due(ms(t0, 59)));
        assert!(r.due(ms(t0, 60)));
        assert_eq!(r.until_next(ms(t0, 20)), Duration::from_millis(40));
    }

    #[test]
    fn activity_and_new_scenes_reset_the_backoff() {
        let t0 = Instant::now();
        let mut r = Refresh::new(t0);
        for _ in 0..6 {
            r.probed(t0, false, 0);
        }
        assert_eq!(r.probe_gap(), Duration::from_millis(500));
        r.activity();
        assert_eq!(r.probe_gap(), Duration::from_millis(60));
        for _ in 0..6 {
            r.probed(t0, false, 0);
        }
        r.installed(t0, false);
        assert_eq!(r.probe_gap(), Duration::from_millis(60));
    }

    #[test]
    fn a_counter_only_scene_ends_the_stretch() {
        let t0 = Instant::now();
        let mut r = Refresh::new(t0);
        r.installed(t0, true);
        r.installed(t0, true);
        r.installed(t0, false);
        assert_eq!(r.read_gap(t0), Duration::from_millis(150));
    }

    #[test]
    fn a_failure_does_not_stop_later_reads() {
        let t0 = Instant::now();
        let mut r = Refresh::new(t0);
        r.probed(t0, true, 0);
        r.failed(ms(t0, 10));
        assert!(r.dirty_since.is_none());
        assert!(r.due(ms(t0, 100)));
        assert!(r.probed(ms(t0, 1000), true, 500));
    }

    #[test]
    fn a_page_that_settles_again_is_read_again() {
        let t0 = Instant::now();
        let mut r = Refresh::new(t0);
        assert!(r.probed(ms(t0, 1000), true, 500));
        r.installed(ms(t0, 1000), true);
        for i in 1..8 {
            assert!(!r.probed(ms(t0, 1000 + i * 500), false, 100000));
        }
        assert_eq!(r.probe_gap(), Duration::from_millis(500));
        assert!(r.probed(ms(t0, 9000), true, 130));
    }
}
