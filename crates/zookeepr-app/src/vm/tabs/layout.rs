//! The strip's layout for a width (AC-TABS-07, AC-TABS-22, AC-TABS-26, AC-TABS-27): the arrows, label, tabs, `+`, the drag gap,
//! the zoom label and the caption buttons.

use zookeepr_proto::model::LineCount;

use super::*;

/// The button of the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StripButton {
    /// Against the last commit; none without changes or git.
    pub lines: LineCount,
    pub open: bool,
}

/// What "Files and changes" has in the strip.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Files {
    /// The width of the sidebar's button with its numbers, and without.
    pub button: Option<(f32, f32)>,
    /// The strip goes on over the open sidebar, whose head takes this much of its right end.
    pub sidebar: f32,
}

/// What pinned tabs leave the others at least beside a number, else they scroll with them.
const STILL_MIN: f32 = TAB_MIN_WIDTH + TAB_MIN_WIDTH / 2.0;

/// Everything [`StripLayout`] needs besides the width, so a view can lay out once its width is known.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutInput {
    pub chrome: Chrome,
    /// `tabs.add` takes its square (see [`StripInput::add`]).
    pub add: bool,
    /// The two arrows at the start take this much ([`NAV_WIDTH`]).
    pub nav: f32,
    pub label_width: Option<f32>,
    /// The terminal zoom label's width, while it shows (`vm::zoom_indicator`).
    pub zoom_width: Option<f32>,
    pub files: Files,
    /// Total width of the tabs, and of the pinned ones at their start.
    pub content: f32,
    pub pinned: f32,
    /// The active tab and its span in content coordinates.
    pub active: Option<(String, Span)>,
    pub edges: Edges,
}

/// What the tab in front gives up where it is wider than the strip shows of the tabs: its title is cut then, not its
/// close button.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Squeeze {
    /// The tab in the coordinates of [`TabStrip::spans`], as wide as it is drawn.
    tab: Span,
    by: f32,
}

impl Squeeze {
    /// Where the tab at `span` of [`TabStrip::spans`] is drawn.
    pub fn drawn(self, span: Span) -> Span {
        if span.x < self.tab.x || self.by <= 0.0 {
            span
        } else if span.x == self.tab.x {
            self.tab
        } else {
            Span {
                x: span.x - self.by,
                ..span
            }
        }
    }
}

/// The strip's regions for one width, strip-relative logical px.
#[derive(Clone, Debug, PartialEq)]
pub struct StripLayout {
    pub label: Option<Span>,
    /// The pinned tabs, which stand still; none where they would leave the others no room, and all scroll together.
    pub pinned: Option<Span>,
    /// The clipped window onto the other tabs; as wide as they are until they overflow.
    pub viewport: Span,
    pub squeeze: Squeeze,
    /// How wide the tabs are as they are drawn, and where the window begins on them.
    pub content: f32,
    pub offset: f32,
    /// The numbers of the tabs out of sight, over the viewport's ends.
    pub more: [Option<More>; 2],
    pub add: Span,
    /// The free gap between `+` and the zoom label or the caption buttons.
    pub drag: Span,
    /// The terminal zoom label, at the gap's right end.
    pub zoom: Option<Span>,
    /// The sidebar's button, left of it, and whether its numbers have room.
    pub button: Option<(Span, bool)>,
    /// Minimize, maximize, close.
    pub caption: Option<[Span; 3]>,
}

impl StripLayout {
    /// Strip x → tab content x (the coordinates of [`TabStrip::spans`]).
    pub fn content_x(&self, strip_x: f32) -> f32 {
        let drawn = match self.pinned.filter(|pinned| strip_x < pinned.right()) {
            Some(pinned) => strip_x - pinned.x,
            None => strip_x - self.viewport.x + self.offset,
        };
        if drawn >= self.squeeze.tab.right() {
            drawn + self.squeeze.by
        } else {
            drawn
        }
    }

    /// Hit-test of a strip-relative point.
    pub fn hit(&self, x: f32, y: f32) -> Hit {
        if !(0.0..HEIGHT).contains(&y) {
            return Hit::Client;
        }
        if let Some([min, max, close]) = self.caption {
            for (span, hit) in [(min, Hit::Min), (max, Hit::Max), (close, Hit::Close)] {
                if span.contains(x) {
                    return hit;
                }
            }
        }
        if self.drag.contains(x) {
            Hit::Caption
        } else {
            Hit::Client
        }
    }
}

