//! The settings page in the work column (AC-CONFIG-07..14): `Settings` with its links, then every section's rows of
//! what `config.toml` holds, each with its control and `Reset`.
//!
//! Paints a [`Page`] and decides nothing: the rows, what a control asks for and where the keys go are in
//! `vm/settings.rs`. The view holds what is only here: the focus, a value being typed, the shortcut being recorded
//! and why the last change was refused. It emits [`SettingsEvent`]; the root writes the file.

use std::collections::BTreeMap;

use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Toggled, Window, div, prelude::FluentBuilder as _, px,
};
use toml::Value;

use crate::icons::Icon;
use crate::ui::scrollbar::scrollbar;
use crate::ui::text_input::{TextInput, TextInputStyle};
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
use crate::vm::settings::{Act, Cell, Look, Page, Row, Section, Step, TITLE, entered};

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
const LINK_GAP: f32 = 16.0;
/// The names never get less: the controls go below them first.
const NAMES_WIDTH: f32 = 240.0;
const CELLS_WIDTH: f32 = 264.0;
const RESET_WIDTH: f32 = 56.0;
const CELL_HEIGHT: f32 = 24.0;
const FIELD_WIDTH: f32 = 72.0;
const EDIT_WIDTH: f32 = 176.0;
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
    page: Page,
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
    /// The focused row grew by that message: it scrolls into view again.
    reveal: bool,
    scroll: ScrollHandle,
}

impl EventEmitter<SettingsEvent> for SettingsView {}

