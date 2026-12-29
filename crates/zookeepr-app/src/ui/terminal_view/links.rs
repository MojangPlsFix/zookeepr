//! The terminal view's links (AC-TERM-14 to 16): the link under the pointer is underlined, and a tooltip says how to open
//! one the pointer moved onto, and the address of one whose text does not. With Ctrl held a click asks the host to open it. What a link is and when it
//! opens is decided in `vm/links.rs`.
//!
//! Without Ctrl only a pointer that moves finds a link; output keeps the one found or ends it. So output running by under
//! a resting pointer shows nothing and reads nothing.
//!
//! The mirror runs ahead of the screen: output waits for its frame, and synchronized output holds the frame for up to a
//! second. A click means what the screen shows, so links are read from the frame just painted, and it opens only one that frame underlined ([`Placed`]).

use std::time::Instant;

use gpui::{
    Anchor, AnyElement, AnyView, Bounds, Context, IntoElement as _, Modifiers, ModifiersChangedEvent, MouseMoveEvent,
    ParentElement as _, Pixels, Point, Window, anchored, deferred, div, fill, point, px, size,
};
use zookeepr_vt::{
    Error,
    link::{Line, LineCell},
    render::RenderState,
};

use super::{Cells, TerminalEvent, TerminalView, hsla, report};
use crate::ui::{grid_paint::snap_box, tabs::link_tooltip};
use crate::vm::file_links::of_address;
use crate::vm::links::{self, Opens, Placed};
use crate::vm::terminal_input;

/// Between the link's row and its tooltip.
const TIP_GAP: f32 = 4.0;
/// Room for the tooltip of a long address. With less below the link, it stands above it where there is more.
const TIP_ROOM: f32 = 120.0;

/// The pointer over the terminal, and anywhere while Ctrl is held.
pub(super) struct Pointer {
    pub(super) at: Point<Pixels>,
    /// Ctrl alone is held: a click opens the link, and the next frame shows whichever is under the pointer.
    ctrl: bool,
    /// It moved, and the next frame may show a link it is on.
    moved: bool,
    /// The cell without a link it was last on, until the next frame.
    blank: Option<(u16, u16)>,
    /// It came over the terminal; else Ctrl alone put it here.
    over: bool,
    /// The window said that it had the pointer.
    in_window: bool,
    /// A move brought it to the link, or to where the next frame finds one: its tooltip says how to open it. A link
    /// that Ctrl or output alone put under it opens none, unless it has to tell its address.
    hint: bool,
    /// The link under it as the last frame showed it. Held frames keep it as it is.
    link: Option<Placed>,
    /// Its tooltip, made for the first frame after the one that found the link.
    tip: Option<AnyView>,
}

fn wanted(m: Modifiers) -> bool {
    links::wanted(m.control, m.shift, m.alt, m.platform)
}

impl TerminalView {
    /// A modifier went down or up, the pointer resting anywhere. The host tells, as the focus may be elsewhere.
    pub fn modifiers_changed(&mut self, event: &ModifiersChangedEvent, window: &Window, cx: &mut Context<Self>) {
        let ctrl = wanted(event.modifiers);
        if self.drag.is_some() || !self.held.is_empty() {
            return;
        }
        let at = window.mouse_position();
        // Not on a link and none awaited: what this key finds was not hovered.
        if self.link_on(at).is_none()
            && let Some(p) = &mut self.pointer
            && !p.moved
        {
            p.hint = false;
        }
        match &self.pointer {
            Some(p) if !ctrl && !p.over => self.leave_link(cx),
            None if !ctrl => {}
            _ => self.point(at, ctrl, cx),
        }
    }

    /// The pointer moved over the terminal. A press on a link is still about that link, any other shows none.
    pub(super) fn hover(&mut self, event: &MouseMoveEvent, window: &Window, cx: &mut Context<Self>) {
        if self.drag.is_some() || event.pressed_button.is_some() && self.link_press.is_none() {
            self.leave_link(cx);
            return;
        }
        self.point(event.position, wanted(event.modifiers), cx);
        if let Some(pointer) = &mut self.pointer {
            pointer.over = true;
            pointer.in_window = window.is_window_hovered();
            // A move within a link that Ctrl found asks for its hint.
            if !std::mem::replace(&mut pointer.hint, true) && pointer.link.is_some() {
                cx.notify();
            }
        }
    }

