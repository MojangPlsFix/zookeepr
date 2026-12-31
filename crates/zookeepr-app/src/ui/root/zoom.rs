//! The pill centred at the top of the terminal area for `motion.zoom_pill_ms`: `Zoom 120%` after every change of the
//! terminal level (chord, `Ctrl+wheel`, palette; user, 2026-12-17; `vm::zoom_indicator`), and `Copied` (AC-TERM-35). One
//! one-shot timer ends it and each change re-arms it; nothing is armed while no pill shows. The pill comes in with
//! the open slide, which reduced motion drops: the pill itself still shows.

use std::time::Duration;

use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _, SharedString, Styled as _, Task, Window, div, px,
};

use super::front::ByItself as _;
use super::{RootView, UiZoom};
use crate::ui::clipboard;
use crate::ui::theme::Hairlines as _;
use crate::ui::{
    fonts::ui_font,
    motion::{Slide, open_offset},
    test_ids::ui_id,
    theme,
};
use crate::vm::about::COPIED;
use crate::vm::clipboard::NOT_COPIED;
use crate::vm::metrics::ZoomStep;
use crate::vm::motion::OPEN_SLIDE_MS;
use crate::vm::notice::NoticeKind;
use crate::vm::tabs::TITLE_SIZE;
use crate::vm::zoom_indicator::{PILL_MS, PILL_PADDING_X, PILL_PADDING_Y, PILL_TOP, pill_text};

/// The showing pill: its text, the slide it came in with and the timer that ends it.
pub(super) struct Pill {
    id: &'static str,
    text: SharedString,
    slide: Option<Slide>,
    _timer: Task<()>,
}

impl RootView {
    pub(super) fn show_zoom_pill(&mut self, step: ZoomStep, cx: &mut Context<Self>) {
        self.show_pill("term.zoom_pill", pill_text(step).into(), cx);
    }

    /// Everything the window copies for the user goes to the clipboard here, or says [`Self::tell_copied`] itself.
    pub(super) fn copy_text(&mut self, text: String, cx: &mut Context<Self>) {
        let done = clipboard::copy(text, cx);
        self.tell_copied(done, cx);
    }

    /// What the user copied is on the clipboard, or not: then nothing says that it is.
    pub(super) fn tell_copied(&mut self, done: bool, cx: &mut Context<Self>) {
        if done {
            self.show_pill("term.copied", COPIED.into(), cx);
        } else {
            self.paste_notice(NoticeKind::Error, NOT_COPIED.to_owned(), cx);
        }
    }

    /// Shows `text` and (re-)arms the timer; a pill already showing keeps its slide.
    fn show_pill(&mut self, id: &'static str, text: SharedString, cx: &mut Context<Self>) {
        let slide = match self.pill.take() {
            Some(pill) => pill.slide,
            None => Slide::start(OPEN_SLIDE_MS, cx),
        };
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(PILL_MS)).await;
            let _ = this.by_itself(cx, |this, cx| {
                this.pill = None;
                cx.notify();
            });
        });
        self.pill = Some(Pill {
            id,
            text,
            slide,
            _timer: timer,
        });
        cx.notify();
    }

    /// The pill while it shows: a child of the terminal area, or of the window (`over`) while something covers it.
    pub(super) fn pill(&self, over: bool, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let pill = self.pill.as_ref().filter(|_| self.covered() == over)?;
        if let Some(slide) = &pill.slide {
            slide.follow(window, cx);
        }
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
                        .child(pill.text.clone())
                        .hairline_frame(theme::LINE_STRONG, window),
                    pill.id,
                ))
                .into_any_element(),
        )
    }
}
