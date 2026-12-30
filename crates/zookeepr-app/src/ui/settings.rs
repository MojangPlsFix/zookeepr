//! The settings page in the work column (AC-CONFIG-07..16): `Settings`, the search field over the categories
//! (`settings/side.rs`), and beside them the rows in view of what `config.toml` holds (`settings/row.rs`), each with its
//! control and `Reset`. In a narrow column the search and the categories stand above the rows.
//!
//! Paints what a [`Shown`] has in view and decides nothing: the rows, what a control asks for, what a search finds and
//! where the keys go are in `vm/settings.rs`. The view holds what is only here: the focus, a value being typed, the
//! shortcut being recorded and why the last change was refused. It emits [`SettingsEvent`]; the root writes the file.

mod foot;
mod row;
mod select;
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
    button,
    fonts::{tabular_font, ui_font},
    icons::icon,
    test_ids::{ui_focus_id, ui_id},
    theme,
};
use crate::vm::a11y::activates;
use crate::vm::config::keys_path;
use crate::vm::settings::shortcuts::RECORDING;
use crate::vm::settings::shown::{SEARCH_ID, SEARCH_PLACEHOLDER, Shown, category_id};
use crate::vm::settings::{Act, CLOSE_ID, Cell, Look, Page, Pc, Row, Section, ServerAct, Step, TITLE, entered};
use crate::vm::sounds;
use crate::vm::update;

// The grid (DECISIONS "The settings page has a grid"): the list and the content beside each other, centred together. What
// has a fill or a line starts `FILL_INSET` before its text; what takes a value away hangs in the margin behind the content.
const SIDE_WIDTH: f32 = 176.0;
const GRID_GAP: f32 = 32.0;
const CONTENT_WIDTH: f32 = 600.0;
/// The content gets narrower down to this; then the list goes above it.
const CONTENT_MIN: f32 = 440.0;
/// The least room around the page.
const PADDING: f32 = 16.0;
const FILL_INSET: f32 = 8.0;
const MARGIN: f32 = COLUMN_GAP + TRAIL_WIDTH;
const BESIDE: f32 = 2.0 * PADDING + SIDE_WIDTH + GRID_GAP + CONTENT_MIN + MARGIN;

const TITLE_SIZE: f32 = 15.0;
const TITLE_WEIGHT: u16 = 600;
const BODY_SIZE: f32 = 13.0;
const SMALL_SIZE: f32 = 12.0;
const LINE_HEIGHT: f32 = 20.0;
const SMALL_LINE_HEIGHT: f32 = 16.0;
/// Below the title, before a heading, and between a sentence and what it is about.
const SPACE: f32 = 16.0;
const HEADER_HEIGHT: f32 = 24.0;
const ROW_PADDING: f32 = 4.0;
/// Of a row with an explanation, which belongs to its own title.
const TALL_ROW_PADDING: f32 = 8.0;
const COLUMN_GAP: f32 = 8.0;
/// Less room than this for a row's names, and its controls go below them.
const NAMES_WIDTH: f32 = 200.0;
/// A name without an explanation is short.
const SHORT_WIDTH: f32 = 120.0;
/// An explanation gets no longer lines.
const NAMES_MAX: f32 = 440.0;
const CELL_HEIGHT: f32 = 24.0;
const FIELD_WIDTH: f32 = 72.0;
const EDIT_WIDTH: f32 = 176.0;
/// Behind the values: the cross of a shortcut, then `Reset`. The values end on one line whether something is there or not.
const TRAIL_WIDTH: f32 = CELL_HEIGHT + 52.0;
/// Below this width a row's widest control would lose its left end beside that.
const TIGHT: f32 = 2.0 * PADDING + EDIT_WIDTH + COLUMN_GAP + TRAIL_WIDTH;
/// The entries of a list start this much further in than the row they belong to.
const INDENT: f32 = 16.0;
const CLOSE_ICON: f32 = 12.0;
// The switch: a frame with a square knob, as angular as everything else.
const SWITCH: (f32, f32) = (26.0, 14.0);
const KNOB: f32 = 8.0;
const SWITCH_WORD: f32 = 24.0;

/// Where the grid stands in a page that has the list beside the content.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Grid {
    /// The room before the list.
    left: f32,
    /// The content's width.
    content: f32,
}

