//! The page of the tab "Files and changes", in the terminal's place: one file, or every changed file below the other
//! under headers that stay at the top while their file is read. The place, the selection and what is asked for are
//! `vm/files/view.rs`'s; [`super::code`] paints the lines.

use std::borrow::BorrowMut;
use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, CursorStyle, DispatchPhase, Entity, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseExitEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement as _, Pixels, Point, Render, Role, ScrollEvent,
    ScrollHandle, SharedString, Size, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, canvas,
    container_query, div, img, prelude::FluentBuilder as _, px,
};
use zookeepr_proto::files::{Change, ChangeGroup, ChangeKind};
use zookeepr_proto::model::LineCount;

use super::code::{self, Measure, Piece};
use super::hub::{Hub, HubEvent};
use super::look;
use super::rows::{chevron, comment_mark, counts, letter, name, plain};
use crate::icons::Icon;
use crate::ui::clipboard;
use crate::ui::fonts::ui_font;
use crate::ui::guard::{caught, held};
use crate::ui::icons::icon;
use crate::ui::root::UiZoom;
use crate::ui::scrollbar::{Scrolled, scrollbar};
use crate::ui::tabs::tooltip;
use crate::ui::test_ids::{ui_focus_id, ui_id};
use crate::ui::text_input::{TextInput, TextInputEvent, TextInputStyle};
use crate::ui::theme::{self, Hairlines as _};
use crate::vm::files::block::{Key, Metrics};
use crate::vm::files::doc::{Row, Side};
use crate::vm::files::state::Page;
use crate::vm::files::state::shown::Look;
use crate::vm::files::view::{CodeView, Hit};
use crate::vm::files::{changes, tree};
use crate::vm::keymap::Chord;
use crate::vm::metrics::{CellMetrics, TerminalFont, WheelZoom, ZoomStep};

mod bar;
mod compare;
mod finding;
mod heads;
mod instead;
mod papers;
mod parts;
mod reading;
mod table;
mod talk;

use talk::Lining;

pub const NEXT: &str = "change.next";
pub const PREV: &str = "change.prev";
pub const SPLIT: &str = "changes.split";
pub const SPACING: &str = "changes.spacing";
pub const SEND: &str = "comments.send";
pub const LOOK: &str = "file.code";
const TITLE_WEIGHT: u16 = 500;
/// Lines of an arrow key, and what of a view one page leaves in sight.
const STEP_LINES: f32 = 3.0;
const KEEP_LINES: f32 = 2.0;
/// Columns of an arrow key.
const STEP_COLUMNS: f32 = 4.0;
/// The key that turns between the code and what it is for.
const LOOK_KEY: &str = "v";
/// The key that folds the changed file he reads.
const FOLD_KEY: &str = "f";
const WRITE: &str = "Comment for the agent";
const CANNOT_SHOW: &str = "This picture cannot be shown";

/// What stands in the middle of the page and is fitted to its width.
fn in_the_middle(look: Look) -> bool {
    matches!(look, Look::Text | Look::Drawing | Look::Pages)
}

/// Where the code is and how far it is scrolled, for its scrollbar.
#[derive(Clone, Default)]
struct Scroll(Rc<Cell<Scrolling>>);

#[derive(Clone, Copy, Default)]
struct Scrolling {
    viewport: Bounds<Pixels>,
    max: f32,
    offset: f32,
    /// The scrollbar was moved here.
    to: Option<f32>,
}

impl Scrolled for Scroll {
    fn viewport(&self) -> Bounds<Pixels> {
        self.0.get().viewport
    }

    fn max(&self) -> f32 {
        self.0.get().max
    }

    fn offset(&self) -> f32 {
        self.0.get().offset
    }

    fn scroll_to(&self, offset: f32) {
        let now = self.0.get();
        self.0.set(Scrolling {
            offset,
            to: Some(offset),
            ..now
        });
    }
}

/// [`Scroll`] for the scrollbar: at the edge of the page, also while what is scrolled is laid out `hold` px wider.
#[derive(Clone)]
struct AtEdge {
    scroll: Scroll,
    hold: f32,
}

impl Scrolled for AtEdge {
    fn viewport(&self) -> Bounds<Pixels> {
        let mut at = self.scroll.viewport();
        at.origin.x += px(self.hold / 2.0);
        at.size.width -= px(self.hold);
        at
    }

    fn max(&self) -> f32 {
        self.scroll.max()
    }

