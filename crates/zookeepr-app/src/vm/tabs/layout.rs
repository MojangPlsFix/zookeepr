//! The strip's layout for a width (AC-TABS-07, AC-TABS-22, AC-TABS-26, AC-TABS-27): label, tabs, `+`, the drag gap,
//! the zoom label and the caption buttons.

use zookeepr_proto::model::LineCount;

use super::*;
use crate::icons::Icon;

/// The tab of a file or the changes. It is none of a core's terminals, and always the last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StripPage {
    pub title: String,
    pub icon: Icon,
    /// It is the tab in front.
    pub shown: bool,
}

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
    /// The width of the tab that shows a file or the changes.
    pub page: Option<f32>,
    /// The width of the sidebar's button with its numbers, and without.
    pub button: Option<(f32, f32)>,
    /// The strip goes on over the open sidebar, whose head takes this much of its right end.
    pub sidebar: f32,
}

/// Everything [`StripLayout`] needs besides the width, so a view can lay out once its width is known.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutInput {
    pub chrome: Chrome,
    /// `tabs.add` takes its square (see [`StripInput::add`]).
    pub add: bool,
    pub label_width: Option<f32>,
    /// The terminal zoom label's width, while it shows (`vm::zoom_indicator`).
    pub zoom_width: Option<f32>,
    pub files: Files,
    /// Total width of the tabs.
    pub content: f32,
    /// The active tab and its span in content coordinates.
    pub active: Option<(String, Span)>,
    pub edges: Edges,
}

/// The strip's regions for one width, strip-relative logical px.
#[derive(Clone, Debug, PartialEq)]
pub struct StripLayout {
    pub label: Option<Span>,
    /// The clipped window onto the tabs; as wide as the tabs until they overflow.
    pub viewport: Span,
    /// The tabs' scroll offset inside the viewport.
    pub offset: f32,
    /// The numbers of the tabs out of sight, over the viewport's ends.
    pub more: [Option<More>; 2],
    /// The tab that shows a file or the changes, after the terminals'.
    pub page: Option<Span>,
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
        strip_x - self.viewport.x + self.offset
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
    /// [`MIN_DRAG_GAP`] free with custom chrome), `+` right after it, the drag gap, caption buttons at the end. The
    /// caption buttons always end at the strip's right edge (AC-TABS-27): in a narrow strip the zoom label gives
    /// way first, then the collapsed-panel label, then the tabs. The sidebar's button drops its numbers and then goes
    /// before any of them.
    pub fn layout(&self, width: f32, scroll: &mut Scroll) -> StripLayout {
        let caption_width = if self.chrome.caption_buttons() {
            3.0 * CAPTION_BUTTON_WIDTH
        } else {
            0.0
        };
        let min_drag = if self.chrome.caption_buttons() {
            MIN_DRAG_GAP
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
        let least = add_width + min_drag + one_tab + self.files.page.map_or(0.0, |w| w.min(TAB_MIN_WIDTH));
        let others = self.label_width.unwrap_or(0.0) + self.zoom_width.unwrap_or(0.0);
        let button = self.files.button.and_then(|(full, icon)| {
            let spare = end - least - others;
            let (w, numbers) = if spare >= full { (full, true) } else { (icon, false) };
            (spare >= w).then_some((Span { x: end - w, w }, numbers))
        });
        let end = button.map_or(end, |(span, _)| span.x);
        let spare = (end - least).max(0.0);
        let label = self.label_width.map(|w| Span {
            x: 0.0,
            w: w.min(spare),
        });
        let start = label.map_or(0.0, Span::right);
        let zoom_width = self.zoom_width.map(|w| w.min(spare - start));
        let room = (end - start - add_width - min_drag - zoom_width.unwrap_or(0.0)).max(0.0);
        let page_width = self
            .files
            .page
            .map(|w| w.min((room - one_tab).max(TAB_MIN_WIDTH)).min(room));
        let room = room - page_width.unwrap_or(0.0);
        let viewport = Span {
            x: start,
            w: self.content.min(room),
        };
        let page = page_width.map(|w| Span { x: viewport.right(), w });
        let add = Span {
            x: page.map_or(viewport.right(), Span::right),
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
        let active = self.active.as_ref().map(|(id, span)| (id.as_str(), *span));
        let pad = self.edges.pad(viewport.w, self.content);
        let offset = scroll.fit(viewport.w, self.content, pad, active);
        StripLayout {
            label,
            viewport,
            offset,
            more: self.edges.numbers(viewport, offset, self.content),
            page,
            add,
            drag,
            zoom,
            button,
            caption,
        }
    }
}
