//! The terminal view's pointer: mouse reports against the mirror's modes, selection by press and drag, and the
//! wheel (scrollback, or `Ctrl+wheel` zoom asked of the host).
//!
//! Derived from herdr-app src/terminal.rs (`mouse`, `scroll`, `select`), Apache-2.0; modified (see
//! `ui/terminal_view.rs`).

use gpui::{
    Context, Modifiers, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollDelta, ScrollEvent,
    TouchPhase, Window,
};
use zookeepr_vt::Error;
use zookeepr_vt::input::{Key as VtKey, KeyEvent, MouseAction, MouseButton, MouseEvent, MouseGeometry};
use zookeepr_vt::text::{Pos, Scroll};

use super::{TerminalEvent, TerminalView, button, mods, report};
use crate::ui::press;
use crate::vm::metrics::WHEEL_LINES_PER_NOTCH;
use crate::vm::terminal_input::{
    self, ALT_SCREEN, ALTERNATE_SCROLL, Button, Drag, MOUSE_TRACKING, Phase, PressRoute, SelectStep, WheelRoute,
};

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

    /// The screen cell under `at`.
    pub(super) fn screen_cell(&self, at: Point<Pixels>) -> Result<Option<(u16, u32)>, Error> {
        let Some(c) = self.cells else { return Ok(None) };
        let (x, y) = self.local(at, 1.0);
        let cell = (f32::from(c.grid.cell.width), f32::from(c.grid.cell.height));
        let (col, row) = terminal_input::cell_at(x, y, cell, self.grid);
        let offset = self.term.scrollbar()?.offset;
        Ok(Some((col, terminal_input::screen_row(offset, row))))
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
        window.focus(&self.focus, cx);
        let Some(b) = button(event.button) else { return };
        if b == Button::Left && self.press_link(event.position, event.modifiers, event.click_count) {
            cx.stop_propagation();
            return;
        }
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
                    let Some(at) = self.screen_cell(event.position)? else {
                        return Ok(());
                    };
                    let (drag, step) = Drag::press(at, event.click_count);
                    self.drag = Some(drag);
                    self.apply(step)
                }
                PressRoute::Paste => {
                    self.middle_paste(cx);
                    Ok(())
                }
                PressRoute::Ignore => Ok(()),
            }
        });
        report(result);
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.pointer.is_some() || event.modifiers.control {
            self.point(event.position, event.modifiers, cx);
        }
        let result = if let Some(drag) = self.drag {
            self.drag_to(drag, event.position)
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

    fn drag_to(&mut self, drag: Drag, at: Point<Pixels>) -> Result<(), Error> {
        if let Some(c) = self.cells {
            let (_, y) = self.local(at, 1.0);
            let lines = terminal_input::drag_scroll_lines(y, f32::from(c.grid.cell.height), self.grid.1);
            if lines != 0 {
                self.term.scroll_viewport(Scroll::Delta(lines))?;
            }
        }
        match self.screen_cell(at)? {
            Some(to) => self.apply(drag.to(to)),
            None => Ok(()),
        }
    }

    pub(super) fn mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = button(event.button) else { return };
        if b == Button::Left && self.release_link(event.position, cx) {
            return;
        }
        if b == Button::Left && self.drag.take().is_some() {
            cx.notify();
            return;
        }
        if let Some(i) = self.held.iter().position(|h| *h == b) {
            self.held.remove(i);
            report(self.send_mouse(MouseAction::Release, Some(b.vt()), event.position, event.modifiers));
        }
    }

    pub(super) fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let Some(c) = self.cells else { return };
        let lines = match event.delta {
            ScrollDelta::Lines(p) => p.y,
            ScrollDelta::Pixels(p) => f32::from(p.y) / f32::from(c.grid.cell.height),
        };
        if event.modifiers.control {
            let steps = self.zoom_wheel.push(lines / WHEEL_LINES_PER_NOTCH);
            if steps != 0 {
                cx.emit(TerminalEvent::Zoom(steps));
            }
            return;
        }
        let phase = match event.touch_phase {
            TouchPhase::Started => Phase::Started,
            TouchPhase::Moved => Phase::Moved,
            TouchPhase::Ended | TouchPhase::Cancelled => Phase::Ended,
        };
        let n = terminal_input::wheel_lines(&mut self.wheel, phase, lines, self.grid.1);
        if n == 0 {
            return;
        }
        report(self.wheel_by(n, event.position, event.modifiers));
        cx.notify();
    }

    fn wheel_by(&mut self, n: i32, at: Point<Pixels>, modifiers: Modifiers) -> Result<(), Error> {
        let route = terminal_input::wheel_route(
            self.any_mode(&MOUSE_TRACKING)?,
            self.any_mode(&ALT_SCREEN)?,
            self.term.mode(ALTERNATE_SCROLL)?,
        );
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
                    self.sink.send(&out);
                }
                Ok(())
            }
            WheelRoute::Viewport => self.term.scroll_viewport(terminal_input::viewport_scroll(n)),
        }
    }
}
