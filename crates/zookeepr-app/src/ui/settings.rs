//! The settings page in the work column (AC-CONFIG-07..16): `Settings`, the search field over the categories
//! (`settings/side.rs`), and beside them the rows in view of what `config.toml` holds, each with its control and
//! `Reset`. In a narrow column the search and the categories stand above the rows.
//!
//! Paints what a [`Shown`] has in view and decides nothing: the rows, what a control asks for, what a search finds and
//! where the keys go are in `vm/settings.rs`. The view holds what is only here: the focus, a value being typed, the
//! shortcut being recorded and why the last change was refused. It emits [`SettingsEvent`]; the root writes the file.

mod footer;
mod side;

use std::collections::BTreeMap;

use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, Div, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, Role, ScrollHandle, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, Task, Toggled, Window, div, point,
    prelude::FluentBuilder as _, px,
};
use toml::Value;

use crate::icons::Icon;
use crate::ui::scrollbar::scrollbar;
use crate::ui::text_input::{TextInput, TextInputEvent, TextInputStyle};
use crate::ui::theme::Hairlines as _;
use crate::ui::{
    fonts::{tabular_font, ui_font},
    icons::icon,
    test_ids::{ui_focus_id, ui_id},
    theme,
};
use crate::vm::a11y::activates;
use crate::vm::config::keys_path;
use crate::vm::settings::shortcuts::RECORDING;
use crate::vm::settings::shown::{SEARCH_ID, SEARCH_PLACEHOLDER, Shown, category_id};
use crate::vm::settings::{Act, CLOSE_ID, Cell, Look, Page, Row, Section, ServerAct, Step, TITLE, entered};
use crate::vm::update;

// The Agents page's sizes (`ui/skills.rs`), without its box.
const WIDTH: f32 = 736.0;
const PADDING: f32 = 16.0;
const TITLE_SIZE: f32 = 15.0;
const TITLE_WEIGHT: u16 = 600;
const BODY_SIZE: f32 = 13.0;
const SMALL_SIZE: f32 = 12.0;
const LINE_HEIGHT: f32 = 20.0;
const SMALL_LINE_HEIGHT: f32 = 16.0;
const SECTION_GAP: f32 = 16.0;
const HEADER_HEIGHT: f32 = 24.0;
const ROW_PADDING: f32 = 4.0;
const COLUMN_GAP: f32 = 8.0;
/// The names never get less: the controls go below them first.
const NAMES_WIDTH: f32 = 240.0;
const CELLS_WIDTH: f32 = 264.0;
const RESET_WIDTH: f32 = 56.0;
const CELL_HEIGHT: f32 = 24.0;
const FIELD_WIDTH: f32 = 72.0;
const EDIT_WIDTH: f32 = 176.0;
/// The search field and the categories beside the rows, from the title's left edge to the rows'.
const SIDE_WIDTH: f32 = 144.0;
/// Below this width a row's widest control would lose its left end beside the room for `Reset`.
const TIGHT: f32 = 2.0 * PADDING + EDIT_WIDTH + COLUMN_GAP + RESET_WIDTH;
/// Below this width a row's controls would go under its names: the categories go above the rows first.
const BESIDE: f32 = 2.0 * PADDING + SIDE_WIDTH + NAMES_WIDTH + CELLS_WIDTH + RESET_WIDTH + 2.0 * COLUMN_GAP;
const CLOSE_SIZE: f32 = 24.0;
const CLOSE_ICON: f32 = 12.0;
// The switch: a frame with a square knob, as angular as everything else.
const SWITCH: (f32, f32) = (26.0, 14.0);
const KNOB: f32 = 8.0;

