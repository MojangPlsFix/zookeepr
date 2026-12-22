//! Overlay scrollbars of the chrome's scrollable lists (accepted default 2026-12-17, ui-spec `[metrics.scrollbar]`):
//! the Projects tree, the Agents list, the palette's results and the Agent skills page. A thumb shows whenever the
//! content overflows its viewport and stays while it does (no fade-out timer): `thumb_width` wide, `inset` from the
//! right edge, at least `min_thumb` long. Dragging it scrolls, a press on the track beside it jumps a page, the wheel
//! is unchanged. The terminal has its own scroll indicator and is out of scope.

/// `metrics.scrollbar.thumb_width`.
pub const THUMB_WIDTH: f32 = 4.0;
/// `metrics.scrollbar.inset`: from the viewport's right edge, and the track's margin left of the thumb.
pub const INSET: f32 = 2.0;
/// `metrics.scrollbar.min_thumb`.
pub const MIN_THUMB: f32 = 20.0;
/// The track's width: the band at the right edge that takes the pointer while the content overflows.
pub const TRACK_WIDTH: f32 = INSET + THUMB_WIDTH + INSET;
/// Overflow below this many px (layout rounding) shows no thumb.
const EPSILON: f32 = 0.5;

/// A list's scroll state along y: its viewport's height, how far it can scroll and how far it has.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scroll {
    pub viewport: f32,
    /// The content's height past the viewport (0: it fits).
    pub max: f32,
    /// How far down it is scrolled, in `0..=max`.
    pub offset: f32,
}

/// The thumb, in px from the viewport's top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thumb {
    pub top: f32,
    pub len: f32,
}

impl Thumb {
    pub fn bottom(self) -> f32 {
        self.top + self.len
    }
}

impl Scroll {
    /// The thumb, `None` while the content fits: as long as the viewport's share of the content (never under
    /// [`MIN_THUMB`]), as far down its travel as the list is scrolled.
    pub fn thumb(self) -> Option<Thumb> {
        if self.max < EPSILON || self.viewport <= 0.0 {
            return None;
        }
        let content = self.viewport + self.max;
        let len = (self.viewport * self.viewport / content)
            .max(MIN_THUMB)
            .min(self.viewport);
        let travel = self.viewport - len;
        let top = travel * (self.offset / self.max).clamp(0.0, 1.0);
        Some(Thumb { top, len })
    }

    /// The offset that puts the thumb's top at `top` (a drag), clamped to the scroll range.
    pub fn offset_at(self, top: f32) -> f32 {
        let Some(thumb) = self.thumb() else { return 0.0 };
        let travel = self.viewport - thumb.len;
        if travel <= 0.0 {
            return self.offset;
        }
        (top / travel * self.max).clamp(0.0, self.max)
    }

    /// A press on the track at `y` px from the viewport's top, beside the thumb: a page (one viewport) towards it,
    /// clamped to the scroll range. A press on the thumb leaves the offset as it is.
    pub fn page_towards(self, y: f32) -> f32 {
        let Some(thumb) = self.thumb() else { return self.offset };
        let step = if y < thumb.top {
            -self.viewport
        } else if y >= thumb.bottom() {
            self.viewport
        } else {
            0.0
        };
        (self.offset + step).clamp(0.0, self.max)
    }
}

/// A running thumb drag: where on the thumb it was grabbed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grab {
    /// The pointer's distance below the thumb's top at the press.
    pub at: f32,
}

impl Grab {
    /// A press at `y` px from the viewport's top, on the thumb: the drag it starts (`None` off the thumb).
    pub fn press(scroll: Scroll, y: f32) -> Option<Self> {
        let thumb = scroll.thumb()?;
        (y >= thumb.top && y < thumb.bottom()).then_some(Self { at: y - thumb.top })
    }

