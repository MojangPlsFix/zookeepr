//! Scrolling the terminal view: the wheel and the touchpad, by pixels over the history (AC-TERM-31), the thumb that can be
//! dragged (AC-TERM-30), the button to the newest line (AC-TERM-29) and the steps of the keyboard.
//!
//! The mirror's viewport stands on whole rows. What is between two of them is [`TerminalView::cut`]: the px of the first row
//! above the grid's edge. A view that is cut never stands at the end of the output, so it does not follow it.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, MouseButton, MouseMoveEvent, ParentElement as _,
    Pixels, Point, Role, ScrollDelta, ScrollEvent, StatefulInteractiveElement as _, Styled as _, TouchPhase, Window,
    div, px,
};
use zookeepr_vt::{
    Error,
    text::{Scroll, Scrollbar},
};

use super::{TerminalEvent, TerminalView, report};
use crate::icons::Icon;
use crate::ui::theme::Hairlines as _;
use crate::ui::{
    fonts::ui_font,
    grid_paint::{PADDING_X, thumb_lane},
    icons::icon,
    motion,
    root::UiZoom,
    tabs::{keep_focus, tooltip},
    test_ids::ui_id,
    theme,
};
use crate::vm::glide::{Glide, Stand};
use crate::vm::grid_ops::{self, Scrollback};
use crate::vm::metrics::WHEEL_LINES_PER_NOTCH;
use crate::vm::scroll_step::{self, NEWEST, ScrollStep};
use crate::vm::terminal_input::{self, MOUSE_TRACKING, Phase, WheelRoute};

/// `metrics.terminal.newest`: the button's distance from the bottom of the grid's area, its height, text and padding.
const NEWEST_BOTTOM: f32 = 12.0;
const NEWEST_HEIGHT: f32 = 24.0;
const NEWEST_TEXT: f32 = 12.0;
const NEWEST_ICON: f32 = 14.0;
const NEWEST_PADDING: f32 = 8.0;

/// Where the pointer is about the thumb.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Lane {
    #[default]
    Away,
    /// On the lane, the padding at the right of the grid.
    Over,
    /// It drags the thumb, which it took this many px below its top.
    Drags(f32),
}

fn scrollback(at: Scrollbar) -> Scrollback {
    Scrollback {
        total: at.total,
        offset: at.offset,
        len: at.len,
    }
}

impl TerminalView {
    /// Scrolls by keyboard or palette ([`ScrollStep`]): the viewport, which typing returns to the output, or on the
    /// alternate screen the program itself.
    pub fn scroll_step(&mut self, step: ScrollStep, cx: &mut Context<Self>) {
        report(self.try_scroll_step(step));
        cx.notify();
    }

    fn try_scroll_step(&mut self, step: ScrollStep) -> Result<(), Error> {
        if !self.any_mode(&terminal_input::ALT_SCREEN)? {
            return self.scroll_to(step.viewport(self.grid.1));
        }
        if let Some(key) = step.program_key()
            && !self.input_hold.is_held()
        {
            let mut out = Vec::new();
            self.encode_key(&key, &mut out)?;
            self.sink.send(&out);
        }
        Ok(())
    }

    /// Where the viewport sits in the scrollback.
    pub fn scrollbar(&self) -> Result<Scrollbar, Error> {
        self.term.scrollbar()
    }

    /// How much of the first row is above the grid's edge.
    pub fn cut(&self) -> f32 {
        self.cut
    }

    /// Goes to whole rows at once; a glide ends.
    pub(super) fn scroll_to(&mut self, scroll: Scroll) -> Result<(), Error> {
        self.glide = None;
        self.cut = 0.0;
        self.term.scroll_viewport(scroll)
    }

    /// Moves `by` px (down is positive); false at the end of the way.
    /// `ends`: on a whole row, if one is this near.
    fn scroll_px(&mut self, by: f32, ends: bool) -> Result<bool, Error> {
        let Some(c) = self.cells else { return Ok(false) };
        let at = self.term.scrollbar()?;
        let from = Stand {
            row: at.offset,
            cut: self.cut,
        };
        let (cell, last) = (f32::from(c.grid.cell.height), at.max_offset());
        let to = from.moved(by, cell, last);
        let to = if ends { to.settled(cell, last) } else { to };
        if to.row != from.row {
            let row = usize::try_from(to.row).unwrap_or(usize::MAX);
            let end = to.row >= last;
            self.term
                .scroll_viewport(if end { Scroll::Bottom } else { Scroll::Row(row) })?;
        }
        self.cut = to.cut;
        Ok(to != from)
    }

