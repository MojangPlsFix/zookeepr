//! Single-line text input with IME, selection and clipboard (M1.U18).
//!
//! Adapted from GPUI 0.3.0's `input` example (Apache-2.0). This file only translates GPUI events into
//! [`TextEdit`] calls and paints the result; every editing decision lives in `vm/text_edit.rs`.
//!
//! The field has no box of its own (R5, DD4): hosts draw the hairline. The caret is a steady 1 px bar that is
//! only painted while the field has focus (DD5, `motion.caret_blink = false`), and so is the selection.

use crate::ui::press;
use std::{ops::Range, rc::Rc};

use gpui::{
    Action, App, Bounds, ContentMask, Context, CursorStyle, DispatchPhase, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, Hsla, InspectorElementId,
    InteractiveElement as _, IntoElement, InvalidKeystrokeError, KeyBinding, KeyBindingContextPredicate, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, ParentElement as _, Pixels, Point, Render,
    Role, ShapedLine, SharedString, StatefulInteractiveElement as _, Style, Styled as _, TextAlign, TextRun,
    UTF16Selection, UnderlineStyle, Window, actions, div, fill, point, prelude::FluentBuilder as _, px, relative, size,
};

use crate::ui::{clipboard, theme};

use crate::vm::text_edit::{MASK, Motion, TextEdit, scroll_for_caret};
use zookeepr_proto::ssh_ask::Secret;

mod lines;
pub use lines::{Wrapped, measure};

/// Bytes a field for a secret holds before its buffer grows: more than `ssh` takes.
const SECRET_ROOM: usize = 1024;

/// Key context of the focused input; hosts bind their own keys (Enter, Escape) in an enclosing context.
pub const KEY_CONTEXT: &str = "TextInput";

actions!(
    text_input,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteWordRight,
        Left,
        Right,
        WordLeft,
        WordRight,
        Home,
        End,
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        SelectHome,
        SelectEnd,
        SelectAll,
        Paste,
        Cut,
        Copy,
    ]
);

/// The key table: `secondary` is Ctrl on Linux and Windows, Cmd on macOS.
fn bindings() -> [(&'static str, Box<dyn Action>); 23] {
    [
        ("backspace", Box::new(Backspace)),
        ("delete", Box::new(Delete)),
        ("secondary-backspace", Box::new(DeleteWordLeft)),
        ("secondary-delete", Box::new(DeleteWordRight)),
        ("left", Box::new(Left)),
        ("right", Box::new(Right)),
        ("secondary-left", Box::new(WordLeft)),
        ("secondary-right", Box::new(WordRight)),
        ("home", Box::new(Home)),
        ("end", Box::new(End)),
        ("shift-left", Box::new(SelectLeft)),
        ("shift-right", Box::new(SelectRight)),
        ("secondary-shift-left", Box::new(SelectWordLeft)),
        ("secondary-shift-right", Box::new(SelectWordRight)),
        ("shift-home", Box::new(SelectHome)),
        ("shift-end", Box::new(SelectEnd)),
        ("secondary-a", Box::new(SelectAll)),
        ("secondary-v", Box::new(Paste)),
        ("shift-insert", Box::new(Paste)),
        ("secondary-x", Box::new(Cut)),
        ("shift-delete", Box::new(Cut)),
        ("secondary-c", Box::new(Copy)),
        ("secondary-insert", Box::new(Copy)),
    ]
}

/// Registers the input's key bindings in [`KEY_CONTEXT`]. Fails only on an invalid keystroke in the table.
pub fn bind_keys(cx: &mut App) -> Result<(), InvalidKeystrokeError> {
    let context = KeyBindingContextPredicate::parse(KEY_CONTEXT).ok().map(Rc::new);
    let loaded = bindings()
        .into_iter()
        .map(|(keys, action)| KeyBinding::load(keys, action, context.clone(), false, None, cx))
        .collect::<Result<Vec<_>, _>>()?;
    cx.bind_keys(loaded);
    Ok(())
}

/// Colours and caret height of one input (ui-spec.toml `colors.*`, `metrics.caret_height_*`).
#[derive(Clone, Copy, Debug)]
pub struct TextInputStyle {
    pub text: Hsla,
    pub placeholder: Hsla,
    pub caret: Hsla,
    pub selection: Hsla,
    pub caret_height: Pixels,
}

impl TextInputStyle {
    fn with_caret_height(caret_height: f32) -> Self {
        Self {
            text: theme::FG_STRONG.into(),
            placeholder: theme::MUTED.into(),
            caret: theme::CARET.into(),
            selection: theme::INPUT_SELECTION.into(),
            caret_height: px(caret_height),
        }
    }

    /// Panel filter and modal fields: `metrics.caret_height_field` = 16.
    pub fn field() -> Self {
        Self::with_caret_height(16.0)
    }

    /// The palette query: `metrics.caret_height_palette` = 18.
    pub fn palette() -> Self {
        Self::with_caret_height(18.0)
    }
}

/// Emitted to hosts that observe the input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextInputEvent {
    /// The text changed (typing, paste, cut, delete, IME commit or composition update, `set_text`).
    Changed,
}