/// What the page tells the root.
#[derive(Clone, Debug, PartialEq)]
pub enum SettingsEvent {
    /// Run this action.
    Run(&'static str),
    /// Write the key; `None` resets it.
    Set {
        path: String,
        value: Option<Value>,
    },
    /// Show the environment `id`, or hide it.
    Show {
        id: String,
        shown: bool,
    },
    /// Do this about a newer zookeepr.
    Update(update::Action),
    /// Do this to the server `id`.
    Server {
        id: String,
        what: ServerAct,
    },
    Close,
}

/// A value being typed.
struct Editing {
    path: &'static str,
    /// The field it is typed in.
    stop: String,
    before: String,
    input: Entity<TextInput>,
}

pub struct SettingsView {
    shown: Shown,
    /// Whether the categories stand above the rows.
    narrow: bool,
    /// Not even a row's widest control and its `Reset` fit beside each other: `Reset` goes below.
    tight: bool,
    search: Entity<TextInput>,
    /// The list of categories is one focus stop.
    categories: FocusHandle,
    /// The rows' controls and the close button.
    stops: BTreeMap<String, FocusHandle>,
    /// The stop that had the focus in the last frame.
    focused: Option<String>,
    /// A focused stop that is gone from the page.
    lost: Option<(String, FocusHandle)>,
    editing: Option<Editing>,
    /// The action whose new shortcut is pressed next.
    recording: Option<&'static str>,
    /// Why the last change of the key at this path was not made.
    refused: Option<(String, String)>,
    /// The row that has something to say scrolls into view.
    reveal: Option<String>,
    scroll: ScrollHandle,
    /// The version was copied a moment ago.
    copied: Option<Task<()>>,
}

impl EventEmitter<SettingsEvent> for SettingsView {}

impl SettingsView {
    /// The page, at the category `last` shown.
    pub fn new(page: Page, last: Option<&'static str>, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new(SEARCH_PLACEHOLDER, TextInputStyle::field(), cx).tab_stop());
        cx.subscribe(&search, |this, search, _: &TextInputEvent, cx| {
            let text = search.read(cx).text();
            if text != this.shown.query() {
                this.shown.search(text);
                this.other_rows(cx);
            }
        })
        .detach();
        let mut view = Self {
            shown: Shown::new(page, last),
            narrow: false,
            tight: false,
            search,
            categories: cx.focus_handle().tab_stop(true),
            stops: BTreeMap::new(),
            focused: None,
            lost: None,
            editing: None,
            recording: None,
            refused: None,
            reveal: None,
            scroll: ScrollHandle::new(),
            copied: None,
        };
        view.reveal = view.shown.problem().map(str::to_owned);
        view.sync_stops(cx);
        view
    }

    pub fn page(&self) -> &Page {
        self.shown.page()
    }

    /// What of the page is in view.
    pub fn shown(&self) -> &Shown {
        &self.shown
    }

    /// The page gets `width` px: too few, and the categories go above the rows.
    pub fn fit(&mut self, width: f32, cx: &mut Context<Self>) {
        let (narrow, tight) = (width < BESIDE, width < TIGHT);
        if (self.narrow, self.tight) != (narrow, tight) {
            (self.narrow, self.tight) = (narrow, tight);
            cx.notify();
        }
    }

    /// The page as the file is now; the focus stays with its control.
    pub fn set_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if *self.page() == page {
            return;
        }
        let busy = self.editing.is_some() || self.recording.is_some() || self.shown.searching();
        if self.shown.set_page(page, busy) {
            self.scroll.set_offset(point(px(0.0), px(0.0)));
            self.reveal = self.shown.problem().map(str::to_owned);
        }
        self.sync_stops(cx);
        // A broken file takes the field away under the typing.
        if self
            .editing
            .as_ref()
            .is_some_and(|e| self.page().cell(&e.stop).is_none())
        {
            self.editing = None;
        }
        cx.notify();
    }

    fn sync_stops(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.shown.controls().map(str::to_owned).collect();
        if let Some(id) = self.focused.clone().filter(|id| !ids.contains(id))
            && let Some(handle) = self.stops.remove(&id)
        {
            self.lost = Some((id, handle));
        }
        self.stops.retain(|id, _| ids.contains(id));
        for id in ids {
            // The close button is drawn first and comes last.
            let index = isize::from(id == CLOSE_ID);
            let stop = || cx.focus_handle().tab_index(index).tab_stop(true);
            self.stops.entry(id).or_insert_with(stop);
        }
    }

    /// Other rows are in view, from the first one on.
    fn other_rows(&mut self, cx: &mut Context<Self>) {
        self.scroll.set_offset(point(px(0.0), px(0.0)));
        self.sync_stops(cx);
        cx.notify();
    }

