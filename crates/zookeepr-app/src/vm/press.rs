//! How long a press counts as the start of a click, for which the window stays as it is (`ui::press`).

/// The longest press the window waits for: a click is over by then, and what waits shows.
pub const LIMIT_MS: u64 = 500;
/// How far the pointer may move in a click, in logical px. Past it the press is a drag.
const SLOP: f32 = 4.0;

/// Whether a pointer pressed at `from` and now at `to` may still be clicking.
pub fn may_click(from: (f32, f32), to: (f32, f32)) -> bool {
    (to.0 - from.0).hypot(to.1 - from.1) <= SLOP
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_that_moves_past_the_slop_is_a_drag() {
        let from = (100.0, 40.0);
        for (to, click) in [
            (from, true),
            ((104.0, 40.0), true),
            ((100.0, 36.0), true),
            ((104.5, 40.0), false),
            ((100.0, 44.5), false),
            // Within the slop on each axis, not in distance.
            ((97.0, 37.0), false),
        ] {
            assert_eq!(may_click(from, to), click, "{to:?}");
        }
    }
}