pub struct TextInput {
    focus_handle: FocusHandle,
    edit: TextEdit,
    placeholder: SharedString,
    /// The accessible name (AC-A11Y-08); the placeholder stands in without one.
    name: Option<SharedString>,
    style: TextInputStyle,
    /// Horizontal scroll of the text inside the field, set at paint to keep the caret visible.
    scroll_x: Pixels,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    /// Its text wraps and has line breaks, shaped as it was painted last.
    wrapped: Option<Wrapped>,
    /// The text is a secret: bullets stand for it on the screen, for assistive technology and the input method, and it is
    /// never copied.
    masked: bool,
    /// Stands for the text, on the screen and for assistive technology, until the field has the focus.
    cover: Option<&'static str>,
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl Drop for TextInput {
    fn drop(&mut self) {
        if self.masked {
            drop(Secret::new(self.edit.take()));
        }
    }
}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, style: TextInputStyle, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            edit: TextEdit::default(),
            placeholder: placeholder.into(),
            name: None,
            style,
            scroll_x: px(0.0),
            last_layout: None,
            last_bounds: None,
            is_selecting: false,
            wrapped: None,
            masked: false,
            cover: None,
        }
    }

    /// Covers the text with a word, or shows it. The host does so as the focus comes and goes, before it is drawn.
    pub fn cover(&mut self, with: Option<&'static str>) {
        self.cover = with;
    }

    /// The word in the place of the text.
    pub(super) fn covered(&self) -> Option<&'static str> {
        self.cover.filter(|_| !self.edit.is_empty())
    }

    /// Makes it a field for a secret.
    pub fn masked(mut self) -> Self {
        self.masked = true;
        self.edit = TextEdit::with_capacity(SECRET_ROOM);
        self
    }

    /// The text, which leaves the field empty.
    pub fn take(&mut self, cx: &mut Context<Self>) -> Secret {
        self.last_layout = None;
        cx.notify();
        Secret::new(self.edit.take())
    }

    /// What is drawn for the text.
    fn display(&self) -> SharedString {
        if let Some(cover) = self.covered() {
            cover.into()
        } else if self.masked {
            self.edit.masked().into()
        } else {
            SharedString::from(self.edit.content().to_owned())
        }
    }

    /// Where byte `offset` of the text is in [`TextInput::display`].
    fn shown_at(&self, offset: usize) -> usize {
        if self.masked {
            self.edit.to_masked(offset)
        } else {
            offset
        }
    }

    /// The byte of the text at `offset` of [`TextInput::display`].
    fn text_at(&self, offset: usize) -> usize {
        if self.masked {
            self.edit.from_masked(offset)
        } else {
            offset
        }
    }

    /// Names the field for assistive technology (`Name`, `Hex colour`).
    pub fn named(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Makes the field a stop of the chrome Tab cycle (the panel filter, AC-A11Y-04).
    pub fn tab_stop(mut self) -> Self {
        self.focus_handle = self.focus_handle.clone().tab_stop(true);
        self
    }

    pub fn text(&self) -> &str {
        self.edit.content()
    }

    /// The editing state (selection, composition) for hosts and tests.
    pub fn edit(&self) -> &TextEdit {
        &self.edit
    }

    /// Replaces the text from outside (reset, rename prefill); the caret goes to the end.
    pub fn set_text(&mut self, text: &str, window: &Window, cx: &mut Context<Self>) {
        let changed = self.edit.content() != text;
        self.edit.set_text(text);
        self.after_edit(changed, window, cx);
    }

    /// [`TextInput::set_text`] by a host without its window: for a field that no input method is writing in.
    pub fn fill(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.edit.content() != text {
            self.edit.set_text(text);
            cx.emit(TextInputEvent::Changed);
            cx.notify();
        }
    }

    /// Replaces the accessible name.
    pub fn set_name(&mut self, name: Option<String>) {
        self.name = name.map(SharedString::from);
    }

    /// Replaces the placeholder (a palette step that changes its prompt).
    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    /// Selects the whole text, as the rename modal does on open.
    pub fn select_all_text(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.edit.select_all();
        self.after_edit(false, window, cx);
    }

    fn after_edit(&mut self, content_changed: bool, window: &Window, cx: &mut Context<Self>) {
        if content_changed {
            window.notify_text_input_changed(&self.focus_handle);
            cx.emit(TextInputEvent::Changed);
        } else {
            window.notify_text_selection_changed(&self.focus_handle);
        }
        cx.notify();
    }

    fn motion(&mut self, motion: Motion, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        // The words of a secret show nowhere.
        let motion = match motion {
            Motion::WordLeft if self.masked => Motion::Home,
            Motion::WordRight if self.masked => Motion::End,
            motion => motion,
        };
        self.edit.move_cursor(motion, extend);
        self.after_edit(false, window, cx);
    }

    fn delete_with(&mut self, edit: impl FnOnce(&mut TextEdit) -> bool, window: &mut Window, cx: &mut Context<Self>) {
        let changed = edit(&mut self.edit);
        self.written(changed, window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let changed = self.edit.insert(&text);
            self.written(changed, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.masked
            && let Some(text) = self.edit.copy_text()
        {
            let _ = clipboard::copy(text, cx);
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.masked
            && let Some(text) = self.edit.cut()
        {
            let _ = clipboard::copy(text, cx);
            self.written(true, window, cx);
        }
    }

    /// He changed the text by a chord of the field, which nobody else hears.
    fn written(&mut self, changed: bool, window: &Window, cx: &mut Context<Self>) {
        if changed {
            press::composed(cx);
        }
        self.after_edit(changed, window, cx);
    }

    /// The byte offset under `at` of the window.
    fn index_at(&self, at: Point<Pixels>) -> usize {
        if let (Some(wrapped), Some(bounds)) = (&self.wrapped, &self.last_bounds) {
            return wrapped.index_at(at - bounds.origin);
        }
        let x = at.x;
        match (self.last_bounds.as_ref(), self.last_layout.as_ref()) {
            (Some(bounds), Some(line)) => self.text_at(line.closest_index_for_x(x - bounds.left() + self.scroll_x)),
            _ => 0,
        }
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        if self.covered().is_some() {
            // The place under the pointer is one in the word that covers the text.
            self.motion(Motion::End, false, window, cx);
            return;
        }
        let offset = self.index_at(event.position);
        match event.click_count {
            0 | 1 => {
                self.is_selecting = true;
                if event.modifiers.shift {
                    self.edit.select_to(offset);
                } else {
                    self.edit.move_to(offset);
                }
            }
            2 if !self.masked => self.edit.select_word_at(offset),
            _ => self.edit.select_all(),
        }
        self.after_edit(false, window, cx);
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            let offset = self.index_at(event.position);
            self.edit.select_to(offset);
            self.after_edit(false, window, cx);
        }
    }

    /// The shaped line when it still shows the current content.
    fn current_layout(&self) -> Option<&ShapedLine> {
        self.last_layout.as_ref().filter(|line| line.text == self.display())
    }

    /// Field-relative x of byte offset `offset`; zero for empty content.
    fn x_for_index(&self, offset: usize) -> Option<Pixels> {
        if self.edit.is_empty() {
            return Some(px(0.0));
        }
        Some(self.current_layout()?.x_for_index(self.shown_at(offset)) - self.scroll_x)
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        if self.covered().is_some() {
            return None;
        }
        let (text, actual) = self.edit.text_for_range_utf16(&range_utf16);
        actual_range.replace(actual);
        if self.masked {
            return Some(text.encode_utf16().map(|_| MASK).collect());
        }
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let (range, reversed) = self.edit.selection_utf16();
        Some(UTF16Selection { range, reversed })
    }

    fn set_selected_text_range(&mut self, range_utf16: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.edit.set_selection_utf16(&range_utf16);
        self.after_edit(false, window, cx);
    }

    fn text_length_utf16(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        Some(self.edit.len_utf16())
    }

    fn marked_text_range(&self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        self.edit.marked_utf16()
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit.unmark();
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        press::composed(cx);
        let changed = self.edit.replace_text_in_range(range_utf16, new_text);
        self.after_edit(changed, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        press::composed(cx);
        let changed = self
            .edit
            .replace_and_mark(range_utf16, new_text, new_selected_range_utf16);
        self.after_edit(changed, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.edit.range_from_utf16(&range_utf16);
        if let Some(wrapped) = &self.wrapped {
            return Some(wrapped.caret(range.start, bounds.origin));
        }
        let (start, end) = (self.x_for_index(range.start)?, self.x_for_index(range.end)?);
        Some(Bounds::from_corners(
            point(bounds.left() + start, bounds.top()),
            point(bounds.left() + end, bounds.bottom()),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let local = self.last_bounds?.localize(&point)?;
        if self.edit.is_empty() {
            return Some(0);
        }
        if let Some(wrapped) = &self.wrapped {
            return Some(self.edit.offset_to_utf16(wrapped.index_at(local)));
        }
        let line = self.current_layout()?;
        let utf8 = self.text_at(line.closest_index_for_x(local.x + self.scroll_x));
        Some(self.edit.offset_to_utf16(utf8))
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("text_input")
            .role(if self.masked {
                Role::PasswordInput
            } else {
                Role::TextInput
            })
            .aria_label(self.name.clone().unwrap_or_else(|| self.placeholder.clone()))
            .when(self.name.is_some(), |d| d.aria_placeholder(self.placeholder.clone()))
            .aria_value(self.display())
            .flex()
            .w_full()
            .min_w_0()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(|this, _: &Backspace, window, cx| {
                if this.text().is_empty() {
                    // Nothing to delete: whoever has the field may take the key.
                    cx.propagate();
                }
                this.delete_with(TextEdit::backspace, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Delete, window, cx| this.delete_with(TextEdit::delete, window, cx)))
            .on_action(cx.listener(|this, _: &DeleteWordLeft, window, cx| {
                this.delete_with(TextEdit::delete_word_left, window, cx)
            }))
            .on_action(cx.listener(|this, _: &DeleteWordRight, window, cx| {
                this.delete_with(TextEdit::delete_word_right, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Left, window, cx| this.motion(Motion::Left, false, window, cx)))
            .on_action(cx.listener(|this, _: &Right, window, cx| this.motion(Motion::Right, false, window, cx)))
            .on_action(cx.listener(|this, _: &WordLeft, window, cx| this.motion(Motion::WordLeft, false, window, cx)))
            .on_action(cx.listener(|this, _: &WordRight, window, cx| this.motion(Motion::WordRight, false, window, cx)))
            .on_action(cx.listener(|this, _: &Home, window, cx| this.line_end(false, false, window, cx)))
            .on_action(cx.listener(|this, _: &End, window, cx| this.line_end(true, false, window, cx)))
            .on_action(cx.listener(|this, _: &SelectLeft, window, cx| this.motion(Motion::Left, true, window, cx)))
            .on_action(cx.listener(|this, _: &SelectRight, window, cx| this.motion(Motion::Right, true, window, cx)))
            .on_action(
                cx.listener(|this, _: &SelectWordLeft, window, cx| this.motion(Motion::WordLeft, true, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectWordRight, window, cx| this.motion(Motion::WordRight, true, window, cx)),
            )
            .on_action(cx.listener(|this, _: &SelectHome, window, cx| this.line_end(false, true, window, cx)))
            .on_action(cx.listener(|this, _: &SelectEnd, window, cx| this.line_end(true, true, window, cx)))
            .on_action(cx.listener(|this, _: &SelectAll, window, cx| this.select_all_text(window, cx)))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .map(|d| match &self.wrapped {
                Some(_) => self.with_lines_keys(d, cx),
                None => d.child(TextElement { input: cx.entity() }),
            })
    }
}

/// Lays out, shapes and paints the line, the selection and the caret, and registers the input handler.
struct TextElement {
    input: Entity<TextInput>,
}

struct PrepaintState {
    line: Option<ShapedLine>,
    placeholder: Option<ShapedLine>,
    caret: Option<PaintQuad>,
    selection: Option<PaintQuad>,
    scroll: Pixels,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let style = input.style;
        let content = input.display();
        let selection = input.edit.selection();
        let selection = input.shown_at(selection.start)..input.shown_at(selection.end);
        let cursor = input.shown_at(input.edit.cursor());
        let marked = input
            .edit
            .marked()
            .map(|marked| input.shown_at(marked.start)..input.shown_at(marked.end));
        let placeholder = input.placeholder.clone();
        let focused = input.focus_handle.is_focused(window);
        let scroll_before = input.scroll_x;

        let text_style = window.text_style();
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let run = |len: usize, color: Hsla| TextRun {
            len,
            font: text_style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };

        let line = (!content.is_empty()).then(|| {
            let base = run(content.len(), style.text);
            let runs: Vec<TextRun> = match marked {
                Some(marked) => vec![
                    TextRun {
                        len: marked.start,
                        ..base.clone()
                    },
                    TextRun {
                        len: marked.end - marked.start,
                        underline: Some(UnderlineStyle {
                            color: Some(style.text),
                            thickness: px(1.0),
                            wavy: false,
                        }),
                        ..base.clone()
                    },
                    TextRun {
                        len: content.len() - marked.end,
                        ..base
                    },
                ]
                .into_iter()
                .filter(|run| run.len > 0)
                .collect(),
                None => vec![base],
            };
            window.text_system().shape_line(content.clone(), font_size, &runs, None)
        });
        let placeholder_line = (content.is_empty() && !placeholder.is_empty()).then(|| {
            let runs = [run(placeholder.len(), style.placeholder)];
            window.text_system().shape_line(placeholder, font_size, &runs, None)
        });

        let x_of = |offset: usize| line.as_ref().map_or(px(0.0), |line| line.x_for_index(offset));
        let caret_x = x_of(cursor);
        let text_width = line.as_ref().map_or(px(0.0), |line| line.width);
        let scroll = px(scroll_for_caret(
            f32::from(scroll_before),
            f32::from(caret_x),
            theme::CARET_WIDTH,
            f32::from(bounds.size.width),
            f32::from(text_width),
        ));

        let (selection_quad, caret_quad) = if !focused {
            (None, None)
        } else if selection.is_empty() {
            let height = style.caret_height.min(bounds.size.height);
            let top = bounds.top() + (bounds.size.height - height) / 2.0;
            let caret = fill(
                Bounds::new(
                    point(bounds.left() + caret_x - scroll, top),
                    size(px(theme::CARET_WIDTH), height),
                ),
                style.caret,
            );
            (None, Some(caret))
        } else {
            let selection = fill(
                Bounds::from_corners(
                    point(bounds.left() + x_of(selection.start) - scroll, bounds.top()),
                    point(bounds.left() + x_of(selection.end) - scroll, bounds.bottom()),
                ),
                style.selection,
            );
            (Some(selection), None)
        };

        PrepaintState {
            line,
            placeholder: placeholder_line,
            caret: caret_quad,
            selection: selection_quad,
            scroll,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(&focus_handle, ElementInputHandler::new(bounds, self.input.clone()), cx);

        // Drags continue outside the field and end wherever the button is released.
        let input = self.input.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                input.update(cx, |input, cx| input.on_mouse_move(event, window, cx));
            }
        });
        let input = self.input.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                input.update(cx, |input, cx| input.on_mouse_up(event, window, cx));
            }
        });

        let line_height = window.line_height();
        let scroll = prepaint.scroll;
        let selection = prepaint.selection.take();
        let caret = prepaint.caret.take();
        let line = prepaint.line.take();
        let placeholder = prepaint.placeholder.take();
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(selection) = selection {
                window.paint_quad(selection);
            }
            let origin = point(bounds.origin.x - scroll, bounds.origin.y);
            // A glyph that fails to rasterize leaves a gap; there is nothing else to do with the error.
            if let Some(line) = &line {
                line.paint(origin, line_height, TextAlign::Left, None, window, cx).ok();
            }
            if let Some(placeholder) = &placeholder {
                placeholder
                    .paint(bounds.origin, line_height, TextAlign::Left, None, window, cx)
                    .ok();
            }
            if let Some(caret) = caret {
                window.paint_quad(caret);
            }
        });

        self.input.update(cx, |input, _| {
            input.last_layout = line;
            input.last_bounds = Some(bounds);
            input.scroll_x = scroll;
        });
    }
}