    /// The pointer is at `at`: asks for a frame only when another link may be under it, or Ctrl changes what a click on
    /// it does.
    fn point(&mut self, at: Point<Pixels>, ctrl: bool, cx: &mut Context<Self>) {
        let cell = self.viewport_cell(at);
        let pointer = self.pointer.get_or_insert(Pointer {
            at,
            ctrl,
            moved: false,
            blank: None,
            over: false,
            in_window: false,
            hint: false,
            link: None,
            tip: None,
        });
        pointer.at = at;
        let turned = std::mem::replace(&mut pointer.ctrl, ctrl) != ctrl;
        if cell.is_some() && pointer.blank == cell {
            return;
        }
        if self.link_on(at).is_some() {
            if turned {
                cx.notify();
            }
            return;
        }
        // What a held frame hides is looked up in the next one.
        let holds = self.holds_screen();
        let link = if holds { None } else { self.find_link(at) };
        let found = link.is_some();
        // The address of a file is one of the worktree's if the core says so.
        let asks = |link: &Placed| matches!(&link.opens, Opens::Address(url) if of_address(url).is_some());
        if !holds && link.as_ref().is_none_or(asks) {
            self.ask_file(at, ctrl, cx);
        }
        let Some(pointer) = &mut self.pointer else { return };
        pointer.moved = holds || found;
        pointer.blank = cell.filter(|_| !pointer.moved);
        if pointer.link.take().is_some() || found {
            cx.notify();
        }
    }

    /// Windows tells no element that the pointer left the window, only the window, which then draws a frame.
    pub(super) fn drop_left_pointer(&mut self, window: &Window) {
        if self.pointer.as_ref().is_some_and(|p| p.in_window) && !window.is_window_hovered() {
            self.pointer = None;
        }
    }

    /// The pointer left the terminal, or shows no link for another reason.
    pub(super) fn leave_link(&mut self, cx: &mut Context<Self>) {
        if self.pointer.take().is_some_and(|p| p.link.is_some()) {
            cx.notify();
        }
    }

    /// Whether the next frame shows the last one again (synchronized output).
    fn holds_screen(&self) -> bool {
        self.render
            .as_ref()
            .is_some_and(|r| r.holds(&self.term, Instant::now()).unwrap_or(false))
    }

    /// The link of the last frame, if `at` is on it.
    fn link_on(&self, at: Point<Pixels>) -> Option<&Placed> {
        let cell = self.viewport_cell(at)?;
        self.pointer.as_ref()?.link.as_ref().filter(|l| l.covers(cell))
    }

    /// The link of the last frame at `at`, if the user could see where it leads: underlined, with its tooltip.
    fn shown_at(&self, at: Point<Pixels>) -> Option<&Placed> {
        let told = self.pointer.as_ref()?.tip.is_some();
        self.link_on(at).filter(|l| told || !l.tell)
    }

    /// The viewport cell at `at`, `None` in the padding and outside the view.
    pub(super) fn viewport_cell(&self, at: Point<Pixels>) -> Option<(u16, u16)> {
        let cell = self.cells?.grid.cell;
        let grid = size(
            cell.width * f32::from(self.grid.0),
            cell.height * f32::from(self.grid.1),
        );
        let top = self.origin + point(px(0.0), px(self.painted_cut));
        if !Bounds::new(top, grid).contains(&at) {
            return None;
        }
        let p = at - self.origin;
        let cell = (f32::from(cell.width), f32::from(cell.height));
        Some(terminal_input::cell_at(
            f32::from(p.x),
            f32::from(p.y),
            cell,
            self.shown_grid(),
        ))
    }

    /// The link at `at` in the last frame, read from the mirror, which must not have changed since; what a hold keeps from
    /// the screen has none.
    pub(super) fn find_link(&self, at: Point<Pixels>) -> Option<Placed> {
        if self.holds_screen() {
            return None;
        }
        self.read_link(self.viewport_cell(at)?).unwrap_or_else(|e| {
            report(Err(e));
            None
        })
    }

