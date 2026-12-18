//! The strip's layout for a width (AC-TABS-07, AC-TABS-22, AC-TABS-26, AC-TABS-27): label, tabs, `+`, the drag gap,
//! the zoom label and the caption buttons.

use super::*;

/// Everything [`StripLayout`] needs besides the width, so a view can lay out once its width is known.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutInput {
    pub chrome: Chrome,
    /// `tabs.add` takes its square (see [`StripInput::add`]).
    pub add: bool,
    pub label_width: Option<f32>,
    /// The terminal zoom label's width, while it shows (`vm::zoom_indicator`).
    pub zoom_width: Option<f32>,
    /// Total width of the tabs.
    pub content: f32,
    /// The active tab and its span in content coordinates.
    pub active: Option<(String, Span)>,
}

impl LayoutInput {
    /// Lays the strip out in `width` and fits `scroll`: label, viewport (shrinks once tabs overflow, keeping
    /// [`MIN_DRAG_GAP`] free with custom chrome), `+` right after it, the drag gap, caption buttons at the end. The
    /// caption buttons always end at the strip's right edge (AC-TABS-27): in a narrow strip the zoom label gives
    /// way first, then the collapsed-panel label, then the tabs.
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
        // The collapsed-panel label, then the zoom label, take what is left once the drag gap, `+` and one tab at its
        // minimum width have theirs (AC-TABS-27): in a narrow strip the zoom label gives way first, then the label.
        let one_tab = self.content.min(TAB_MIN_WIDTH);
        let spare = (caption_x - add_width - min_drag - one_tab).max(0.0);
        let label = self.label_width.map(|w| Span {
            x: 0.0,
            w: w.min(spare),
        });
        let start = label.map_or(0.0, Span::right);
        let zoom_width = self.zoom_width.map(|w| w.min(spare - start));
        let room = (caption_x - start - add_width - min_drag - zoom_width.unwrap_or(0.0)).max(0.0);
        let viewport = Span {
            x: start,
            w: self.content.min(room),
        };
        let add = Span {
            x: viewport.right(),
            w: add_width,
        };
        let gap = (caption_x - add.right()).max(0.0);
        let zoom = zoom_width.map(|w| {
            let w = w.min(gap);
            Span { x: caption_x - w, w }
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
        let offset = scroll.fit(viewport.w, self.content, active);
        StripLayout {
            label,
            viewport,
            offset,
            add,
            drag,
            zoom,
            caption,
        }
    }
}