    fn offset(&self) -> f32 {
        self.scroll.offset()
    }

    fn scroll_to(&self, offset: f32) {
        self.scroll.scroll_to(offset);
    }
}

pub struct FilesPage {
    hub: Entity<Hub>,
    focus: FocusHandle,
    tools: [FocusHandle; 6],
    font: TerminalFont,
    zoom: ZoomStep,
    /// The user wants the old lines beside the new ones; it is so while there is room.
    split: bool,
    fits: bool,
    scroll: Scroll,
    measure: Option<Measure>,
    /// Where the pointer is on the code.
    pointer: Option<Point<Pixels>>,
    /// Something is open over the page.
    pub covered: bool,
    /// How much wider than the page its lines are wrapped and its pictures fitted, while a side pane is on its way.
    pub hold: f32,
    /// The lines a comment is to be on, while the pointer chooses them.
    lining: Option<Lining>,
    /// Where comments are written, and for which box.
    field: Entity<TextInput>,
    boxed: Option<u32>,
    /// How far the box is scrolled that is higher than its room, and the row its caret was in then.
    box_scroll: ScrollHandle,
    box_caret: Cell<usize>,
    /// The button is down on the code: the selection follows the pointer.
    selecting: bool,
    /// The chords in the tooltips of the tools.
    chords: [Option<Chord>; 5],
    /// A Markdown text on the page.
    reading: reading::Reading,
    /// The wheel with Ctrl over the pages of a PDF.
    zooming: WheelZoom,
    /// The open find line.
    find: Option<finding::Finding>,
}

/// Runs `act`, which lays out or draws what is on the page. Where it panics nothing stands there in this frame, and something
/// simpler from the next one on ([`crate::vm::files::state::Files::broke`]).
fn guarded<C: BorrowMut<App>, R>(
    hub: &Entity<Hub>,
    window: &mut Window,
    cx: &mut C,
    act: impl FnOnce(&mut Window, &mut C) -> R,
) -> Option<R> {
    let done = caught(|| act(window, cx));
    if done.is_none() {
        let hub = hub.clone();
        cx.borrow_mut().defer(move |cx| {
            hub.update(cx, |hub, cx| hub.act(cx, |files, _| files.broke()));
        });
    }
    done
}

/// A file may stand in two groups.
fn ui_key(key: &Key) -> String {
    match key {
        Key::Plain(path) => path.clone(),
        Key::File(id) => changes::Key::File(id.clone()).ui_key(),
        Key::Endings(group) => changes::Key::Endings(*group).ui_key(),
    }
}

impl Focusable for FilesPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl FilesPage {
    pub fn new(hub: Entity<Hub>, split: bool, cx: &mut Context<Self>) -> FilesPage {
        cx.observe(&hub, |_, _, cx| cx.notify()).detach();
        let stop = |cx: &mut Context<Self>| cx.focus_handle().tab_stop(true);
        let field = cx.new(|cx| {
            TextInput::new(WRITE, TextInputStyle::field(), cx)
                .named(WRITE)
                .with_lines()
        });
        cx.subscribe(&field, |this, field, TextInputEvent::Changed, cx| {
            // Emptied or filled for another box, or of one that is not there any more.
            if !this.box_open(cx) {
                return;
            }
            let text = field.read(cx).text().to_owned();
            this.hub
                .update(cx, |hub, cx| hub.act(cx, |files, _| files.write(&text)));
        })
        .detach();
        FilesPage {
            hub,
            focus: stop(cx),
            tools: [stop(cx), stop(cx), stop(cx), stop(cx), stop(cx), stop(cx)],
            font: TerminalFont::DEFAULT,
            zoom: ZoomStep::DEFAULT,
            split,
            fits: true,
            scroll: Scroll::default(),
            measure: None,
            pointer: None,
            covered: false,
            hold: 0.0,
            lining: None,
            field,
            boxed: None,
            box_scroll: ScrollHandle::new(),
            box_caret: Cell::new(0),
            selecting: false,
            chords: [None; 5],
            reading: reading::Reading::default(),
            zooming: WheelZoom::default(),
            find: None,
        }
    }

    /// The terminal's font and zoom, in which code is written too.
    pub fn set_font(&mut self, font: TerminalFont, zoom: ZoomStep, cx: &mut Context<Self>) {
        if (self.font, self.zoom) != (font, zoom) {
            (self.font, self.zoom) = (font, zoom);
            cx.notify();
        }
    }

