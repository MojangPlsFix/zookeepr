//! The list of the environment variables and the fields of the chosen one below it (AC-CONFIG-27): what
//! `vm/settings/sheet.rs` has in it. The rows are drawn as far as they are seen, so thousands scroll like ten. Each part is a
//! child of the scrolling page behind the rows of its category ([`Shown::sheet_place`]).

mod draw;

use gpui::{ScrollStrategy, UniformListScrollHandle};

use super::*;
use crate::ui::text_input::measure;
use crate::vm::pick_list::{Press, press};
use crate::vm::settings::sheet::{FIELDS, FIND, Field, HIDDEN};
use crate::vm::text_edit::scroll_for_caret;

const ROW_HEIGHT: f32 = 24.0;
/// The most rows of the list, and the fewest in a low window, which has this much beside them.
const ROWS: (f32, f32) = (5.0, 12.0);
const BESIDE_ROWS: f32 = 510.0;
/// The names' part of the list, and at most this much of a narrow one.
const NAME_WIDTH: f32 = 206.0;
const NAME_PART: f32 = 0.4;
/// The fields' names, and the lines of the value one sees.
const LABEL_WIDTH: f32 = 80.0;
const VALUE_LINES: f32 = 3.0;
const VALUE_PADDING: f32 = 4.0;
const FIND_WIDTH: f32 = 120.0;
const FIND_ICON: f32 = 14.0;
/// The rows PageUp and PageDown go.
const LEAP: usize = 10;

/// A focus stop of the sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Find,
    Paste,
    Add,
    List,
    Undo,
    Name,
    Value,
    /// `Remove`, or `Change it here`.
    Act,
}

impl Part {
    const ALL: [Part; 8] = [
        Part::Find,
        Part::Paste,
        Part::Add,
        Part::List,
        Part::Undo,
        Part::Name,
        Part::Value,
        Part::Act,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Part::Find => "variables.find",
            Part::Paste => "variables.paste",
            Part::Add => "variables.add",
            Part::List => "variables.list",
            Part::Undo => "variables.undo",
            Part::Name => "variables.name",
            Part::Value => "variables.value",
            Part::Act => "variables.act",
        }
    }

    /// Which of the sheet's lines it is in.
    fn line(self) -> usize {
        match self {
            Part::Find | Part::Paste | Part::Add => 0,
            Part::List => 1,
            Part::Undo => 2,
            Part::Name => 3,
            Part::Value => 4,
            Part::Act => 5,
        }
    }

    fn field(self) -> Option<Field> {
        match self {
            Part::Name => Some(Field::Name),
            Part::Value => Some(Field::Value),
            _ => None,
        }
    }
}

pub(super) struct SheetView {
    pub(super) sheet: Sheet,
    find: Entity<TextInput>,
    name: Entity<TextInput>,
    value: Entity<TextInput>,
    list: FocusHandle,
    paste: FocusHandle,
    add: FocusHandle,
    undo: FocusHandle,
    act: FocusHandle,
    scroll: UniformListScrollHandle,
    value_scroll: ScrollHandle,
    /// The caret and the text's length as the value was drawn last: another one is brought into view.
    caret: (usize, usize),
    /// The field that had the focus in the last frame.
    typing: Option<Field>,
}

