//! On which display he works now: where zookeepr's own notifications stand (AC-NOTIF-27). What the system says of its displays,
//! the window in front and the pointer comes from `display_sys`; rectangles are `[left, top, right, bottom]` in its own pixels,
//! and those left of or above the primary display are negative.

pub type Rect = [i32; 4];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Display {
    /// The same as long as the display is there.
    pub id: u64,
    pub bounds: Rect,
    /// What the taskbar and panels leave of it.
    pub work: Rect,
    pub primary: bool,
    /// How wide what GPUI calls its display is: this one, on X11 the screen around all of them.
    pub whole: i32,
}

/// The window that has the keyboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Front {
    /// Its class; empty where the system knows it for a program's window.
    pub class: String,
    pub bounds: Rect,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Desktop {
    pub displays: Vec<Display>,
    pub front: Option<Front>,
    pub pointer: Option<(i32, i32)>,
}

/// Windows' own: the desktop, and the taskbar of the primary and of each other display. They have the keyboard when nothing he
/// works in does.
const SHELL: [&str; 4] = ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"];

impl Desktop {
    /// Whether `display` is as it was: what stands there still does.
    pub fn has(&self, display: &Display) -> bool {
        let same = |now: &&Display| {
            (now.id, now.bounds, now.work, now.whole) == (display.id, display.bounds, display.work, display.whole)
        };
        self.displays.iter().any(|now| same(&now))
    }

    /// The display with the most of the window in front, else the one with the pointer, else the primary one.
    pub fn current(&self) -> Option<&Display> {
        let front = self.front.as_ref().filter(|front| !SHELL.contains(&&*front.class));
        let front = front.and_then(|front| {
            let most = self
                .displays
                .iter()
                .max_by_key(|display| shared(display.bounds, front.bounds));
            most.filter(|display| shared(display.bounds, front.bounds) > 0)
        });
        let pointed = || {
            let (x, y) = self.pointer?;
            let under = |display: &&Display| shared(display.bounds, [x, y, x + 1, y + 1]) > 0;
            self.displays.iter().find(under)
        };
        front
            .or_else(pointed)
            .or_else(|| self.displays.iter().find(|display| display.primary))
            .or(self.displays.first())
    }
}

/// How many pixels two rectangles have in common.
fn shared(a: Rect, b: Rect) -> i64 {
    let side = |low: usize| i64::from(a[low + 2].min(b[low + 2])) - i64::from(a[low].max(b[low]));
    side(0).max(0) * side(1).max(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Side by side: one left of the primary, the primary, and one above it.
    fn desktop() -> Desktop {
        let display = |id, bounds: Rect| Display {
            id,
            bounds,
            work: bounds,
            primary: id == 2,
            whole: bounds[2] - bounds[0],
        };
        Desktop {
            displays: vec![
                display(1, [-2_560, 0, 0, 1_440]),
                display(2, [0, 0, 1_920, 1_080]),
                display(3, [0, -1_080, 1_920, 0]),
            ],
            front: None,
            pointer: None,
        }
    }

    fn front(class: &str, bounds: Rect) -> Option<Front> {
        Some(Front {
            class: class.to_owned(),
            bounds,
        })
    }

    fn at(desktop: &Desktop) -> Option<u64> {
        desktop.current().map(|display| display.id)
    }

    /// The window he types in says where, wherever the pointer is: also left of and above the primary display, and with the most
    /// of it where it lies over two.
    #[test]
    fn the_window_in_front_says_where() {
        for (bounds, id) in [
            ([100, 100, 900, 700], 2),
            ([-2_000, 200, -1_000, 900], 1),
            ([200, -900, 1_200, -100], 3),
            ([-300, 100, 500, 700], 2),
            ([-500, 100, 300, 700], 1),
            // Maximized, a window is larger than its display.
            ([-2_568, -8, 8, 1_448], 1),
        ] {
            let desktop = Desktop {
                front: front("Chrome_WidgetWin_1", bounds),
                pointer: Some((50, 50)),
                ..desktop()
            };
            assert_eq!(at(&desktop), Some(id), "{bounds:?}");
        }
    }

    /// Without one, or with the desktop or a taskbar in front, or one on no display, it is where the pointer is.
    #[test]
    fn else_the_pointer_says_where() {
        let whole = [-2_560, -1_080, 1_920, 1_440];
        for none in [
            None,
            front("Progman", whole),
            front("WorkerW", whole),
            front("Shell_TrayWnd", [0, 1_032, 1_920, 1_080]),
            front("Shell_SecondaryTrayWnd", [0, -48, 1_920, 0]),
            front("Notepad", [-32_000, -32_000, -31_840, -31_972]),
        ] {
            let mut desktop = Desktop {
                front: none,
                ..desktop()
            };
            for (pointer, id) in [((-1, 0), 1), ((0, 0), 2), ((0, -1), 3), ((-2_560, 1_439), 1)] {
                desktop.pointer = Some(pointer);
                assert_eq!(at(&desktop), Some(id), "{desktop:?}");
            }
            for nowhere in [None, Some((1_920, 0)), Some((-1, 1_440))] {
                desktop.pointer = nowhere;
                assert_eq!(at(&desktop), Some(2), "the primary one: {desktop:?}");
            }
        }
    }

    /// What stands on a display stays while that is as it was, whichever is the primary one.
    #[test]
    fn a_display_that_changed_is_another_place() {
        let mut desktop = desktop();
        let second = desktop.displays[1].clone();
        desktop.displays[1].primary = false;
        assert!(desktop.has(&second));
        desktop.displays[1].work[3] -= 48;
        assert!(!desktop.has(&second), "its taskbar came");
        desktop.displays.remove(1);
        assert!(!desktop.has(&second));
    }

    /// A display that is gone is never the answer, and without any there is none.
    #[test]
    fn a_display_that_is_gone_is_not_chosen() {
        let mut desktop = Desktop {
            front: front("Notepad", [-2_000, 200, -1_000, 900]),
            pointer: Some((-10, 10)),
            ..desktop()
        };
        assert_eq!(at(&desktop), Some(1));
        desktop.displays.remove(0);
        assert_eq!(at(&desktop), Some(2));
        desktop.displays.remove(0);
        assert_eq!(at(&desktop), Some(3), "none is the primary one for a moment");
        desktop.displays.clear();
        assert_eq!(at(&desktop), None);
    }
}
