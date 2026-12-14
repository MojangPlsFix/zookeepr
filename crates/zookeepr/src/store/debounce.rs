//! Pure: cosmetic-write debounce scheduling over an injected monotonic clock (milliseconds).

/// A cosmetic change is published this long after the *first* unpublished change, inside the 300–500 ms window
/// (D10, D53). The deadline is not extended by later changes, so staleness is bounded.
pub const DEBOUNCE_MS: u64 = 400;

#[derive(Debug, Default)]
pub struct Debouncer {
    first_change_ms: Option<u64>,
}

impl Debouncer {
    pub const fn new() -> Self {
        Self { first_change_ms: None }
    }

    /// Records a change at `now_ms`; only the first one since the last publication starts the timer.
    pub fn mark(&mut self, now_ms: u64) {
        self.first_change_ms.get_or_insert(now_ms);
    }

    /// When the pending publication is due, if any change is pending.
    pub fn deadline_ms(&self) -> Option<u64> {
        self.first_change_ms.map(|t| t.saturating_add(DEBOUNCE_MS))
    }

    /// Milliseconds until the deadline (0 when due); `None` when nothing is pending.
    pub fn wait_ms(&self, now_ms: u64) -> Option<u64> {
        self.deadline_ms().map(|d| d.saturating_sub(now_ms))
    }

    pub fn is_due(&self, now_ms: u64) -> bool {
        self.wait_ms(now_ms) == Some(0)
    }

    pub fn is_pending(&self) -> bool {
        self.first_change_ms.is_some()
    }

    /// Forgets the pending change (it was published, synchronously or not).
    pub fn clear(&mut self) {
        self.first_change_ms = None;
    }
}