impl SheetView {
    pub(super) fn new(page: &Page, drafts: Drafts, cx: &mut Context<SettingsView>) -> SheetView {
        let field = |name: &'static str, cx: &mut Context<SettingsView>, lines: bool| {
            cx.new(|cx| {
                let input = TextInput::new("", TextInputStyle::field(), cx).named(name).tab_stop();
                if lines { input.with_lines() } else { input }
            })
        };
        let find = cx.new(|cx| TextInput::new(FIND, TextInputStyle::field(), cx).tab_stop());
        let (name, value) = (field(FIELDS[0], cx, false), field(FIELDS[1], cx, true));
        cx.subscribe(&find, |this, find, _: &TextInputEvent, cx| {
            let text = find.read(cx).text();
            if text != this.sheet.sheet.query() {
                this.sheet.sheet.search(text);
                this.show_chosen_row();
                cx.notify();
            }
        })
        .detach();
        for (input, field) in [(&name, Field::Name), (&value, Field::Value)] {
            cx.subscribe(input, move |this, input, _: &TextInputEvent, cx| {
                this.sheet.sheet.typed(field, input.read(cx).text());
                cx.notify();
            })
            .detach();
        }
        let stop = |cx: &mut Context<SettingsView>| cx.focus_handle().tab_stop(true);
        let view = SheetView {
            sheet: Sheet::new(page.variables.clone(), drafts),
            find,
            name,
            value,
            list: stop(cx),
            paste: stop(cx),
            add: stop(cx),
            undo: stop(cx),
            act: stop(cx),
            scroll: UniformListScrollHandle::new(),
            value_scroll: ScrollHandle::new(),
            caret: (0, 0),
            typing: None,
        };
        view.load(None, cx);
        view
    }

    fn handle(&self, part: Part, cx: &gpui::App) -> FocusHandle {
        match part {
            Part::Find => self.find.focus_handle(cx),
            Part::Name => self.name.focus_handle(cx),
            Part::Value => self.value.focus_handle(cx),
            Part::List => self.list.clone(),
            Part::Paste => self.paste.clone(),
            Part::Add => self.add.clone(),
            Part::Undo => self.undo.clone(),
            Part::Act => self.act.clone(),
        }
    }

    /// The handle of the stop `id`, while there is one to go to.
    pub(super) fn handle_of(&self, id: &str, cx: &gpui::App) -> Option<FocusHandle> {
        let part = Part::ALL.into_iter().find(|part| part.id() == id)?;
        let there = part.field().is_none() || self.sheet.fields().is_some_and(|fields| fields.open);
        there.then(|| self.handle(part, cx))
    }

    pub(super) fn focused(&self, window: &Window, cx: &gpui::App) -> Option<Part> {
        let mut parts = Part::ALL.into_iter();
        parts.find(|part| self.handle(*part, cx).is_focused(window))
    }

    /// The fields hold what the chosen one says.
    fn load(&self, window: Option<&Window>, cx: &mut gpui::App) {
        let fields = self.sheet.fields();
        let texts = fields.map_or(("", ""), |fields| (fields.name, fields.value));
        for (input, text) in [(&self.name, texts.0), (&self.value, texts.1)] {
            if input.read(cx).text() != text {
                input.update(cx, |input, cx| match window {
                    Some(window) => input.set_text(text, window, cx),
                    None => input.fill(text, cx),
                });
            }
        }
    }
}

impl SettingsView {
    /// The page has another list, or the same one with changes.
    pub(super) fn set_sheet(&mut self, cx: &mut Context<Self>) {
        if *self.sheet.sheet.data() == self.page().variables {
            return;
        }
        let elsewhere = self.sheet.sheet.data().place != self.page().variables.place;
        let data = self.page().variables.clone();
        self.sheet.sheet.set(data);
        self.sheet.load(None, cx);
        if elsewhere {
            self.sheet.scroll.scroll_to_item(0, ScrollStrategy::Top);
            self.show_chosen_row();
        }
    }

    /// Shows the environment variables, with the focus on their list.
    pub fn show_variables(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choose(crate::vm::variables::TITLE, window, cx);
        self.focus_part(Part::List, window, cx);
        self.show_chosen_row();
    }

