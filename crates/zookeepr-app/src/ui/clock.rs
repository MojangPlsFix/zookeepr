//! The wall clock the UI decides with (AGENTS §Tests: an injected clock): the GPUI scheduler's `utc_now`. In the app
//! that is the system clock; under the UI harness and the e2e app (`HeadlessAppContext`) it is the test clock,
//! which moves only with `advance`, so an age such as an Attention row's `3m` reads the same in every frame.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_scheduler::Clock;

/// The scheduler's clock, kept for code that runs without a context (`ui.json` and snapshot writes).
#[derive(Clone)]
pub struct WallClock(Arc<dyn Clock>);

impl WallClock {
    /// The clock of `cx`'s scheduler.
    pub fn of(cx: &gpui::App) -> WallClock {
        WallClock(cx.background_executor().scheduler_executor().scheduler().clock())
    }

    /// Milliseconds since the Unix epoch.
    pub fn unix_ms(&self) -> u64 {
        unix_ms(self.0.utc_now())
    }

    /// Seconds since the Unix epoch.
    pub fn unix_secs(&self) -> u64 {
        self.unix_ms() / 1000
    }

    /// Under GPUI's test dispatcher (the UI harness, the e2e app): sets the test clock's wall time to `at`, from
    /// which it moves only with `advance_clock`. False on a real dispatcher, which keeps the system clock.
    #[cfg(feature = "ui-test")]
    pub fn set_test_now(cx: &gpui::App, at: SystemTime) -> bool {
        match cx.background_executor().dispatcher().as_test() {
            Some(test) => {
                test.scheduler().clock().set_utc_now(at);
                true
            }
            None => false,
        }
    }
}

/// A fixed UTC offset (seconds) that replaces the system zone: set by the UI harness, whose fixture texts are UTC.
#[derive(Clone, Copy)]
struct FixedZone(i32);

impl gpui::Global for FixedZone {}

/// The local zone's UTC offset in seconds at unix ms `at_ms`, for reset times (`vm::usage::reset_text`): the
/// system zone's, or the harness's fixed one.
pub fn utc_offset_s(cx: &gpui::App, at_ms: i64) -> i32 {
    if let Some(FixedZone(offset)) = cx.try_global::<FixedZone>() {
        return *offset;
    }
    jiff::Timestamp::from_millisecond(at_ms).map_or(0, |at| jiff::tz::TimeZone::system().to_offset(at).seconds())
}

/// Under the UI harness: reset times read in this fixed UTC offset instead of the system zone.
#[cfg(feature = "ui-test")]
pub fn set_test_zone(cx: &mut gpui::App, offset_s: i32) {
    cx.set_global(FixedZone(offset_s));
}

/// `at` in milliseconds since the Unix epoch (0 before it).
fn unix_ms(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui_scheduler::TestClock;

    use super::*;
    use crate::vm::new_worktree::age;

    /// An Attention age reads the injected clock: fixed, it stays; advanced, it moves with it (no wall clock).
    #[test]
    fn ages_read_the_injected_clock() {
        let clock = Arc::new(TestClock::new());
        let start = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        clock.set_utc_now(start);
        let wall = WallClock(clock.clone());
        let since = unix_ms(start) - 3 * 60_000;
        assert_eq!(age(wall.unix_ms(), since), "3m");
        assert_eq!(
            age(wall.unix_ms(), since),
            "3m",
            "a fixed clock gives the same text every frame"
        );
        clock.advance(Duration::from_secs(3600));
        assert_eq!(age(wall.unix_ms(), since), "1h");
        assert_eq!(wall.unix_secs(), 1_800_003_600);
    }
}
