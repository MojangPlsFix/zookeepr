//! The list of the environment variables and the fields of the chosen one below it (AC-CONFIG-27): what
//! `vm/settings/sheet.rs` has in it. The rows are drawn as far as they are seen, so thousands scroll like ten. Each part is a
//! child of the scrolling page behind the rows of its category ([`Shown::sheet_place`]).

mod draw;

use gpui::{ScrollStrategy, UniformListScrollHandle};

use super::*;
use crate::ui::text_input::measure;
use crate::vm::pick_list::{Press, press};
use crate::vm::settings::sheet::steps::Done;
use crate::vm::settings::sheet::{Field, HIDDEN, Identity, Leave};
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

    pub fn id(self, kind: Kind) -> String {
        kind.id(match self {
            Part::Find => "find",
            Part::Paste => "paste",
            Part::Add => "add",
            Part::List => "list",
            Part::Undo => "undo",
            Part::Name => "name",
            Part::Value => "value",
            Part::Act => "act",
        })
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
    /// Which one that was about: leaving it writes what was typed for that one alone.
    about: Identity,
    /// The fields are about another one than the caret was put into, so it leaves them before anything else is typed.
    leave: bool,
    /// Which one they were about as a write of the page began.
    before: Option<Identity>,
    /// The step whose `Undo` was pressed: leaving a field by that press adds another one.
    undoing: Option<u64>,
}

