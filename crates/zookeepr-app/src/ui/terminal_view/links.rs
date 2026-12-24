//! The terminal view's links (AC-TERM-14 to 16): while Ctrl is held the link under the pointer is underlined, tells its
//! address when its text does not, and a click asks the host to open it. What a link is and when it opens is decided
//! in `vm/links.rs`. Without Ctrl nothing is read, kept or painted.
//!
//! The mirror runs ahead of the screen: output waits for its frame, and synchronized output holds the frame for up to a
//! second. A click means what the screen shows, so links are read from the frame just painted, and it opens only one that frame underlined ([`Placed`]).

use std::time::Instant;

use gpui::{
    AnyElement, AnyView, Bounds, Context, IntoElement as _, Modifiers, ModifiersChangedEvent, ParentElement as _,
    Pixels, Point, Window, anchored, deferred, div, fill, point, px, size,
};
use zookeepr_vt::{Error, link::LineCell, render::RenderState};

use super::{Cells, TerminalEvent, TerminalView, hsla, report};
use crate::ui::{grid_paint::snap_box, tabs::address_tooltip};
use crate::vm::links::{self, Placed};
use crate::vm::terminal_input;

/// Between the link's row and its tooltip.
const TIP_GAP: f32 = 4.0;

/// The pointer while Ctrl is held.
pub(super) struct Pointer {
    at: Point<Pixels>,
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
        if self.pointer.is_some() || wanted(event.modifiers) {
            self.point(window.mouse_position(), event.modifiers, cx);
        }
    }

    /// The pointer is at `at` with `modifiers`: asks for a frame only when another link may be under it.
    pub(super) fn point(&mut self, at: Point<Pixels>, modifiers: Modifiers, cx: &mut Context<Self>) {
        if !wanted(modifiers) {
            self.leave_link(cx);
            return;
        }
        let pointer = self.pointer.get_or_insert(Pointer {
            at,
            link: None,
            tip: None,
        });
        pointer.at = at;
        if self.link_on(at).is_some() {
            return;
        }
        let left = self.pointer.as_mut().and_then(|p| p.link.take());
        if left.is_some() || self.find_link(at).is_some() {
            cx.notify();
        }
    }

    /// The pointer left the terminal, or Ctrl is up.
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
    fn viewport_cell(&self, at: Point<Pixels>) -> Option<(u16, u16)> {
        let cell = self.cells?.grid.cell;
        let grid = size(
            cell.width * f32::from(self.grid.0),
            cell.height * f32::from(self.grid.1),
        );
        if !Bounds::new(self.origin, grid).contains(&at) {
            return None;
        }
        let p = at - self.origin;
        let cell = (f32::from(cell.width), f32::from(cell.height));
        Some(terminal_input::cell_at(f32::from(p.x), f32::from(p.y), cell, self.grid))
    }

    /// The link at `at` in the last frame, read from the mirror, which must not have changed since; what a hold keeps from
    /// the screen has none.
    fn find_link(&self, at: Point<Pixels>) -> Option<Placed> {
        if self.holds_screen() {
            return None;
        }
        self.read_link(self.viewport_cell(at)?).unwrap_or_else(|e| {
            report(Err(e));
            None
        })
    }

    fn read_link(&self, (col, row): (u16, u16)) -> Result<Option<Placed>, Error> {
        let Some(frame) = self.render.as_ref().and_then(RenderState::last_frame) else {
            return Ok(None);
        };
        let offset = self.term.scrollbar()?.offset;
        let cell = (col, terminal_input::screen_row(offset, row));
        let Some(line) = self.term.line_around(cell, links::rows(self.grid.0))? else {
            return Ok(None);
        };
        let line = links::as_painted(line, frame, self.painter.over(), offset);
        let on = &line.cells[line.at];
        // An address longer than any that opens is a link all the same: its text is not taken instead.
        let link = match self.term.hyperlink((on.x, on.y), usize::MAX)? {
            None => links::from_text(&line),
            Some(url) => {
                let target = url.clone();
                let same = |c: &LineCell| {
                    let url = self.term.hyperlink((c.x, c.y), target.len());
                    matches!(url, Ok(Some(url)) if url == target)
                };
                links::from_osc8(&line, url, same)
            }
        };
        Ok(link.map(|link| link.seen(offset, self.grid.1, self.covered_rows())))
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
    pub(super) fn press_link(&mut self, at: Point<Pixels>, modifiers: Modifiers, clicks: usize) -> bool {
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
        true
    }

    /// The release of a press on a link: opens it when the pointer is still on it and no frame since showed another
    /// there. False when no link was pressed.
    pub(super) fn release_link(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(pressed) = self.link_press.take() else {
            return false;
        };
        let Some(pressed) = pressed else { return true };
        // With Ctrl up already nothing is underlined, and what the press was on stands.
        let same = self.pointer.is_none() || self.shown_at(at).is_some_and(|s| s.url == pressed.url);
        if same && self.viewport_cell(at).is_some_and(|cell| pressed.covers(cell)) {
            cx.emit(TerminalEvent::OpenLink(pressed.url));
        }
        true
    }

    pub(super) fn on_link(&self) -> bool {
        self.pointer.as_ref().is_some_and(|p| p.link.is_some())
    }

    /// The tooltip with the address of a link that does not show it, right below the link.
    pub(super) fn link_tip(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let cell = self.cells?.grid.cell;
        let pointer = self.pointer.as_mut()?;
        let link = pointer.link.as_ref().filter(|l| l.tell)?;
        let (first, last) = (link.spans.first()?, link.spans.last()?);
        let tip = pointer.tip.get_or_insert_with(|| address_tooltip(link.told(), cx));
        let at = self.origin
            + point(
                cell.width * first.from as f32,
                cell.height * (last.row + 1) as f32 + px(TIP_GAP),
            );
        Some(
            deferred(anchored().position(at).snap_to_window().child(div().child(tip.clone())))
                .with_priority(1)
                .into_any_element(),
        )
    }

    /// Finds the link under the pointer in the frame just painted and underlines it. One that must tell its address is
    /// underlined with its tooltip, in the next frame. `held`: the frame is the last one again with the same fills, and so is
    /// its link; what else covers it may have changed.
    pub(super) fn paint_link(
        &mut self,
        c: &Cells,
        foreground: zookeepr_vt::Rgb,
        held: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.pointer.as_ref().map(|p| p.at) else {
            return;
        };
        let link = if held {
            self.link_on(at).cloned().map(|l| l.under(self.covered_rows()))
        } else {
            self.find_link(at)
        };
        let Some(pointer) = &mut self.pointer else { return };
        if pointer.link != link {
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
