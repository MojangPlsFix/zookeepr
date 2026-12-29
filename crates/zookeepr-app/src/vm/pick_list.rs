//! A small list to choose one of a few things from: a menu at the pointer, or the list of a select box. What the keys do in
//! it, and where it stands.

/// The room kept between the list and the window's edge.
pub const EDGE: f32 = 8.0;

/// What a key does in the open list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// To this entry; nothing is chosen yet.
    To(usize),
    Choose,
    /// The list goes, the focus back to what it belongs to.
    Close,
    /// The list goes, and the key does what it does anywhere: the focus moves on.
    Leave,
    /// Nothing, here or below.
    Stay,
}

/// `key` (GPUI's name of it) pressed with entry `at` of `count` marked, whose names `label` tells; `None` for a chord, which
/// is not the list's.
pub fn press<'a>(count: usize, label: impl Fn(usize) -> &'a str, at: usize, key: &str, plain: bool) -> Option<Press> {
    if key == "tab" {
        return Some(Press::Leave);
    }
    if !plain {
        return None;
    }
    let last = count.saturating_sub(1);
    Some(match key {
        "up" => Press::To(at.saturating_sub(1)),
        "down" => Press::To((at + 1).min(last)),
        "home" => Press::To(0),
        "end" => Press::To(last),
        "enter" | "space" => Press::Choose,
        "escape" => Press::Close,
        // The next entry that begins so, from the marked one round.
        letter => {
            let begins = |i: &usize| label(*i).to_lowercase().starts_with(letter);
            let mut round = (at + 1..count).chain(0..count.min(at + 1));
            round.find(begins).map_or(Press::Stay, Press::To)
        }
    })
}

/// Where a list belongs, in the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    /// The place of the pointer: the list begins there.
    Point(f32, f32),
    /// Something of this left, top, right and bottom: the list stands below it, from its left side on.
    Below([f32; 4]),
    /// The same, but it ends where the thing does.
    BelowEnd([f32; 4]),
}

/// A place in the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Where a list that wants `(w, h)` stands at `anchor` in a window of that size: right of and below it, on the other side
/// where it has no room there, and never out of the window: a list too high for it scrolls.
pub fn place(anchor: Anchor, (w, h): (f32, f32), window: (f32, f32)) -> Place {
    let [left, top, right, bottom] = match anchor {
        Anchor::Point(x, y) => [x, y, x, y],
        Anchor::Below(rect) | Anchor::BelowEnd(rect) => rect,
    };
    let w = w.min(window.0 - 2.0 * EDGE).max(0.0);
    let x = if let Anchor::BelowEnd(_) = anchor {
        (right - w).max(EDGE)
    } else if left.max(EDGE) + w <= window.0 - EDGE {
        left.max(EDGE)
    } else if right - w >= EDGE {
        right.min(window.0 - EDGE) - w
    } else {
        window.0 - EDGE - w
    };
    let (above, below) = ((top - EDGE).max(0.0), (window.1 - EDGE - bottom).max(0.0));
    let (y, h) = match anchor {
        _ if h <= below => (bottom, h),
        _ if h <= above => (top - h, h),
        // A menu may cover the place it was asked for, not the thing it belongs to.
        Anchor::Point(..) => {
            let h = h.min((window.1 - 2.0 * EDGE).max(0.0));
            (window.1 - EDGE - h, h)
        }
        _ if below >= above => (bottom, below),
        _ => (top - above, above),
    };
    Place { x, y, w, h }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_move_choose_and_leave() {
        const LIST: [&str; 4] = ["Owl", "Peanut", "Penguin", "None"];
        let press = |at, key, plain| press(LIST.len(), |at| LIST[at], at, key, plain);
        for (at, key, does) in [
            (1, "up", Press::To(0)),
            (0, "up", Press::To(0)),
            (1, "down", Press::To(2)),
            (3, "down", Press::To(3)),
            (2, "home", Press::To(0)),
            (0, "end", Press::To(3)),
            // One after the other, and round again.
            (0, "p", Press::To(1)),
            (1, "p", Press::To(2)),
            (2, "p", Press::To(1)),
            (0, "o", Press::To(0)),
            (3, "o", Press::To(0)),
            (1, "x", Press::Stay),
            (1, "f5", Press::Stay),
            (1, "enter", Press::Choose),
            (1, "space", Press::Choose),
            (1, "escape", Press::Close),
            (1, "tab", Press::Leave),
        ] {
            assert_eq!(press(at, key, true), Some(does), "{key} at {at}");
        }
        assert_eq!(press(1, "tab", false), Some(Press::Leave), "Shift+Tab");
        assert_eq!(press(1, "p", false), None, "a chord of the app");
    }

    const WINDOW: (f32, f32) = (1000.0, 800.0);

    fn at(anchor: Anchor, size: (f32, f32), window: (f32, f32)) -> (f32, f32, f32, f32) {
        let Place { x, y, w, h } = place(anchor, size, window);
        (x, y, w, h)
    }

    #[test]
    fn at_the_pointer_it_turns_where_it_has_no_room() {
        let point = |x, y| at(Anchor::Point(x, y), (220.0, 200.0), WINDOW);
        assert_eq!(point(300.0, 100.0), (300.0, 100.0, 220.0, 200.0));
        assert_eq!(point(772.0, 592.0), (772.0, 592.0, 220.0, 200.0), "it just fits");
        assert_eq!(
            point(773.0, 593.0),
            (553.0, 393.0, 220.0, 200.0),
            "one more, and it turns"
        );
        assert_eq!(point(999.0, 799.0), (772.0, 599.0, 220.0, 200.0), "not into the edge");
        assert_eq!(point(2.0, 100.0).0, EDGE);
        // No room on either side of the pointer: over it, and one higher than the window scrolls.
        assert_eq!(
            at(Anchor::Point(50.0, 100.0), (220.0, 200.0), (300.0, 250.0)),
            (50.0, 42.0, 220.0, 200.0)
        );
        assert_eq!(
            at(Anchor::Point(50.0, 100.0), (500.0, 900.0), (300.0, 250.0)),
            (8.0, 8.0, 284.0, 234.0)
        );
    }

    #[test]
    fn at_a_thing_it_leaves_that_in_sight() {
        let button = [900.0, 100.0, 932.0, 124.0];
        assert_eq!(
            at(Anchor::Below(button), (220.0, 200.0), WINDOW),
            (712.0, 124.0, 220.0, 200.0)
        );
        assert_eq!(
            at(Anchor::Below([40.0, 700.0, 260.0, 724.0]), (220.0, 200.0), WINDOW),
            (40.0, 500.0, 220.0, 200.0)
        );
        assert_eq!(
            at(Anchor::BelowEnd([600.0, 100.0, 700.0, 124.0]), (200.0, 900.0), WINDOW),
            (500.0, 124.0, 200.0, 668.0)
        );
        // A low window: the roomier side, and it scrolls.
        assert_eq!(
            at(
                Anchor::BelowEnd([600.0, 300.0, 700.0, 324.0]),
                (200.0, 500.0),
                (1000.0, 360.0)
            ),
            (500.0, 8.0, 200.0, 292.0)
        );
    }
}
