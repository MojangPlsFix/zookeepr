//! Status repaint pacing (AC-STAT-13; M1.T8 "coalesced to ≤ 4 Hz"): the daemon publishes every status change, but a
//! terminal's glyph changes at most [`STATUS_COALESCE_HZ`] times a second. The first change after a quiet window
//! shows at once (a result is never delayed); the changes that follow inside the window are held, and the latest of
//! them shows when the window ends. Records are whole states, so skipping the ones between loses nothing.
//!
//! Pure: callers pass the clock (ms) and arm the timer for [`Offer::Hold`]. No `gpui` import.

use std::collections::HashMap;

/// `motion.status_coalesce_hz`.
pub const STATUS_COALESCE_HZ: u64 = 4;
/// Milliseconds between two applications for one terminal.
pub const WINDOW_MS: u64 = 1000 / STATUS_COALESCE_HZ;

/// What to do with a status that arrived.
#[derive(Debug, PartialEq, Eq)]
pub enum Offer<T> {
    /// Show it now.
    Apply(T),
    /// Held: nothing to show yet, and `release` is due at `due_ms` (arm a timer).
    Hold { due_ms: u64 },
    /// Held, replacing an earlier held one: the timer is already armed.
    Held,
}

struct Slot<T> {
    /// When this terminal's status was last applied.
    last_ms: u64,
    held: Option<T>,
}

/// The pacing state of every terminal of one environment.
pub struct StatusPacer<T> {
    slots: HashMap<String, Slot<T>>,
}

impl<T> Default for StatusPacer<T> {
    fn default() -> Self {
        StatusPacer { slots: HashMap::new() }
    }
}

impl<T> StatusPacer<T> {
    /// A status for `terminal` at `now_ms`.
    pub fn offer(&mut self, terminal: &str, now_ms: u64, status: T) -> Offer<T> {
        let Some(slot) = self.slots.get_mut(terminal) else {
            self.slots.insert(
                terminal.to_owned(),
                Slot {
                    last_ms: now_ms,
                    held: None,
                },
            );
            return Offer::Apply(status);
        };
        let due_ms = slot.last_ms.saturating_add(WINDOW_MS);
        if slot.held.is_none() && now_ms >= due_ms {
            slot.last_ms = now_ms;
            return Offer::Apply(status);
        }
        let first = slot.held.replace(status).is_none();
        if first { Offer::Hold { due_ms } } else { Offer::Held }
    }

    /// The held statuses whose window ended by `now_ms`, to show now.
    pub fn release(&mut self, now_ms: u64) -> Vec<(String, T)> {
        self.take(now_ms, |slot| now_ms >= slot.last_ms.saturating_add(WINDOW_MS))
    }

    /// Every held status, window ended or not: nothing is painted (tray-only), so nothing is paced.
    pub fn release_all(&mut self, now_ms: u64) -> Vec<(String, T)> {
        self.take(now_ms, |_| true)
    }

    fn take(&mut self, now_ms: u64, due: impl Fn(&Slot<T>) -> bool) -> Vec<(String, T)> {
        let mut out = Vec::new();
        for (terminal, slot) in &mut self.slots {
            if slot.held.is_some() && due(slot) {
                slot.last_ms = now_ms;
                out.extend(slot.held.take().map(|status| (terminal.clone(), status)));
            }
        }
        out
    }

    /// The status held for `terminal`: the latest one, which its glyph does not show yet.
    pub fn held(&self, terminal: &str) -> Option<&T> {
        self.slots.get(terminal)?.held.as_ref()
    }

    /// When the earliest held status is due, if any is held.
    pub fn next_due(&self) -> Option<u64> {
        self.slots
            .values()
            .filter(|slot| slot.held.is_some())
            .map(|slot| slot.last_ms.saturating_add(WINDOW_MS))
            .min()
    }

    /// `terminal`'s record came whole (an upsert or a list) or the terminal is gone: nothing of it is held any more.
    pub fn forget(&mut self, terminal: &str) {
        self.slots.remove(terminal);
    }

