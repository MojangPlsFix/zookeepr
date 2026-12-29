//! Projects and worktrees are dragged into order (AC-TREE-27): the row's name goes along with the pointer, and a line shows
//! where the row lands. Where that is decides `vm/tree/places.rs`.

use gpui::{Div, DragMoveEvent, Stateful};

use super::*;
use crate::vm::tree::Landing;

/// How near to an end of the list the pointer makes it scroll, and by how much a frame.
const EDGE: f32 = 16.0;
const STEP: f32 = 4.0;
/// How far from the pointer the name stands.
const NAME_OFFSET: f32 = 12.0;

/// What is dragged, for GPUI: the view knows which row.
struct DraggedRow;

/// The name beside the pointer.
pub(crate) struct DraggedName(pub(crate) SharedString);

impl Render for DraggedName {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let zoom = UiZoom::get(cx);
        div().pl(px(NAME_OFFSET)).child(
            div()
                .h(px(zoom.scaled(ROW_HEIGHT)))
                .px(px(SIDE_PADDING))
                .flex()
                .items_center()
                .whitespace_nowrap()
                .font(ui_font(ROW_WEIGHT))
                .text_size(px(zoom.scaled(ROW_TEXT_SIZE)))
                .text_color(theme::FG_STRONG)
                .bg(theme::FILL_SELECTED)
                .border(theme::hairline(window))
                .border_color(theme::LINE_STRONG)
                .child(self.0.clone()),
        )
    }
}

/// The line at `y` of its list where a dragged row lands.
pub(crate) fn landing_line(y: f32, window: &Window) -> Div {
    div()
        .absolute()
        .top(px(y))
        .left(px(INDENT_BASE))
        .right(px(PADDING_RIGHT))
        .h(theme::hairline(window))
        .bg(theme::FG)
}

/// The running drag.
pub(super) struct Dragging {
    key: RowKey,
    /// The pointer's distance from the top of the list on screen, once it moved in it.
    y: Option<f32>,
}

impl ProjectsView {
    /// Makes the row `body` of `key` one that can be dragged, if it can.
    pub(super) fn draggable(&self, body: Stateful<Div>, key: &RowKey, name: &str, cx: &Context<Self>) -> Stateful<Div> {
        if !self.tree.draggable(key) {
            return body;
        }
        let (key, name, view) = (key.clone(), SharedString::from(name.to_owned()), cx.weak_entity());
        body.on_drag(DraggedRow, move |_, _, _, cx| {
            // The list may be gone; then nothing moves.
            let _ = view.update(cx, |this, cx| {
                this.dragging = Some(Dragging {
                    key: key.clone(),
                    y: None,
                });
                cx.notify();
            });
            cx.new(|_| DraggedName(name.clone()))
        })
    }

    /// The list `body` follows a drag, and the row lands where it is let go in it.
    pub(super) fn drop_target(body: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        body.on_drag_move::<DraggedRow>(cx.listener(|this, event: &DragMoveEvent<DraggedRow>, _, cx| {
            if let Some(dragging) = &mut this.dragging {
                dragging.y = Some(f32::from(event.event.position.y - event.bounds.origin.y));
                cx.notify();
            }
        }))
        .on_drop(cx.listener(|this, _: &DraggedRow, _, cx| {
            if let Some(landing) = this.landing(cx) {
                cx.emit(ProjectsEvent::Reorder(landing.reorder));
            }
            this.dragging = None;
            cx.notify();
        }))
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                if this.dragging.take().is_some() {
                    cx.notify();
                }
            }),
        )
    }

    fn landing(&self, cx: &gpui::App) -> Option<Landing> {
        let dragging = self.dragging.as_ref()?;
        let row = UiZoom::get(cx).scaled(ROW_HEIGHT);
        let scrolled = f32::from(-self.scroll.0.borrow().base_handle.offset().y);
        self.tree.landing(&dragging.key, (dragging.y? + scrolled) / row)
    }

    /// The line where the dragged row lands. At an end of a list that goes on it scrolls.
    pub(super) fn landing_line(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let y = self.dragging.as_ref()?.y?;
        let handle = self.scroll.0.borrow().base_handle.clone();
        let (height, before) = (f32::from(handle.bounds().size.height), handle.offset());
        let step = if y < EDGE {
            STEP
        } else if y > height - EDGE {
            -STEP
        } else {
            0.0
        };
        let to = (f32::from(before.y) + step).clamp(-f32::from(handle.max_offset().y), 0.0);
        if to != f32::from(before.y) {
            handle.set_offset(gpui::point(before.x, px(to)));
            window.request_animation_frame();
        }
        let landing = self.landing(cx)?;
        let row = UiZoom::get(cx).scaled(ROW_HEIGHT);
        let line = landing_line(landing.row as f32 * row + to, window);
        Some(ui_id(line, "panel.tree.landing").into_any_element())
    }
}