    pub(super) fn focus_part(&self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.sheet.handle(part, cx), cx);
    }

    /// `write` was made, or why it was not.
    pub fn written(&mut self, write: Write, result: Result<(), String>, cx: &mut Context<Self>) {
        self.sheet.sheet.written(write, result);
        self.sheet.load(None, cx);
        self.show_chosen_row();
        cx.notify();
    }

    /// What is typed in the fields and is to be written, as they are left.
    pub fn unwritten(&mut self) -> Option<Write> {
        self.sheet.sheet.take(false)
    }

    /// [`SettingsView::written`] for a page that is going.
    pub fn kept(&mut self, write: Write, result: Result<(), String>) {
        self.sheet.sheet.written(write, result);
    }

    /// The page goes: what could not be written is there again in the next one.
    pub fn drafts(&mut self) -> Drafts {
        std::mem::take(&mut self.sheet.sheet).drafts()
    }

    fn show_chosen_row(&self) {
        if let Some(at) = self.sheet.sheet.at() {
            self.sheet.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        }
    }

    /// `write` goes to the root, and the page shows what the sheet holds now.
    fn sheet_changed(&mut self, write: Option<Write>, window: &Window, cx: &mut Context<Self>) {
        if let Some(write) = write {
            cx.emit(SettingsEvent::Write(write));
        }
        self.sheet.load(Some(window), cx);
        self.show_chosen_row();
        cx.notify();
    }

    fn go_to_row(&mut self, at: usize, window: &Window, cx: &mut Context<Self>) {
        let write = self.sheet.sheet.go(at);
        self.sheet.value_scroll.set_offset(point(px(0.0), px(0.0)));
        self.sheet_changed(write, window, cx);
    }

    fn paste_variables(&mut self, window: &Window, cx: &mut Context<Self>) {
        let text = cx.read_from_clipboard().and_then(|item| item.text());
        let write = self.sheet.sheet.paste(text.as_deref());
        self.sheet_changed(write, window, cx);
    }

    /// A click, Enter or Space on a button.
    fn press_part(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        match part {
            Part::Paste => self.paste_variables(window, cx),
            Part::Add => {
                let write = self.sheet.sheet.add();
                self.sheet_changed(write, window, cx);
                self.focus_part(Part::Name, window, cx);
            }
            Part::Undo => {
                let write = self.sheet.sheet.undo();
                self.sheet_changed(write, window, cx);
                self.focus_part(Part::List, window, cx);
            }
            Part::Act => {
                let own = self.sheet.sheet.fields().is_some_and(|fields| fields.whose.is_some());
                let write = self.sheet.sheet.act();
                self.sheet_changed(write, window, cx);
                self.focus_part(if own { Part::Value } else { Part::List }, window, cx);
            }
            Part::Find | Part::List | Part::Name | Part::Value => {}
        }
    }

    /// The sheet's part of a key. True when it was one of its.
    pub(super) fn sheet_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(part) = self.sheet.focused(window, cx) else {
            return false;
        };
        let key = event.keystroke.key.as_str();
        let plain = !event.keystroke.modifiers.modified();
        let taken = match part {
            Part::Find => plain && self.find_key(key, window, cx),
            Part::List => self.rows_key(event, window, cx),
            Part::Name | Part::Value => plain && self.field_key(part, key, window, cx),
            _ if activates(key, plain) => {
                // A held key is one press.
                if !event.is_held {
                    self.press_part(part, window, cx);
                }
                true
            }
            _ => false,
        };
        if taken {
            cx.stop_propagation();
            cx.notify();
        }
        // Escape is left for the page; the rest a field has done.
        taken || key != "escape"
    }

    fn find_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            "escape" if !self.sheet.sheet.query().is_empty() => {
                self.sheet.find.update(cx, |find, cx| find.set_text("", window, cx));
            }
            "enter" | "down" => {
                if self.sheet.sheet.at().is_none() {
                    self.go_to_row(0, window, cx);
                }
                self.focus_part(Part::List, window, cx);
            }
            _ => return false,
        }
        true
    }

    fn rows_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let key = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        let plain = !m.modified();
        if (m.control && !m.alt && !m.shift && key == "v") || (m.shift && !m.control && key == "insert") {
            self.paste_variables(window, cx);
            return true;
        }
        let sheet = &self.sheet.sheet;
        let (at, last) = (sheet.at().unwrap_or(0), sheet.len().saturating_sub(1));
        let to = match key {
            "pageup" if plain => at.saturating_sub(LEAP),
            "pagedown" if plain => (at + LEAP).min(last),
            "delete" if plain && sheet.fields().is_some_and(|fields| fields.whose.is_none()) => {
                self.press_part(Part::Act, window, cx);
                return true;
            }
            _ => match press(sheet.len(), |at| sheet.label(at), at, key, plain) {
                Some(Press::To(to)) => to,
                Some(Press::Choose) if !event.is_held => {
                    let open = sheet.fields().map(|fields| fields.open);
                    let to = if open == Some(true) { Part::Value } else { Part::Act };
                    if open.is_some() {
                        self.focus_part(to, window, cx);
                    }
                    return true;
                }
                _ => return false,
            },
        };
        self.go_to_row(to, window, cx);
        true
    }

    fn field_key(&mut self, part: Part, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            "enter" => {
                let on = part == Part::Name;
                let write = self.sheet.sheet.take(on && self.sheet.sheet.is_new());
                self.sheet_changed(write, window, cx);
                let wrong = self.sheet.sheet.fields().and_then(|fields| fields.wrong);
                if wrong.is_none() {
                    self.focus_part(if on { Part::Value } else { Part::List }, window, cx);
                }
            }
            "escape" => {
                if !self.sheet.sheet.take_back() {
                    // A new one without anything in it goes.
                    let write = self.sheet.sheet.take(false);
                    self.focus_part(Part::List, window, cx);
                    self.sheet_changed(write, window, cx);
                } else {
                    self.sheet_changed(None, window, cx);
                    if self.sheet.sheet.fields().is_none() {
                        self.focus_part(Part::Add, window, cx);
                    }
                }
            }
            _ => return false,
        }
        true
    }

    /// Before each frame: fields that were left are written, a secret is covered while its field has no focus, and the caret
    /// of the value is in view. Says which line of the page the focus moved to with a key.
    pub(super) fn follow_sheet(&mut self, moved: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<usize> {
        let now = self.sheet.focused(window, cx);
        let field = now.and_then(Part::field);
        let before = std::mem::replace(&mut self.sheet.typing, field);
        let both_left = field.is_none() || !self.sheet.sheet.is_new();
        if before.is_some() && before != field && both_left {
            cx.defer_in(window, |this, window, cx| {
                let write = this.sheet.sheet.take(false);
                this.sheet_changed(write, window, cx);
            });
        }
        let hidden = self.sheet.sheet.fields().is_some_and(|fields| fields.hidden);
        let focused = field == Some(Field::Value);
        self.sheet
            .value
            .update(cx, |value, _| value.cover((hidden && !focused).then_some(HIDDEN)));
        let value = self.sheet.value.read(cx);
        let caret = (value.edit().cursor(), value.text().len());
        if focused && std::mem::replace(&mut self.sheet.caret, caret) != caret {
            let above = value.text().get(..caret.0).unwrap_or_default();
            let row = self.value_rows(above, window) - 1.0;
            let scroll = &self.sheet.value_scroll;
            let at = scroll_for_caret(
                -f32::from(scroll.offset().y),
                row * LINE_HEIGHT,
                LINE_HEIGHT,
                VALUE_LINES * LINE_HEIGHT,
                self.value_rows(value.text(), window) * LINE_HEIGHT,
            );
            scroll.set_offset(point(px(0.0), px(-at)));
        }
        let line = self.shown.sheet_place()? + now.filter(|_| moved)?.line();
        Some(line)
    }

    /// The fields' width.
    fn field_width(&self) -> f32 {
        let content = if self.narrow {
            (self.lines.unwrap_or(self.place.1) - 2.0 * PADDING).min(CONTENT_WIDTH)
        } else {
            self.grid.content
        };
        content - if self.tight { 0.0 } else { LABEL_WIDTH }
    }

    /// The lines `text` takes in the field of the value.
    fn value_rows(&self, text: &str, window: &Window) -> f32 {
        measure(
            text,
            &ui_font(400),
            BODY_SIZE,
            self.field_width() - 2.0 * (COLUMN_GAP + theme::HAIRLINE),
            window,
        ) as f32
    }
}