    /// Every record was read again.
    pub fn clear(&mut self) {
        self.slots.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ac_stat_13_the_window_is_a_quarter_second() {
        assert_eq!(WINDOW_MS, 250);
    }

    #[test]
    fn ac_stat_13_the_first_status_shows_at_once_and_the_rest_wait_for_the_window() {
        let mut pace = StatusPacer::default();
        assert_eq!(pace.offer("t", 1_000, 0), Offer::Apply(0));
        assert_eq!(pace.offer("t", 1_000, 1), Offer::Hold { due_ms: 1_250 });
        for n in 2..20 {
            assert_eq!(pace.offer("t", 1_000, n), Offer::Held, "status {n}");
        }
        assert_eq!(pace.next_due(), Some(1_250));
        assert_eq!(pace.release(1_249), []);
        // The latest shows, once.
        assert_eq!(pace.release(1_250), [("t".to_owned(), 19)]);
        assert_eq!(pace.release(2_000), []);
        assert_eq!(pace.next_due(), None);
    }

    #[test]
    fn ac_stat_13_twenty_statuses_in_a_second_show_at_most_four_times() {
        let mut pace = StatusPacer::default();
        let mut shown = 0;
        for n in 0..20u64 {
            let now = n * 50;
            shown += pace.release(now).len();
            shown += usize::from(matches!(pace.offer("t", now, n), Offer::Apply(_)));
        }
        shown += pace.release(999).len();
        assert!(shown <= STATUS_COALESCE_HZ as usize, "{shown} applications in 1 s");
        // Not fewer than the rate allows either: the glyph still follows the agent.
        assert_eq!(shown, STATUS_COALESCE_HZ as usize);
    }

    #[test]
    fn a_quiet_window_shows_the_next_status_at_once() {
        let mut pace = StatusPacer::default();
        assert_eq!(pace.offer("t", 0, 'a'), Offer::Apply('a'));
        assert_eq!(pace.offer("t", WINDOW_MS - 1, 'b'), Offer::Hold { due_ms: WINDOW_MS });
        assert_eq!(pace.release(WINDOW_MS), [("t".to_owned(), 'b')]);
        // The release opened a window of its own.
        assert_eq!(
            pace.offer("t", WINDOW_MS + 1, 'c'),
            Offer::Hold { due_ms: 2 * WINDOW_MS }
        );
        assert_eq!(pace.release(2 * WINDOW_MS), [("t".to_owned(), 'c')]);
        assert_eq!(pace.offer("t", 10 * WINDOW_MS, 'd'), Offer::Apply('d'));
    }

    #[test]
    fn release_all_shows_what_is_held_before_its_window_ends() {
        let mut pace = StatusPacer::default();
        pace.offer("t", 0, 1);
        pace.offer("t", 10, 2);
        assert_eq!(pace.release_all(20), [("t".to_owned(), 2)]);
        assert_eq!(pace.next_due(), None);
        // The window restarts at the release.
        assert_eq!(pace.offer("t", 30, 3), Offer::Hold { due_ms: 20 + WINDOW_MS });
    }

    #[test]
    fn the_held_status_is_the_latest_until_it_shows() {
        let mut pace = StatusPacer::default();
        pace.offer("t", 0, 1);
        assert_eq!(pace.held("t"), None, "shown at once");
        pace.offer("t", 10, 2);
        pace.offer("t", 20, 3);
        assert_eq!((pace.held("t"), pace.held("u")), (Some(&3), None));
        pace.release(WINDOW_MS);
        assert_eq!(pace.held("t"), None);
    }

    #[test]
    fn a_status_at_the_window_edge_applies() {
        let mut pace = StatusPacer::default();
        pace.offer("t", 0, 1);
        assert_eq!(pace.offer("t", WINDOW_MS, 2), Offer::Apply(2));
    }

    #[test]
    fn terminals_are_paced_apart_and_forgotten_whole() {
        let mut pace = StatusPacer::default();
        pace.offer("a", 0, 1);
        pace.offer("b", 10, 2);
        assert_eq!(pace.offer("a", 20, 3), Offer::Hold { due_ms: WINDOW_MS });
        assert_eq!(pace.offer("b", 20, 4), Offer::Hold { due_ms: 10 + WINDOW_MS });
        assert_eq!(pace.next_due(), Some(WINDOW_MS));
        assert_eq!(pace.release(WINDOW_MS), [("a".to_owned(), 3)]);
        assert_eq!(pace.next_due(), Some(10 + WINDOW_MS));
        // A whole record (an upsert) supersedes what was held.
        pace.forget("b");
        assert_eq!(pace.release(10 * WINDOW_MS), []);
        assert_eq!(pace.offer("b", 20, 5), Offer::Apply(5));
        pace.clear();
        assert_eq!(pace.offer("a", 30, 6), Offer::Apply(6));
    }
}
