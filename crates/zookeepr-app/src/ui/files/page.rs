//! The page of the tab "Files and changes", in the terminal's place: one file, or every changed file below the other
//! under headers that stay at the top while their file is read. The place, the selection and what is asked for are
//! `vm/files/view.rs`'s; [`super::code`] paints the lines.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, ClipboardItem, Context, CursorStyle, DispatchPhase, Entity, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, ParentElement as _, Pixels, Point, Render, Role, ScrollEvent, SharedString, Size,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, canvas, container_query, div, img,
    prelude::FluentBuilder as _, px,
};
use zookeepr_proto::files::ChangeGroup;
use zookeepr_proto::model::LineCount;

use super::code::{self, Measure, Piece};
use super::hub::{Hub, HubEvent};
use super::list::FilesList;
use super::look;
use super::rows::{Tool, counts, letter, name, plain, tool};
use crate::icons::Icon;
use crate::ui::fonts::ui_font;
use crate::ui::icons::icon;
use crate::ui::root::UiZoom;
use crate::ui::scrollbar::{Scrolled, scrollbar};
use crate::ui::tabs::tooltip;
use crate::ui::test_ids::{ui_focus_id, ui_id};
use crate::ui::theme::{self, Hairlines as _};
use crate::vm::a11y;
use crate::vm::files::block::{Key, LOADING, Metrics};
use crate::vm::files::doc::{Row, Side};
use crate::vm::files::state::Page;
use crate::vm::files::view::{CodeView, Hit};
use crate::vm::files::{changes, tree};
use crate::vm::keymap::Chord;
use crate::vm::metrics::{CellMetrics, TerminalFont, ZoomStep};

mod parts;

pub const NEXT: &str = "change.next";
pub const PREV: &str = "change.prev";
pub const SPLIT: &str = "changes.split";
pub const SPACING: &str = "changes.spacing";
const TIP_SPLIT: &str = "Side by side";
const TIP_NO_ROOM: &str = "Side by side needs a wider window";
const TIP_SPACING: &str = "Hide spacing changes";
const TIP_SPACING_ON: &str = "Show spacing changes";
const SPACING_HIDDEN: &str = "Spacing hidden";
const MOVED: &str = "Moved";
const TIP_MOVED: &str = "Lines on blue only moved: they stand unchanged at another place";
const TITLE_WEIGHT: u16 = 500;
/// Lines of an arrow key, and what of a view one page leaves in sight.
const STEP_LINES: f32 = 3.0;
const KEEP_LINES: f32 = 2.0;
/// Columns of an arrow key.
const STEP_COLUMNS: f32 = 4.0;
const CANNOT_SHOW: &str = "This picture cannot be shown";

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