impl LayoutInput {
    /// Lays the strip out in `width` and fits `scroll`: label, viewport (shrinks once tabs overflow, keeping
    /// [`MIN_DRAG_GAP`] free with custom chrome, [`NARROW_DRAG_GAP`] where the tab in front needs it), `+` right after
    /// it, the drag gap, caption buttons at the end. The
    /// caption buttons always end at the strip's right edge (AC-TABS-27): in a narrow strip the zoom label gives
    /// way first, then the collapsed-panel label, then the tabs. The sidebar's button drops its numbers and then goes
    /// before any of them.
    pub fn layout(&self, width: f32, scroll: &mut Scroll) -> StripLayout {
        let caption_width = if self.chrome.caption_buttons() {
            3.0 * CAPTION_BUTTON_WIDTH
        } else {
            0.0
        };
        let add_width = if self.add { ADD_BUTTON } else { 0.0 };
        let caption_x = (width - caption_width).max(0.0);
        // Where everything but the caption buttons ends.
        let end = (width - caption_width.max(self.files.sidebar)).max(0.0);
        // The collapsed-panel label, then the zoom label, take what is left once the drag gap, `+` and one tab at its
        // minimum width have theirs (AC-TABS-27): in a narrow strip the zoom label gives way first, then the label.
        let one_tab = self.content.min(TAB_MIN_WIDTH);
        // The arrows are always there, at the same place.
        let nav = self.nav;
        // The drag gap gives some of its own before the tab in front is shorter than its sign, a bit of its name and its cross.
        let front = self.content.min(FRONT_MIN_WIDTH + self.edges.width);
        let (most_drag, min_drag) = if self.chrome.caption_buttons() {
            let left = end - nav - add_width - front;
            (MIN_DRAG_GAP, left.clamp(NARROW_DRAG_GAP, MIN_DRAG_GAP))
        } else {
            (0.0, 0.0)
        };
        let least = nav + add_width + most_drag + one_tab;
        let others = self.label_width.unwrap_or(0.0) + self.zoom_width.unwrap_or(0.0);
        let button = self.files.button.and_then(|(full, icon)| {
            let spare = end - least - others;
            let (w, numbers) = if spare >= full { (full, true) } else { (icon, false) };
            (spare >= w).then_some((Span { x: end - w, w }, numbers))
        });
        let end = button.map_or(end, |(span, _)| span.x);
        let spare = (end - least).max(0.0);
        let label = self.label_width.map(|w| Span {
            x: nav,
            w: w.min(spare),
        });
        let start = label.map_or(nav, Span::right);
        let zoom_width = self.zoom_width.map(|w| w.min(spare + nav - start));
        let room = (end - start - add_width - min_drag - zoom_width.unwrap_or(0.0)).max(0.0);
        let still = if self.pinned > 0.0 && (self.content <= room || room - self.pinned >= STILL_MIN + self.edges.width)
        {
            self.pinned
        } else {
            0.0
        };
        let pinned = (still > 0.0).then_some(Span { x: start, w: still });
        let (start, room) = (start + still, room - still);
        let active = self.active.as_ref().filter(|(_, span)| span.right() > still);
        let squeeze = self.squeeze(active.map(|(_, span)| *span), still, room);
        let content = self.content - squeeze.by - still;
        let viewport = Span {
            x: start,
            w: content.min(room),
        };
        let add = Span {
            x: viewport.right(),
            w: add_width,
        };
        let gap = (end - add.right()).max(0.0);
        let zoom = zoom_width.map(|w| {
            let w = w.min(gap);
            Span { x: end - w, w }
        });
        let drag = Span {
            x: add.right(),
            w: gap - zoom.map_or(0.0, |z| z.w),
        };
        let caption = self.chrome.caption_buttons().then(|| {
            [0.0, 1.0, 2.0].map(|i| Span {
                x: caption_x + i * CAPTION_BUTTON_WIDTH,
                w: CAPTION_BUTTON_WIDTH,
            })
        });
        // The scroll and the numbers are about what moves.
        let shift = |span: Span| Span {
            x: span.x - still,
            ..span
        };
        let active = active.map(|(id, span)| (id.as_str(), shift(squeeze.drawn(*span))));
        let edges = self.edges.behind(still, squeeze);
        let pad = edges.pads(viewport.w, content, edges.one);
        let offset = scroll.fit(viewport.w, edges.reach(viewport.w, content), pad, active);
        StripLayout {
            label,
            pinned,
            viewport,
            squeeze,
            content: content + still,
            offset: offset + still,
            more: edges.numbers(viewport, offset, content),
            add,
            drag,
            zoom,
            button,
            caption,
        }
    }

    /// Tabs that overflow `room` px leave the one in front what the numbers do not cover, and at least what a short title has
    /// beside its sign. Where not even that is seen the title goes before the close button.
    fn squeeze(&self, active: Option<Span>, still: f32, room: f32) -> Squeeze {
        let content = self.content - still;
        let Some(tab) = active.filter(|_| content > room) else {
            return Squeeze::default();
        };
        let sign = self.edges.tabs.iter().any(|lined| lined.span == tab && lined.sign);
        let least = TAB_MIN_WIDTH + if sign { TAB_GAP + STATUS_GLYPH } else { 0.0 };
        if room < least {
            return Squeeze::default();
        }
        let [left, right] = self.edges.pads(room, content, still > 0.0);
        let left = if tab.x > still { left } else { 0.0 };
        // Beside pinned tabs the right number counts both ends.
        let right = if still > 0.0 || tab.right() < self.content {
            right
        } else {
            0.0
        };
        let w = tab.w.min((room - left - right).max(least));
        Squeeze {
            tab: Span { w, ..tab },
            by: tab.w - w,
        }
    }
}
