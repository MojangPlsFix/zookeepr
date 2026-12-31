//! The text below the name of a variable or a program: its label, one line or a field of several that wraps and scrolls, what is
//! wrong with it, and a note.

use gpui::{Div, point, prelude::FluentBuilder as _};

use super::*;
use crate::ui::text_input::measure;
use crate::vm::settings::sheet::{HIDDEN, spelled_out};
use crate::vm::text_edit::scroll_for_caret;

/// `metrics.modal.second_*`: the lines of a value one sees.
const LINES: f32 = 5.0;
const LINE: f32 = 20.0;
const LABEL_LINE: f32 = 16.0;
const MARGIN_TOP: f32 = 12.0;
const INSET_X: f32 = 8.0;
const INSET_Y: f32 = 4.0;

pub(super) fn input(edit: &Edit, cx: &mut Context<EditModal>) -> Entity<TextInput> {
    let second = edit.second();
    let (name, lines) = second.map_or(("", false), |second| (second.label, second.lines));
    cx.new(|cx| {
        let input = TextInput::new("", TextInputStyle::field(), cx).named(name);
        if lines { input.with_lines() } else { input }
    })
}

pub(super) fn read_only(d: Div, text: &str) -> Div {
    d.text_color(theme::MUTED).truncate().child(spelled_out(text, false))
}

fn small(text: impl Into<SharedString>, ink: Color) -> Div {
    div()
        .text_size(px(SMALL_SIZE))
        .line_height(px(LABEL_LINE))
        .text_color(ink)
        .child(text.into())
}

impl EditModal {
    /// The field holds the text; one that can only be read stays out of it, as it would be changed there.
    pub(super) fn sync_second(&self, window: &Window, cx: &mut Context<Self>) {
        let Some(second) = self.edit.second().filter(|second| !second.fixed) else {
            return;
        };
        if self.second.read(cx).text() != second.now.reveal() {
            let text = second.now.reveal().to_owned();
            self.second.update(cx, |input, cx| input.set_text(&text, window, cx));
        }
    }

    pub(super) fn name_label(&self) -> Option<Div> {
        let label = self.edit.second()?.name_label?;
        Some(small(label, theme::MUTED))
    }

    /// The lines `text` takes in the field of the value.
    fn rows(text: &str, window: &Window) -> f32 {
        let room = WIDTH.min(f32::from(window.viewport_size().width) - 2.0 * PADDING);
        let width = room - 2.0 * (PADDING + INSET_X + theme::HAIRLINE);
        measure(text, &ui_font(400), TEXT_SIZE, width, window) as f32
    }

    /// Another place of the caret is brought into view.
    fn follow_caret(&mut self, window: &Window, cx: &gpui::App) {
        let input = self.second.read(cx);
        let caret = (input.edit().cursor(), input.text().len());
        if std::mem::replace(&mut self.caret, caret) == caret {
            return;
        }
        let above = input.text().get(..caret.0).unwrap_or_default();
        let at = scroll_for_caret(
            -f32::from(self.second_scroll.offset().y),
            (Self::rows(above, window) - 1.0) * LINE,
            LINE,
            LINES * LINE,
            (Self::rows(input.text(), window) - 1.0) * LINE,
        );
        self.second_scroll.set_offset(point(px(0.0), px(-at)));
    }

    pub(super) fn second_field(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.edit.second()?;
        let focused = self.edit.focus() == Stop::Second && self.second.focus_handle(cx).is_focused(window);
        let hides = self.edit.hides() && !focused;
        self.second.update(cx, |input, _| input.cover(hides.then_some(HIDDEN)));
        if focused {
            self.follow_caret(window, cx);
        }
        let second = self.edit.second()?;
        let line = match (&second.error, focused) {
            (Some(_), _) => theme::ERROR.color,
            (None, true) => theme::FG,
            (None, false) => theme::LINE,
        };
        let text = if hides && !second.now.reveal().is_empty() {
            HIDDEN.to_owned()
        } else {
            spelled_out(second.now.reveal(), second.lines)
        };
        let height = Self::rows(&text, window).max(LINES) * LINE;
        let inside = if second.fixed {
            div()
                .id("modal.second.text")
                .role(Role::Label)
                .aria_label(second.label)
                .aria_value(text.clone())
                .text_color(theme::MUTED)
                .child(text)
        } else {
            div().id("modal.second.input").child(self.second.clone())
        };
        let field = div().id("modal.second").relative().when(!second.fixed, |d| {
            d.on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.field_clicked(Stop::Second, window, cx)),
            )
        });
        let field = if second.lines {
            let scrolled = div()
                .id("modal.second.scroll")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.second_scroll)
                .px(px(INSET_X))
                .py(px(INSET_Y))
                .line_height(px(LINE))
                .child(ui_id(inside.flex_none().w_full().h(px(height)), "modal.second.input"));
            field
                .mt(px(ERROR_PADDING_TOP))
                .h(px(LINES * LINE + 2.0 * (INSET_Y + theme::HAIRLINE)))
                .rounded(px(theme::RADIUS_MAX))
                .child(scrolled)
                .child(scrollbar("modal.second.scrollbar", &self.second_scroll))
                .hairline_frame(line, window)
        } else {
            field
                .h(px(FIELD_HEIGHT))
                .flex()
                .items_center()
                .child(inside.flex_1().min_w_0().when(second.fixed, |d| d.truncate()))
                .hairlines(theme::Sides::BOTTOM, line, window)
        };
        let error = second.error.clone().map(|why| {
            let line = small(why, theme::ERROR.color).pt(px(ERROR_PADDING_TOP));
            ui_id(line, "modal.second.error")
        });
        let note = small(second.note.clone(), theme::MUTED).pt(px(ERROR_PADDING_TOP));
        let all = div()
            .mt(px(MARGIN_TOP))
            .child(small(second.label, theme::MUTED))
            .child(ui_focus_id(field, "modal.second", focused))
            .children(error)
            .child(ui_id(note, "modal.second.note"));
        Some(all.into_any_element())
    }
}
