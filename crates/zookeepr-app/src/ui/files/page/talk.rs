//! The comments on the page: under their lines, the box one is written in, and the numbers, where the pointer chooses the
//! lines for it. What follows from each is `vm/files/state/talk.rs`'s.

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Focusable as _, Font, InteractiveElement as _, IntoElement as _,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement as _, Pixels, Point, Role, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use zookeepr_proto::notes::{Author, Note, NoteState, PlacedNote};

use super::super::look;
use super::{FilesPage, Measure, TITLE_WEIGHT};
use crate::icons::Icon;
use crate::ui::files::code;
use crate::ui::files::rows::plain;
use crate::ui::fonts::{mono_text_font, ui_font};
use crate::ui::icons::icon;
use crate::ui::root::UiZoom;
use crate::ui::scrollbar::Scrolled as _;
use crate::ui::tabs::tooltip;
use crate::ui::test_ids::ui_id;
use crate::ui::text_input;
use crate::ui::theme::{self, Hairlines as _};
use crate::vm::drawn::Drawn;
use crate::vm::files::comments::{Anchor, Apart, Comments, Item, Remark, Writing, lines};
use crate::vm::files::doc::Side;
use crate::vm::files::state::Files;
use crate::vm::files::tree;
use crate::vm::files::view::{CodeView, Hit};
use crate::vm::metrics::ZoomStep;
use crate::vm::tabs::Harness;

const YOU: &str = "You";
const AGENT: &str = "An agent";
const COMMAND: &str = "A command";
const OUTDATED: &str = "Outdated: these lines are gone";
const NOT_SAVED: &str = "Not saved";
const SAVE: &str = "Save";
/// The box is so many lines high at least.
const BOX_LINES: usize = 2;
/// Lines of what an outdated comment was on.
const OLD_LINES: usize = 6;

/// The lines the pointer chooses in the numbers: where it went down and where it is.
#[derive(Clone, Copy, Debug)]
pub(super) struct Lining {
    block: usize,
    side: Side,
    from: usize,
    to: usize,
}

impl Lining {
    fn rows(self) -> std::ops::Range<usize> {
        self.from.min(self.to)..self.from.max(self.to) + 1
    }
}

/// What a comment is made of begins where the code does.
fn beside(m: &Measure) -> Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(m.code))
        .right(px(look::PADDING))
}

/// How wide the text of a comment is, and what it is written in.
struct Room {
    width: f32,
    font: Font,
    size: f32,
    line: f32,
    zoom: ZoomStep,
}

impl Room {
    fn new(page: &FilesPage, m: &Measure, cx: &App) -> Room {
        let zoom = UiZoom::get(cx);
        let whole = f32::from(page.scroll.viewport().size.width);
        Room {
            width: (whole - m.code - 2.0 * look::PADDING).max(look::TOOL),
            font: ui_font(400),
            size: zoom.scaled(look::ROW_TEXT),
            line: zoom.scaled(look::COMMENT_LINE),
            zoom,
        }
    }

    fn rows(&self, text: &str, window: &Window) -> usize {
        text_input::measure(text, &self.font, self.size, self.width, window)
    }

    fn box_rows(&self, text: &str, window: &Window) -> usize {
        self.rows(text, window).max(BOX_LINES)
    }
}

/// Lines of what `placed` was on that are shown: those of one that is outdated.
fn old_lines(remark: &Remark, placed: &PlacedNote) -> usize {
    match remark.under {
        Err(Apart::Outdated) => placed.note.quote.code.len().min(OLD_LINES),
        _ => 0,
    }
}

/// What stands behind the name.
fn told(remark: &Remark, placed: &PlacedNote) -> String {
    let note = &placed.note;
    let at = placed.at.unwrap_or((note.first, note.last));
    let place = match remark.under {
        Ok(_) if at.0 == at.1 => None,
        Ok(_) | Err(Apart::Hidden) => Some(lines(at)),
        Err(Apart::Outdated) => Some(OUTDATED.to_owned()),
        Err(Apart::Elsewhere) => Some(format!("{} in another comparison", lines(at))),
    };
    let state = match (&note.author, note.state) {
        (_, NoteState::Done) => Some("Done"),
        (Author::User, NoteState::Draft) => Some("Not sent"),
        (Author::User, NoteState::Sent) => Some("Sent"),
        _ => None,
    };
    let parts: Vec<String> = place.into_iter().chain(state.map(str::to_owned)).collect();
    parts.join(" · ")
}