    /// Another worktree: what the pointer and the keyboard were about is not here.
    pub fn moved(&mut self, window: &Window, cx: &mut Context<Self>) {
        (self.lining, self.selecting, self.pointer, self.boxed) = (None, false, None, None);
        self.reading = reading::Reading::default();
        self.find = None;
        self.field.update(cx, |field, cx| field.set_text("", window, cx));
    }

    pub fn set_chords(&mut self, chords: [Option<Chord>; 5]) {
        self.chords = chords;
    }

    pub fn set_split(&mut self, split: bool, cx: &mut Context<Self>) {
        self.split = split;
        cx.notify();
    }

    /// Whether `at` is on the code.
    pub fn covers(&self, at: Point<Pixels>) -> bool {
        self.scroll.viewport().contains(&at)
    }

    /// Whether the keyboard is in the open comment box.
    pub fn writes(&self, window: &Window, cx: &App) -> bool {
        self.boxed.is_some() && self.field.focus_handle(cx).is_focused(window)
    }

    /// The keyboard comes to the page: into the box that is open.
    pub fn refocus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = match self.boxed {
            Some(_) => self.field.focus_handle(cx),
            None => self.focus.clone(),
        };
        window.focus(&handle, cx);
    }

    /// Whether there is room for two columns.
    pub fn fits_split(&self) -> bool {
        self.fits
    }

    /// The selected code; `None` without a selection.
    pub fn selection(&self, cx: &App) -> Option<String> {
        match self.look(cx) {
            Look::Text => self.hub.read(cx).files().shown.text.copy(),
            Look::Table => self.hub.read(cx).files().shown.table.copy(),
            Look::Pages => None,
            Look::Code | Look::Drawing => self.hub.read(cx).files().view()?.copy().filter(|text| !text.is_empty()),
        }
    }

    /// Copies the selected code; false without one.
    pub fn copy(&self, cx: &mut Context<Self>) -> bool {
        let text = self.selection(cx);
        let copied = text.is_some();
        if let Some(text) = text {
            let done = clipboard::copy(text, cx);
            self.hub.update(cx, |_, cx| cx.emit(HubEvent::Copied(done)));
        }
        copied
    }

    fn view<R>(&self, cx: &mut Context<Self>, act: impl FnOnce(&mut CodeView) -> R) -> Option<R> {
        self.hub
            .update(cx, |hub, cx| hub.act(cx, |files, _| files.view_mut().map(act)))
    }

    /// Up or down by `pages` views.
    pub fn page_by(&self, pages: f32, cx: &mut Context<Self>) {
        match self.look(cx) {
            Look::Text => return self.read_on(pages, cx),
            Look::Table => return self.page_table(pages, cx),
            Look::Pages => return self.leaf(pages, cx),
            Look::Code | Look::Drawing => {}
        }
        self.view(cx, |view| {
            let m = view.metrics();
            let page = (view.height() - m.header - KEEP_LINES * m.line).max(m.line);
            view.scroll_by(f64::from(pages * page));
        });
    }

    pub fn to_end(&self, end: bool, cx: &mut Context<Self>) {
        match self.look(cx) {
            Look::Text => return self.text(cx, |text| text.scroll_to(if end { f64::MAX } else { 0.0 })),
            Look::Table => return self.table_to_end(end, cx),
            Look::Pages => return self.pages(cx, |pages| pages.scroll_to(if end { f64::MAX } else { 0.0 })),
            Look::Code | Look::Drawing => {}
        }
        self.view(cx, |view| view.scroll_to(if end { f64::MAX } else { 0.0 }));
    }

    pub fn step(&self, forward: bool, cx: &mut Context<Self>) {
        self.view(cx, |view| view.step(forward));
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.field.focus_handle(cx).is_focused(window) {
            return self.box_key(event, window, cx);
        }
        // The find line hears its keys itself, and those it does not know do nothing here.
        if self.finds(window, cx) {
            return;
        }
        let (key, m) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        let opens = key == finding::KEY && m.control && !m.shift && !m.alt;
        if opens || key == "escape" && !m.modified() && self.find.is_some() {
            match opens {
                true => self.open_find(window, cx),
                false => drop(self.close_find(window, cx)),
            }
            cx.stop_propagation();
            return;
        }
        if self.has_pages(cx) {
            if self.pages_key(event, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if self.look(cx) != Look::Code {
            return self.reading_key(event, window, cx);
        }
        let line = |lines: f32, this: &Self, cx: &mut Context<Self>| {
            this.view(cx, |view| view.scroll_by(f64::from(lines * view.metrics().line)));
        };
        let column = |columns: f32, this: &Self, cx: &mut Context<Self>| {
            let room = this.measure.map_or(1.0, |m| m.room());
            this.view(cx, |view| view.scroll_left(view.left + columns, room));
        };
        if m.control && !m.alt && !m.shift {
            match key {
                "a" => {
                    self.view(cx, CodeView::select_all);
                }
                "c" => {
                    self.copy(cx);
                }
                "home" => self.to_end(false, cx),
                "end" => self.to_end(true, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        if m.control || m.alt || m.platform {
            return;
        }
        let stage = match event.keystroke.key_char.as_deref().unwrap_or(key) {
            "+" => Some(true),
            "-" => Some(false),
            _ => None,
        };
        if let Some(stage) = stage {
            self.stage_chosen(stage, cx);
            cx.stop_propagation();
            return;
        }
        if self.comment_key(event, window, cx) {
            cx.stop_propagation();
            return;
        }
        if !m.shift && self.file_key(key, cx) {
            cx.stop_propagation();
            return;
        }
        match key {
            "escape" => self.hub.update(cx, |_, cx| cx.emit(HubEvent::Back)),
            "up" => line(-STEP_LINES, self, cx),
            "down" => line(STEP_LINES, self, cx),
            "left" => column(-STEP_COLUMNS, self, cx),
            "right" => column(STEP_COLUMNS, self, cx),
            "pageup" => self.page_by(-1.0, cx),
            "pagedown" => self.page_by(1.0, cx),
            "space" => self.page_by(if m.shift { -1.0 } else { 1.0 }, cx),
            "home" => self.to_end(false, cx),
            "end" => self.to_end(true, cx),
            LOOK_KEY if !m.shift && self.hub.read(cx).files().turns() => self.turn_look(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.measure else { return };
        let delta = event.delta.pixel_delta(px(m.line));
        let (mut x, mut y) = (f32::from(delta.x), f32::from(delta.y));
        if event.modifiers.shift && x == 0.0 {
            (x, y) = (y, 0.0);
        }
        if self.has_pages(cx) {
            return self.wheel_pages(x, y, event, cx);
        }
        if self.look(cx) != Look::Code {
            return self.scroll_text(x, y, event.position, cx);
        }
        self.view(cx, |view| {
            view.scroll_by(f64::from(-y));
            view.scroll_left(view.left - x / m.advance, m.room());
        });
    }

    // The pointer on the code.

    /// The line of file `path` under the pointer, else the first in sight.
    pub fn line_of(&self, path: &str, cx: &App) -> Option<u32> {
        if matches!(self.look(cx), Look::Text | Look::Table) {
            return Some(self.text_line(cx));
        }
        let view = self.hub.read(cx).files().view()?;
        let top = self.scroll.viewport().top();
        let at = self.pointer.map(|at| f32::from(at.y - top));
        at.and_then(|y| view.line_below(path, y))
            .or_else(|| view.line_below(path, 0.0))
    }

    /// The place in the text at `at` (window px); beside the code, the nearest in the same line.
    fn pos_at(&self, at: Point<Pixels>, window: &Window, cx: &App) -> Option<crate::vm::files::view::Pos> {
        let m = self.measure?;
        let origin = self.scroll.viewport().origin;
        let (x, y) = (f32::from(at.x - origin.x), f32::from(at.y - origin.y));
        let view = self.hub.read(cx).files().view()?;
        let Some(Hit::Row(block, row)) = view.hit(y) else {
            return None;
        };
        let side = m.side(x);
        let of = view.blocks.get(block)?;
        let line = crate::vm::files::doc::Doc::line_of(*of.rows.get(row)?, side)?;
        let column = if m.split && side == Side::New { m.column } else { 0.0 };
        let into = x - column - m.code + view.left * m.advance;
        let byte = code::byte_at(of.doc.as_ref()?, line, into.max(0.0), &m, window);
        view.pos(block, row, side, byte)
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if self.begin_lining(event.position, event.modifiers.shift, window, cx) {
            return;
        }
        let pos = self.pos_at(event.position, window, cx);
        let clicks = event.click_count;
        self.selecting = pos.is_some() && clicks == 1;
        self.view(cx, |view| match pos {
            Some(pos) if clicks == 1 => view.press(pos),
            Some(pos) => view.select(&pos, clicks > 2),
            None => {
                view.deselect();
            }
        });
    }

    fn drag(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            (self.selecting, self.lining) = (false, None);
            return;
        }
        if self.lining.is_some() {
            return self.go_on_lining(event, cx);
        }
        let bounds = self.scroll.viewport();
        // Beyond an end the code comes after the pointer.
        let over = f32::from(
            (event.position.y - bounds.bottom()).max(px(0.0)) + (event.position.y - bounds.top()).min(px(0.0)),
        );
        if over != 0.0 {
            self.view(cx, |view| view.scroll_by(f64::from(over)));
        }
        let inside = event
            .position
            .y
            .clamp(bounds.top(), (bounds.bottom() - px(1.0)).max(bounds.top()));
        if let Some(pos) = self.pos_at(Point::new(event.position.x, inside), window, cx) {
            self.view(cx, |view| view.extend(pos));
        }
    }

    // The code.

    /// The code in a space of `size`: measured in the frame that draws it, so that neither lags behind the window.
    fn body(&mut self, size: Size<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (width, height) = (f32::from(size.width), f32::from(size.height));
        let changes = self.hub.read(cx).files().page() == Some(&Page::Changes);
        // The columns of code follow the edge of a pane, as nothing in them is wrapped. What is wrapped or drawn to fit has
        // the width it will have, and stands in the middle of the page as before.
        let (hold, laid) = (self.hold, width + self.hold);
        self.fits = laid >= look::SPLIT_MIN;
        let split = changes && self.split && self.fits;
        let Some(cell) = CellMetrics::terminal(self.font, self.zoom, window.scale_factor()) else {
            return div().into_any_element();
        };
        let zoom = UiZoom::get(cx);
        let moved = self.scroll.0.get().to;
        let look = self.look(cx);
        let digits = self.hub.read(cx).files().view().map_or(0, CodeView::digits);
        let m = Measure::new(&cell, width, digits, split, changes);
        let metrics = Metrics {
            line: m.line,
            note: zoom.scaled(look::NOTE),
            header: zoom.scaled(look::HEADER),
        };
        self.measure = Some(m);
        let instead = self.instead(cx).or_else(|| self.said_line(&m, metrics.note, zoom, cx));
        let hub = self.hub.clone();
        let body = |this: &mut Self, height: f32, window: &mut Window, cx: &mut Context<Self>| {
            let drawn = guarded(&hub, window, cx, |window, cx| match look {
                Look::Code => this.code(&m, metrics, height, moved, window, cx),
                Look::Text => this.read_text((laid, height), &cell, moved, window, cx),
                Look::Drawing => this.drawing((laid, height), window, cx),
                Look::Pages => this.papers((laid, height), moved, window, cx),
                Look::Table => this.table((width, height), &m, moved, window, cx),
            });
            drawn.unwrap_or_else(|| div().into_any_element())
        };
        let body = |this: &mut Self, height: f32, window: &mut Window, cx: &mut Context<Self>| {
            let shown = body(this, height, window, cx);
            if hold == 0.0 || !in_the_middle(look) {
                return shown;
            }
            let middle = div().absolute().top_0().bottom_0().left(px(-hold / 2.0)).w(px(laid));
            let place = div().relative().size_full().overflow_hidden();
            place.child(middle.child(shown)).into_any_element()
        };
        let Some((over, open)) = self.loose_box(instead.is_some(), height, &m, window, cx) else {
            return instead.unwrap_or_else(|| body(self, height, window, cx));
        };
        // The open box has its own room above what is not its file.
        let over = over.min(height);
        let below = instead.unwrap_or_else(|| body(self, height - over, window, cx));
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .absolute()
                    .top(px(over))
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .overflow_hidden()
                    .child(below),
            )
            .child(open)
            .into_any_element()
    }

    /// The files as they are scrolled, in `height` px.
    fn code(
        &mut self,
        m: &Measure,
        metrics: Metrics,
        height: f32,
        moved: Option<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let changes = self.hub.read(cx).files().page() == Some(&Page::Changes);
        let split = m.split;
        // The size decides which diffs are near: they are asked for right after.
        held(&self.hub, cx, |hub, cx| {
            hub.lay_out(cx, |view| {
                view.set_size(metrics, height);
                view.set_split(split);
                if let Some(to) = moved {
                    view.scroll_to(f64::from(to));
                }
                view.scroll_left(view.left, m.room());
            });
        });
        self.measure_comments(m, window, cx);
        self.measure_compared(m.whole() + self.hold, window, cx);
        let cx = &*cx;
        let files = self.hub.read(cx).files();
        let Some(view) = files.view() else {
            return div().into_any_element();
        };
        self.scroll.0.set(Scrolling {
            viewport: self.scroll.viewport(),
            max: view.furthest() as f32,
            offset: view.position() as f32,
            to: None,
        });
        let pieces = code::pieces(view, |at, row, side| self.marked(files, view, at, row, side));
        let mut headers: Vec<AnyElement> = Vec::new();
        let sticky = view.sticky();
        if changes {
            for seen in view.seen() {
                if Some(seen.block) != sticky.map(|(at, _)| at) {
                    headers.extend(self.header(view, seen.block, seen.y, window, cx));
                }
            }
            headers.extend(sticky.and_then(|(at, up)| self.header(view, at, up, window, cx)));
        }
        let mut notes = self.notes(view, m, window, cx);
        notes.extend(self.comment_button(files, m, cx));
        if changes {
            notes.extend(self.part_buttons(view, m, cx));
        }
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(self.canvas(pieces, view.left, *m, cx))
            .when(split, |d| {
                let line = div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(m.column))
                    .w(theme::hairline(window))
                    .bg(theme::LINE);
                d.child(line)
            })
            // A comment goes over both columns.
            .children(notes)
            .children(self.open_elsewhere(m, metrics.note, UiZoom::get(cx), cx))
            .children(headers)
            .into_any_element()
    }

    fn canvas(&self, pieces: Vec<Piece>, left: f32, m: Measure, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (scroll, page, hub) = (self.scroll.clone(), cx.entity(), self.hub.clone());
        let code = canvas(
            move |bounds, _, _| {
                let now = scroll.0.get();
                scroll.0.set(Scrolling {
                    viewport: bounds,
                    ..now
                });
            },
            move |bounds, (), window, cx| {
                guarded(&hub, window, cx, |window, cx| {
                    code::paint(&pieces, bounds, left, &m, window, cx);
                });
                // Heard in the whole window: the pointer may leave the code with the button down, and the buttons over the
                // code stay while it is on them. A press and its release can come before the next frame.
                let (moved, up, left) = (page.clone(), page.clone(), page);
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        moved.update(cx, |page, cx| {
                            // Under a menu it stays where that was opened.
                            if page.covered {
                                return;
                            }
                            page.point(bounds.contains(&event.position).then_some(event.position), cx);
                            if page.selecting || page.lining.is_some() {
                                page.drag(event, window, cx);
                            }
                        });
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        up.update(cx, |page, cx| {
                            if page.selecting || page.lining.is_some() {
                                page.selecting = false;
                                page.end_lining(window, cx);
                                cx.notify();
                            }
                        });
                    }
                });
                window.on_mouse_event(move |_: &MouseExitEvent, _, _, cx| {
                    left.update(cx, |page, cx| page.point(None, cx));
                });
            },
        )
        .size_full();
        let area = div()
            .id("page.code")
            .size_full()
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .child(code);
        ui_id(area, "page.code")
    }
}

