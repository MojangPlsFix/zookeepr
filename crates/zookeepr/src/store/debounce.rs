//! Pure: cosmetic-write debounce scheduling over an injected monotonic clock (milliseconds).

/// A cosmetic change is published this long after the *first* unpublished change, inside the 300–500 ms window
/// (D10, D53). The deadline is not extended by later changes, so staleness is bounded.
pub const DEBOUNCE_MS: u64 = 400;

#[derive(Debug, Default)]
pub struct Debouncer {
    deadline_ms: Option<u64>,
}

impl Debouncer {
    pub const fn new() -> Self {
        Self { deadline_ms: None }
    }

    /// Records a change at `now_ms`; only the first one since the last publication starts the timer.
    pub fn mark(&mut self, now_ms: u64) {
        self.mark_within(now_ms, DEBOUNCE_MS);
    }

    /// Records a change at `now_ms` that may wait `wait_ms`: it brings the deadline forward or leaves it.
    pub fn mark_within(&mut self, now_ms: u64, wait_ms: u64) {
        let due = now_ms.saturating_add(wait_ms);
        self.deadline_ms = Some(self.deadline_ms.map_or(due, |deadline| deadline.min(due)));
    }

    /// When the pending publication is due, if any change is pending.
    pub fn deadline_ms(&self) -> Option<u64> {
        self.deadline_ms
    }

    /// Milliseconds until the deadline (0 when due); `None` when nothing is pending.
    pub fn wait_ms(&self, now_ms: u64) -> Option<u64> {
        self.deadline_ms().map(|d| d.saturating_sub(now_ms))
    }

    pub fn is_due(&self, now_ms: u64) -> bool {
        self.wait_ms(now_ms) == Some(0)
    }

    pub fn is_pending(&self) -> bool {
        self.deadline_ms.is_some()
    }

    /// Forgets the pending change (it was published, synchronously or not).
    pub fn clear(&mut self) {
        self.deadline_ms = None;
    }
}
