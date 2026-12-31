//! Panel width decisions (M1.U25, D26; AC-PANEL-32, AC-PANEL-33): the clamp, the drag on the panel's right edge,
//! double-click and palette reset, and the drag handle's hit area.
//!
//! The stored width is `ui.json`'s `panel.width` ([`crate::vm::ui_state::PanelState`]); a drag only shows its width
//! while it runs and hands the final one back on release, so `ui.json` is written once per drag (the root
//! schedules the debounced write). Collapsing keeps the stored width: nothing here touches it.

use crate::vm::tabs::{ADD_BUTTON, CAPTION_BUTTON_WIDTH, Chrome, FRONT_MIN_WIDTH, NARROW_DRAG_GAP, NAV_WIDTH};
use crate::vm::{rail, ui_state::DEFAULT_PANEL_WIDTH};

/// `metrics.panel.width`: the default and reset width, including the right hairline (D26).
pub const DEFAULT_WIDTH: u32 = DEFAULT_PANEL_WIDTH;
/// `metrics.panel.width_min`.
pub const MIN_WIDTH: u32 = 180;
/// `metrics.panel.width_max`.
pub const MAX_WIDTH: u32 = 400;
/// `metrics.panel.resize_hit`: hit area px on each side of the right hairline.
pub const RESIZE_HIT: f32 = 4.0;
/// The drag handle's width: the hairline plus [`RESIZE_HIT`] either side (≥ 6 px).
pub const HANDLE_WIDTH: f32 = 2.0 * RESIZE_HIT + 1.0;

/// The width for a pointer-derived `width`, rounded to whole logical px and kept in [`MIN_WIDTH`], [`MAX_WIDTH`].
pub fn clamp(width: f32) -> u32 {
    width.max(MIN_WIDTH as f32).min(MAX_WIDTH as f32).round() as u32
}

/// The width a stored `ui.json` value opens with: a hand-edited value out of range opens at the nearest end.
pub fn restore(stored: u32) -> u32 {
    stored.clamp(MIN_WIDTH, MAX_WIDTH)
}

/// The width to store for a reset (double-click, `panel.reset_width`); `None` when `stored` already is the default.
pub fn reset(stored: u32) -> Option<u32> {
    (stored != DEFAULT_WIDTH).then_some(DEFAULT_WIDTH)
}

/// The work column's narrowest (AC-TABS-27): the caption buttons and the drag gap with custom chrome, the arrows,
/// `+` and one tab with its sign, name and cross, and the
/// `+2` for those that have no room. The panel gives way to keep it: down to its minimum width, then it collapses.
pub const fn work_min_width(chrome: Chrome) -> f32 {
    let caption = if chrome.caption_buttons() {
        3.0 * CAPTION_BUTTON_WIDTH + NARROW_DRAG_GAP
    } else {
        0.0
    };
    caption + NAV_WIDTH + ADD_BUTTON + FRONT_MIN_WIDTH + MORE_ROOM
}

/// What `+2` beside the tab in front takes.
const MORE_ROOM: f32 = 42.0;

/// `metrics.window.min_height`: the window's minimum height (with [`window_min_width`], the OS stops a resize there).
pub const WINDOW_MIN_HEIGHT: f32 = 360.0;

/// The window's minimum width: the rail, its hairline and the work column's minimum `work_min` (the panel
/// collapses before that, AC-TABS-27).
pub fn window_min_width(work_min: f32) -> f32 {
    rail::WIDTH + RAIL_HAIRLINE + work_min
}

/// The rail's right hairline, between the rail and the panel.
const RAIL_HAIRLINE: f32 = 1.0;

/// The widest the panel may be drawn in a window `window_width` px wide whose work column needs `work_min` px
/// (AC-TABS-27): the stored width while there is room for it, less as the window narrows, and `None` once even
/// [`MIN_WIDTH`] does not fit: the panel collapses on its own (the stored width and `ui.json`'s `visible` stay as
/// they are) and comes back when the window widens again.
pub fn room(window_width: f32, work_min: f32) -> Option<u32> {
    let room = (work_width(window_width, 0.0) - work_min).floor();
    (room >= MIN_WIDTH as f32).then(|| room.min(MAX_WIDTH as f32) as u32)
}

/// The work column's width in a window `window_width` px wide beside a panel of `panel` px (0 while collapsed).
pub fn work_width(window_width: f32, panel: f32) -> f32 {
    window_width - rail::WIDTH - RAIL_HAIRLINE - panel
}