impl SheetView {
    fn new(kind: Kind, page: &Page, drafts: Drafts, cx: &mut Context<SettingsView>) -> SheetView {
        let field = |name: &'static str, cx: &mut Context<SettingsView>, lines: bool| {
            cx.new(|cx| {
                let input = TextInput::new("", TextInputStyle::field(), cx).named(name).tab_stop();
                if lines { input.with_lines() } else { input }
            })
        };
        let words = kind.words();
        let find = cx.new(|cx| TextInput::new(kind.words().find, TextInputStyle::field(), cx).tab_stop());
        let (name, value) = (field(words.fields[0], cx, false), field(words.fields[1], cx, true));
        cx.subscribe(&find, move |this, find, _: &TextInputEvent, cx| {
            let text = find.read(cx).text();
            if text != this.sheets[kind].sheet.query() {
                this.sheets[kind].sheet.search(text);
                this.show_chosen_row(kind);
                cx.notify();
            }
        })
        .detach();
        for (input, field) in [(&name, Field::Name), (&value, Field::Value)] {
            cx.subscribe(input, move |this, input, _: &TextInputEvent, cx| {
                // Typed for the one that is gone.
                if !this.sheets[kind].leave {
                    this.sheets[kind].sheet.typed(field, input.read(cx).text());
                }
                cx.notify();
            })
            .detach();
        }
        let stop = |cx: &mut Context<SettingsView>| cx.focus_handle().tab_stop(true);
        let view = SheetView {
            sheet: Sheet::new(page.sheets[kind as usize].clone(), drafts),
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
            about: None,
            leave: false,
            before: None,
            undoing: None,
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

    /// Whether `part` is there, as a stop for the keyboard. The page draws it by this, and nothing goes to one that is not.
    fn draws(&self, part: Part) -> bool {
        let open = !self.sheet.data().locked;
        let fields = self.sheet.fields();
        match part {
            Part::Find | Part::List => true,
            Part::Paste => open && self.sheet.data().kind == Kind::Variables,
            Part::Add => open,
            Part::Undo => open && self.sheet.told().is_some_and(|told| told.undo.is_some()),
            Part::Name => fields.is_some_and(|fields| fields.takes(Field::Name)),
            Part::Value => fields.is_some_and(|fields| fields.takes(Field::Value)),
            Part::Act => open && fields.is_some(),
        }
    }

    /// The handle of the stop `id`, while it is there.
    fn handle_of(&self, id: &str, cx: &gpui::App) -> Option<FocusHandle> {
        let mut parts = Part::ALL.into_iter();
        let part = parts.find(|part| part.id(self.sheet.data().kind) == id && self.draws(*part))?;
        Some(self.handle(part, cx))
    }

    fn focused(&self, window: &Window, cx: &gpui::App) -> Option<Part> {
        let mut parts = Part::ALL.into_iter();
        parts.find(|part| self.handle(*part, cx).is_focused(window))
    }

    /// The fields hold what the chosen one says, one that can only be read stays out of them.
    fn load(&self, window: Option<&Window>, cx: &mut gpui::App) {
        let texts = self.sheet.fields().map_or(("", ""), |fields| {
            let held = |field, text| if fields.takes(field) { text } else { "" };
            (held(Field::Name, fields.name), held(Field::Value, fields.value))
        });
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

/// Both of them, by their kind.
pub(super) struct Sheets([SheetView; 2]);

impl std::ops::Index<Kind> for Sheets {
    type Output = SheetView;

    fn index(&self, kind: Kind) -> &SheetView {
        &self.0[kind as usize]
    }
}

impl std::ops::IndexMut<Kind> for Sheets {
    fn index_mut(&mut self, kind: Kind) -> &mut SheetView {
        &mut self.0[kind as usize]
    }
}

impl Sheets {
    pub(super) fn new(page: &Page, drafts: [Drafts; 2], cx: &mut Context<SettingsView>) -> Sheets {
        let [variables, programs] = drafts;
        Sheets([
            SheetView::new(Kind::Variables, page, variables, cx),
            SheetView::new(Kind::Programs, page, programs, cx),
        ])
    }

    /// The part that has the focus, and of which one.
    pub(super) fn focused(&self, window: &Window, cx: &gpui::App) -> Option<(Kind, Part)> {
        let mut kinds = Kind::ALL.into_iter();
        kinds.find_map(|kind| Some((kind, self[kind].focused(window, cx)?)))
    }

    /// The handle of the stop `id`, while there is one to go to.
    pub(super) fn handle_of(&self, id: &str, cx: &gpui::App) -> Option<FocusHandle> {
        self.0.iter().find_map(|view| view.handle_of(id, cx))
    }
}

impl SettingsView {
    /// The page has other lists, or the same ones with changes.
    pub(super) fn set_sheets(&mut self, cx: &mut Context<Self>) {
        for kind in Kind::ALL {
            let data = &self.shown.page().sheets[kind as usize];
            let view = &mut self.sheets[kind];
            if view.sheet.data() == data {
                continue;
            }
            let elsewhere = view.sheet.data().place() != data.place();
            // What is typed goes to its own place.
            if elsewhere && let Some(write) = view.sheet.take(Leave::Away) {
                cx.emit(SettingsEvent::Write(Box::new(write)));
            }
            let about = view.sheet.identity();
            view.sheet.set(data.clone());
            // A write of the page's own has its say first ([`SettingsView::written`]).
            view.leave |= view.before.is_none() && view.sheet.identity() != about;
            view.load(None, cx);
            if elsewhere {
                view.scroll.scroll_to_item(0, ScrollStrategy::Top);
                self.show_chosen_row(kind);
            }
        }
    }

    /// Shows the environment variables, with the focus on their list.
    pub fn show_variables(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kind = Kind::Variables;
        self.choose(kind.words().title, window, cx);
        self.focus_part(kind, Part::List, window, cx);
        self.show_chosen_row(kind);
    }

    /// The keyboard to `part`, or to the list while that is not there.
    pub(super) fn focus_part(&self, kind: Kind, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        let part = if self.sheets[kind].draws(part) {
            part
        } else {
            Part::List
        };
        window.focus(&self.sheets[kind].handle(part, cx), cx);
    }

    /// A write of the page is about to be made, and then shown.
    pub fn writes(&mut self, kind: Kind) {
        self.sheets[kind].before = Some(self.sheets[kind].sheet.identity());
    }

    /// `write` was made, or why it was not.
    pub fn written(&mut self, write: &Write, result: Result<Done, String>, cx: &mut Context<Self>) {
        let kind = write.kind;
        let view = &mut self.sheets[kind];
        view.sheet.written(write, result);
        let about = view.sheet.identity();
        let led = about.as_ref().and_then(|(_, name, _)| name.as_deref()) == write.leads_to();
        view.leave |= view.before.take().is_some_and(|before| before != about) && !led;
        view.load(None, cx);
        self.show_chosen_row(kind);
        cx.notify();
    }

    /// What is typed in the fields and is to be written, as they are left.
    pub fn unwritten(&mut self) -> Vec<Write> {
        let sheets = self.sheets.0.iter_mut();
        sheets.filter_map(|view| view.sheet.take(Leave::Away)).collect()
    }

    /// [`SettingsView::written`] for a page that is going.
    pub fn kept(&mut self, write: &Write, result: Result<Done, String>) {
        self.sheets[write.kind].sheet.written(write, result);
    }

    /// The page goes: what could not be written is there again in the next one.
    pub fn drafts(&mut self) -> [Drafts; 2] {
        self.sheets
            .0
            .each_mut()
            .map(|view| std::mem::take(&mut view.sheet).drafts())
    }

    fn show_chosen_row(&self, kind: Kind) {
        if let Some(at) = self.sheets[kind].sheet.at() {
            self.sheets[kind].scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        }
    }

    /// `write` goes to the root, and the page shows what the sheet holds now.
    fn sheet_changed(&mut self, kind: Kind, write: Option<Write>, window: &Window, cx: &mut Context<Self>) {
        if let Some(write) = write {
            cx.emit(SettingsEvent::Write(Box::new(write)));
        }
        self.sheets[kind].load(Some(window), cx);
        self.show_chosen_row(kind);
        cx.notify();
    }

    fn go_to_row(&mut self, kind: Kind, at: usize, window: &Window, cx: &mut Context<Self>) {
        let write = self.sheets[kind].sheet.go(at);
        self.sheets[kind].value_scroll.set_offset(point(px(0.0), px(0.0)));
        self.sheet_changed(kind, write, window, cx);
    }

    fn paste_variables(&mut self, kind: Kind, window: &Window, cx: &mut Context<Self>) {
        let text = cx.read_from_clipboard().and_then(|item| item.text());
        let write = self.sheets[kind].sheet.paste(text.as_deref());
        self.sheet_changed(kind, write, window, cx);
    }

    /// A click, Enter or Space on a button.
    fn press_part(&mut self, kind: Kind, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        match part {
            Part::Paste => self.paste_variables(kind, window, cx),
            Part::Add => {
                let write = self.sheets[kind].sheet.add();
                self.sheet_changed(kind, write, window, cx);
                self.focus_part(kind, Part::Name, window, cx);
            }
            Part::Undo => {
                let serial = self.sheets[kind].undoing.take();
                let write = serial.and_then(|serial| self.sheets[kind].sheet.undo(serial));
                self.sheet_changed(kind, write, window, cx);
                self.focus_part(kind, Part::List, window, cx);
            }
            Part::Act => {
                let own = self.sheets[kind]
                    .sheet
                    .fields()
                    .is_some_and(|fields| fields.whose.is_some());
                let write = self.sheets[kind].sheet.act();
                self.sheet_changed(kind, write, window, cx);
                // The one of this place, whose fields open once it is written.
                let odd = self.sheets[kind]
                    .sheet
                    .fields()
                    .is_some_and(|fields| fields.odd[1].is_some());
                if own && !odd {
                    window.focus(&self.sheets[kind].handle(Part::Value, cx), cx);
                } else {
                    self.focus_part(kind, Part::List, window, cx);
                }
            }
            Part::Find | Part::List | Part::Name | Part::Value => {}
        }
    }

    /// The caret into the value, or into the name where the value is only read; without either the button has the focus, and
    /// without that the list.
    pub(super) fn enter_fields(&self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(fields) = self.sheets[kind].sheet.fields() else {
            return;
        };
        let part = match () {
            () if fields.takes(Field::Value) => Part::Value,
            () if fields.takes(Field::Name) => Part::Name,
            () => Part::Act,
        };
        self.focus_part(kind, part, window, cx);
    }

    /// The sheet's part of a key. True when it was one of its.
    pub(super) fn sheet_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((kind, part)) = self.sheets.focused(window, cx) else {
            return false;
        };
        let key = event.keystroke.key.as_str();
        let plain = !event.keystroke.modifiers.modified();
        // A held key is one press: its repeats would go on to what that press led to.
        let once = matches!(key, "enter" | "escape") || part == Part::List && matches!(key, "delete" | "v" | "insert");
        if event.is_held && once {
            cx.stop_propagation();
            return true;
        }
        let taken = match part {
            Part::Find => plain && self.find_key(kind, key, window, cx),
            Part::List => self.rows_key(kind, event, window, cx),
            Part::Name | Part::Value => plain && self.field_key(kind, part, key, window, cx),
            _ if activates(key, plain) => {
                if !event.is_held {
                    self.aim(kind);
                    self.press_part(kind, part, window, cx);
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

    fn find_key(&mut self, kind: Kind, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            "escape" if !self.sheets[kind].sheet.query().is_empty() => {
                self.sheets[kind]
                    .find
                    .update(cx, |find, cx| find.set_text("", window, cx));
            }
            "enter" | "down" => {
                if self.sheets[kind].sheet.at().is_none() {
                    self.go_to_row(kind, 0, window, cx);
                }
                self.focus_part(kind, Part::List, window, cx);
            }
            _ => return false,
        }
        true
    }

    fn rows_key(&mut self, kind: Kind, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let key = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        let plain = !m.modified();
        let paste = (m.control && !m.alt && !m.shift && key == "v") || (m.shift && !m.control && key == "insert");
        if paste && kind == Kind::Variables {
            self.paste_variables(kind, window, cx);
            return true;
        }
        let sheet = &self.sheets[kind].sheet;
        let (at, last) = (sheet.at().unwrap_or(0), sheet.len().saturating_sub(1));
        let to = match key {
            "pageup" if plain => at.saturating_sub(LEAP),
            "pagedown" if plain => (at + LEAP).min(last),
            "delete" if plain && sheet.fields().is_some_and(|fields| fields.whose.is_none()) => {
                self.aim(kind);
                self.press_part(kind, Part::Act, window, cx);
                return true;
            }
            _ => match press(sheet.len(), |at| sheet.label(at), at, key, plain) {
                Some(Press::To(to)) => to,
                Some(Press::Choose) => {
                    self.enter_fields(kind, window, cx);
                    return true;
                }
                _ => return false,
            },
        };
        self.go_to_row(kind, to, window, cx);
        true
    }

    fn field_key(&mut self, kind: Kind, part: Part, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            "enter" => {
                let on = part == Part::Name;
                let next = on && self.sheets[kind].sheet.is_new();
                let how = if next { Leave::Name } else { Leave::Enter };
                let write = self.sheets[kind].sheet.take(how);
                self.sheet_changed(kind, write, window, cx);
                let wrong = self.sheets[kind].sheet.fields().and_then(|fields| fields.wrong);
                if wrong.is_none() {
                    let next = on
                        && self.sheets[kind]
                            .sheet
                            .fields()
                            .is_some_and(|fields| fields.takes(Field::Value));
                    self.focus_part(kind, if next { Part::Value } else { Part::List }, window, cx);
                }
            }
            "escape" => {
                let about = self.sheets[kind].sheet.identity();
                let typed = self.sheets[kind].sheet.take_back();
                // A new one without anything in it goes.
                let write = if typed {
                    None
                } else {
                    self.sheets[kind].sheet.take(Leave::Away)
                };
                self.sheet_changed(kind, write, window, cx);
                // The fields of another one are not to be typed in unseen.
                if self.sheets[kind].sheet.fields().is_none() {
                    self.focus_part(kind, Part::Add, window, cx);
                } else if !typed || self.sheets[kind].sheet.identity() != about {
                    self.focus_part(kind, Part::List, window, cx);
                }
            }
            _ => return false,
        }
        true
    }

    /// A button of the sheet is pressed, with the pointer or a key: what it is for is what he sees now.
    pub(super) fn aim(&mut self, kind: Kind) {
        let view = &mut self.sheets[kind];
        view.sheet.aim();
        view.undoing = view.sheet.told().and_then(|told| told.undo);
    }

    /// Before each frame: fields that were left are written, a secret is covered while its field has no focus, and the caret
    /// of the value is in view. Says which line of the page the focus moved to with a key.
    pub(super) fn follow_sheet(
        &mut self,
        kind: Kind,
        moved: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let now = self.sheets[kind].focused(window, cx);
        let field = now.and_then(Part::field);
        let gone = now.is_some_and(|part| !self.sheets[kind].draws(part));
        // Until it has left: more than one frame may come before that.
        self.sheets[kind].leave &= field.is_some();
        let leaves = self.sheets[kind].leave || gone;
        if leaves {
            // Not to the list, where a key that was meant for a field or a button would do something.
            cx.defer_in(window, move |this, window, cx| {
                this.sheets[kind].load(Some(window), cx);
                window.focus(&this.categories, cx);
            });
        }
        // Of another one the value stays covered, also in the frames until the caret has gone.
        let field = field.filter(|_| !leaves);
        let before = std::mem::replace(&mut self.sheets[kind].typing, field);
        let identity = self.sheets[kind].sheet.identity();
        let about = std::mem::replace(&mut self.sheets[kind].about, identity);
        let both_left = field.is_none() || !self.sheets[kind].sheet.is_new();
        if before.is_some() && before != field && both_left {
            cx.defer_in(window, move |this, window, cx| {
                if this.sheets[kind].sheet.identity() != about {
                    return;
                }
                let write = this.sheets[kind].sheet.take(Leave::Away);
                this.sheet_changed(kind, write, window, cx);
            });
        }
        let hidden = self.sheets[kind].sheet.fields().is_some_and(|fields| fields.hidden);
        let focused = field == Some(Field::Value);
        self.sheets[kind]
            .value
            .update(cx, |value, _| value.cover((hidden && !focused).then_some(HIDDEN)));
        let value = self.sheets[kind].value.read(cx);
        let caret = (value.edit().cursor(), value.text().len());
        if focused && std::mem::replace(&mut self.sheets[kind].caret, caret) != caret {
            let above = value.text().get(..caret.0).unwrap_or_default();
            let row = self.value_rows(above, window) - 1.0;
            let scroll = &self.sheets[kind].value_scroll;
            let at = scroll_for_caret(
                -f32::from(scroll.offset().y),
                row * LINE_HEIGHT,
                LINE_HEIGHT,
                VALUE_LINES * LINE_HEIGHT,
                self.value_rows(value.text(), window) * LINE_HEIGHT,
            );
            scroll.set_offset(point(px(0.0), px(-at)));
        }
        let line = self.shown.sheet_place(kind)? + now.filter(|_| moved)?.line();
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
