//! The terminal's paint rate, the frame trace `just perf-budget` reads (M5.X5: the UI's frame rate while `cat` runs,
//! AC-BUD-12, and the full redraw on software rendering, AC-BUD-15). Paints are counted into windows of at least
//! [`WINDOW`]; each window is reported once, by the paint that closes it, so no timer is involved. A pause of a
//! [`WINDOW`] or more between two paints starts a new window: idle time never reads as slow frames.

use std::time::{Duration, Instant};

pub const WINDOW: Duration = Duration::from_secs(1);

/// One closed window: `frames` paints after its first one, over `span`, the longest gap between two of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameWindow {
    pub frames: u32,
    pub span: Duration,
    pub worst_gap: Duration,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FrameRate {
    start: Option<Instant>,
    last: Option<Instant>,
    frames: u32,
    worst_gap: Duration,
}

impl FrameRate {
    /// A paint at `now`: the window it closes, if it closes one.
    pub fn paint(&mut self, now: Instant) -> Option<FrameWindow> {
        let (Some(start), Some(last)) = (self.start, self.last) else {
            self.restart(now);
            return None;
        };
        let gap = now.saturating_duration_since(last);
        if gap >= WINDOW {
            self.restart(now);
            return None;
        }
        self.frames += 1;
        self.last = Some(now);
        self.worst_gap = self.worst_gap.max(gap);
        let span = now.saturating_duration_since(start);
        if span < WINDOW {
            return None;
        }
        let done = FrameWindow {
            frames: self.frames,
            span,
            worst_gap: self.worst_gap,
        };
        self.start = Some(now);
        self.frames = 0;
        self.worst_gap = Duration::ZERO;
        Some(done)
    }

    fn restart(&mut self, now: Instant) {
        *self = FrameRate {
            start: Some(now),
            last: Some(now),
            frames: 0,
            worst_gap: Duration::ZERO,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_window_closes_on_the_paint_that_reaches_one_second() {
        let t0 = Instant::now();
        let mut rate = FrameRate::default();
        assert_eq!(rate.paint(t0), None, "the first paint opens the window");
        for i in 1..60 {
            assert_eq!(rate.paint(t0 + ms(i * 16)), None, "paint {i} at {} ms", i * 16);
        }
        // 63 × 16 ms = 1008 ms: the 63rd paint after the first closes the window.
        assert_eq!(rate.paint(t0 + ms(60 * 16)), None);
        assert_eq!(rate.paint(t0 + ms(61 * 16)), None);
        assert_eq!(rate.paint(t0 + ms(62 * 16)), None);
        assert_eq!(
            rate.paint(t0 + ms(63 * 16)),
            Some(FrameWindow {
                frames: 63,
                span: ms(1008),
                worst_gap: ms(16)
            })
        );
        // The next window starts at that paint.
        assert_eq!(rate.paint(t0 + ms(1008 + 500)), None);
        assert_eq!(
            rate.paint(t0 + ms(1008 + 1000)),
            Some(FrameWindow {
                frames: 2,
                span: ms(1000),
                worst_gap: ms(500)
            })
        );
    }

    #[test]
    fn a_pause_of_a_window_or_more_starts_over() {
        let t0 = Instant::now();
        let mut rate = FrameRate::default();
        rate.paint(t0);
        assert_eq!(rate.paint(t0 + ms(999)), None, "999 ms is a slow frame, not a pause");
        assert_eq!(
            rate.paint(t0 + ms(1000)),
            Some(FrameWindow {
                frames: 2,
                span: ms(1000),
                worst_gap: ms(999)
            })
        );
        // A 1000 ms gap is a pause: the window restarts there and reports nothing.
        assert_eq!(rate.paint(t0 + ms(2000)), None);
        assert_eq!(rate.paint(t0 + ms(2999)), None);
        assert_eq!(
            rate.paint(t0 + ms(3000)),
            Some(FrameWindow {
                frames: 2,
                span: ms(1000),
                worst_gap: ms(999)
            })
        );
    }
}
