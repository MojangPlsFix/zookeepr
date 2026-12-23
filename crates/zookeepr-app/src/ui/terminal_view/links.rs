//! The terminal view's links (AC-TERM-14 to 16): while Ctrl is held the link under the pointer is underlined, tells its
//! address when its text does not, and a click asks the host to open it. What a link is and when it opens is decided
//! in `vm/links.rs`. Without Ctrl nothing is read, kept or painted.
//!
//! The mirror runs ahead of the screen: output waits for its frame, and synchronized output holds the frame for up to a
//! second. A click means what the screen shows, so it opens only a link the last frame underlined ([`Shown`]).

use std::time::Instant;

use gpui::{
    AnyElement, AnyView, Bounds, Context, IntoElement as _, Modifiers, ModifiersChangedEvent, ParentElement as _,
    Pixels, Point, Window, anchored, deferred, div, fill, point, px, size,
};
use zookeepr_vt::Error;

use super::{Cells, TerminalEvent, TerminalView, hsla, report};
use crate::ui::{grid_paint::snap_box, tabs::address_tooltip};
use crate::vm::links::{self, Link};
use crate::vm::terminal_input::{self, Span};

/// Between the link's row and its tooltip.
const TIP_GAP: f32 = 4.0;

/// The pointer while Ctrl is held.
pub(super) struct Pointer {
    at: Point<Pixels>,
    /// The screen cell it is over; `None` outside the grid.
    cell: Option<(u16, u32)>,
    link: Option<Link>,
    tip: Option<AnyView>,
    /// The link on the screen, underlined and with its tooltip.
    shown: Option<Shown>,
}

/// A link as a frame painted it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Shown {
    url: String,
    /// Its cells in the viewport of that frame.
    spans: Vec<Span>,
}

impl Shown {
    fn covers(&self, (col, row): (u16, u16)) -> bool {
        let (col, row) = (usize::from(col), usize::from(row));
        self.spans.iter().any(|s| s.row == row && (s.from..s.to).contains(&col))
    }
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

    /// The pointer is at `at` with `modifiers`: asks for a frame only when the link under it changed.
    pub(super) fn point(&mut self, at: Point<Pixels>, modifiers: Modifiers, cx: &mut Context<Self>) {
        if !wanted(modifiers) {
            self.leave_link(cx);
            return;
        }
        let cell = self.cell_inside(at);
        let before = self.pointer.take();
        if let Some(mut pointer) = before {
            pointer.at = at;
            let moved = pointer.cell != cell;
            self.pointer = Some(pointer);
            if !moved {
                return;
            }
        } else {
            self.pointer = Some(Pointer {
                at,
                cell,
                link: None,
                tip: None,
                shown: None,
            });
        }
        if self.refresh_link(cx) {
            cx.notify();
        }
    }

    /// The pointer left the terminal, or Ctrl is up.
    pub(super) fn leave_link(&mut self, cx: &mut Context<Self>) {
        if self.pointer.take().is_some_and(|p| p.link.is_some()) {
            cx.notify();
        }
    }

    /// Reads the link under the pointer again (output, a scroll or a resize may have moved it); true when it changed.
    /// While the program holds the screen there is only the link it shows.
    pub(super) fn refresh_link(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(at) = self.pointer.as_ref().map(|p| p.at) else {
            return false;
        };
        let cell = self.cell_inside(at);
        let link = if self.holds_screen() {
            let kept = self.shown_at(at).is_some();
            self.pointer.as_ref().and_then(|p| p.link.clone()).filter(|_| kept)
        } else {
            self.link_at(cell)
        };
        let Some(pointer) = &mut self.pointer else { return false };
        pointer.cell = cell;
        if pointer.link == link {
            return false;
        }
        pointer.tip = link.as_ref().filter(|l| l.tell).map(|l| address_tooltip(l.told(), cx));
        pointer.link = link;
        true
    }

    /// Whether the next frame shows the last one again (synchronized output).
    pub(super) fn holds_screen(&self) -> bool {
        self.render
            .as_ref()
            .is_some_and(|r| r.holds(&self.term, Instant::now()).unwrap_or(false))
    }