impl SettingsView {
    pub fn new(page: Page, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            page,
            stops: BTreeMap::new(),
            focused: None,
            lost: None,
            editing: None,
            recording: None,
            refused: None,
            reveal: false,
            scroll: ScrollHandle::new(),
        };
        view.sync_stops(cx);
        view
    }

    pub fn page(&self) -> &Page {
        &self.page
    }

    /// The page as the file is now; the focus stays with its control.
    pub fn set_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page == page {
            return;
        }
        self.page = page;
        self.sync_stops(cx);
        // A broken file takes the field away under the typing.
        if self.editing.as_ref().is_some_and(|e| self.page.cell(&e.stop).is_none()) {
            self.editing = None;
        }
        cx.notify();
    }

    fn sync_stops(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.page.stops().into_iter().map(str::to_owned).collect();
        if let Some(id) = self.focused.clone().filter(|id| !ids.contains(id))
            && let Some(handle) = self.stops.remove(&id)
        {
            self.lost = Some((id, handle));
        }
        self.stops.retain(|id, _| ids.contains(id));
        for id in ids {
            self.stops.entry(id).or_insert_with(|| cx.focus_handle().tab_stop(true));
        }
    }

    /// Puts the focus where the page starts.
    pub fn focus_first(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = self.page.first_stop().and_then(|id| self.stops.get(id)) {
            window.focus(handle, cx);
        }
    }

    /// The focus back on the page: the control it was last on, else the first.
    pub fn refocus(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.focused.as_ref().and_then(|id| self.stops.get(id)) {
            Some(handle) => window.focus(handle, cx),
            None => self.focus_first(window, cx),
        }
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

    /// The key at `path` was not changed, and why; it shows at its row until the next change.
    pub fn refuse(&mut self, path: &str, why: String, cx: &mut Context<Self>) {
        self.refused = Some((path.to_owned(), why));
        self.reveal = true;
        cx.notify();
    }

    /// A click, Enter or Space on the control `id`.
    fn activate(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(act) = self.page.cell(id).and_then(|cell| cell.act.clone()) else {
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
            Act::Edit { path, text } => self.edit(path, id, text, window, cx),
            Act::Record(action) => self.recording = Some(action),
        }
        cx.notify();
    }

    fn edit(&mut self, path: &'static str, stop: &str, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.page.cell(stop).map(|cell| cell.name.clone()).unwrap_or_default();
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

    /// Escape leaves the typing, else the page; the arrows move by row and within one.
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
        if key == "escape" && plain {
            cx.stop_propagation();
            cx.emit(SettingsEvent::Close);
            return;
        }
        let Some(at) = self.focused_stop(window) else { return };
        if activates(key, plain) {
            cx.stop_propagation();
            // A held key is one press.
            if !event.is_held {
                self.activate(&at, window, cx);
            }
        } else if let Some(step) = Step::parse(key, plain) {
            cx.stop_propagation();
            if let Some(to) = self.page.moved(&at, step).map(str::to_owned) {
                self.focus_stop(&to, window, cx);
            }
        }
    }

    /// The control that has the keyboard focus.
    pub fn focused_stop(&self, window: &Window) -> Option<String> {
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
            Look::Switch(true) | Look::Field { set: true } => theme::FG,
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
            Look::Field { .. } => base
                .role(Role::Button)
                .min_w(px(FIELD_WIDTH))
                .font(tabular_font(400))
                .child(label)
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
        let Some(handle) = self.stops.get(&cell.id).filter(|_| live) else {
            return ui_id(drawn, cell.id.clone()).into_any_element();
        };
        let focused = handle.is_focused(window);
        let id = cell.id.clone();
        let drawn = drawn
            .track_focus(handle)
            .when(focused && !recording && window.last_input_was_keyboard(), |d| {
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
        let controls = div()
            .flex_none()
            .max_w_full()
            .flex()
            .gap(px(COLUMN_GAP))
            .child(
                div()
                    .w(px(CELLS_WIDTH))
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(COLUMN_GAP / 2.0))
                    .children(cells),
            )
            .child(
                div()
                    .w(px(RESET_WIDTH))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .children(reset),
            );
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

    fn section_head(section: &Section) -> AnyElement {
        let title = section.title;
        let head = div()
            .id(title)
            .role(Role::Heading)
            .aria_label(title)
            .h(px(HEADER_HEIGHT))
            .flex()
            .items_center()
            .font(ui_font(500))
            .text_size(px(SMALL_SIZE))
            .text_color(theme::MUTED)
            .child(title);
        div()
            .w_full()
            .pt(px(SECTION_GAP))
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
        let close = self.cell(&self.page.close, window, cx);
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
        let links: Vec<AnyElement> = self.page.links.iter().map(|link| self.cell(link, window, cx)).collect();
        div()
            .flex_none()
            .w_full()
            .max_w(px(WIDTH + 2.0 * PADDING))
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
                    .child(div().relative().size(px(CLOSE_SIZE)).child(glyph).child(close)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    // The first link starts where the title does.
                    .ml(px(-COLUMN_GAP))
                    .gap_x(px(LINK_GAP - 2.0 * COLUMN_GAP))
                    .children(links),
            )
            .children(self.page.broken.clone().map(|why| {
                ui_id(
                    div()
                        .line_height(px(LINE_HEIGHT))
                        .text_color(theme::BLOCKED.color)
                        .child(format!("{why} Nothing can be changed here meanwhile.")),
                    "settings.broken",
                )
            }))
            .into_any_element()
    }

    /// Follows the focus: it moves on from a control that is gone, abandoned typing or recording ends, and the row a key
    /// moved to scrolls into view.
    fn follow_focus(&mut self, row_of: &BTreeMap<String, usize>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((id, handle)) = self.lost.take()
            && handle.is_focused(window)
            && let Some(to) = self.page.stand_in(&id).map(str::to_owned)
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
        let now = self.focused_stop(window);
        if let Some(action) = self.recording
            && now != Some(format!("settings.control:{}", keys_path(action)))
        {
            self.recording = None;
            self.refused = None;
        }
        let reveal = std::mem::take(&mut self.reveal);
        if now.is_none() || now == self.focused && !reveal {
            return;
        }
        if (reveal || window.last_input_was_keyboard())
            && let Some(row) = now.as_ref().and_then(|id| row_of.get(id))
        {
            self.scroll.scroll_to_item(*row);
        }
        self.focused = now;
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
        // Every row is a child of the scrolling list, so that it can be scrolled to.
        let mut row_of = BTreeMap::new();
        let mut at = 0;
        for section in &self.page.sections {
            at += 1;
            for row in &section.rows {
                let cells = row.cells.iter().chain(&row.reset);
                row_of.extend(cells.map(|cell| (cell.id.clone(), at)));
                at += 1;
            }
        }
        self.follow_focus(&row_of, window, cx);
        let head = self.head(window, cx);
        let mut children: Vec<AnyElement> = Vec::with_capacity(at);
        for section in &self.page.sections {
            children.push(Self::section_head(section));
            children.extend(section.rows.iter().map(|row| self.row(row, window, cx)));
        }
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
                    .mx_auto()
                    .px(px(PADDING))
                    .child(child)
            }));
        let page = div()
            .id("settings.page")
            .size_full()
            .flex()
            .flex_col()
            .font(ui_font(400))
            .text_size(px(BODY_SIZE))
            .text_color(theme::FG)
            .on_key_down(cx.listener(Self::key_down))
            .child(head)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(ui_id(list, "settings.body"))
                    .child(scrollbar("settings.scrollbar", &self.scroll)),
            );
        ui_id(page, "settings.page")
    }
}
