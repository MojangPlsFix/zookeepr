//! The terminal zoom pill (user, 2026-12-17; `vm::zoom_indicator`): `Zoom 120%` centred at the top of the terminal
//! area for `motion.zoom_pill_ms` after every change of the terminal level (chord, `Ctrl+wheel`, palette). One
//! one-shot timer ends it and each change re-arms it; nothing is armed while no pill shows. The pill comes in with
//! the open slide, which reduced motion drops: the pill itself still shows.

use std::time::Duration;

use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, Task, Window, div, px};

use super::{RootView, UiZoom};
use crate::ui::theme::Hairlines as _;
use crate::ui::{
    fonts::ui_font,
    motion::{Slide, open_offset},
    test_ids::ui_id,
    theme,
};
use crate::vm::metrics::ZoomStep;
use crate::vm::motion::OPEN_SLIDE_MS;
use crate::vm::tabs::TITLE_SIZE;
use crate::vm::zoom_indicator::{PILL_MS, PILL_PADDING_X, PILL_PADDING_Y, PILL_TOP, pill_text};

/// The showing pill: its level, the slide it came in with and the timer that ends it.
pub(super) struct ZoomPill {
    step: ZoomStep,
    slide: Option<Slide>,
    _timer: Task<()>,
}

impl RootView {
    /// Shows the pill for `step` and (re-)arms its timer; a pill already showing keeps its slide.
    pub(super) fn show_zoom_pill(&mut self, step: ZoomStep, cx: &mut Context<Self>) {
        let slide = match self.zoom_pill.take() {
            Some(pill) => pill.slide,
            None => Slide::start(OPEN_SLIDE_MS, cx),
        };
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(PILL_MS)).await;
            let _ = this.update(cx, |this, cx| {
                this.zoom_pill = None;
                cx.notify();
            });
        });
        self.zoom_pill = Some(ZoomPill {
            step,
            slide,
            _timer: timer,
        });
    }

    /// The pill (`term.zoom_pill`) as a child of the terminal area, while it shows.
    pub(super) fn zoom_pill(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let pill = self.zoom_pill.as_ref()?;
        let top = PILL_TOP - open_offset(pill.slide.as_ref(), cx);
        Some(
            div()
                .absolute()
                .top(px(top))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(ui_id(
                    div()
                        .relative()
                        .px(px(PILL_PADDING_X))
                        .py(px(PILL_PADDING_Y))
                        .bg(theme::BG)
                        .rounded(px(theme::RADIUS_MAX))
                        .whitespace_nowrap()
                        .font(ui_font(400))
                        .text_size(UiZoom::px(cx, TITLE_SIZE))
                        .text_color(theme::FG)
                        .child(pill_text(pill.step))
                        .hairline_frame(theme::LINE_STRONG, window),
                    "term.zoom_pill",
                ))
                .into_any_element(),
        )
    }
}
