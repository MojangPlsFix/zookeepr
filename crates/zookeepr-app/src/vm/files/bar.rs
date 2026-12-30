//! How wide the sidebar "Files and changes" is, right of the work column, and what a drag on its left edge does.

use crate::vm::panel;

/// `metrics.files.width` and its range, with the left hairline.
pub const DEFAULT_WIDTH: u32 = 320;
pub const MIN_WIDTH: u32 = 300;
pub const MAX_WIDTH: u32 = 640;
/// `metrics.files.work_min`: what the terminal keeps beside it.
pub const WORK_MIN: f32 = 304.0;

fn clamp(width: f32) -> u32 {
    width.clamp(MIN_WIDTH as f32, MAX_WIDTH as f32).round() as u32
}

/// The width a stored `ui.json` value opens with.
pub fn restore(stored: u32) -> u32 {
    stored.clamp(MIN_WIDTH, MAX_WIDTH)
}

/// The widest it may be in a window `window` px wide beside a panel of `panel` px, or `None` where it has no room: it goes
/// before the terminal and the panel do.
pub fn room(window: f32, panel: f32) -> Option<u32> {
    let room = (panel::work_width(window, panel) - WORK_MIN).floor();
    (room >= MIN_WIDTH as f32).then(|| room.min(MAX_WIDTH as f32) as u32)
}

/// The drag on its left edge.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Resize(Option<Drag>);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Drag {
    from_x: f32,
    from_width: u32,
    width: u32,
}

impl Resize {
    pub fn active(&self) -> bool {
        self.0.is_some()
    }

    /// The width it is drawn at: the running drag's, else the stored one.
    pub fn width(&self, stored: u32) -> u32 {
        self.0.map_or(restore(stored), |drag| drag.width)
    }

    /// The left button went down at window x `x` on the edge of the sidebar, `shown` px wide.
    pub fn press(&mut self, x: f32, shown: u32) {
        self.0 = Some(Drag {
            from_x: x,
            from_width: shown,
            width: shown,
        });
    }

    /// The pointer is at `x` now: to the left it grows. True when that changed the width.
    pub fn moved(&mut self, x: f32) -> bool {
        let Some(drag) = &mut self.0 else { return false };
        let width = clamp(drag.from_width as f32 + drag.from_x - x);
        std::mem::replace(&mut drag.width, width) != width
    }

    /// The drag is over: the width to store when that is another one.
    pub fn release(&mut self, stored: u32) -> Option<u32> {
        let drag = self.0.take()?;
        (drag.width != stored).then_some(drag.width)
    }

    pub fn cancel(&mut self) {
        self.0 = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Beside the panel's default width it needs 220 px more than without it, and the terminal never pays.
    #[test]
    fn it_gives_way_before_the_terminal() {
        let edge = 45.0 + WORK_MIN + MIN_WIDTH as f32;
        assert_eq!((room(edge, 0.0), room(edge - 1.0, 0.0)), (Some(MIN_WIDTH), None));
        assert_eq!(
            (room(edge + 220.0, 220.0), room(edge + 219.0, 220.0)),
            (Some(MIN_WIDTH), None)
        );
        assert_eq!(room(1_400.0, 220.0), Some(MAX_WIDTH));
        assert_eq!(room(1_000.0, 220.0), Some(1_000 - 45 - 220 - 304));
    }

    #[test]
    fn a_drag_to_the_left_makes_it_wider() {
        let mut resize = Resize::default();
        assert_eq!((resize.width(10_000), resize.width(0)), (MAX_WIDTH, MIN_WIDTH));
        resize.press(960.0, 320);
        assert!(resize.moved(900.0));
        assert_eq!(resize.width(320), 380);
        assert!(resize.moved(-500.0) && !resize.moved(-600.0));
        assert_eq!((resize.release(320), resize.active()), (Some(MAX_WIDTH), false));
        resize.press(960.0, 320);
        assert_eq!(resize.release(320), None);
    }
}
