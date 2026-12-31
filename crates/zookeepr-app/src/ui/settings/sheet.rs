//! The lists of the environment variables and of the programs (AC-CONFIG-27, AC-CONFIG-28): what `vm/settings/sheet.rs` has in
//! it. The rows are drawn as far as they are seen, so thousands scroll like ten. Each part is a child of the scrolling page
//! behind the rows of its category ([`Shown::sheet_place`]). One is added and edited in the Edit window.

mod draw;

use gpui::{ScrollStrategy, UniformListScrollHandle};

use super::*;
use crate::ui::actions::is_menu_key;
use crate::ui::menu;
use crate::vm::pick_list::{Press, press};
use crate::vm::settings::sheet::steps::Done;

const ROW_HEIGHT: f32 = 24.0;
/// The fewest rows of the list, for a low window; it has the room below it, but for this much of the window beside it.
const ROWS_MIN: f32 = 5.0;
const BESIDE_ROWS: f32 = 260.0;
/// The names' part of the list, and at most this much of a narrow one.
const NAME_WIDTH: f32 = 206.0;
const NAME_PART: f32 = 0.4;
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
}

impl Part {
    const ALL: [Part; 5] = [Part::Find, Part::Paste, Part::Add, Part::List, Part::Undo];

    pub fn id(self, kind: Kind) -> String {
        kind.id(match self {
            Part::Find => "find",
            Part::Paste => "paste",
            Part::Add => "add",
            Part::List => "list",
            Part::Undo => "undo",
        })
    }

    /// Which of the sheet's lines it is in.
    fn line(self) -> usize {
        match self {
            Part::Find | Part::Paste | Part::Add => 0,
            Part::List => 1,
            Part::Undo => 2,
        }
    }
}

pub(super) struct SheetView {
    pub(super) sheet: Sheet,
    find: Entity<TextInput>,
    list: FocusHandle,
    paste: FocusHandle,
    add: FocusHandle,
    undo: FocusHandle,
    scroll: UniformListScrollHandle,
}

impl SheetView {
    fn new(kind: Kind, page: &Page, cx: &mut Context<SettingsView>) -> SheetView {
        let find = cx.new(|cx| TextInput::new(kind.words().find, TextInputStyle::field(), cx).tab_stop());
        cx.subscribe(&find, move |this, find, _: &TextInputEvent, cx| {
            let sheet = &mut this.sheets[kind].sheet;
            sheet.search(find.read(cx).text());
            if sheet.at().is_none() {
                sheet.go(0);
            }
            this.show_chosen_row(kind);
            cx.notify();
        })
        .detach();
        let stop = |cx: &mut Context<SettingsView>| cx.focus_handle().tab_stop(true);
        SheetView {
            sheet: Sheet::new(page.sheets[kind as usize].clone()),
            find,
            list: stop(cx),
            paste: stop(cx),
            add: stop(cx),
            undo: stop(cx),
            scroll: UniformListScrollHandle::new(),
        }
    }

    fn handle(&self, part: Part, cx: &gpui::App) -> FocusHandle {
        match part {
            Part::Find => self.find.focus_handle(cx),
            Part::List => self.list.clone(),
            Part::Paste => self.paste.clone(),
            Part::Add => self.add.clone(),
            Part::Undo => self.undo.clone(),
        }
    }