impl Grid {
    /// In `width` px, with its lines as in `laid` px.
    fn of(width: f32, laid: f32) -> Grid {
        let content = (laid - (BESIDE - CONTENT_MIN)).clamp(CONTENT_MIN, CONTENT_WIDTH);
        let spare = width - SIDE_WIDTH - GRID_GAP - content;
        // In the middle, as soon as the margin behind the content has its room.
        let left = (spare / 2.0).min(spare - MARGIN - PADDING).max(PADDING).floor();
        Grid { left, content }
    }
}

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
    /// Take these keys out of the file.
    Reset([&'static str; 2]),
    /// Show the environment `id`, or hide it.
    Show {
        id: String,
        shown: bool,
    },
    /// Choose or play a sound.
    Sound(sounds::Ask),
    /// Do this about a newer zookeepr.
    Update(update::Action),
    /// Do this to the server `id`.
    Server {
        id: String,
        what: ServerAct,
    },
    /// Add the WSL distro `id`, or ask whether to remove it.
    Distro {
        id: String,
        add: bool,
    },
    /// Prepare a Windows PC as a server.
    Pc(Pc),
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
    grid: Grid,
    /// The width its lines are wrapped for, where that is another one than the page's.
    lines: Option<f32>,
    /// How far from the rail it begins, and its width.
    place: (f32, f32),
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
    /// The select box whose list is open.
    open: Option<select::Open>,
    places: select::Places,
    /// The action whose new shortcut is pressed next.
    recording: Option<&'static str>,
    /// Why the last change of the key at this path was not made.
    refused: Option<(String, String)>,
    /// The row that has something to say scrolls into view.
    reveal: Option<String>,
    scroll: ScrollHandle,
    side_scroll: ScrollHandle,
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
            grid: Grid::default(),
            lines: None,
            place: (0.0, 0.0),
            search,
            categories: cx.focus_handle().tab_stop(true),
            stops: BTreeMap::new(),
            focused: None,
            lost: None,
            editing: None,
            open: None,
            places: Default::default(),
            recording: None,
            refused: None,
            reveal: None,
            scroll: ScrollHandle::new(),
            side_scroll: ScrollHandle::new(),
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

    /// The page gets `width` px, `left` px from the rail: too few, and the categories go above the rows. While a side pane
    /// is on its way the page is laid out `hold` px wider (`vm::panes`), and only its place follows.
    pub fn fit(&mut self, left: f32, width: f32, hold: f32, cx: &mut Context<Self>) {
        // An open list stands where its field was.
        if std::mem::replace(&mut self.place, (left, width)) != (left, width) {
            self.open = None;
        }
        let laid = width + hold;
        let now = (laid < BESIDE, laid < TIGHT, Grid::of(width, laid));
        let lines = (hold > 0.0).then_some(laid);
        if (self.narrow, self.tight, self.grid, self.lines) != (now.0, now.1, now.2, lines) {
            (self.narrow, self.tight, self.grid) = now;
            self.lines = lines;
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
            // The close button is drawn first and comes last, after the version, which may stand before the rows.
            let index = match id.as_str() {
                CLOSE_ID => 2,
                id if id == self.page().foot.cell.id => 1,
                _ => 0,
            };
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

    /// The focus back on the page: the control it was last on or what took its place,
    /// else the first.
    pub fn refocus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.focused.as_ref().and_then(|id| {
            let instead = || self.handle(self.shown.stand_in(id)?, cx);
            self.handle(id, cx).or_else(instead)
        });
        match last {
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
        self.run(id, act, window, cx);
    }

    /// Does what the control `id` asks for.
    fn run(&mut self, id: &str, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        self.recording = None;
        self.refused = None;
        match act {
            Act::Keep => {}
            Act::Close => cx.emit(SettingsEvent::Close),
            Act::Run(action) => cx.emit(SettingsEvent::Run(action)),
            Act::Set { path, value } => cx.emit(SettingsEvent::Set { path, value }),
            Act::Reset(paths) => cx.emit(SettingsEvent::Reset(paths)),
            Act::Show { id, shown } => cx.emit(SettingsEvent::Show { id, shown }),
            Act::Copy(text) => self.copy(text, cx),
            Act::Open(address) => cx.open_url(&address),
            Act::Update(action) => cx.emit(SettingsEvent::Update(action)),
            Act::Server { id, what } => cx.emit(SettingsEvent::Server { id, what }),
            Act::Distro { id, add } => cx.emit(SettingsEvent::Distro { id, add }),
            Act::Pc(pc) => cx.emit(SettingsEvent::Pc(pc)),
            Act::Edit { path, text } => self.edit(path, id, text, window, cx),
            Act::Record(action) => self.recording = Some(action),
            Act::Select(_) => self.open_list(id, window),
            Act::Sound(ask) => cx.emit(SettingsEvent::Sound(ask)),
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
        if self.list_key(event, window, cx) {
            return;
        }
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
            .text_color(theme::FG_STRONG)
            .child(title);
        div()
            .w_full()
            .when(!first, |d| d.pt(px(SPACE)))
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

    /// The quiet heading above the first row of a group.
    fn group_head(title: &'static str) -> AnyElement {
        let head = div()
            .id(SharedString::from(format!("settings.group:{title}")))
            .role(Role::Heading)
            .aria_label(title)
            .h(px(HEADER_HEIGHT))
            .mt(px(SPACE))
            .flex()
            .items_center()
            .font(ui_font(500))
            .text_size(px(SMALL_SIZE))
            .text_color(theme::MUTED)
            .child(title);
        ui_id(head, format!("settings.group:{title}")).into_any_element()
    }

    fn head(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let cell = &self.page().close;
        let close = button::close(CLOSE_ID).aria_label(cell.name.clone());
        let close = self.control(close, cell, true, window, cx);
        let title = div()
            .id("settings.title")
            .role(Role::Heading)
            .aria_label(TITLE)
            .font(ui_font(TITLE_WEIGHT))
            .text_size(px(TITLE_SIZE))
            .line_height(px(LINE_HEIGHT))
            .text_color(theme::FG_STRONG)
            .child(TITLE);
        let place = div().flex_none().w_full();
        let place = if self.narrow {
            place.px(px(PADDING)).pt(px(PADDING)).pb(px(COLUMN_GAP))
        } else {
            place
                .flex()
                .child(div().flex_none().w(px(self.grid.left + FILL_INSET)))
                .pt(px(PADDING))
                .pb(px(SPACE))
        };
        let inside = div()
            .w_full()
            // The categories' texts stand below the title, the values end below the button.
            .map(|d| {
                if self.narrow {
                    d.max_w(px(CONTENT_WIDTH)).mx_auto()
                } else {
                    d.max_w(px(SIDE_WIDTH - FILL_INSET + GRID_GAP + self.grid.content))
                }
            })
            .flex()
            .flex_col()
            .gap(px(COLUMN_GAP))
            .child(
                div()
                    .h(px(HEADER_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(ui_id(title, "settings.title"))
                    // The cross itself ends where the values do.
                    .child(
                        div()
                            .relative()
                            .left(px((button::GLYPH_SIZE - CLOSE_ICON) / 2.0))
                            .child(close),
                    ),
            )
            .children(self.broken().filter(|_| !self.narrow));
        place.child(inside).into_any_element()
    }

    /// The mistake that makes the file unusable: below the title, in a narrow page the first line of the rows, whose
    /// room it would take.
    fn broken(&self) -> Option<AnyElement> {
        let why = self.page().broken.as_ref()?;
        let line = div()
            .line_height(px(LINE_HEIGHT))
            .text_color(theme::ERROR.color)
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
        self.check_list(now.as_deref(), window);
        if let Some(action) = self.recording
            && now != Some(format!("settings.control:{}", keys_path(action)))
        {
            self.recording = None;
            self.refused = None;
        }
        let place = if let Some(id) = self.reveal.take() {
            self.shown.place(|row| row.holds(&id))
        } else if now.is_some() && now != self.focused && window.last_input_was_keyboard() {
            let focused = |cell: &Cell| Some(&cell.id) == now.as_ref();
            let at_foot = focused(&self.page().foot.cell);
            if !self.narrow {
                // A window too low for the column scrolls it.
                let part = match now.as_deref() {
                    Some(SEARCH_ID) => Some(side::SEARCH),
                    _ if self.categories.is_focused(window) => Some(side::LIST),
                    _ => at_foot.then_some(side::FOOT),
                };
                if let Some(part) = part {
                    self.side_scroll.scroll_to_item(part);
                }
            }
            let at_foot = at_foot && self.narrow;
            let row = self.shown.place(|row| row.cells.iter().chain(&row.reset).any(focused));
            row.or(at_foot.then(|| self.shown.lines_in_view()))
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
            let mut group = None;
            let mut entry = false;
            for row in rows {
                // After the entries of a list something else begins.
                let apart = std::mem::replace(&mut entry, row.entry()) && !entry;
                // One child with its first row, so that the rows are counted as before and it comes into view with it.
                let head = row.group.filter(|title| group.replace(*title) != Some(*title));
                let row = self.row(row, window, cx);
                children.push(match head {
                    Some(title) => div().child(Self::group_head(title)).child(row).into_any_element(),
                    None if apart => div().pt(px(SPACE)).child(row).into_any_element(),
                    None => row,
                });
            }
        }
        if children.len() == above {
            children.push(Self::nothing_found());
        }
        if self.narrow {
            children.push(self.foot(window, cx));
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
                let place = div().flex_none().w_full().pr(px(PADDING));
                if self.narrow {
                    let most = CONTENT_WIDTH + 2.0 * PADDING;
                    let place = place.max_w(px(most)).mx_auto().pl(px(PADDING));
                    place.when_some(self.lines, |d, laid| d.w(px(laid.min(most))))
                } else {
                    place
                        .w(px(GRID_GAP + self.grid.content + MARGIN))
                        .pl(px(GRID_GAP))
                        .pr_0()
                }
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
            // The rows' scrollbar stays at the page's edge.
            below
                .child(div().flex_none().w(px(self.grid.left)))
                .child(side)
                .child(body.flex_1())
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