pub struct FilesPage {
    hub: Entity<Hub>,
    focus: FocusHandle,
    tools: [FocusHandle; 4],
    font: TerminalFont,
    zoom: ZoomStep,
    /// The user wants the old lines beside the new ones; it is so while there is room.
    split: bool,
    fits: bool,
    scroll: Scroll,
    measure: Option<Measure>,
    /// Where the pointer is on the code.
    pointer: Option<Point<Pixels>>,
    /// The button is down on the code: the selection follows the pointer.
    selecting: bool,
    /// The chords in the tooltips of the tools.
    chords: [Option<Chord>; 4],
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
        FilesPage {
            hub,
            focus: stop(cx),
            tools: [stop(cx), stop(cx), stop(cx), stop(cx)],
            font: TerminalFont::DEFAULT,
            zoom: ZoomStep::DEFAULT,
            split,
            fits: true,
            scroll: Scroll::default(),
            measure: None,
            pointer: None,
            selecting: false,
            chords: [None; 4],
        }
    }

    /// The terminal's font and zoom, in which code is written too.
    pub fn set_font(&mut self, font: TerminalFont, zoom: ZoomStep, cx: &mut Context<Self>) {
        if (self.font, self.zoom) != (font, zoom) {
            (self.font, self.zoom) = (font, zoom);
            cx.notify();
        }
    }

    pub fn set_chords(&mut self, chords: [Option<Chord>; 4]) {
        self.chords = chords;
    }

    pub fn set_split(&mut self, split: bool, cx: &mut Context<Self>) {
        self.split = split;
        cx.notify();
    }

    /// Whether there is room for two columns.
    pub fn fits_split(&self) -> bool {
        self.fits
    }

    /// The selected code; `None` without a selection.
    pub fn selection(&self, cx: &App) -> Option<String> {
        self.hub.read(cx).files().view()?.copy().filter(|text| !text.is_empty())
    }

    /// Copies the selected code; false without one.
    pub fn copy(&self, cx: &mut Context<Self>) -> bool {
        let text = self.selection(cx);
        let copied = text.is_some();
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        copied
    }

    fn view<R>(&self, cx: &mut Context<Self>, act: impl FnOnce(&mut CodeView) -> R) -> Option<R> {
        self.hub
            .update(cx, |hub, cx| hub.act(cx, |files, _| files.view_mut().map(act)))
    }

    /// Up or down by `pages` views.
    pub fn page_by(&self, pages: f32, cx: &mut Context<Self>) {
        self.view(cx, |view| {
            let m = view.metrics();
            let page = (view.height() - m.header - KEEP_LINES * m.line).max(m.line);
            view.scroll_by(f64::from(pages * page));
        });
    }

    pub fn to_end(&self, end: bool, cx: &mut Context<Self>) {
        self.view(cx, |view| view.scroll_to(if end { f64::MAX } else { 0.0 }));
    }

    pub fn step(&self, forward: bool, cx: &mut Context<Self>) {
        self.view(cx, |view| view.step(forward));
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (key, m) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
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
        self.view(cx, |view| {
            view.scroll_by(f64::from(-y));
            view.scroll_left(view.left - x / m.advance, m.room());
        });
    }

    // The pointer on the code.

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
            self.selecting = false;
            return;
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

    // The bar.

    fn bar(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let files = hub.files();
        let zoom = UiZoom::get(cx);
        let bar = div()
            .relative()
            .w_full()
            .h(px(zoom.scaled(look::HEADER)))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(look::CODE_PADDING))
            .pl(px(look::PADDING))
            .pr(px(look::LEAD_GAP))
            .text_size(px(zoom.scaled(look::ROW_TEXT)))
            .font(ui_font(TITLE_WEIGHT))
            .text_color(theme::FG_STRONG)
            .hairlines(theme::Sides::BOTTOM, theme::LINE, window);
        let muted = |text: SharedString| name(text).font(ui_font(400)).text_color(theme::MUTED);
        let run = |id: &'static str| {
            let hub = self.hub.clone();
            move |_: &mut Window, cx: &mut App| hub.update(cx, |_, cx| cx.emit(HubEvent::Run(id)))
        };
        match files.page()? {
            Page::File(path) => {
                let hub = self.hub.clone();
                let of = path.clone();
                let menu = move |_: &mut Window, cx: &mut App| {
                    hub.update(cx, |_, cx| cx.emit(HubEvent::Menu(of.clone())));
                };
                let more = Tool {
                    id: "page.more",
                    tip: "More actions".into(),
                    icon: Icon::More,
                    on: false,
                    off: false,
                };
                let bar = bar
                    .child(ui_id(div().flex_none().child(plain(tree::name(path))), "page.title"))
                    .child(muted(plain(tree::parent(path))))
                    .child(div().flex_1())
                    .child(tool(more, &self.tools[0], window, menu));
                Some(ui_id(bar, "page.bar").into_any_element())
            }
            Page::Changes => {
                let count = files.list.count();
                let told = if count == 1 {
                    "1 file".to_owned()
                } else {
                    format!("{count} files")
                };
                let step = |id, action, label: &str, chord: Option<Chord>, icon, focus: &FocusHandle| {
                    let look = Tool {
                        id,
                        tip: a11y::tooltip(label, chord).into(),
                        icon,
                        on: false,
                        off: count == 0,
                    };
                    tool(look, focus, window, run(action))
                };
                let spaced = !files.ignore_spacing();
                let spacing = Tool {
                    id: "page.spacing",
                    tip: a11y::tooltip(if spaced { TIP_SPACING } else { TIP_SPACING_ON }, self.chords[2]).into(),
                    icon: Icon::Whitespace,
                    on: !spaced,
                    off: false,
                };
                let split = Tool {
                    id: "page.split",
                    tip: a11y::tooltip(if self.fits { TIP_SPLIT } else { TIP_NO_ROOM }, self.chords[3]).into(),
                    icon: Icon::SplitView,
                    on: self.split && self.fits,
                    off: !self.fits,
                };
                // Said only while one is in sight.
                let moved = files.view().is_some_and(CodeView::moved_in_sight).then(|| {
                    let swatch = div().size(px(look::ICON_SMALL)).flex_none().bg(look::MOVED).hairlines(
                        theme::Sides::ALL,
                        look::MOVED_NUMBER,
                        window,
                    );
                    let legend = div()
                        .id("page.moved")
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(look::LEAD_GAP))
                        .child(swatch)
                        .child(muted(MOVED.into()))
                        .tooltip(|_, cx| tooltip(TIP_MOVED, cx));
                    ui_id(legend, "page.moved")
                });
                let title = FilesList::scope(hub);
                let bar = bar
                    .child(ui_id(div().min_w_0().truncate().child(title), "page.title"))
                    .children((count > 0).then(|| muted(told.into()).flex_none()))
                    .children(counts(files.list.lines(), zoom))
                    .children(moved)
                    .child(div().flex_1())
                    .child(step(
                        "page.prev",
                        PREV,
                        "Previous change",
                        self.chords[0],
                        Icon::ChevronUp,
                        &self.tools[0],
                    ))
                    .child(step(
                        "page.next",
                        NEXT,
                        "Next change",
                        self.chords[1],
                        Icon::ChevronDown,
                        &self.tools[1],
                    ))
                    .children((!spaced).then(|| muted(SPACING_HIDDEN.into()).flex_none()))
                    .child(tool(spacing, &self.tools[2], window, run(SPACING)))
                    .child(tool(split, &self.tools[3], window, run(SPLIT)));
                Some(ui_id(bar, "page.bar").into_any_element())
            }
        }
    }

    // The code.

    /// The header of file `at`, `y` below the view's top.
    fn header(&self, view: &CodeView, at: usize, y: f32, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let block = view.blocks.get(at)?;
        let zoom = UiZoom::get(cx);
        let (title, folder, lines) = match (&block.key, &block.change) {
            (Key::Endings(_), _) => (SharedString::from("Line endings"), None, LineCount::default()),
            (key, change) => {
                let path = key.path();
                let from = change.as_ref().and_then(|change| change.old_path.as_deref());
                let folder = match from {
                    Some(from) => format!("{}  from {}", plain(tree::parent(path)), plain(from)),
                    None => plain(tree::parent(path)).to_string(),
                };
                let lines = change.as_ref().map_or(LineCount::default(), |change| LineCount {
                    added: change.added.unwrap_or(0),
                    removed: change.removed.unwrap_or(0),
                });
                (plain(tree::name(path)), Some(folder.trim().to_owned()), lines)
            }
        };
        let id = format!("page.file:{}", ui_key(&block.key));
        let stage = match &block.key {
            Key::File(id) if id.group == ChangeGroup::Staged => Some((id.path.clone(), false, "Unstage", Icon::Remove)),
            Key::File(id) if id.group == ChangeGroup::Unstaged => Some((id.path.clone(), true, "Stage", Icon::Add)),
            _ => None,
        };
        let stage = stage.map(|(path, stage, label, glyph)| {
            let id = format!("{id}.stage");
            let button = div()
                .id(SharedString::from(id.clone()))
                .role(Role::Button)
                .aria_label(label)
                .size(px(look::TOOL))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .hover(|s| s.bg(theme::FILL_SELECTED))
                .child(icon(glyph, look::ICON_SMALL, theme::MUTED))
                .tooltip(move |_, cx| tooltip(label, cx))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let paths = vec![path.clone()];
                    this.hub
                        .update(cx, |hub, cx| hub.act(cx, |files, _| files.stage(paths, stage)));
                }));
            ui_id(button, id)
        });
        let menu = matches!(block.key, Key::File(_)).then(|| block.path().to_owned());
        let header = div()
            .id(SharedString::from(id.clone()))
            .role(Role::Heading)
            .aria_label(plain(block.path()))
            .absolute()
            .top(px(y))
            .left_0()
            .w_full()
            .h(px(view.metrics().header))
            .flex()
            .items_center()
            .gap(px(look::CODE_PADDING))
            .px(px(look::PADDING))
            .bg(theme::FILL_HOVER)
            .font(ui_font(TITLE_WEIGHT))
            .text_size(px(zoom.scaled(look::ROW_TEXT)))
            .text_color(theme::FG_STRONG)
            .occlude()
            .children(block.change.as_ref().map(|change| letter(change.kind)))
            .child(div().flex_none().child(title))
            .children(folder.map(|folder| name(folder.into()).font(ui_font(400)).text_color(theme::MUTED)))
            .child(div().flex_1())
            .children(counts(lines, zoom))
            .children(stage)
            .hairlines(theme::Sides::BOTTOM, theme::LINE, window)
            .when_some(menu, |d, path| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        let path = path.clone();
                        this.hub.update(cx, |_, cx| cx.emit(HubEvent::Menu(path)));
                    }),
                )
            });
        Some(ui_id(header, id).into_any_element())
    }

    /// The lines about the code that are in sight: gaps, which open, and notes.
    fn notes(&self, view: &CodeView, m: &Measure, cx: &Context<Self>) -> Vec<AnyElement> {
        let zoom = UiZoom::get(cx);
        let mut notes = Vec::new();
        for seen in view.seen() {
            let block = &view.blocks[seen.block];
            for row in seen.rows.clone() {
                let y = seen.y + block.top(row, view.metrics());
                let line = |text: SharedString| {
                    div()
                        .absolute()
                        .top(px(y))
                        .left(px(m.code))
                        .right_0()
                        .h(px(view.metrics().note))
                        .flex()
                        .items_center()
                        .gap(px(look::CODE_PADDING))
                        .text_size(px(zoom.scaled(look::SMALL_TEXT)))
                        .text_color(theme::MUTED)
                        .child(text)
                };
                match block.rows[row] {
                    Row::Gap(gap) => {
                        let lines = block.doc.as_ref().and_then(|doc| doc.gaps.get(gap as usize)?.lines);
                        let text = match lines {
                            Some(1) => "⋯  1 unchanged line".to_owned(),
                            Some(lines) => format!("⋯  {lines} unchanged lines"),
                            None => "⋯  Unchanged lines".to_owned(),
                        };
                        let id = format!("page.gap:{}:{gap}", ui_key(&block.key));
                        let at = seen.block;
                        let gap = line(text.clone().into())
                            .id(SharedString::from(id.clone()))
                            .role(Role::Button)
                            .aria_label(text)
                            .hover(|s| s.text_color(theme::FG_STRONG))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.hub.update(cx, |hub, cx| hub.act(cx, |files, _| files.widen(at)));
                            }));
                        notes.push(ui_id(gap, id).into_any_element());
                    }
                    Row::Note(note) => {
                        let text = block.notes.get(note as usize).cloned().unwrap_or_default();
                        let id = format!("page.note:{}:{note}", ui_key(&block.key));
                        notes.push(ui_id(line(text.into()), id).into_any_element());
                    }
                    Row::Line(_) | Row::Both(..) => {}
                }
            }
        }
        notes
    }

    /// The code in a space of `size`: measured in the frame that draws it, so that neither lags behind the window.
    fn body(&mut self, size: Size<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (width, height) = (f32::from(size.width), f32::from(size.height));
        let changes = self.hub.read(cx).files().page() == Some(&Page::Changes);
        self.fits = width >= look::SPLIT_MIN;
        let split = changes && self.split && self.fits;
        let Some(cell) = CellMetrics::terminal(self.font, self.zoom, window.scale_factor()) else {
            return div().into_any_element();
        };
        let zoom = UiZoom::get(cx);
        let moved = self.scroll.0.get().to;
        let digits = self.hub.read(cx).files().view().map_or(0, CodeView::digits);
        let m = Measure::new(&cell, width, digits, split, changes);
        let metrics = Metrics {
            line: m.line,
            note: zoom.scaled(look::NOTE),
            header: zoom.scaled(look::HEADER),
        };
        self.measure = Some(m);
        // The size decides which diffs are near: they are asked for right after.
        self.hub.update(cx, |hub, cx| {
            hub.lay_out(cx, |view| {
                view.set_size(metrics, height);
                view.set_split(split);
                if let Some(to) = moved {
                    view.scroll_to(f64::from(to));
                }
                view.scroll_left(view.left, m.room());
            });
        });
        let cx = &*cx;
        let Some(view) = self.hub.read(cx).files().view() else {
            return div().into_any_element();
        };
        self.scroll.0.set(Scrolling {
            viewport: self.scroll.viewport(),
            max: view.furthest() as f32,
            offset: view.position() as f32,
            to: None,
        });
        let pieces = code::pieces(view);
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
        let mut notes = self.notes(view, &m, cx);
        if changes {
            notes.extend(self.part_buttons(view, &m, cx));
        }
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(self.canvas(pieces, view.left, m, cx))
            .children(notes)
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
            .children(headers)
            .into_any_element()
    }

    fn canvas(&self, pieces: Vec<Piece>, left: f32, m: Measure, cx: &Context<Self>) -> impl IntoElement + use<> {
        let scroll = self.scroll.clone();
        let selecting = self.selecting;
        let page = cx.entity();
        let code = canvas(
            move |bounds, _, _| {
                let now = scroll.0.get();
                scroll.0.set(Scrolling {
                    viewport: bounds,
                    ..now
                });
            },
            move |bounds, (), window, cx| {
                code::paint(&pieces, bounds, left, &m, window, cx);
                if !selecting {
                    return;
                }
                // The pointer may leave the code with the button down.
                let (moved, up) = (page.clone(), page);
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        moved.update(cx, |page, cx| page.drag(event, window, cx));
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        up.update(cx, |page, cx| {
                            page.selecting = false;
                            cx.notify();
                        });
                    }
                });
            },
        )
        .size_full();
        let area = div()
            .id("page.code")
            .size_full()
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| this.point(Some(event.position), cx)))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if !over {
                    this.point(None, cx);
                }
            }))
            .child(code);
        ui_id(area, "page.code")
    }

    /// What stands in the code's place: a picture, or a line about the comparison.
    fn instead(&self, cx: &App) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let files = hub.files();
        let said = |text: String| {
            let line = div().text_color(theme::MUTED).child(text);
            let line = div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(look::PADDING))
                .child(line);
            Some(ui_id(line, "page.said").into_any_element())
        };
        match files.page()? {
            Page::File(_) => {
                let picture = hub.picture()?;
                if hub.picture_failed() {
                    return said(CANNOT_SHOW.to_owned());
                }
                let shown = picture.map(|picture| {
                    let picture = img(picture.clone())
                        .max_w_full()
                        .max_h_full()
                        .object_fit(ObjectFit::ScaleDown);
                    ui_id(picture, "page.picture")
                });
                let frame = div()
                    .size_full()
                    .p(px(look::PADDING))
                    .flex()
                    .items_center()
                    .justify_center();
                Some(frame.children(shown).into_any_element())
            }
            Page::Changes if files.list.files().is_empty() => match files.listed() {
                None => said(LOADING.to_owned()),
                Some(Err(why)) => said(why.to_owned()),
                Some(Ok(())) => said(changes::NOTHING.to_owned()),
            },
            Page::Changes => None,
        }
    }
}

impl Render for FilesPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let label = match self.hub.read(cx).files().page() {
            Some(Page::File(path)) => plain(tree::name(path)),
            _ => "Changes".into(),
        };
        let body = self.instead(cx).unwrap_or_else(|| {
            let page = cx.entity();
            container_query(move |size, window, cx| page.update(cx, |page, cx| page.body(size, window, cx)))
                .into_any_element()
        });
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
                    .child(scrollbar("page.scrollbar", &self.scroll)),
            );
        ui_focus_id(page, "page", focused)
    }
}