/// Window x of the drag handle's left edge for a panel `width` px wide: the right hairline (the panel's last
/// column, after the rail and its hairline) minus [`RESIZE_HIT`].
pub fn handle_left(width: f32) -> f32 {
    rail::WIDTH + width - RESIZE_HIT
}

/// What a left press on the handle did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// A drag began; moves now change the shown width.
    Began,
    /// A double-click: the caller resets the width ([`reset`]) and no drag runs.
    Reset,
}

/// The drag handle's state: at most one drag, with the width it shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Resize {
    drag: Option<Drag>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Drag {
    origin_x: f32,
    origin_width: u32,
    width: u32,
}

impl Resize {
    /// A drag is running.
    pub fn active(&self) -> bool {
        self.drag.is_some()
    }

    /// The width the panel is laid out at: the running drag's, else the stored one.
    pub fn width(&self, stored: u32) -> u32 {
        self.drag.map_or(stored, |d| d.width)
    }

    /// A left press at window x `pointer_x` on the handle; `click_count` is the platform's consecutive-click count.
    pub fn press(&mut self, click_count: usize, pointer_x: f32, stored: u32) -> Press {
        if click_count >= 2 {
            self.drag = None;
            return Press::Reset;
        }
        self.drag = Some(Drag {
            origin_x: pointer_x,
            origin_width: stored,
            width: stored,
        });
        Press::Began
    }

    /// The pointer moved to window x `pointer_x`: the width follows it by the distance travelled since the press,
    /// so the edge keeps its grab offset. Returns whether the shown width changed.
    pub fn moved(&mut self, pointer_x: f32) -> bool {
        let Some(drag) = &mut self.drag else { return false };
        let width = clamp(drag.origin_width as f32 + pointer_x - drag.origin_x);
        let changed = width != drag.width;
        drag.width = width;
        changed
    }

    /// The drag ended (button released, or a move without the button): the width to store, `None` when no drag ran
    /// or it ended where it began.
    pub fn release(&mut self, stored: u32) -> Option<u32> {
        let drag = self.drag.take()?;
        (drag.width != stored).then_some(drag.width)
    }

    /// Drops a running drag without a result (the panel collapsed under it).
    pub fn cancel(&mut self) {
        self.drag = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AC-TABS-27: the panel narrows to its minimum as the window does, then collapses on its own, and comes back.
    #[test]
    fn the_panel_gives_way_to_the_work_column() {
        let work = 415.0;
        assert_eq!(window_min_width(work), 460.0);
        assert_eq!(WINDOW_MIN_HEIGHT, 360.0);
        // 1280: room for the widest panel.
        assert_eq!(room(1280.0, work), Some(MAX_WIDTH));
        // 640: 640 − 45 − 415 = 180.
        assert_eq!(room(640.0, work), Some(MIN_WIDTH));
        assert_eq!(room(639.9, work), None, "then it collapses");
        assert_eq!(room(480.0, work), None);
        assert_eq!(room(300.0, work), None);
        assert_eq!(work_width(640.0, MIN_WIDTH as f32), work);
        assert_eq!(work_width(460.0, 0.0), work);
    }

    #[test]
    fn bounds_and_default_are_the_spec_values() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let spec: toml::Table =
            toml::from_str(&std::fs::read_to_string(path).expect("read ui-spec.toml")).expect("parse ui-spec.toml");
        let panel = |key: &str| {
            spec["metrics"]["panel"][key]
                .as_integer()
                .unwrap_or_else(|| panic!("metrics.panel.{key}"))
        };
        let widths = [MIN_WIDTH, DEFAULT_WIDTH, MAX_WIDTH].map(i64::from);
        assert_eq!(widths, ["width_min", "width", "width_max"].map(panel));
        assert_eq!(f64::from(RESIZE_HIT), panel("resize_hit") as f64);
        // The hit band on both sides of the 1 px hairline.
        assert_eq!(f64::from(HANDLE_WIDTH), (2 * panel("resize_hit") + 1) as f64);
        // The hit area is at least 6 px wide.
        const { assert!(HANDLE_WIDTH >= 6.0) };
    }

    #[test]
    fn clamp_rounds_and_stops_at_both_ends() {
        assert_eq!(clamp(179.9), 180);
        assert_eq!(clamp(180.0), 180);
        assert_eq!(clamp(180.4), 180);
        assert_eq!(clamp(180.6), 181);
        assert_eq!(clamp(399.6), 400);
        assert_eq!(clamp(400.0), 400);
        assert_eq!(clamp(10_000.0), 400);
        assert_eq!(clamp(-50.0), 180);
        assert_eq!(clamp(f32::NAN), 180);
        assert_eq!(clamp(250.4), 250);
    }

