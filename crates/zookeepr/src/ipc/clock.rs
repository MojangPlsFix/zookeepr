//! The daemon's clock (the `Clock` seam of `testing/E2E.md` §2.8): real time, or in `test-hooks` builds with
//! `ZOOKEEPR_TEST_CLOCK=virtual` a virtual clock whose monotonic and wall readings start at
//! `<home>/test/clock.json` (`{"now_ms":…}`, else the real wall time) and move only through `test.clock`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Test hook: `virtual` selects the virtual clock.
pub(crate) const CLOCK_HOOK: &str = "ZOOKEEPR_TEST_CLOCK";

#[derive(Debug)]
pub struct DaemonClock {
    start: Instant,
    virtual_ms: Option<AtomicU64>,
}

pub(crate) fn real_wall_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

impl DaemonClock {
    pub fn real() -> Self {
        Self {
            start: Instant::now(),
            virtual_ms: None,
        }
    }

    pub fn virtual_at(now_ms: u64) -> Self {
        Self {
            start: Instant::now(),
            virtual_ms: Some(AtomicU64::new(now_ms)),
        }
    }

    pub fn is_virtual(&self) -> bool {
        self.virtual_ms.is_some()
    }

    /// Monotonic ms (from process start in real mode).
    pub fn mono_ms(&self) -> u64 {
        match &self.virtual_ms {
            Some(now) => now.load(Ordering::Acquire),
            None => u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX),
        }
    }

    /// Wall-clock Unix ms.
    pub fn wall_ms(&self) -> u64 {
        match &self.virtual_ms {
            Some(now) => now.load(Ordering::Acquire),
            None => real_wall_ms(),
        }
    }

    /// Advances a virtual clock; returns the new reading. A real clock does not move.
    pub fn advance(&self, ms: u64) -> u64 {
        match &self.virtual_ms {
            Some(now) => now.fetch_add(ms, Ordering::AcqRel).saturating_add(ms),
            None => self.mono_ms(),
        }
    }
}

impl crate::store::Clock for DaemonClock {
    fn mono_ms(&self) -> u64 {
        DaemonClock::mono_ms(self)
    }

    fn unix_secs(&self) -> u64 {
        self.wall_ms() / 1000
    }
}

/// The `clock.json` start value.
pub(crate) fn parse_clock_file(text: &str) -> Option<u64> {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()?
        .get("now_ms")?
        .as_u64()
}
