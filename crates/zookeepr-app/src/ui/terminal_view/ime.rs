//! The terminal view's [`EntityInputHandler`]: committed text and the IME preedit.
//!
//! Derived from herdr-app src/terminal.rs (the `EntityInputHandler` impl), Apache-2.0; modified (see
//! `ui/terminal_view.rs`).

use crate::ui::press;
use gpui::{Bounds, ClipboardItem, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window, point};

use super::{TerminalView, report};
use crate::vm::input_hold::HeldInput;

impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        range: std::ops::Range<usize>,
        adjusted: &mut Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let units: Vec<u16> = self.marked.as_deref().unwrap_or_default().encode_utf16().collect();
        let range = range.start.min(units.len())..range.end.min(units.len());
        let text = String::from_utf16_lossy(units.get(range.clone())?);
        *adjusted = Some(range);
        Some(text)
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let len = self.marked.as_deref().map_or(0, |m| m.encode_utf16().count());
        Some(UTF16Selection {
            range: len..len,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<std::ops::Range<usize>> {
        self.marked.as_deref().map(|m| 0..m.encode_utf16().count())
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(target) = self.text_target(window, cx) {
            if let Some(owner) = target {
                owner.update(cx, |v, cx| v.unmark_text(window, cx));
            }
            return;
        }
        self.marked = None;
        cx.notify();
    }

    fn paste(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(target) = self.text_target(window, cx) {
            if let Some(owner) = target {
                owner.update(cx, |v, cx| EntityInputHandler::paste(v, item, window, cx));
            }
            return;
        }
        self.paste_item(&item, cx);
    }

    /// An IME commit (or a key's text the key handler left to the platform): typed into the program.
    fn replace_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The terminal ignores ranges: the text goes where the cursor is.
        if let Some(target) = self.text_target(window, cx) {
            if let Some(owner) = target {
                owner.update(cx, |v, cx| v.replace_text_in_range(None, text, window, cx));
            }
            return;
        }
        press::composed(cx);
        if self.marked.take().is_some() {
            cx.notify();
        }
        if !self.strays(cx) && self.input_hold.admit(HeldInput::Text(text.to_owned())).is_some() {
            report(self.send_typed(text.as_bytes(), cx));
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: Option<std::ops::Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(target) = self.text_target(window, cx) {
            if let Some(owner) = target {
                owner.update(cx, |v, cx| {
                    v.replace_and_mark_text_in_range(None, text, None, window, cx)
                });
            }
            return;
        }
        press::composed(cx);
        self.marked = (!text.is_empty()).then(|| text.to_owned());
        cx.notify();
    }

    /// The cursor cell, so the platform puts its candidate window there.
    fn bounds_for_range(
        &mut self,
        range: std::ops::Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let c = self.cells?;
        let (x, y) = self.term.cursor().ok()?;
        let cell = c.grid.cell;
        let at = self.origin
            + point(
                cell.width * (f32::from(x) + range.start as f32),
                cell.height * f32::from(y),
            );
        Some(Bounds::new(at, cell))
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}
