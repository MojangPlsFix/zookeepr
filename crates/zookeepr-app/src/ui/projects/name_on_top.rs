//! The project's name stays on top of the list while its rows scroll by (AC-TREE-26): its own row, drawn over the first
//! ones, with all it does. The next project pushes it away.

use gpui::{App, Bounds, Entity, Pixels, Point, UniformListDecoration};

use super::*;
use crate::ui::theme::Hairlines as _;

/// Draws the project row over the list; made for each frame.
pub(super) struct NameOnTop(pub(super) Entity<ProjectsView>);

impl UniformListDecoration for NameOnTop {
    fn compute(
        &self,
        visible: Range<usize>,
        list: Bounds<Pixels>,
        scroll_offset: Point<Pixels>,
        row_height: Pixels,
        _: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let row = self.0.update(cx, |view, cx| {
            view.keep_in_sight(list.size.height, scroll_offset.y, row_height, window);
            view.name_on_top(visible.start, scroll_offset.y, row_height, window, cx)
        });
        // The layer scrolls with the list.
        div().size_full().relative().children(row).into_any_element()
    }
}

impl ProjectsView {
    /// The project row that stands on top while row `first` is the first one on screen; `None` while the list stands at its
    /// start.
    pub(super) fn on_top(&self, first: usize) -> Option<usize> {
        let scrolled = f32::from(-self.scroll.0.borrow().base_handle.offset().y);
        self.tree.project_row(first).filter(|_| scrolled > 0.0)
    }

    fn name_on_top(
        &mut self,
        first: usize,
        offset: Pixels,
        height: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let at = self.on_top(first)?;
        let top = -offset;
        let pushed = self
            .tree
            .next_project_row(first)
            .map_or(top, |next| top.min(height * (next as f32 - 1.0)));
        let row = self.draw(at, window, cx)?;
        let row = div()
            .absolute()
            .top(pushed)
            .left_0()
            .right_0()
            .h(height)
            .bg(theme::BG)
            .block_mouse_except_scroll()
            .child(row)
            .hairlines(theme::Sides::BOTTOM, theme::LINE, window);
        Some(ui_id(row, "panel.tree.on_top").into_any_element())
    }

    /// Scrolls row `index` into view, clear of the project's name on top of the list.
    pub(super) fn reveal(&self, index: usize) {
        let covered = usize::from(self.tree.project_row(index) != Some(index));
        self.scroll
            .scroll_to_item_with_offset(index, ScrollStrategy::Nearest, covered);
    }
}
