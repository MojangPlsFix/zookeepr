//! The reconnect schedule after a lost connection (PLAN §Autostart 6): delays 0, 1, 2, 5, 10, 30 s between
//! attempts (30 s from then on), and at most 5 attempts in any rolling 60 s. The cap wins, so the attempts fall
//! at 0, 1, 3, 8, 18 and 60 s. Pure: times are milliseconds on the caller's clock.

/// Delay before attempt `n` (0-based) after the previous one; the first attempt is immediate.
pub const DELAYS_MS: [u64; 6] = [0, 1_000, 2_000, 5_000, 10_000, 30_000];
/// The rolling window of the cap.
pub const WINDOW_MS: u64 = 60_000;
/// Attempts allowed in one window.
pub const MAX_PER_WINDOW: usize = 5;

/// The schedule of one disconnection; [`Reconnect::reset`] after a successful connect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reconnect {
    lost_ms: u64,
    attempts: usize,
    /// The most recent attempts, oldest first, at most [`MAX_PER_WINDOW`].
    recent: Vec<u64>,
}

impl Reconnect {
    /// The connection was lost at `lost_ms`.
    pub fn new(lost_ms: u64) -> Reconnect {
        Reconnect {
            lost_ms,
            attempts: 0,
            recent: Vec::with_capacity(MAX_PER_WINDOW),
        }
    }

    /// When the next attempt may run.
    pub fn next_at(&self) -> u64 {
        let index = self.attempts.min(DELAYS_MS.len() - 1);
        let after = self.recent.last().copied().unwrap_or(self.lost_ms);
        let by_delay = after + DELAYS_MS[index];
        if self.recent.len() < MAX_PER_WINDOW {
            return by_delay;
        }
        // The window holds MAX attempts: wait until the oldest of them leaves it.
        by_delay.max(self.recent[0] + WINDOW_MS)
    }

    /// Records an attempt made at `at_ms`.
    pub fn attempted(&mut self, at_ms: u64) {
        if self.recent.len() == MAX_PER_WINDOW {
            self.recent.remove(0);
        }
        self.recent.push(at_ms);
        self.attempts = self.attempts.saturating_add(1);
    }

    /// A successful connect: the next loss starts over at delay 0.
    pub fn reset(&mut self, lost_ms: u64) {
        *self = Reconnect::new(lost_ms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Attempt times when every attempt runs as soon as allowed.
    fn schedule(lost_ms: u64, n: usize) -> Vec<u64> {
        let mut r = Reconnect::new(lost_ms);
        (0..n)
            .map(|_| {
                let at = r.next_at();
                r.attempted(at);
                at
            })
            .collect()
    }

    #[test]
    fn cap_wins_over_the_delays() {
        // PLAN §Autostart 6: attempts at 0, 1, 3, 8, 18, 60 s, then every 30 s.
        let s = |v: &[u64]| v.iter().map(|x| x * 1000).collect::<Vec<_>>();
        assert_eq!(schedule(0, 9), s(&[0, 1, 3, 8, 18, 60, 90, 120, 150]));
        assert_eq!(schedule(7_000, 6), s(&[7, 8, 10, 15, 25, 67]));
    }

    #[test]
    fn never_more_than_five_per_rolling_minute() {
        let times = schedule(0, 40);
        for (i, &t) in times.iter().enumerate() {
            let in_window = times[..=i].iter().filter(|&&x| x + WINDOW_MS > t).count();
            assert!(
                in_window <= MAX_PER_WINDOW,
                "{in_window} attempts in the minute before {t}"
            );
        }
    }

    #[test]
    fn late_attempts_count_from_when_they_ran() {
        let mut r = Reconnect::new(0);
        r.attempted(0);
        assert_eq!(r.next_at(), 1_000);
        r.attempted(4_000); // ran late
        assert_eq!(r.next_at(), 6_000);
        r.attempted(6_000);
        r.attempted(11_000);
        r.attempted(21_000);
        // Five in the window [0, 21]: the cap (60 s after 0) is later than 21 + 30.
        assert_eq!(r.next_at(), 60_000);
        r.attempted(70_000);
        // Window now [4, 6, 11, 21, 70]: 70 + 30 beats 4 + 60.
        assert_eq!(r.next_at(), 100_000);
    }

    #[test]
    fn reset_starts_over() {
        let mut r = Reconnect::new(0);
        for at in [0, 1_000, 3_000, 8_000, 18_000, 60_000] {
            r.attempted(at);
        }
        r.reset(100_000);
        assert_eq!(r, Reconnect::new(100_000));
        assert_eq!(r.next_at(), 100_000);
    }
}