    /// Whether `part` is there. The page draws it by this, and nothing goes to one that is not.
    fn draws(&self, part: Part) -> bool {
        let open = !self.sheet.data().locked;
        match part {
            Part::Find | Part::List => true,
            Part::Paste => open && self.sheet.data().kind == Kind::Variables,
            Part::Add => open,
            Part::Undo => open && self.sheet.told().is_some_and(|told| told.undo),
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
    pub(super) fn new(page: &Page, cx: &mut Context<SettingsView>) -> Sheets {
        Sheets(Kind::ALL.map(|kind| SheetView::new(kind, page, cx)))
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
    pub(super) fn set_sheets(&mut self) {
        for kind in Kind::ALL {
            let data = &self.shown.page().sheets[kind as usize];
            let view = &mut self.sheets[kind];
            if view.sheet.data() == data {
                continue;
            }
            let elsewhere = view.sheet.data().place() != data.place();
            view.sheet.set(data.clone());
            if elsewhere {
                view.scroll.scroll_to_item(0, ScrollStrategy::Top);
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

    /// `write` was made, or why it was not.
    pub fn written(&mut self, write: &Write, result: Result<Done, String>, cx: &mut Context<Self>) {
        self.sheets[write.kind].sheet.written(write, result);
        self.show_chosen_row(write.kind);
        // The line that says so, with `Undo`, may be below the window's edge.
        if let Some(at) = self.shown.sheet_place(write.kind) {
            let above = usize::from(self.narrow && self.page().broken.is_some());
            self.scroll.scroll_to_item(above + at + Part::Undo.line());
        }
        cx.notify();
    }

    /// The Edit window wrote the one called `name`: it is the chosen one.
    pub fn show_entry(&mut self, kind: Kind, name: &str, cx: &mut Context<Self>) {
        self.sheets[kind].sheet.choose(name);
        self.show_chosen_row(kind);
        cx.notify();
    }

    fn show_chosen_row(&self, kind: Kind) {
        if let Some(at) = self.sheets[kind].sheet.at() {
            self.sheets[kind].scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        }
    }

    fn go_to_row(&mut self, kind: Kind, at: usize, cx: &mut Context<Self>) {
        self.sheets[kind].sheet.go(at);
        self.show_chosen_row(kind);
        cx.notify();
    }

    /// The Edit window of the chosen one.
    fn edit_chosen(&self, kind: Kind, cx: &mut Context<Self>) {
        let sheet = &self.sheets[kind].sheet;
        if let Some(line) = sheet.line().filter(|_| sheet.at().is_some()) {
            cx.emit(SettingsEvent::EditEntry(kind, Some(line.name.clone())));
        }
    }

    fn row_menu(&self, kind: Kind, cx: &mut Context<Self>) {
        let sheet = &self.sheets[kind].sheet;
        if let Some(line) = sheet.line().filter(|_| sheet.at().is_some()) {
            menu::from(&kind.id(&format!("row:{}", line.name)), cx);
            cx.emit(SettingsEvent::EntryMenu(kind, line.name.clone()));
        }
    }

    /// `Remove` of the one called `name`.
    pub fn remove_entry(&mut self, kind: Kind, name: &str, cx: &mut Context<Self>) {
        let write = self.sheets[kind].sheet.remove(name);
        Self::ask_write(write, cx);
    }

    fn ask_write(write: Option<Write>, cx: &mut Context<Self>) {
        if let Some(write) = write {
            cx.emit(SettingsEvent::Write(Box::new(write)));
        }
        cx.notify();
    }

    fn paste_variables(&mut self, kind: Kind, cx: &mut Context<Self>) {
        let text = cx.read_from_clipboard().and_then(|item| item.text());
        let write = self.sheets[kind].sheet.paste(text.as_deref());
        Self::ask_write(write, cx);
    }

    /// A click, Enter or Space on a button.
    fn press_part(&mut self, kind: Kind, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        match part {
            Part::Paste => self.paste_variables(kind, cx),
            Part::Add => cx.emit(SettingsEvent::EditEntry(kind, None)),
            Part::Undo => {
                let write = self.sheets[kind].sheet.undo();
                Self::ask_write(write, cx);
                self.focus_part(kind, Part::List, window, cx);
            }
            Part::Find | Part::List => {}
        }
    }

    /// The sheet's part of a key. True when it was one of its.
    pub(super) fn sheet_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((kind, part)) = self.sheets.focused(window, cx) else {
            return false;
        };
        let key = event.keystroke.key.as_str();
        let plain = !event.keystroke.modifiers.modified();
        // A held key is one press.
        let once = part != Part::Find && matches!(key, "enter" | "space" | "delete" | "v" | "insert");
        let taken = match part {
            _ if event.is_held && once => true,
            Part::Find => plain && self.find_key(kind, key, window, cx),
            Part::List => self.rows_key(kind, event, cx),
            _ if activates(key, plain) => {
                self.press_part(kind, part, window, cx);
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
            "enter" | "down" => self.focus_part(kind, Part::List, window, cx),
            _ => return false,
        }
        true
    }

    fn rows_key(&mut self, kind: Kind, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let key = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        let plain = !m.modified();
        let paste = (m.control && !m.alt && !m.shift && key == "v") || (m.shift && !m.control && key == "insert");
        if paste && kind == Kind::Variables {
            self.paste_variables(kind, cx);
            return true;
        }
        if is_menu_key(&event.keystroke) {
            self.row_menu(kind, cx);
            return true;
        }
        let sheet = &self.sheets[kind].sheet;
        let (at, last) = (sheet.at().unwrap_or(0), sheet.len().saturating_sub(1));
        let to = match key {
            "pageup" if plain => at.saturating_sub(LEAP),
            "pagedown" if plain => (at + LEAP).min(last),
            "delete" if plain => {
                let write = sheet.line().and_then(|line| sheet.remove(&line.name));
                Self::ask_write(write, cx);
                return true;
            }
            _ => match press(sheet.len(), |at| sheet.label(at), at, key, plain) {
                Some(Press::To(to)) => to,
                Some(Press::Choose) => {
                    self.edit_chosen(kind, cx);
                    return true;
                }
                _ => return false,
            },
        };
        self.go_to_row(kind, to, cx);
        true
    }

    /// Before each frame: the keyboard leaves a part that is gone. Says which line of the page the focus moved to with a key.
    pub(super) fn follow_sheet(
        &self,
        kind: Kind,
        moved: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let now = self.sheets[kind].focused(window, cx);
        if now.is_some_and(|part| !self.sheets[kind].draws(part)) {
            cx.defer_in(window, move |this, window, cx| {
                this.focus_part(kind, Part::List, window, cx)
            });
        }
        Some(self.shown.sheet_place(kind)? + now.filter(|_| moved)?.line())
    }
}