impl Render for FilesPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.box_open(cx) {
            cx.defer_in(window, |this, window, cx| this.follow_box(window, cx));
        }
        let focused = self.focus.is_focused(window);
        let label = match self.hub.read(cx).files().page() {
            Some(Page::File(path)) => plain(tree::name(path)),
            _ => "Changes".into(),
        };
        let writes = self.hub.read(cx).files().comments.open().is_some();
        let instead = self.instead(cx);
        let pictured = instead.is_some() || self.look(cx) == Look::Drawing;
        let body = instead.filter(|_| !writes).unwrap_or_else(|| {
            let page = cx.entity();
            container_query(move |size, window, cx| page.update(cx, |page, cx| page.body(size, window, cx)))
                .into_any_element()
        });
        let at_edge = AtEdge {
            scroll: self.scroll.clone(),
            hold: if in_the_middle(self.look(cx)) { self.hold } else { 0.0 },
        };
        let page = div()
            .id("page")
            .role(Role::Document)
            .aria_label(label)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_scroll(cx.listener(Self::wheel))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::BG)
            .children(self.bar(window, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(body)
                    .children((!pictured).then(|| scrollbar("page.scrollbar", &at_edge)))
                    .children(self.find_line(window, cx)),
            );
        ui_focus_id(page, "page", focused)
    }
}