    #[test]
    fn restore_clamps_a_hand_edited_value() {
        assert_eq!(restore(0), 180);
        assert_eq!(restore(179), 180);
        assert_eq!(restore(180), 180);
        assert_eq!(restore(300), 300);
        assert_eq!(restore(400), 400);
        assert_eq!(restore(401), 400);
        assert_eq!(restore(u32::MAX), 400);
    }

    #[test]
    fn reset_is_a_change_only_away_from_the_default() {
        assert_eq!(reset(220), None);
        assert_eq!(reset(180), Some(220));
        assert_eq!(reset(400), Some(220));
        assert_eq!(reset(221), Some(220));
    }

    #[test]
    fn handle_straddles_the_right_hairline() {
        // Rail 44 + its hairline, then a 220 px panel whose last column (x = 264) is the hairline.
        assert_eq!(handle_left(220.0), 260.0);
        assert_eq!(handle_left(220.0) + HANDLE_WIDTH, 269.0);
        assert_eq!(handle_left(180.0), 220.0);
        assert_eq!(handle_left(400.0), 440.0);
    }

    #[test]
    fn drag_follows_the_pointer_and_clamps_both_ways() {
        let mut r = Resize::default();
        assert!(!r.active());
        assert_eq!(r.width(220), 220);
        assert_eq!(r.press(1, 264.0, 220), Press::Began);
        assert!(r.active());
        // +240 from 220 stops at 400 (AC-PANEL-32); the width shown is the drag's.
        assert!(r.moved(504.0));
        assert_eq!(r.width(220), 400);
        // Moving further changes nothing at the clamp.
        assert!(!r.moved(600.0));
        // Coming back inside the range follows the pointer again.
        assert!(r.moved(304.0));
        assert_eq!(r.width(220), 260);
        assert_eq!(r.release(220), Some(260));
        assert!(!r.active());
        assert_eq!(r.width(260), 260);
    }

    #[test]
    fn second_drag_of_minus_300_from_400_stops_at_180() {
        let mut r = Resize::default();
        r.press(1, 444.0, 400);
        r.moved(144.0);
        assert_eq!(r.width(400), 180);
        assert_eq!(r.release(400), Some(180));
    }

    #[test]
    fn drag_distance_is_relative_to_the_press_and_rounds() {
        let mut r = Resize::default();
        r.press(1, 100.25, 250);
        assert!(r.moved(110.0)); // +9.75 → 259.75 → 260
        assert_eq!(r.width(250), 260);
        assert!(r.moved(90.5)); // -9.75 → 240.25 → 240
        assert_eq!(r.width(250), 240);
        assert!(!r.moved(90.4)); // 240.15 still rounds to 240
    }

    #[test]
    fn release_reports_only_a_changed_width() {
        let mut r = Resize::default();
        assert_eq!(r.release(220), None, "no drag");
        r.press(1, 264.0, 220);
        assert_eq!(r.release(220), None, "a press without movement");
        r.press(1, 264.0, 400);
        assert!(r.moved(228.0)); // -36 → 364
        assert!(r.moved(264.0)); // back to the press point
        assert_eq!(r.release(400), None, "ended where it began");
        // A drag that clamps to the stored width is no change either.
        r.press(1, 264.0, 400);
        r.moved(900.0);
        assert_eq!(r.release(400), None);
    }

    #[test]
    fn move_without_a_drag_does_nothing() {
        let mut r = Resize::default();
        assert!(!r.moved(500.0));
        assert_eq!(r.width(220), 220);
    }

    #[test]
    fn double_click_resets_instead_of_dragging() {
        let mut r = Resize::default();
        assert_eq!(r.press(1, 264.0, 300), Press::Began);
        assert_eq!(r.release(300), None);
        assert_eq!(r.press(2, 264.0, 300), Press::Reset);
        assert!(!r.active());
        assert!(!r.moved(500.0));
        assert_eq!(r.release(300), None);
        // A running drag is dropped by the second press.
        r.press(1, 264.0, 300);
        assert_eq!(r.press(3, 264.0, 300), Press::Reset);
        assert!(!r.active());
    }

    #[test]
    fn cancel_drops_the_drag_without_a_result() {
        let mut r = Resize::default();
        r.press(1, 264.0, 220);
        r.moved(300.0);
        r.cancel();
        assert!(!r.active());
        assert_eq!(r.width(220), 220);
        assert_eq!(r.release(220), None);
    }
}