    /// The line at a viewport cell, as the last frame shows it.
    pub(super) fn read_line(&self, (col, row): (u16, u16)) -> Result<Option<Line>, Error> {
        let Some(frame) = self.render.as_ref().and_then(RenderState::last_frame) else {
            return Ok(None);
        };
        let offset = self.term.scrollbar()?.offset;
        let cell = (col, terminal_input::screen_row(offset, row));
        let line = self.term.line_around(cell, links::rows(self.grid.0))?;
        Ok(line.map(|line| links::as_painted(line, frame, self.painter.over(), offset)))
    }

    fn read_link(&self, cell: (u16, u16)) -> Result<Option<Placed>, Error> {
        let Some(line) = self.read_line(cell)? else {
            return Ok(None);
        };
        let on = &line.cells[line.at];
        let on_server = self.target().server.is_some();
        // An address longer than any that opens is a link all the same: its text is not taken instead.
        let link = match self.term.hyperlink((on.x, on.y), usize::MAX)? {
            None => links::from_text(&line, on_server).or_else(|| self.known_file(&line)),
            Some(url) if self.known_address(&url).is_some() => self.known_address(&url).map(|(path, number)| {
                let same = |c: &&LineCell| {
                    let other = self.term.hyperlink((c.x, c.y), url.len());
                    matches!(other, Ok(Some(other)) if other == url)
                };
                let cells: Vec<LineCell> = line.cells.iter().filter(same).cloned().collect();
                links::to_file(&cells, path, number, true)
            }),
            Some(url) => {
                let target = url.clone();
                let same = |c: &LineCell| {
                    let url = self.term.hyperlink((c.x, c.y), target.len());
                    matches!(url, Ok(Some(url)) if url == target)
                };
                links::from_osc8(&line, url, on_server, same)
            }
        };
        let offset = self.term.scrollbar()?.offset;
        let rows = self.shown_grid().1;
        let below = u64::from(rows).saturating_sub(self.newest_covers());
        Ok(link.map(|link| link.seen(offset, rows, self.covered_rows()).over(below)))
    }

    /// The core said which file stands under the pointer: the next frame looks again.
    pub(super) fn look_again(&mut self, cx: &mut Context<Self>) {
        if let Some(pointer) = &mut self.pointer {
            pointer.moved = pointer.over;
            pointer.blank = None;
            cx.notify();
        }
    }

    /// The first rows of the viewport that something may cover part of: what the root floats over the view and a text
    /// being composed all of them, the find line its own.
    fn covered_rows(&self) -> u64 {
        if self.floated || self.marked.is_some() {
            u64::MAX
        } else if self.find.is_some() {
            self.find_covers
        } else {
            0
        }
    }

    /// Whether the host paints anything over this view in the frame it is drawing.
    pub fn set_floated(&mut self, floated: bool) {
        self.floated = floated;
    }

    /// A press with Ctrl on a link, whatever program runs; false when it is not one. The click opens it on release, if
    /// the screen showed it at the press.
    pub(super) fn press_link(
        &mut self,
        at: Point<Pixels>,
        modifiers: Modifiers,
        clicks: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        self.link_press = None;
        if !wanted(modifiers) {
            return false;
        }
        let shown = self.shown_at(at).cloned();
        if shown.is_none() && self.link_on(at).is_none() && self.find_link(at).is_none() {
            return false;
        }
        // The second press of a double click belongs to the first.
        self.link_press = Some(shown.filter(|_| clicks <= 1));
        cx.notify();
        true
    }

    /// The release of a press on a link: opens it when the pointer is still on it and no frame since showed another
    /// there. False when no link was pressed.
    pub(super) fn release_link(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(pressed) = self.link_press.take() else {
            return false;
        };
        cx.notify();
        let Some(pressed) = pressed else { return true };
        // The pointer may be gone with Ctrl or the focus, and what the press was on stands.
        let same = self.pointer.is_none() || self.shown_at(at).is_some_and(|s| s.opens == pressed.opens);
        if same && self.viewport_cell(at).is_some_and(|cell| pressed.covers(cell)) {
            cx.emit(match pressed.refused(self.target().server.as_deref()) {
                Some(why) => TerminalEvent::Refused(why),
                None => match pressed.opens {
                    Opens::Address(url) => TerminalEvent::OpenLink(url),
                    Opens::File { path, line } => TerminalEvent::OpenFile { path, line },
                },
            });
        }
        true
    }

