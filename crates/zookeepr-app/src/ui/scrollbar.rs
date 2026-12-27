//! The overlay scrollbar of a scrollable list (`vm::scrollbar`, ui-spec `[metrics.scrollbar]`): an element placed
//! after the list's scroll container, in the same frame reading the bounds and range that container just laid out,
//! so the thumb never lags a frame. It takes no room in the layout. The thumb is `line_strong` at rest and `muted`
//! while hovered or dragged; nothing else is drawn (no track fill, no arrows). It changes only on input: a drag, a
//! press on the track, the wheel (which redraws the list's view), or the pointer entering or leaving the thumb. No
//! timer runs.

use std::{cell::Cell, panic::Location, rc::Rc};

use gpui::{
    App, Bounds, DispatchPhase, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ScrollHandle, SharedString, Style,
    Window, fill, point, px, size,
};

use crate::ui::{test_ids, theme};
use crate::vm::scrollbar::{Grab, INSET, Scroll, THUMB_WIDTH, TRACK_WIDTH};

/// What a scrollbar belongs to: where it is and how far it is scrolled, as the frame just laid it out.
pub trait Scrolled: Clone + 'static {
    fn viewport(&self) -> Bounds<Pixels>;
    fn max(&self) -> f32;
    fn offset(&self) -> f32;
    fn scroll_to(&self, offset: f32);
}

impl Scrolled for ScrollHandle {
    fn viewport(&self) -> Bounds<Pixels> {
        self.bounds()
    }

    fn max(&self) -> f32 {
        f32::from(self.max_offset().y)
    }

    fn offset(&self) -> f32 {
        -f32::from(ScrollHandle::offset(self).y)
    }

    fn scroll_to(&self, offset: f32) {
        self.set_offset(point(ScrollHandle::offset(self).x, px(-offset)));
    }
}

/// The scrollbar of what `handle` scrolls; `id` names it (the thumb records as `<id>.thumb`).
pub fn scrollbar<H: Scrolled>(id: impl Into<SharedString>, handle: &H) -> Scrollbar<H> {
    Scrollbar {
        id: id.into(),
        handle: handle.clone(),
    }
}

pub struct Scrollbar<H> {
    id: SharedString,
    handle: H,
}

/// The drag in progress, kept across frames.
type DragState = Rc<Cell<Option<Grab>>>;

pub struct Laid {
    viewport: Bounds<Pixels>,
    scroll: Scroll,
    thumb: Bounds<Pixels>,
    track: Hitbox,
    over_thumb: Hitbox,
    drag: DragState,
}

impl<H: Scrolled> Element for Scrollbar<H> {
    type RequestLayoutState = ();
    type PrepaintState = Option<Laid>;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name(self.id.clone()))
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        // Out of the flow and empty: the list's layout is the same with or without it.
        let style = Style {
            position: gpui::Position::Absolute,
            size: size(px(0.0).into(), px(0.0).into()),
            ..Style::default()
        };
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Laid> {
        let viewport = self.handle.viewport();
        let scroll = Scroll {
            viewport: f32::from(viewport.size.height),
            max: self.handle.max(),
            offset: self.handle.offset(),
        };
        let id = id?;
        let drag = window.with_element_state(id, |state: Option<DragState>, _| {
            let state = state.unwrap_or_default();
            (state.clone(), state)
        });
        let Some(thumb) = scroll.thumb() else {
            drag.set(None);
            return None;
        };
        let right = viewport.right();
        let track = Bounds::new(
            point(right - px(TRACK_WIDTH), viewport.top()),
            size(px(TRACK_WIDTH), viewport.size.height),
        );
        let thumb = Bounds::new(
            point(right - px(INSET + THUMB_WIDTH), viewport.top() + px(thumb.top)),
            size(px(THUMB_WIDTH), px(thumb.len)),
        );
        test_ids::record(cx, window, format!("{}.thumb", self.id), thumb);
        // The track takes the pointer from the rows under it, but not the wheel.
        let track_hit = window.insert_hitbox(track, HitboxBehavior::BlockMouseExceptScroll);
        let thumb_hit = window.insert_hitbox(
            Bounds::new(
                point(track.left(), thumb.top()),
                size(track.size.width, thumb.size.height),
            ),
            HitboxBehavior::Normal,
        );
        Some(Laid {
            viewport,
            scroll,
            thumb,
            track: track_hit,
            over_thumb: thumb_hit,
            drag,
        })
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        laid: &mut Option<Laid>,
        window: &mut Window,
        _cx: &mut App,
    ) {
        let Some(laid) = laid.take() else { return };
        let hovered = laid.over_thumb.is_hovered(window);
        let lit = hovered || laid.drag.get().is_some();
        let ink = if lit { theme::MUTED } else { theme::LINE_STRONG };
        window.paint_quad(fill(laid.thumb, ink));

        let (top, scroll) = (laid.viewport.top(), laid.scroll);
        let y = move |at: gpui::Point<Pixels>| f32::from(at.y - top);
        let (handle, drag, track, over_thumb) = (self.handle.clone(), laid.drag, laid.track, laid.over_thumb);
        let scroll_to = move |handle: &H, offset: f32, window: &mut Window| {
            handle.scroll_to(offset);
            window.refresh();
        };
        // In the capture phase: a press on the track is the scrollbar's even where a later element without its own
        // hit blocking lies over it (the panel edge's resize band reaches `resize_hit` px into the panel).
        window.on_mouse_event({
            let (handle, drag) = (handle.clone(), drag.clone());
            move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || event.button != MouseButton::Left || !track.is_hovered(window) {
                    return;
                }
                cx.stop_propagation();
                let at = y(event.position);
                match Grab::press(scroll, at) {
                    Some(grab) => {
                        drag.set(Some(grab));
                        window.refresh();
                    }
                    None => scroll_to(&handle, scroll.page_towards(at), window),
                }
            }
        });
        window.on_mouse_event({
            let drag = drag.clone();
            move |event: &MouseMoveEvent, phase, window, _| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                match drag.get() {
                    Some(grab) if event.pressed_button == Some(MouseButton::Left) => {
                        scroll_to(&handle, grab.moved(scroll, y(event.position)), window);
                    }
                    Some(_) => {
                        // The release happened where no event reached us.
                        drag.set(None);
                        window.refresh();
                    }
                    None if over_thumb.is_hovered(window) != hovered => window.refresh(),
                    None => {}
                }
            }
        });
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, _| {
            if phase == DispatchPhase::Bubble && event.button == MouseButton::Left && drag.take().is_some() {
                window.refresh();
            }
        });
    }
}