    /// The link the last frame underlined, if `at` is on it.
    fn shown_at(&self, at: Point<Pixels>) -> Option<&Shown> {
        let cell = self.viewport_cell(at)?;
        self.pointer.as_ref()?.shown.as_ref().filter(|s| s.covers(cell))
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

    /// The screen cell at `at`.
    fn cell_inside(&self, at: Point<Pixels>) -> Option<(u16, u32)> {
        let (col, row) = self.viewport_cell(at)?;
        let offset = self.term.scrollbar().ok()?.offset;
        Some((col, terminal_input::screen_row(offset, row)))
    }

    fn link_at(&self, cell: Option<(u16, u32)>) -> Option<Link> {
        self.read_link(cell?).unwrap_or_else(|e| {
            report(Err(e));
            None
        })
    }

    fn read_link(&self, cell: (u16, u32)) -> Result<Option<Link>, Error> {
        let Some(line) = self.term.line_around(cell, links::rows(self.grid.0))? else {
            return Ok(None);
        };
        let bar = self.term.scrollbar()?;
        let on = &line.cells[line.at];
        // An address longer than any that opens is a link all the same: its text is not taken instead.
        let Some(url) = self.term.hyperlink((on.x, on.y), usize::MAX)? else {
            return Ok(links::from_text(&line).map(|l| l.seen(bar.offset, self.grid.1)));
        };
        let target = url.clone();
        let same = |c: &zookeepr_vt::link::LineCell| matches!(self.term.hyperlink((c.x, c.y), target.len()), Ok(Some(u)) if u == target);
        Ok(links::from_osc8(&line, url, same).map(|l| l.seen(bar.offset, self.grid.1)))
    }

    /// A press with Ctrl on a link, whatever program runs; false when it is not one. The click opens it on release, if
    /// the screen showed it at the press.
    pub(super) fn press_link(&mut self, at: Point<Pixels>, modifiers: Modifiers, clicks: usize) -> bool {
        self.link_press = None;
        if !wanted(modifiers) {
            return false;
        }
        let shown = self.shown_at(at).cloned();
        if shown.is_none() && self.link_at(self.cell_inside(at)).is_none() {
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

    fn link_spans(&self) -> Vec<Span> {
        let Some(link) = self.pointer.as_ref().and_then(|p| p.link.as_ref()) else {
            return Vec::new();
        };
        self.term
            .scrollbar()
            .map(|bar| link.spans(bar.offset, self.grid.1))
            .unwrap_or_default()
    }

    /// The tooltip with the address of a link whose text is another one, right below the link.
    pub(super) fn link_tip(&self) -> Option<AnyElement> {
        let tip = self.pointer.as_ref()?.tip.clone()?;
        let cell = self.cells?.grid.cell;
        let spans = self.link_spans();
        let (first, last) = (spans.first()?, spans.last()?);
        let at = self.origin
            + point(
                cell.width * first.from as f32,
                cell.height * (last.row + 1) as f32 + px(TIP_GAP),
            );
        Some(
            deferred(anchored().position(at).snap_to_window().child(div().child(tip)))
                .with_priority(1)
                .into_any_element(),
        )
    }

    /// Underlines the link under the pointer over the painted grid; from here on a click opens it. `held`: the frame
    /// is the last one again. A link the frame's elements did not know (a resize, a hold that ended) waits for the next.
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
        let shown = if held {
            self.shown_at(at).cloned()
        } else {
            let link = self.link_at(self.cell_inside(at));
            if link.as_ref() != self.pointer.as_ref().and_then(|p| p.link.as_ref()) {
                cx.defer_in(window, |_, _, cx| cx.notify());
                None
            } else {
                link.map(|link| Shown {
                    spans: self.link_spans(),
                    url: link.url,
                })
            }
        };
        let scale = window.scale_factor();
        for s in shown.iter().flat_map(|s| &s.spans) {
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
        if let Some(pointer) = &mut self.pointer {
            pointer.shown = shown;
        }
    }
}