    /// Whether a click here opens a link.
    pub(super) fn opens_link(&self) -> bool {
        self.pointer.as_ref().is_some_and(|p| p.ctrl && p.link.is_some())
    }

    /// The link's tooltip, right below it, or above it near the bottom of the window: how to open it, and its address when it
    /// does not show it. None while the button is down on the link, and none for a link that shows its address unless the
    /// pointer moved onto it.
    pub(super) fn link_tip(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.link_press.is_some() {
            return None;
        }
        let cell = self.cells?.grid.cell;
        let server = self.target().server;
        let pointer = self.pointer.as_mut()?;
        let link = pointer.link.as_ref().filter(|l| pointer.hint || l.tell)?;
        let (first, last) = (link.spans.first()?, link.spans.last()?);
        let tip = pointer.tip.get_or_insert_with(|| {
            let hint = link
                .refused(server.as_deref())
                .unwrap_or_else(|| links::OPEN_HINT.to_owned());
            link_tooltip(link.tell.then(|| link.told()), hint, cx)
        });
        let left = self.origin.x + cell.width * first.from as f32;
        let above = self.origin.y + cell.height * first.row as f32 - px(TIP_GAP);
        let below = self.origin.y + cell.height * (last.row + 1) as f32 + px(TIP_GAP);
        let room = window.viewport_size().height - below;
        let (anchor, top) = if room < px(TIP_ROOM) && room < above {
            (Anchor::BottomLeft, above)
        } else {
            (Anchor::TopLeft, below)
        };
        let tip = anchored()
            .anchor(anchor)
            .position(point(left, top))
            .snap_to_window()
            .child(div().child(tip.clone()));
        Some(deferred(tip).with_priority(1).into_any_element())
    }

    /// Finds the link under the pointer in the frame just painted and underlines it: whichever there is with Ctrl held or
    /// after a move, else only the one shown already. One that must tell its address is underlined with its tooltip, in
    /// the next frame. `held`: the frame is the last one again with the same fills, and so is its link; what else covers it
    /// may have changed.
    pub(super) fn paint_link(
        &mut self,
        c: &Cells,
        foreground: zookeepr_vt::Rgb,
        held: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pointer) = &mut self.pointer else { return };
        let at = pointer.at;
        let mut moved = false;
        let link = if held {
            self.link_on(at).cloned().map(|l| l.under(self.covered_rows()))
        } else {
            pointer.blank = None;
            moved = std::mem::take(&mut pointer.moved);
            let any = moved || pointer.ctrl;
            if any {
                self.find_link(at)
            } else {
                // The same link in the same place; it may have to tell its address now.
                let shown = self.link_on(at);
                shown.and_then(|old| self.find_link(at).filter(|l| l.is(old)))
            }
        };
        // With Ctrl a file is a link as soon as the core knows it, also when output put it there.
        if link.is_none() && !held && self.pointer.as_ref().is_some_and(|p| p.ctrl) {
            self.ask_file(at, true, cx);
        }
        let Some(pointer) = &mut self.pointer else { return };
        if pointer.link != link {
            // Output put another link, or the same one elsewhere, under a pointer that did not move.
            let same = |old: &Placed| link.as_ref().is_some_and(|l| l.is(old));
            if !moved && !pointer.link.as_ref().is_some_and(same) {
                pointer.hint = false;
            }
            pointer.link = link;
            pointer.tip = None;
            cx.defer_in(window, |_, _, cx| cx.notify());
        }
        let scale = window.scale_factor();
        let spans = self.shown_at(at).map(|l| l.spans.as_slice()).unwrap_or_default();
        for s in spans {
            let cell = c.grid.cell;
            let line = Bounds::new(
                self.origin
                    + point(
                        cell.width * s.from as f32,
                        cell.height * s.row as f32 + c.grid.underline,
                    ),
                size(cell.width * (s.to - s.from) as f32, c.grid.underline_thickness),
            );
            window.paint_quad(fill(snap_box(line, scale), hsla(foreground)));
        }
    }
}