    /// The handle of the focus stop `id`.
    fn handle(&self, id: &str, cx: &gpui::App) -> Option<FocusHandle> {
        if id == SEARCH_ID {
            Some(self.search.focus_handle(cx))
        } else if id == category_id(self.shown.category()) {
            Some(self.categories.clone())
        } else {
            self.stops.get(id).cloned()
        }
    }

    /// Puts the focus where the page starts: on its first control, else on its category.
    pub fn focus_first(&self, window: &mut Window, cx: &mut Context<Self>) {
        let first = self.shown.first_control().and_then(|id| self.stops.get(id));
        window.focus(first.unwrap_or(&self.categories), cx);
    }

    /// The focus back on the page: the control it was last on, else the first.
    pub fn refocus(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.focused.as_ref().and_then(|id| self.handle(id, cx)) {
            Some(handle) => window.focus(&handle, cx),
            None => self.focus_first(window, cx),
        }
    }

    /// Shows the category `title`, with the focus on it. The field being typed in is left.
    fn choose(&mut self, title: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_edit(false, window, cx);
        self.recording = None;
        self.refused = None;
        self.shown.choose(title);
        window.focus(&self.categories, cx);
        self.other_rows(cx);
    }

    /// The action whose shortcut the next chord sets.
    pub fn recording(&self) -> Option<&'static str> {
        self.recording
    }

    pub fn stop_recording(&mut self, cx: &mut Context<Self>) {
        self.recording = None;
        self.refused = None;
        cx.notify();
    }

    /// The key at `path` was not changed, and why; it shows at its row, wherever that is, until the next change.
    pub fn refuse(&mut self, path: &str, why: String, cx: &mut Context<Self>) {
        if self.shown.reveal(path) {
            self.other_rows(cx);
        }
        self.refused = Some((path.to_owned(), why));
        self.reveal = Some(path.to_owned());
        cx.notify();
    }

    /// Brings the row `id` into view with its category.
    pub fn show_row(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.shown.reveal(id) {
            self.other_rows(cx);
        }
        self.reveal = Some(id.to_owned());
        cx.notify();
    }

    /// A click, Enter or Space on the control `id`.
    fn activate(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(act) = self.page().cell(id).and_then(|cell| cell.act.clone()) else {
            return;
        };
        self.recording = None;
        self.refused = None;
        match act {
            Act::Keep => {}
            Act::Close => cx.emit(SettingsEvent::Close),
            Act::Run(action) => cx.emit(SettingsEvent::Run(action)),
            Act::Set { path, value } => cx.emit(SettingsEvent::Set { path, value }),
            Act::Show { id, shown } => cx.emit(SettingsEvent::Show { id, shown }),
            Act::Copy(text) => self.copy(text, cx),
            Act::Open(address) => cx.open_url(&address),
            Act::Update(action) => cx.emit(SettingsEvent::Update(action)),
            Act::Server { id, what } => cx.emit(SettingsEvent::Server { id, what }),
            Act::Edit { path, text } => self.edit(path, id, text, window, cx),
            Act::Record(action) => self.recording = Some(action),
        }
        cx.notify();
    }

    fn edit(&mut self, path: &'static str, stop: &str, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.page().cell(stop).map(|cell| cell.name.clone()).unwrap_or_default();
        let input = cx.new(|cx| TextInput::new("", TextInputStyle::field(), cx).named(name).tab_stop());
        input.update(cx, |input, cx| {
            input.set_text(&text, window, cx);
            input.select_all_text(window, cx);
        });
        let handle = input.focus_handle(cx);
        window.focus(&handle, cx);
        self.editing = Some(Editing {
            path,
            stop: stop.to_owned(),
            before: text,
            input,
        });
    }

    /// Ends the typing: with Enter, which keeps a wrong text open and says why, or by leaving the field, which saves
    /// what is right in it.
    fn finish_edit(&mut self, with_enter: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.editing.take() else { return };
        self.refused = None;
        match entered(edit.path, &edit.before, edit.input.read(cx).text()) {
            Ok(Some(Act::Set { path, value })) => cx.emit(SettingsEvent::Set { path, value }),
            Ok(_) => {}
            Err(why) if with_enter => {
                self.refuse(edit.path, format!("{why}."), cx);
                self.editing = Some(edit);
                return;
            }
            Err(_) => {}
        }
        if with_enter {
            self.focus_stop(&edit.stop, window, cx);
        }
        cx.notify();
    }

    /// The change that leaving the field being typed in makes: its key and value.
    pub fn typed(&self, cx: &gpui::App) -> Option<(String, Option<Value>)> {
        let edit = self.editing.as_ref()?;
        match entered(edit.path, &edit.before, edit.input.read(cx).text()) {
            Ok(Some(Act::Set { path, value })) => Some((path, value)),
            _ => None,
        }
    }

    fn focus_stop(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = self.stops.get(id) {
            window.focus(handle, cx);
        }
    }

    /// Escape leaves the typing or empties the search, else it leaves the page; the arrows move within the list the
    /// focus is in: the categories, or the rows and the controls of one.
    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let plain = !event.keystroke.modifiers.modified();
        if let Some(edit) = &self.editing {
            match key {
                "enter" if plain => self.finish_edit(true, window, cx),
                "escape" if plain => {
                    let stop = edit.stop.clone();
                    self.editing = None;
                    self.refused = None;
                    self.focus_stop(&stop, window, cx);
                }
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let searching = self.search.focus_handle(cx).is_focused(window);
        if key == "escape" && plain {
            cx.stop_propagation();
            if !self.search.read(cx).text().is_empty() {
                self.search.update(cx, |search, cx| search.set_text("", window, cx));
                let field = self.search.focus_handle(cx);
                window.focus(&field, cx);
            } else {
                cx.emit(SettingsEvent::Close);
            }
            return;
        }
        if searching {
            // On to what it found; every other key is the field's.
            if plain && matches!(key, "enter" | "down") {
                cx.stop_propagation();
                if let Some(to) = self.shown.first_control().map(str::to_owned) {
                    self.focus_stop(&to, window, cx);
                }
            }
            return;
        }
        if self.categories.is_focused(window) {
            let step = Step::parse(key, plain);
            if step.is_some() || activates(key, plain) {
                cx.stop_propagation();
                let to = step.map_or(Some(self.shown.category()), |step| self.shown.next_category(step));
                if let Some(title) = to {
                    self.choose(title, window, cx);
                }
            }
            return;
        }
        let Some(at) = self.focused_stop(window, cx) else {
            return;
        };
        if activates(key, plain) {
            cx.stop_propagation();
            // A held key is one press.
            if !event.is_held {
                self.activate(&at, window, cx);
            }
        } else if let Some(step) = Step::parse(key, plain) {
            cx.stop_propagation();
            if let Some(to) = self.shown.moved(&at, step).map(str::to_owned) {
                self.focus_stop(&to, window, cx);
            }
        }
    }

    /// The control that has the keyboard focus.
    pub fn focused_stop(&self, window: &Window, cx: &gpui::App) -> Option<String> {
        if self.search.focus_handle(cx).is_focused(window) {
            return Some(SEARCH_ID.to_owned());
        }
        if self.categories.is_focused(window) {
            return Some(category_id(self.shown.category()));
        }
        let edited = self.editing.as_ref().map(|edit| edit.stop.clone());
        edited.or_else(|| {
            let found = self.stops.iter().find(|(_, handle)| handle.is_focused(window));
            found.map(|(id, _)| id.clone())
        })
    }

    /// The field of `cell` while its value is typed.
    fn input(&self, cell: &Cell, window: &Window) -> Option<AnyElement> {
        let edit = self.editing.as_ref().filter(|edit| edit.stop == cell.id)?;
        let field = div()
            .relative()
            .w(px(EDIT_WIDTH))
            .max_w_full()
            .h(px(CELL_HEIGHT))
            .px(px(COLUMN_GAP))
            .flex()
            .items_center()
            .overflow_hidden()
            .rounded(px(theme::RADIUS_MAX))
            .child(edit.input.clone())
            .hairline_frame(theme::FG_STRONG, window);
        Some(ui_focus_id(field, cell.id.clone(), true).into_any_element())
    }

    fn cell(&self, cell: &Cell, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(input) = self.input(cell, window) {
            return input;
        }
        let live = cell.act.is_some();
        let recording =
            self.recording.is_some() && matches!(cell.act, Some(Act::Record(id)) if self.recording == Some(id));
        let (label, name) = if recording {
            (RECORDING.to_owned(), format!("{RECORDING}, Escape cancels"))
        } else {
            (cell.label.clone(), cell.name.clone())
        };
        let ink = match cell.look {
            _ if !live => theme::FAINT,
            _ if recording => theme::FG_STRONG,
            Look::Word { chosen: true } => theme::FG_STRONG,
            Look::Switch(true) | Look::Field { set: true } | Look::Action => theme::FG,
            _ => theme::MUTED,
        };
        let base = div()
            .id(SharedString::from(cell.id.clone()))
            .aria_label(name)
            .relative()
            .h(px(CELL_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .px(px(COLUMN_GAP))
            .rounded(px(theme::RADIUS_MAX))
            .text_color(ink)
            // A long one takes a second line.
            .when(self.tight, |d| {
                d.h_auto().min_h(px(CELL_HEIGHT)).max_w_full().whitespace_normal()
            })
            .when(live, |d| {
                d.hover(|s| s.bg(theme::FILL_HOVER).text_color(theme::FG_STRONG))
            });
        let toggled = |on: bool| if on { Toggled::True } else { Toggled::False };
        let drawn = match cell.look {
            Look::Switch(on) => base
                .role(Role::Switch)
                .aria_toggled(toggled(on))
                .gap(px(COLUMN_GAP))
                // Its frame ends where the fields' do.
                .mr(px(-COLUMN_GAP))
                .child(label)
                .child(switch(on, if live { ink } else { theme::FAINT }, window)),
            Look::Word { chosen } => base
                .role(Role::RadioButton)
                .aria_toggled(toggled(chosen))
                .when(chosen, |d| d.bg(theme::FILL_SELECTED))
                .child(label),
            Look::Field { .. } | Look::Action => base
                .role(Role::Button)
                .min_w(px(FIELD_WIDTH))
                .font(tabular_font(400))
                .child(div().min_w_0().child(label))
                .hairline_frame(
                    if recording {
                        theme::FG_STRONG
                    } else {
                        theme::LINE_STRONG
                    },
                    window,
                ),
            Look::Button => base.role(Role::Button).child(label),
        };
        self.control(drawn, cell, !recording, window, cx)
    }

    /// `drawn` as the focus stop `cell`, with a focus `ring`; plain while the control cannot be used.
    fn control(
        &self,
        drawn: Stateful<Div>,
        cell: &Cell,
        ring: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(handle) = self.stops.get(&cell.id).filter(|_| cell.act.is_some()) else {
            return ui_id(drawn, cell.id.clone()).into_any_element();
        };
        let focused = handle.is_focused(window);
        let id = cell.id.clone();
        let drawn = drawn
            .track_focus(handle)
            .when(focused && ring && window.last_input_was_keyboard(), |d| {
                d.child(theme::focus_ring(window))
            })
            // Enter and Space act on key down; GPUI's key-up click for them is ignored.
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if !event.is_keyboard() {
                    this.activate(&id, window, cx);
                }
            }));
        ui_focus_id(drawn, cell.id.clone(), focused).into_any_element()
    }

    fn row(&self, row: &Row, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let small = |text: String, color: theme::Color| {
            div()
                .text_size(px(SMALL_SIZE))
                .line_height(px(SMALL_LINE_HEIGHT))
                .text_color(color)
                .child(text)
        };
        let refused = self.refused.as_ref().filter(|(path, _)| *path == row.id);
        let wrong = refused.map(|(_, why)| why.clone()).or_else(|| row.problem.clone());
        let names = div()
            .flex_grow_1()
            .flex_basis(px(NAMES_WIDTH))
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .line_height(px(LINE_HEIGHT))
                    .text_color(theme::FG)
                    .child(row.title.clone()),
            )
            .children(row.about.clone().map(|about| small(about, theme::MUTED)))
            .children(wrong.map(|why| ui_id(small(why, theme::BLOCKED.color), format!("settings.error:{}", row.id))));
        let cells: Vec<AnyElement> = row.cells.iter().map(|cell| self.cell(cell, window, cx)).collect();
        let reset = row.reset.as_ref().map(|cell| self.cell(cell, window, cx));
        let tight = self.tight;
        let controls = div()
            .flex_none()
            .max_w_full()
            .flex()
            .gap(px(COLUMN_GAP))
            .when(tight, |d| d.w_full().flex_col().gap(px(COLUMN_GAP / 2.0)))
            .child(
                div()
                    .map(|d| if tight { d.w_full() } else { d.w(px(CELLS_WIDTH)) })
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(COLUMN_GAP / 2.0))
                    .children(cells),
            )
            .when(!tight || reset.is_some(), |d| {
                d.child(
                    div()
                        .map(|d| if tight { d.w_full() } else { d.w(px(RESET_WIDTH)) })
                        .flex_none()
                        .flex()
                        .justify_end()
                        .children(reset),
                )
            });
        let bare = row.cells.is_empty() && row.reset.is_none();
        ui_id(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(COLUMN_GAP))
                .py(px(ROW_PADDING))
                .child(names)
                .when(!bare, |d| d.child(controls)),
            format!("settings.row:{}", row.id),
        )
        .into_any_element()
    }

    fn section_head(&self, section: &Section, first: bool) -> AnyElement {
        let title = section.title;
        let head = div()
            .id(title)
            .role(Role::Heading)
            .aria_label(title)
            // The first one is on a line with the search field beside it.
            .h(px(if first && !self.narrow {
                side::SEARCH_HEIGHT
            } else {
                HEADER_HEIGHT
            }))
            .flex()
            .items_center()
            .font(ui_font(500))
            .text_size(px(SMALL_SIZE))
            .text_color(theme::MUTED)
            .child(title);
        div()
            .w_full()
            .when(!first, |d| d.pt(px(SECTION_GAP)))
            .child(ui_id(head, format!("settings.section:{title}")))
            .children(section.about.map(|about| {
                div()
                    .text_size(px(SMALL_SIZE))
                    .line_height(px(SMALL_LINE_HEIGHT))
                    .text_color(theme::MUTED)
                    .child(about)
            }))
            .into_any_element()
    }

    fn head(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let close = self.cell(&self.page().close, window, cx);
        let glyph = div()
            .absolute()
            .top_0()
            .left_0()
            .size(px(CLOSE_SIZE))
            .flex()
            .items_center()
            .justify_center()
            .child(icon(Icon::Close, CLOSE_ICON, theme::MUTED));
        let title = div()
            .id("settings.title")
            .role(Role::Heading)
            .aria_label(TITLE)
            .font(ui_font(TITLE_WEIGHT))
            .text_size(px(TITLE_SIZE))
            .line_height(px(LINE_HEIGHT))
            .text_color(theme::FG_STRONG)
            .child(TITLE);
        div()
            .flex_none()
            .w_full()
            .max_w(px(SIDE_WIDTH + WIDTH + 2.0 * PADDING))
            .mx_auto()
            .px(px(PADDING))
            .pt(px(PADDING))
            .pb(px(COLUMN_GAP))
            .flex()
            .flex_col()
            .gap(px(COLUMN_GAP / 2.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(ui_id(title, "settings.title"))
                    // The glyph last: the button's hover fill is under it.
                    .child(div().relative().size(px(CLOSE_SIZE)).child(close).child(glyph)),
            )
            .children(self.broken().filter(|_| !self.narrow))
            .into_any_element()
    }

    /// The mistake that makes the file unusable: below the title, in a narrow page the first line of the rows, whose
    /// room it would take.
    fn broken(&self) -> Option<AnyElement> {
        let why = self.page().broken.as_ref()?;
        let line = div()
            .line_height(px(LINE_HEIGHT))
            .text_color(theme::BLOCKED.color)
            .child(format!("{why} Nothing can be changed here meanwhile."));
        Some(ui_id(line, "settings.broken").into_any_element())
    }

    /// Follows the focus: it moves on from a control that is gone, abandoned typing or recording ends, and the row a key
    /// moved to scrolls into view.
    fn follow_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A category was chosen, by the user or for its message: the field no longer says what is in view.
        if self.search.read(cx).text() != self.shown.query() {
            cx.defer_in(window, |this, window, cx| {
                let query = this.shown.query().to_owned();
                this.search.update(cx, |search, cx| search.set_text(&query, window, cx));
            });
        }
        if let Some((id, handle)) = self.lost.take()
            && handle.is_focused(window)
            && let Some(to) = self.shown.stand_in(&id).map(str::to_owned)
        {
            cx.defer_in(window, move |this, window, cx| this.focus_stop(&to, window, cx));
            return;
        }
        if let Some(edit) = &self.editing
            && !edit.input.focus_handle(cx).is_focused(window)
        {
            cx.defer_in(window, |this, window, cx| this.finish_edit(false, window, cx));
            return;
        }
        let now = self.focused_stop(window, cx);
        if let Some(action) = self.recording
            && now != Some(format!("settings.control:{}", keys_path(action)))
        {
            self.recording = None;
            self.refused = None;
        }
        let place = if let Some(id) = self.reveal.take() {
            self.shown.place(|row| row.id == id)
        } else if now.is_some() && now != self.focused && window.last_input_was_keyboard() {
            let focused = |cell: &Cell| Some(&cell.id) == now.as_ref();
            let in_footer = self.page().footer.iter().any(focused);
            let row = self.shown.place(|row| row.cells.iter().chain(&row.reset).any(focused));
            row.or(in_footer.then(|| self.shown.lines_in_view()))
        } else {
            None
        };
        if let Some(place) = place {
            let above = usize::from(self.narrow && self.page().broken.is_some());
            self.scroll.scroll_to_item(above + place);
        }
        self.focused = now.or(self.focused.take());
    }
}