    /// The pointer moved to `y` px from the viewport's top: the offset that keeps the grabbed point under it.
    pub fn moved(self, scroll: Scroll, y: f32) -> f32 {
        scroll.offset_at(y - self.at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: Scroll = Scroll {
        viewport: 200.0,
        max: 600.0,
        offset: 0.0,
    };

    #[test]
    fn spec_values() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let spec: toml::Table =
            toml::from_str(&std::fs::read_to_string(path).expect("read ui-spec.toml")).expect("parse ui-spec.toml");
        let metric = |key: &str| {
            spec["metrics"]["scrollbar"][key]
                .as_integer()
                .unwrap_or_else(|| panic!("metrics.scrollbar.{key}")) as f32
        };
        let (thumb, inset) = (metric("thumb_width"), metric("inset"));
        assert_eq!(
            (THUMB_WIDTH, INSET, MIN_THUMB, TRACK_WIDTH),
            (thumb, inset, metric("min_thumb"), thumb + 2.0 * inset)
        );
    }

    #[test]
    fn a_thumb_shows_only_while_the_content_overflows() {
        assert_eq!(Scroll { max: 0.0, ..LIST }.thumb(), None);
        assert_eq!(Scroll { max: 0.4, ..LIST }.thumb(), None, "rounding is no overflow");
        assert!(Scroll { max: 0.5, ..LIST }.thumb().is_some(), "half a px is");
        assert!(Scroll { max: 1.0, ..LIST }.thumb().is_some());
        assert_eq!(Scroll { viewport: 0.0, ..LIST }.thumb(), None);
    }

    #[test]
    fn the_thumb_is_the_viewports_share_and_follows_the_offset() {
        // 200 of 800 px: a quarter of the track.
        assert_eq!(LIST.thumb(), Some(Thumb { top: 0.0, len: 50.0 }));
        let half = Scroll { offset: 300.0, ..LIST };
        assert_eq!(half.thumb(), Some(Thumb { top: 75.0, len: 50.0 }));
        let end = Scroll { offset: 600.0, ..LIST };
        assert_eq!(
            end.thumb().map(Thumb::bottom),
            Some(200.0),
            "at the end it ends at the bottom"
        );
        // A long list keeps a grabbable thumb.
        let long = Scroll { max: 100_000.0, ..LIST };
        assert_eq!(long.thumb().map(|t| t.len), Some(MIN_THUMB));
        // An offset past the range (a stale frame) keeps the thumb inside the track.
        let past = Scroll { offset: 900.0, ..LIST };
        assert_eq!(past.thumb().map(Thumb::bottom), Some(200.0));
    }

    #[test]
    fn a_drag_keeps_the_grabbed_point_under_the_pointer() {
        let grab = Grab::press(LIST, 10.0).expect("on the thumb");
        assert_eq!(grab.at, 10.0);
        // Down by 75 px of the 150 px travel: half the range.
        assert_eq!(grab.moved(LIST, 85.0), 300.0);
        assert_eq!(grab.moved(LIST, 1000.0), 600.0, "clamped at the end");
        assert_eq!(grab.moved(LIST, -50.0), 0.0, "clamped at the top");
        assert_eq!(Grab::press(LIST, 60.0), None, "below the thumb");
        assert_eq!(Grab::press(LIST, 50.0), None, "its bottom edge is below it");
        let mid = Scroll { offset: 300.0, ..LIST };
        assert_eq!(
            Grab::press(mid, 80.0),
            Some(Grab { at: 5.0 }),
            "grabbed 5 px below its top"
        );
        assert_eq!(Grab::press(mid, 74.0), None, "above the thumb");
        assert_eq!(Grab::press(Scroll { max: 0.0, ..LIST }, 10.0), None, "no thumb");
        let full = Scroll {
            viewport: 20.0,
            max: 1.0,
            offset: 0.5,
        };
        assert_eq!(full.offset_at(5.0), 0.5, "a thumb as long as the track does not move");
    }

    #[test]
    fn the_track_jumps_a_page_towards_the_press() {
        let mid = Scroll { offset: 300.0, ..LIST };
        assert_eq!(mid.page_towards(10.0), 100.0, "above the thumb: a page up");
        assert_eq!(mid.page_towards(190.0), 500.0, "below: a page down");
        assert_eq!(mid.page_towards(80.0), 300.0, "on the thumb: nothing");
        assert_eq!(mid.page_towards(75.0), 300.0, "its top edge is the thumb");
        assert_eq!(mid.page_towards(125.0), 500.0, "its bottom edge is below it");
        assert_eq!(LIST.page_towards(190.0), 200.0);
        assert_eq!(Scroll { offset: 500.0, ..LIST }.page_towards(199.0), 600.0, "clamped");
        assert_eq!(Scroll { max: 0.0, ..LIST }.page_towards(10.0), 0.0);
    }
}