    /// Before a frame: the way the wheel has the view go on, and what is left of a row once output or a program put the view at
    /// the end. Whether that moved the view.
    pub(super) fn glide(&mut self, window: &Window, cx: &Context<Self>) -> bool {
        let mut moves = false;
        if let Some(mut glide) = self.glide.take() {
            let now = cx.background_executor().now();
            let (by, over) = (glide.step(now), glide.over(now));
            let moved = self.scroll_px(by, over).unwrap_or_else(|e| {
                report(Err(e));
                false
            });
            moves = moved;
            // Two frames may come at one time; else nothing moved because the way ends here.
            if !over && (moved || by == 0.0) {
                self.glide = Some(glide);
                window.request_animation_frame();
            }
        }
        if self.cut > 0.0 && self.term.scrollbar().is_ok_and(|at| at.at_bottom()) {
            (self.cut, moves) = (0.0, true);
        }
        moves
    }

    pub(super) fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let Some(c) = self.cells else { return };
        let cell = f32::from(c.grid.cell.height);
        let lines = match event.delta {
            ScrollDelta::Lines(p) => p.y,
            ScrollDelta::Pixels(p) => f32::from(p.y) / cell,
        };
        if event.modifiers.control {
            let steps = self.zoom_wheel.push(lines / WHEEL_LINES_PER_NOTCH);
            if steps != 0 {
                cx.emit(TerminalEvent::Zoom(steps));
            }
            return;
        }
        match self.wheel_route() {
            Ok(WheelRoute::Viewport) if motion::moves(cx) => {
                let by = -lines * cell;
                if by == 0.0 || self.term.scrollbar().is_ok_and(|at| at.max_offset() == 0) {
                    return;
                }
                if matches!(event.delta, ScrollDelta::Pixels(_)) {
                    self.glide = None;
                    report(self.scroll_px(by, false).map(drop));
                } else {
                    self.glide = Some(Glide::on(self.glide, by, cx.background_executor().now()));
                }
            }
            Ok(route) => {
                let phase = match event.touch_phase {
                    TouchPhase::Started => Phase::Started,
                    TouchPhase::Moved => Phase::Moved,
                    TouchPhase::Ended | TouchPhase::Cancelled => Phase::Ended,
                };
                let n = terminal_input::wheel_lines(&mut self.wheel, phase, lines, self.grid.1);
                if n == 0 {
                    return;
                }
                report(self.wheel_by(route, n, event.position, event.modifiers));
            }
            Err(e) => return report(Err(e)),
        }
        cx.notify();
    }

    fn wheel_route(&self) -> Result<WheelRoute, Error> {
        Ok(terminal_input::wheel_route(
            self.any_mode(&MOUSE_TRACKING)?,
            self.any_mode(&terminal_input::ALT_SCREEN)?,
            self.term.mode(terminal_input::ALTERNATE_SCROLL)?,
        ))
    }

    // The thumb.

    /// The viewport's place, where there is a history to go through.
    fn history(&self) -> Option<Scrollback> {
        let at = self.term.scrollbar().ok()?;
        (at.max_offset() > 0).then(|| scrollback(at))
    }

    /// Whether `at` is on the thumb's lane: the padding at the right, so no cell of the program's.
    fn on_lane(&self, at: Point<Pixels>) -> bool {
        self.bounds.contains(&at) && at.x >= self.bounds.right() - px(PADDING_X) && self.history().is_some()
    }

    pub(super) fn thumb_held(&self) -> bool {
        self.lane != Lane::Away
    }

    /// The pointer moved, or left with `None`: the thumb shows while it is on its lane, and follows it once taken.
    pub(super) fn lane_moved(&mut self, at: Option<Point<Pixels>>, pressed: bool, cx: &mut Context<Self>) -> bool {
        if let Lane::Drags(took) = self.lane
            && (pressed || at.is_none())
        {
            if let Some(at) = at {
                self.drag_thumb(at, took);
                cx.notify();
            }
            return true;
        }
        let over = !pressed && at.is_some_and(|at| self.on_lane(at));
        let lane = if over { Lane::Over } else { Lane::Away };
        if std::mem::replace(&mut self.lane, lane) != lane {
            cx.notify();
        }
        over
    }

    /// While the thumb is taken it follows the pointer wherever that goes.
    pub(super) fn follow_drag(&self, window: &mut Window, cx: &Context<Self>) {
        if !matches!(self.lane, Lane::Drags(_)) {
            return;
        }
        let view = cx.weak_entity();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
            if phase.capture() {
                let pressed = event.pressed_button == Some(MouseButton::Left);
                let _ = view.update(cx, |view, cx| view.lane_moved(Some(event.position), pressed, cx));
            }
        });
    }

    /// A press on the lane takes the thumb, or goes a page towards the pointer; false when it is not on it.
    pub(crate) fn press_lane(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some((sb, c)) = self.history().zip(self.cells).filter(|_| self.on_lane(at)) else {
            return false;
        };
        let (track, min) = thumb_lane(&c.grid, self.grid.1);
        let Some((top, len)) = grid_ops::lane_thumb(sb, track, min) else {
            return false;
        };
        let y = f32::from(at.y - self.bounds.top()) - f32::from(self.lane_top());
        let page = ScrollStep::viewport;
        let paged = match y {
            y if y < top => Some(page(ScrollStep::PageUp, self.grid.1)),
            y if y >= top + len => Some(page(ScrollStep::PageDown, self.grid.1)),
            _ => None,
        };
        match paged {
            Some(scroll) => {
                self.lane = Lane::Over;
                report(self.scroll_to(scroll));
            }
            None => self.lane = Lane::Drags(y - top),
        }
        cx.notify();
        true
    }

    /// The button came up; whether it had the thumb.
    pub(super) fn release_lane(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let dragged = matches!(self.lane, Lane::Drags(_));
        if dragged {
            self.lane_moved(Some(at), false, cx);
        }
        dragged
    }

    /// The top of the lane, from the top of the view.
    fn lane_top(&self) -> Pixels {
        self.grid_top() - self.bounds.top()
    }

    fn drag_thumb(&mut self, at: Point<Pixels>, took: f32) {
        let Some((sb, c)) = self.history().zip(self.cells) else {
            return;
        };
        let (track, min) = thumb_lane(&c.grid, self.grid.1);
        let top = f32::from(at.y - self.bounds.top() - self.lane_top()) - took;
        let row = grid_ops::dragged_row(sb, track, min, top);
        let end = row >= sb.total - sb.len;
        let row = usize::try_from(row).unwrap_or(usize::MAX);
        report(self.scroll_to(if end { Scroll::Bottom } else { Scroll::Row(row) }));
    }

    // The button.

    /// Whether what the program writes last is out of sight.
    pub(super) fn is_back(&self) -> bool {
        self.cut > 0.0 || self.term.scrollbar().is_ok_and(|at| !at.at_bottom())
    }

    /// The rows on the screen that show whole, with nothing of ours over them: the first one, and the one behind the last. The
    /// edges of the grid cut one each in a view between two rows; the find line covers rows at the top, the button to the
    /// newest line at the bottom.
    pub(super) fn whole_rows(&self) -> (u64, u64) {
        let Some(c) = self.cells else { return (0, 0) };
        let cell = f32::from(c.grid.cell.height);
        let top = f32::from(self.lane_top());
        let bottom = top + cell * f32::from(self.grid.1);
        let shows = (
            self.covers.0.max(top),
            (f32::from(self.bounds.size.height) - self.covers.1).min(bottom),
        );
        let rows = |y: f32| (y - top + self.painted_cut) / cell;
        // What sums of floats leave is no part of a row.
        let speck = 0.01;
        (
            (rows(shows.0) - speck).ceil().max(0.0) as u64,
            (rows(shows.1) + speck).floor().max(0.0) as u64,
        )
    }

    /// The button to the newest line, in the middle over the bottom of the terminal while it is scrolled back.
    pub(super) fn newest_button(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.covers.1 = 0.0;
        if !self.is_back() {
            return None;
        }
        let zoom = UiZoom::get(cx);
        self.covers.1 = NEWEST_BOTTOM + zoom.scaled(NEWEST_HEIGHT);
        let tip = scroll_step::newest_tip(&self.keymap);
        let button = div()
            .id("term.newest")
            // one-look: over the terminal, with its sign before the word
            .role(Role::Button)
            .aria_label(NEWEST)
            .relative()
            .h(px(zoom.scaled(NEWEST_HEIGHT)))
            .px(px(NEWEST_PADDING))
            .flex()
            .items_center()
            .gap(px(4.0))
            .bg(theme::BG)
            .rounded(px(theme::RADIUS_MAX))
            .whitespace_nowrap()
            .font(ui_font(400))
            .text_size(px(zoom.scaled(NEWEST_TEXT)))
            .text_color(theme::FG)
            .occlude()
            .hover(|s| s.text_color(theme::FG_STRONG).bg(theme::FILL_HOVER))
            .child(icon(Icon::ChevronDown, NEWEST_ICON, theme::MUTED))
            .child(NEWEST)
            .hairline_frame(theme::LINE_STRONG, window)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .tooltip(move |_, cx| tooltip(&tip, cx))
            .on_click(cx.listener(|this, _, _, cx| this.scroll_step(ScrollStep::Bottom, cx)));
        Some(
            div()
                .absolute()
                .bottom(px(NEWEST_BOTTOM))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(ui_id(keep_focus(button), "term.newest"))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_equals_ui_spec() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let spec: toml::Table = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let newest = &spec["metrics"]["terminal"]["newest"];
        let value = |key: &str| newest[key].as_integer().unwrap() as f32;
        assert_eq!(
            [NEWEST_BOTTOM, NEWEST_HEIGHT, NEWEST_TEXT, NEWEST_ICON, NEWEST_PADDING],
            ["bottom", "height", "text", "icon", "padding_x"].map(value)
        );
        assert_eq!(spec["copy"]["term_newest"].as_str(), Some(NEWEST));
    }
}
