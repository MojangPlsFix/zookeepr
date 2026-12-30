//! The terminal view's pointer: mouse reports against the mirror's modes, selection by press and drag, and the
//! wheel (scrollback, or `Ctrl+wheel` zoom asked of the host).
//!
//! Derived from herdr-app src/terminal.rs (`mouse`, `scroll`, `select`), Apache-2.0; modified (see
//! `ui/terminal_view.rs`).

use gpui::{Context, Modifiers, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Window, px};
use zookeepr_vt::input::{Key as VtKey, KeyEvent, MouseAction, MouseButton, MouseEvent, MouseGeometry};
use zookeepr_vt::text::{Pos, Scroll};
use zookeepr_vt::{Error, Place};

use super::{TerminalView, button, mods, report, select};
use crate::ui::press;
use crate::vm::terminal_input::{self, Button, Drag, MOUSE_TRACKING, PressRoute, SelectStep, WheelRoute};

/// A selection made while the button is down.
pub(super) struct Dragging {
    drag: Drag,
    /// The cell pressed on, wherever the history has it by now.
    from: Place,
    /// The press took a path or an output whole, which is what is selected.
    whole: bool,
}

impl TerminalView {
    /// The pointer as device px from the grid's top-left (mouse reports and SGR-pixels use device px).
    fn local(&self, at: Point<Pixels>, scale: f32) -> (f32, f32) {
        let p = at - self.origin;
        (f32::from(p.x) * scale, f32::from(p.y) * scale)
    }

    fn send_mouse(
        &mut self,
        action: MouseAction,
        button: Option<MouseButton>,
        at: Point<Pixels>,
        modifiers: Modifiers,
    ) -> Result<(), Error> {
        let Some(c) = self.cells else { return Ok(()) };
        let m = c.metrics;
        let (x, y) = self.local(at, m.scale);
        self.mouse.set_from_terminal(&self.term)?;
        self.mouse.set_geometry(&MouseGeometry {
            screen_width: u32::from(self.grid.0) * m.advance,
            screen_height: u32::from(self.grid.1) * m.height,
            cell_width: m.advance,
            cell_height: m.height,
            padding_top: 0,
            padding_bottom: 0,
            padding_left: 0,
            padding_right: 0,
        })?;
        self.mouse.set_any_button_pressed(!self.held.is_empty())?;
        let mut out = Vec::new();
        self.mouse.encode(
            &MouseEvent {
                action,
                button,
                mods: mods(modifiers),
                x: x.max(0.0),
                y: y.max(0.0),
            },
            &mut out,
        )?;
        // Mouse reports during a paint are dropped: the pointer they describe is stale once the paint ends.
        if !out.is_empty() && !self.input_hold.is_held() {
            self.sink.send(&out);
        }
        Ok(())
    }

    /// The columns and rows that show, also in part.
    pub(super) fn shown_grid(&self) -> (u16, u16) {
        (self.grid.0, self.grid.1 + u16::from(self.painted_cut > 0.0))
    }

    /// The screen cell under `at`.
    pub(super) fn screen_cell(&self, at: Point<Pixels>) -> Result<Option<(u16, u32)>, Error> {
        let Some(c) = self.cells else { return Ok(None) };
        let (x, y) = self.local(at, 1.0);
        let cell = (f32::from(c.grid.cell.width), f32::from(c.grid.cell.height));
        let (col, row) = terminal_input::cell_at(x, y, cell, self.shown_grid());
        Ok(Some((col, terminal_input::screen_row(self.top_row()?, row))))
    }

    /// The first row on the screen. While the program holds its frame that stays, wherever the viewport went.
    pub(super) fn top_row(&self) -> Result<u64, Error> {
        if self.holds_screen() {
            Ok(self.painted_row)
        } else {
            Ok(self.term.scrollbar()?.offset)
        }
    }

    /// The top edge of the grid, which cuts its first row in a view between two rows.
    pub(super) fn grid_top(&self) -> Pixels {
        self.origin.y + px(self.painted_cut)
    }

    fn apply(&mut self, step: SelectStep) -> Result<(), Error> {
        match step {
            SelectStep::Clear => self.term.clear_selection(),
            SelectStep::Select { gesture, anchor, to } => self
                .term
                .select(gesture, Pos::screen(anchor.0, anchor.1), Pos::screen(to.0, to.1), false)
                .map(drop),
        }
    }

