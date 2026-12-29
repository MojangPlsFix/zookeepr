//! Slides (D27 as amended by the user 2026-12-17; ui-spec `[motion]`): the side panel slides
//! `motion.panel_slide_ms` when it collapses or expands, and the palette, the row menu and the dialogs come in from
//! `motion.open_slide_px` above over `motion.open_slide_ms` when they open and go back out that way over
//! `motion.close_slide_ms` when they close. Hover, tab switches and terminal content stay instant; reduced motion
//! turns every slide off. The wheel over a terminal has its own way (`glide.rs`). A slide is a function of the time since it started: ease-out cubic, one frame every
//! `1000 / motion.max_fps` ms until it ends, then no timer.

/// `motion.panel_slide_ms`.
pub const PANEL_SLIDE_MS: u64 = 150;
/// `motion.open_slide_ms`.
pub const OPEN_SLIDE_MS: u64 = 120;
/// `motion.close_slide_ms`.
pub const CLOSE_SLIDE_MS: u64 = 80;
/// `motion.open_slide_px`.
pub const OPEN_SLIDE_PX: f32 = 6.0;
/// One frame at `motion.max_fps` (60).
pub const FRAME_MS: u64 = 1000 / 60;

/// How far a slide of `duration_ms` has come after `elapsed_ms`: 0 at the start, 1 from its end on (ease-out cubic).
pub fn eased(elapsed_ms: u64, duration_ms: u64) -> f32 {
    if elapsed_ms >= duration_ms {
        return 1.0;
    }
    let t = elapsed_ms as f32 / duration_ms as f32;
    1.0 - (1.0 - t).powi(3)
}

/// What is left of `distance` px after `elapsed_ms` of a slide of `duration_ms`: `distance` at the start, 0 at its end.
pub fn remaining(distance: f32, elapsed_ms: u64, duration_ms: u64) -> f32 {
    distance * (1.0 - eased(elapsed_ms, duration_ms))
}

/// How far a slide of `duration_ms` has moved `distance` px after `elapsed_ms`: 0 at the start, `distance` at its end
/// (a closing box going back out).
pub fn covered(distance: f32, elapsed_ms: u64, duration_ms: u64) -> f32 {
    distance * eased(elapsed_ms, duration_ms)
}

/// The wait before the next frame of a slide of `duration_ms` after `elapsed_ms`; `None` once it has ended.
pub fn next_frame_in(elapsed_ms: u64, duration_ms: u64) -> Option<u64> {
    (elapsed_ms < duration_ms).then(|| FRAME_MS.min(duration_ms - elapsed_ms))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slide_eases_out_from_its_distance_to_zero() {
        assert_eq!(remaining(OPEN_SLIDE_PX, 0, OPEN_SLIDE_MS), OPEN_SLIDE_PX);
        assert_eq!(remaining(OPEN_SLIDE_PX, OPEN_SLIDE_MS, OPEN_SLIDE_MS), 0.0);
        assert_eq!(remaining(OPEN_SLIDE_PX, 10_000, OPEN_SLIDE_MS), 0.0);
        // Ease-out: half the time covers 7/8 of the way.
        assert!((eased(60, 120) - 0.875).abs() < 1e-6);
        let steps: Vec<f32> = (0..=PANEL_SLIDE_MS)
            .step_by(5)
            .map(|t| eased(t, PANEL_SLIDE_MS))
            .collect();
        assert!(steps.windows(2).all(|w| w[0] < w[1]), "strictly forward: {steps:?}");
        // Closing runs the same way back out: none of the way at the start, all of it at the end.
        assert_eq!(covered(OPEN_SLIDE_PX, 0, CLOSE_SLIDE_MS), 0.0);
        assert_eq!(covered(OPEN_SLIDE_PX, CLOSE_SLIDE_MS, CLOSE_SLIDE_MS), OPEN_SLIDE_PX);
        assert!((covered(OPEN_SLIDE_PX, 40, CLOSE_SLIDE_MS) - 0.875 * OPEN_SLIDE_PX).abs() < 1e-5);
    }

    #[test]
    fn frames_run_only_within_the_slide() {
        assert_eq!(FRAME_MS, 16, "one frame at motion.max_fps = 60");
        assert_eq!(next_frame_in(0, OPEN_SLIDE_MS), Some(FRAME_MS));
        assert_eq!(
            next_frame_in(110, OPEN_SLIDE_MS),
            Some(10),
            "the last frame lands on the end"
        );
        assert_eq!(next_frame_in(OPEN_SLIDE_MS, OPEN_SLIDE_MS), None);
        assert_eq!(next_frame_in(OPEN_SLIDE_MS + 1, OPEN_SLIDE_MS), None);
    }
}