/// The frame and knob of a switch.
fn switch(on: bool, ink: theme::Color, window: &Window) -> impl IntoElement {
    div()
        .relative()
        .flex_none()
        .w(px(SWITCH.0))
        .h(px(SWITCH.1))
        .px(px(2.0))
        .flex()
        .items_center()
        .when(on, |d| d.justify_end())
        .rounded(px(theme::RADIUS_MAX))
        .child(div().size(px(KNOB)).rounded(px(theme::HAIRLINE)).bg(ink))
        .hairline_frame(if on { theme::MUTED } else { theme::LINE_STRONG }, window)
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_focus(window, cx);
        let head = self.head(window, cx);
        let side = self.side(window, cx);
        // Every row is a child of the scrolling list, so that it can be scrolled to (`Shown::place`).
        let mut children: Vec<AnyElement> = self.broken().filter(|_| self.narrow).into_iter().collect();
        let above = children.len();
        for (section, rows) in self.shown.sections() {
            children.push(self.section_head(section, children.len() == above));
            children.extend(rows.into_iter().map(|row| self.row(row, window, cx)));
        }
        if children.len() == above {
            children.push(Self::nothing_found());
        }
        children.push(self.footer(window, cx));
        let list = div()
            .id("settings.body")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .pb(px(PADDING))
            .children(children.into_iter().map(|child| {
                div()
                    .flex_none()
                    .w_full()
                    .max_w(px(WIDTH + 2.0 * PADDING))
                    .px(px(PADDING))
                    .child(child)
            }));
        let body = div()
            .relative()
            .min_w_0()
            .min_h_0()
            .child(ui_id(list, "settings.body"))
            .child(scrollbar("settings.scrollbar", &self.scroll));
        let below = div().flex_1().min_h_0().w_full().flex();
        let below = if self.narrow {
            below.flex_col().child(side).child(body.flex_1())
        } else {
            // The room left over goes half before the categories and half behind the rows, whose scrollbar stays at the
            // page's edge.
            below
                .child(div().flex_1())
                .child(side)
                .child(body.flex_grow_1().flex_shrink_1().flex_basis(px(WIDTH + 2.0 * PADDING)))
        };
        let page = div()
            .id("settings.page")
            .tab_group()
            .size_full()
            .flex()
            .flex_col()
            .font(ui_font(400))
            .text_size(px(BODY_SIZE))
            .text_color(theme::FG)
            .on_key_down(cx.listener(Self::key_down))
            .child(head)
            .child(below);
        ui_id(page, "settings.page")
    }
}