    pub(super) fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Nothing here moves from under the pointer, and its output goes on.
        press::end(cx);
        self.deaf.end();
        window.focus(&self.focus, cx);
        let Some(b) = button(event.button) else { return };
        if b == Button::Left && self.press_lane(event.position, cx) {
            self.leave_link(cx);
            cx.stop_propagation();
            return;
        }
        if b == Button::Right && self.press_menu(event, cx) {
            cx.stop_propagation();
            return;
        }
        if b == Button::Left && self.press_link(event.position, event.modifiers, event.click_count, cx) {
            cx.stop_propagation();
            return;
        }
        self.leave_link(cx);
        let result = self.any_mode(&MOUSE_TRACKING).and_then(|tracking| {
            match terminal_input::press_route(tracking, event.modifiers.shift, b) {
                PressRoute::Program => {
                    if !self.held.contains(&b) {
                        self.held.push(b);
                    }
                    self.term.clear_selection()?;
                    self.send_mouse(MouseAction::Press, Some(b.vt()), event.position, event.modifiers)
                }
                PressRoute::Select => {
                    self.drag = None;
                    let Some(at) = self.screen_cell(event.position)? else {
                        return Ok(());
                    };
                    let (drag, step) = Drag::press(at, event.click_count);
                    let unit = self.unit_at(at, event.click_count)?;
                    self.output = event.click_count > 2 && unit.is_some();
                    self.drag = Some(Dragging {
                        drag,
                        from: self.term.track(Pos::screen(at.0, at.1))?,
                        whole: unit.is_some(),
                    });
                    match unit {
                        Some(unit) => self.select_unit(unit),
                        None => self.apply(step),
                    }
                }
                PressRoute::Paste => {
                    self.middle_paste(cx);
                    Ok(())
                }
                PressRoute::Menu => Ok(()),
            }
        });
        report(result);
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let pressed = event.pressed_button == Some(gpui::MouseButton::Left);
        if event.pressed_button.is_none() {
            self.released_elsewhere(event);
        }
        if self.drag.is_none() && self.held.is_empty() && self.lane_moved(Some(event.position), pressed, cx) {
            self.leave_link(cx);
            return;
        }
        self.hover(event, window, cx);
        let result = if self.drag.is_some() {
            self.drag_to(event.position)
        } else {
            self.any_mode(&MOUSE_TRACKING).and_then(|tracking| {
                if tracking && !event.modifiers.shift {
                    let held = self.held.first().map(|b| b.vt());
                    self.send_mouse(MouseAction::Motion, held, event.position, event.modifiers)
                } else {
                    Ok(())
                }
            })
        };
        report(result);
        if self.drag.is_some() {
            cx.notify();
        }
    }

    /// No button is down: what a press began here ended where this view did not hear of it, as another tab showed by then.
    fn released_elsewhere(&mut self, event: &MouseMoveEvent) {
        self.drag = None;
        while let Some(button) = self.held.pop() {
            report(self.send_mouse(MouseAction::Release, Some(button.vt()), event.position, event.modifiers));
        }
    }

    fn drag_to(&mut self, at: Point<Pixels>) -> Result<(), Error> {
        if let Some(c) = self.cells {
            let y = f32::from(at.y - self.grid_top());
            let lines = terminal_input::drag_scroll_lines(y, f32::from(c.grid.cell.height), self.grid.1);
            if lines != 0 {
                self.scroll_to(Scroll::Delta(lines))?;
            }
        }
        let Some((to, dragging)) = self.screen_cell(at)?.zip(self.drag.as_mut()) else {
            return Ok(());
        };
        // The path or the output pressed on stays whole until the pointer leaves it.
        if dragging.whole
            && self
                .term
                .selection()?
                .is_some_and(|selected| select::holds(&selected, to))
        {
            return Ok(());
        }
        (dragging.whole, self.output) = (false, false);
        let Some(anchor) = self.term.whereabouts(&dragging.from)? else {
            // The history dropped what was pressed on: nothing begins there any more.
            self.drag = None;
            return self.term.clear_selection();
        };
        let drag = Drag {
            anchor,
            ..dragging.drag
        };
        self.apply(drag.to(to))
    }

    pub(super) fn mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = button(event.button) else { return };
        if b == Button::Left && self.release_link(event.position, cx) {
            return;
        }
        if b == Button::Left && self.release_lane(event.position, cx) {
            return;
        }
        if b == Button::Left && self.drag.take().is_some() {
            self.selected(cx);
            cx.notify();
            return;
        }
        if let Some(i) = self.held.iter().position(|h| *h == b) {
            self.held.remove(i);
            report(self.send_mouse(MouseAction::Release, Some(b.vt()), event.position, event.modifiers));
        }
    }

    /// `n` whole wheel lines (up is positive) go to `route`.
    pub(super) fn wheel_by(
        &mut self,
        route: WheelRoute,
        n: i32,
        at: Point<Pixels>,
        modifiers: Modifiers,
    ) -> Result<(), Error> {
        let up = n > 0;
        match route {
            WheelRoute::Program => {
                for _ in 0..n.unsigned_abs() {
                    self.send_mouse(
                        MouseAction::Press,
                        Some(terminal_input::wheel_button(up)),
                        at,
                        modifiers,
                    )?;
                }
                Ok(())
            }
            WheelRoute::Arrows => {
                let key = KeyEvent::press(if up { VtKey::ArrowUp } else { VtKey::ArrowDown });
                let mut out = Vec::new();
                for _ in 0..n.unsigned_abs() {
                    self.encode_key(&key, &mut out)?;
                }
                if !self.input_hold.is_held() {
                    self.sink.wheel(&out);
                }
                Ok(())
            }
            WheelRoute::Viewport => self.scroll_to(terminal_input::viewport_scroll(n)),
        }
    }
}