fn author(note: &Note) -> (Option<Icon>, SharedString) {
    match &note.author {
        Author::User => (None, YOU.into()),
        Author::Agent { harness, .. } => match Harness::from_id(harness) {
            Some(harness) => (Some(harness.icon()), harness.name().into()),
            None => (Some(Icon::Shell), AGENT.into()),
        },
        Author::Command { .. } => (Some(Icon::Shell), COMMAND.into()),
        Author::Unknown => (None, AGENT.into()),
    }
}

/// The element id's end for `item`.
fn key(item: &Item) -> String {
    match item {
        Item::Note(id) => id.clone(),
        Item::Writing(id) => format!("box{id}"),
    }
}

impl FilesPage {
    // The heights, in the frame that draws them.

    pub(super) fn measure_comments(&self, m: &Measure, window: &Window, cx: &mut Context<Self>) {
        let files = self.hub.read(cx).files();
        if files.view().is_none_or(|view| view.remarks().next().is_none()) {
            return;
        }
        let room = Room::new(self, m, cx);
        let comments = &files.comments;
        let height = |remark: &Remark| {
            let text = match &remark.item {
                Item::Note(id) => match comments.note(id) {
                    Some(placed) if !comments.folded(&placed.note) => {
                        let old = old_lines(remark, placed) as f32 * m.line;
                        room.rows(&placed.note.text, window) as f32 * room.line + old
                    }
                    _ => return room.zoom.scaled(look::NOTE),
                },
                Item::Writing(id) => match comments.writing(*id) {
                    Some(writing) if writing.open => room.box_rows(&writing.text, window) as f32 * room.line,
                    _ => return room.zoom.scaled(look::NOTE),
                },
            };
            2.0 * look::COMMENT_PADDING + room.line + text
        };
        let heights: Vec<(Item, f32)> = files.view().map_or(Vec::new(), |view| {
            view.remarks()
                .map(|remark| (remark.item.clone(), height(remark)))
                .collect()
        });
        self.hub.update(cx, |hub, cx| {
            hub.lay_out(cx, |view| {
                view.measure_remarks(|remark| {
                    let height = heights.iter().find(|(item, _)| *item == remark.item);
                    height.map_or(look::NOTE, |(_, height)| *height)
                });
            });
        });
    }

    // What is drawn.

    /// The comment `remark`, `y` below the view's top.
    pub(super) fn comment(
        &self,
        files: &Files,
        remark: &Remark,
        y: f32,
        m: &Measure,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let room = Room::new(self, m, cx);
        let current = files.comments.current() == Some(&remark.item);
        let id = format!("page.comment:{}", key(&remark.item));
        let line = if current { theme::MUTED } else { theme::LINE_STRONG };
        let frame = div()
            .id(SharedString::from(id.clone()))
            .absolute()
            .top(px(y))
            .left_0()
            .w_full()
            .h(px(remark.height.unwrap_or(look::NOTE)))
            .bg(theme::BG)
            .hairlines(theme::Sides::TOP, line, window)
            .hairlines(theme::Sides::BOTTOM, line, window)
            .block_mouse_except_scroll()
            .text_size(px(room.size))
            .line_height(px(room.line))
            .font(ui_font(400));
        let element = match &remark.item {
            Item::Writing(of) => {
                let writing = files.comments.writing(*of)?;
                if writing.open {
                    self.writing(frame, &id, remark, writing, &room, m, window, cx)
                } else {
                    self.standing(frame, &id, writing, &room, m, cx)
                }
            }
            Item::Note(of) => {
                let placed = files.comments.note(of)?;
                self.note(
                    frame,
                    &id,
                    remark,
                    placed,
                    files.comments.folded(&placed.note),
                    &room,
                    m,
                    cx,
                )
            }
        };
        Some(ui_id(element, id).into_any_element())
    }

    /// The open box for the top of the page and how high it is, while it stands in no file there: what it was about left the
    /// comparison, is folded away or still to come, or he looks at another file: at most half of the `page` px, and scrolled then.
    /// `alone`: no file is drawn at all.
    pub(super) fn loose_box(
        &self,
        alone: bool,
        page: f32,
        m: &Measure,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<(f32, AnyElement)> {
        let files = self.hub.read(cx).files();
        let open = files.comments.open()?;
        let item = Item::Writing(open.id);
        if !alone && files.view().is_some_and(|view| view.find_remark(&item).is_some()) {
            return None;
        }
        let room = Room::new(self, m, cx);
        let around = 2.0 * look::COMMENT_PADDING + room.line;
        let rows = room.box_rows(&open.text, window);
        let fits = (((page / 2.0 - around) / room.line) as usize).max(BOX_LINES);
        let height = around + rows.min(fits) as f32 * room.line;
        let edit = self.field.read(cx).edit();
        let caret = room.rows(&edit.content()[..edit.cursor()], window).saturating_sub(1);
        if self.box_caret.replace(caret) != caret {
            let (at, line) = (self.box_scroll.offset(), room.line);
            let least = (caret + 1).saturating_sub(fits) as f32 * line;
            let top = (-f32::from(at.y)).min(caret as f32 * line).max(least);
            self.box_scroll.set_offset(gpui::point(at.x, px(-top)));
        }
        let remark = Remark {
            item,
            under: Err(if open.gone { Apart::Outdated } else { Apart::Hidden }),
            height: Some(height),
        };
        Some((height, self.comment(files, &remark, 0.0, m, window, cx)?))
    }

    /// A small button of a comment.
    fn small(
        &self,
        id: String,
        glyph: Icon,
        tip: &'static str,
        cx: &Context<Self>,
        press: impl Fn(&mut Files) + 'static,
    ) -> AnyElement {
        let button = div()
            .id(SharedString::from(id.clone()))
            .role(Role::Button)
            .aria_label(tip.split("  ").next().unwrap_or(tip))
            .size(px(look::COMMENT_LINE))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .hover(|s| s.bg(theme::FILL_SELECTED))
            .child(icon(glyph, look::ICON_SMALL, theme::MUTED))
            .tooltip(move |_, cx| tooltip(tip, cx))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.hub.update(cx, |hub, cx| hub.act(cx, |files, _| press(files)));
            }));
        ui_id(button, id).into_any_element()
    }

    #[expect(clippy::too_many_arguments, reason = "what a comment is drawn from")]
    fn note(
        &self,
        frame: Stateful<Div>,
        id: &str,
        remark: &Remark,
        placed: &PlacedNote,
        folded: bool,
        room: &Room,
        m: &Measure,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let note = &placed.note;
        let (glyph, name) = author(note);
        let told = told(remark, placed);
        let users = note.author == Author::User;
        let open = matches!(note.state, NoteState::Draft) == users && note.state != NoteState::Done;
        let of = &note.id;
        let act = |part: &str| format!("{id}.{part}");
        let (edit, mark, remove) = (Item::Note(of.clone()), of.clone(), Item::Note(of.clone()));
        let actions = div()
            .flex_none()
            .flex()
            .when(users && note.state == NoteState::Draft && !folded, |d| {
                d.child(self.small(act("edit"), Icon::Edit, "Edit  Enter", cx, move |files| {
                    files.edit(&edit)
                }))
            })
            .when(!users && !folded, |d| {
                let tip = if note.state == NoteState::Done {
                    "Not done  D"
                } else {
                    "Done  D"
                };
                d.child(self.small(act("done"), Icon::Check, tip, cx, move |files| files.mark(&mark)))
            })
            .child(
                self.small(act("remove"), Icon::Close, "Remove  Delete", cx, move |files| {
                    files.remove(&remove)
                }),
            );
        let head = div()
            .h(px(room.line))
            .flex()
            .items_center()
            .gap(px(look::CODE_PADDING))
            .children(glyph.map(|glyph| icon(glyph, look::ICON, theme::MUTED)))
            .child(
                div()
                    .flex_none()
                    .when(!folded, |d| d.font(ui_font(TITLE_WEIGHT)).text_color(theme::FG_STRONG))
                    .child(name.clone()),
            );
        let small = px(room.zoom.scaled(look::SMALL_TEXT));
        let state = div()
            .flex_none()
            .text_size(small)
            .text_color(theme::MUTED)
            .child(told.clone());
        let by = match note.author {
            Author::Command { .. } => COMMAND.to_lowercase().into(),
            _ => name,
        };
        let label = format!("Comment by {by}, {told}: {}", note.text);
        let turns = of.clone();
        let frame = frame.role(Role::Comment).aria_label(label).on_click(cx.listener(
            move |this, _: &ClickEvent, window, cx| {
                window.focus(&this.focus, cx);
                this.hub.update(cx, |hub, cx| {
                    hub.act(cx, |files, _| match open {
                        true => files.go_to(Item::Note(turns.clone())),
                        false => files.turn(&turns),
                    });
                });
            },
        ));
        if folded {
            let line = note.text.lines().next().unwrap_or_default().to_owned();
            let text = div().flex_1().min_w_0().truncate().text_color(theme::MUTED).child(line);
            return frame
                .aria_expanded(false)
                .text_color(theme::MUTED)
                .child(beside(m).child(head.h_full().child(text).child(state).child(actions)));
        }
        let code = &note.quote.code[..old_lines(remark, placed)];
        let code = code.iter().map(|line| {
            div()
                .h(px(m.line))
                .truncate()
                .font(mono_text_font(false))
                .text_size(px(m.font))
                .line_height(px(m.line))
                .text_color(theme::MUTED)
                .line_through()
                .child(Drawn::of(line).text)
        });
        let body = beside(m)
            .py(px(look::COMMENT_PADDING))
            .child(head.child(state).child(div().flex_1()).child(actions))
            .children(code)
            .child(div().w(px(room.width)).text_color(theme::FG).child(note.text.clone()));
        frame.when(!open, |d| d.aria_expanded(true)).child(body)
    }

    /// The box, open.
    #[expect(clippy::too_many_arguments, reason = "what a comment is drawn from")]
    fn writing(
        &self,
        frame: Stateful<Div>,
        id: &str,
        remark: &Remark,
        writing: &Writing,
        room: &Room,
        m: &Measure,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Anchor { first, last, .. } = writing.anchor;
        let can = Comments::savable(writing);
        let save = format!("{id}.save");
        let button = div()
            .id(SharedString::from(save.clone()))
            .role(Role::Button)
            .aria_label(SAVE)
            .h(px(room.line))
            .px(px(look::CODE_PADDING))
            .flex_none()
            .flex()
            .items_center()
            .text_size(px(room.zoom.scaled(look::SMALL_TEXT)))
            .text_color(if can { theme::FG_STRONG } else { theme::FAINT })
            .when(can, |d| d.bg(theme::FILL_SELECTED).hover(|s| s.bg(theme::FILL_HOVER)))
            .child(SAVE)
            .tooltip(|_, cx| tooltip("Save  Enter", cx))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.write_with(window, cx, Files::save_writing);
            }));
        let at = lines((first, last));
        let place = match remark.under {
            Err(Apart::Outdated) => OUTDATED.to_owned(),
            Err(Apart::Hidden) => format!("{at}, not shown here"),
            Ok(_) | Err(Apart::Elsewhere) => at,
        };
        // Over another file it says which one it is about.
        let own = |view: &CodeView| view.find_remark(&Item::Writing(writing.id)).is_some();
        let place = if self.hub.read(cx).files().view().is_some_and(own) {
            place
        } else {
            let lines = lines((first, last)).to_lowercase();
            let of = if writing.gone { OUTDATED.to_lowercase() } else { lines };
            format!("{}, {of}", plain(tree::name(&writing.anchor.path)))
        };
        let rows = room.rows(&writing.text, window).max(BOX_LINES);
        let of = Item::Writing(writing.id);
        let head = div()
            .h(px(room.line))
            .flex()
            .items_center()
            .gap(px(look::CODE_PADDING))
            .text_color(theme::MUTED)
            .child(div().flex_1().min_w_0().truncate().child(place.clone()))
            .child(ui_id(button, save))
            .child(
                self.small(format!("{id}.discard"), Icon::Close, "Discard", cx, move |files| {
                    files.remove(&of)
                }),
            );
        frame
            .role(Role::Group)
            // Anywhere on it: the keyboard may have gone to the code meanwhile.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    this.refocus(window, cx);
                    window.prevent_default();
                }),
            )
            .aria_label(match writing.gone {
                true => format!("Comment. {place}"),
                false => format!("Comment on {}", place.to_lowercase()),
            })
            .child(
                beside(m)
                    .py(px(look::COMMENT_PADDING))
                    .flex()
                    .flex_col()
                    .child(head)
                    .child(
                        div()
                            .id("page.comment.scroll")
                            .w(px(room.width))
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.box_scroll)
                            .line_height(px(room.line))
                            .child(div().h(px(rows as f32 * room.line)).child(self.field.clone())),
                    ),
            )
    }

    /// What was written and not saved: one line that opens the box again.
    fn standing(
        &self,
        frame: Stateful<Div>,
        id: &str,
        writing: &Writing,
        room: &Room,
        m: &Measure,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (open, discard) = (Item::Writing(writing.id), Item::Writing(writing.id));
        let text = writing.text.trim().lines().next().unwrap_or_default().to_owned();
        let told = if writing.saving { "Saving…" } else { NOT_SAVED };
        frame
            .role(Role::Button)
            .aria_label(format!("{told}: {text}"))
            .text_color(theme::MUTED)
            .child(
                beside(m)
                    .flex()
                    .items_center()
                    .gap(px(look::CODE_PADDING))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(room.zoom.scaled(look::SMALL_TEXT)))
                            .child(told),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(text))
                    .child(
                        self.small(format!("{id}.discard"), Icon::Close, "Discard", cx, move |files| {
                            files.remove(&discard)
                        }),
                    ),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.write_with(window, cx, |files| files.edit(&open));
            }))
    }

    /// The `+` beside the line under the pointer.
    pub(super) fn comment_button(&self, files: &Files, m: &Measure, cx: &Context<Self>) -> Option<AnyElement> {
        let view = files
            .view()
            .filter(|_| files.commentable() && !self.selecting && self.lining.is_none())?;
        let at = self.pointer? - self.scroll.viewport().origin;
        let Some(Hit::Row(block, row)) = view.hit(f32::from(at.y)) else {
            return None;
        };
        let side = self.side_at(view, block, row, f32::from(at.x), m)?;
        view.anchor(block, row..row + 1, side)?;
        let seen = view.seen().into_iter().find(|seen| seen.block == block)?;
        let y = seen.y + view.blocks[block].top(row, view.metrics());
        let left = if m.split && side == Side::New { m.column } else { 0.0 };
        let button = div()
            .id("page.comment_add")
            .role(Role::Button)
            .aria_label("Comment on this line")
            .w(px(look::NUMBER_PADDING + look::CODE_PADDING))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::FG)
            .child(icon(Icon::Add, look::ICON_SMALL, theme::BG))
            .tooltip(|_, cx| tooltip("Comment  C", cx))
            .on_click(cx.listener(|_, _: &ClickEvent, _, _| ()));
        // In the place of the number, which would show in part beside it.
        let place = div()
            .absolute()
            .top(px(y))
            .left(px(left))
            .w(px(m.numbers()))
            .h(px(m.line))
            .bg(view.blocks[block].line(row, side).map_or(theme::BG, code::behind))
            .child(ui_id(button, "page.comment_add"));
        Some(place.into_any_element())
    }

    // The pointer in the numbers.

    /// The side of row `row` a comment would be on with the pointer `x` px into the code view.
    fn side_at(&self, view: &CodeView, block: usize, row: usize, x: f32, m: &Measure) -> Option<Side> {
        match m.split {
            true => Some(m.side(x)),
            false => view.side_of(block, row),
        }
    }

    /// The side of a split view the pointer is over.
    pub(super) fn side_under(&self, view: &CodeView) -> Option<Side> {
        let x = f32::from(self.pointer?.x - self.scroll.viewport().origin.x);
        view.split().then(|| self.measure.map(|m| m.side(x)))?
    }

    /// Whether the press at `at` begins to choose lines; with Shift it goes on from the box that is open.
    pub(super) fn begin_lining(
        &mut self,
        at: Point<Pixels>,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(m) = self.measure else { return false };
        let origin = self.scroll.viewport().origin;
        let (x, y) = (f32::from(at.x - origin.x), f32::from(at.y - origin.y));
        let column = if m.split && x >= m.column { m.column } else { 0.0 };
        if x - column >= m.code - look::CODE_PADDING {
            return false;
        }
        let files = self.hub.read(cx).files();
        let Some(view) = files.view().filter(|_| files.commentable()) else {
            return false;
        };
        let Some(Hit::Row(block, row)) = view.hit(y) else {
            return false;
        };
        let Some(side) = self.side_at(view, block, row, x, &m) else {
            return false;
        };
        let Some(line) = view.anchor(block, row..row + 1, side) else {
            return false;
        };
        if shift {
            self.write_with(window, cx, |files| files.reach(&line));
            window.focus(&self.field.focus_handle(cx), cx);
            // The page would take the keyboard for the press.
            window.prevent_default();
        } else {
            self.lining = Some(Lining {
                block,
                side,
                from: row,
                to: row,
            });
            cx.notify();
        }
        true
    }

    pub(super) fn go_on_lining(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let y = f32::from(event.position.y - self.scroll.viewport().origin.y);
        let Some(view) = self.hub.read(cx).files().view() else {
            return;
        };
        if let (Some(lining), Some(Hit::Row(block, row))) = (&mut self.lining, view.hit(y))
            && lining.block == block
            && lining.to != row
        {
            lining.to = row;
            cx.notify();
        }
    }

    pub(super) fn end_lining(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lining) = self.lining.take() else { return };
        let view = self.hub.read(cx).files().view();
        let anchor = view.and_then(|view| view.anchor(lining.block, lining.rows(), lining.side));
        if let Some(anchor) = anchor {
            self.write_with(window, cx, |files| files.comment_on(anchor));
            self.refocus(window, cx);
        }
        cx.notify();
    }

    /// Whether `side` of row `row` of block `at` is among the lines chosen, or those of the open box.
    pub(super) fn marked(&self, files: &Files, view: &CodeView, at: usize, row: usize, side: Side) -> bool {
        if let Some(lining) = self.lining {
            return lining.block == at
                && lining.rows().contains(&row)
                && (lining.side == side || !view.split())
                && view.anchor(at, row..row + 1, lining.side).is_some();
        }
        let open = files.comments.open().map(|open| &open.anchor);
        open.is_some_and(|open| (open.side == side || !view.split()) && view.anchored(open, at, row))
    }

    // The box.

    /// Does `act`, after which a box may be open, and puts the keyboard there or back.
    pub fn write_with<R>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Files) -> R,
    ) -> R {
        let result = self.hub.update(cx, |hub, cx| hub.act(cx, |files, _| act(files)));
        self.follow_box(window, cx);
        result
    }

    /// The field has the text of the box that is open, and the keyboard with it.
    pub(super) fn follow_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.hub.read(cx).files().comments.open();
        let (id, text) = open.map_or((None, None), |open| (Some(open.id), Some(open.text.clone())));
        if id == self.boxed {
            return;
        }
        self.boxed = id;
        let focused = self.field.focus_handle(cx).is_focused(window);
        self.field
            .update(cx, |field, cx| field.set_text(&text.unwrap_or_default(), window, cx));
        if id.is_some() {
            window.focus(&self.field.focus_handle(cx), cx);
        } else if focused {
            window.focus(&self.focus, cx);
        }
    }

    pub(super) fn box_open(&self, cx: &App) -> bool {
        self.hub.read(cx).files().comments.open().map(|open| open.id) == self.boxed
    }

    /// A key in the box; the field has the ones that write.
    pub(super) fn box_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = event.keystroke.modifiers;
        match event.keystroke.key.as_str() {
            // What an input method composes is not done yet.
            "enter" if !m.modified() && self.field.read(cx).edit().marked().is_none() => {
                self.write_with(window, cx, Files::save_writing);
            }
            "escape" if !m.modified() => self.write_with(window, cx, Files::close_writing),
            key @ ("up" | "down") if m.alt && !m.control => {
                let (begin, down) = (m.shift, key == "down");
                self.write_with(window, cx, |files| files.stretch(begin, down));
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// A key of the page that is about the comments: `c` writes one, `n` and `Shift+N` go through them, and the one gone to
    /// takes `Enter`, `D` and `Delete`.
    pub(super) fn comment_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let shift = event.keystroke.modifiers.shift;
        let current = {
            let files = self.hub.read(cx).files();
            let current = files.comments.current().cloned();
            current.filter(|item| files.view().is_some_and(|view| view.find_remark(item).is_some()))
        };
        match (event.keystroke.key.as_str(), current) {
            ("c", _) if !shift => {
                self.write_with(window, cx, Files::comment_here);
                self.refocus(window, cx);
            }
            ("n", _) => self.step_comment(!shift, cx),
            ("enter", Some(item)) => {
                self.write_with(window, cx, |files| files.open_or_turn(&item));
                self.refocus(window, cx);
            }
            ("d", Some(Item::Note(id))) if !shift => self.write_with(window, cx, |files| files.mark(&id)),
            ("delete", Some(item)) => self.write_with(window, cx, |files| files.put_away(&item)),
            _ => return false,
        }
        true
    }

    pub fn step_comment(&self, forward: bool, cx: &mut Context<Self>) {
        self.hub
            .update(cx, |hub, cx| hub.act(cx, |files, now| files.step_comment(forward, now)));
    }
}
