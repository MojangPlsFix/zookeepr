//! The terminal view's painting: cell geometry, the grid paint with its render state and render hold, the IME
//! preedit, and what a hidden view keeps (M5.T1, AC-PERF-12: no shaped rows; no render state after 10 s hidden).
//!
//! Derived from herdr-app src/terminal.rs (the paint path), Apache-2.0; modified (see `ui/terminal_view.rs`).

use std::time::{Duration, Instant};

use gpui::{App, Bounds, Context, Pixels, Point, TextAlign, TextRun, UnderlineStyle, Window, fill, point, px, size};
use zookeepr_vt::render::RenderState;

use super::{Cells, TerminalView, hsla, report};
use crate::{
    ui::{
        fonts,
        grid_paint::{self, GridMetrics, GridPainter, GridView},
    },
    vm::{
        attach_plan::HIDDEN_RENDER_FREE,
        grid_ops::Scrollback,
        metrics::CellMetrics,
        terminal_input::{self, Span},
    },
};

impl TerminalView {
    /// The visible tab paints; LRU-attached tabs keep parsing without painting (D8, PLAN §Rendering pipeline 4).
    /// Hidden, the view drops its shaped rows and its render hold at once and frees its render state once hidden
    /// for [`HIDDEN_RENDER_FREE`] (M5.T1); shown, it repaints every row.
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        if visible {
            self.free_render = None;
            self.invalidate_render();
            self.find_text(cx);
            cx.notify();
            return;
        }
        self.pause_find();
        self.pointer = None;
        self.painter = GridPainter::default();
        self.hold = None;
        self.free_render = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HIDDEN_RENDER_FREE).await;
            let _ = this.update(cx, |this, _| this.free_render());
        }));
    }

    /// Frees the render state of a view hidden for [`HIDDEN_RENDER_FREE`] (a show cancels the timer).
    fn free_render(&mut self) {
        self.free_render = None;
        self.render = None;
    }

    /// Whether the view holds a render state: false once freed while hidden, until its next paint.
    pub fn holds_render(&self) -> bool {
        self.render.is_some()
    }

    /// The next frame reads every row; a freed render state is built fresh, which reads every row anyway.
    pub(super) fn invalidate_render(&mut self) {
        if let Some(render) = &mut self.render {
            render.invalidate();
        }
    }

    /// The cell geometry at `scale`, recomputed when the scale or font changed.
    fn cells_at(&mut self, scale: f32) -> Option<Cells> {
        let key = (scale, self.font.0, self.font.1);
        if let Some(c) = self.cells
            && c.key == key
        {
            return Some(c);
        }
        let metrics = CellMetrics::terminal(self.font.0, self.font.1, scale)?;
        let (strike, strike_thickness) = terminal_input::strike_line(&metrics)?;
        let l = |d: u32| px(d as f32 / scale);
        let cells = Cells {
            key,
            metrics,
            grid: GridMetrics {
                cell: size(l(metrics.advance), l(metrics.height)),
                font_size: px(metrics.size_px),
                glyph_x: px(0.0),
                baseline: l(metrics.baseline),
                underline: l(metrics.underline_top),
                underline_thickness: l(metrics.underline_thickness),
                strike: l(strike),
                strike_thickness: l(strike_thickness),
            },
        };
        if (self.cells).is_some_and(|before| before.grid.cell.height != cells.grid.cell.height) {
            // A part of a row is measured in the rows that were: the view goes on from the whole one.
            (self.cut, self.painted_cut, self.glide) = (0.0, 0.0, None);
        }
        self.cells = Some(cells);
        self.invalidate_render();
        Some(cells)
    }

    /// The grid is fitted as if the view were `width` px wider, and cut by whoever holds the view: a side pane is on its way.
    pub fn set_hold(&mut self, width: f32) {
        self.hold_width = width;
    }

    /// Fits the mirror to `bounds` and, when visible, paints it.
    pub(super) fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let scale = window.scale_factor();
        let Some(c) = self.cells_at(scale) else { return };
        // On whole pixels, as the bounds are: every frame of a way comes to the same.
        let width = ((f32::from(bounds.size.width) + self.hold_width) * scale).round() / scale;
        let grid = terminal_input::grid_size(
            (width, f32::from(bounds.size.height)),
            (grid_paint::PADDING_X, grid_paint::PADDING_Y),
            (f32::from(c.grid.cell.width), f32::from(c.grid.cell.height)),
        );
        let cell = (c.metrics.advance, c.metrics.height);
        if grid != self.grid || cell != self.cell {
            report(self.term.resize(grid.0, grid.1, cell.0, cell.1));
            self.cell = cell;
        }
        let refit = grid != self.grid;
        if refit {
            self.grid = grid;
            self.sink.resize(grid.0, grid.1);
        }
        if self.glide(window, cx) || refit {
            // The marks were read before their cells moved.
            self.refresh_find(cx);
        }
        // The button to the newest line was drawn, or not, for where the view stood before that.
        if self.is_back() != (self.covers.1 > 0.0) {
            window.request_animation_frame();
        }
        self.follow_drag(window, cx);
        let now = Instant::now();
        let held = self.render.as_ref().map_or(Ok(false), |r| r.holds(&self.term, now));
        let (held, scrollbar) = match (held, self.term.scrollbar()) {
            (Ok(held), Ok(at)) => (held, at),
            (Err(e), _) | (_, Err(e)) => return report(Err(e)),
        };
        // A held frame shows again what it did, where it did.
        if !held {
            self.painted_cut = (self.cut * scale).round() / scale;
            self.painted_row = scrollbar.offset;
        }
        self.bounds = bounds;
        self.origin = grid_paint::grid_origin(bounds, scale) - point(px(0.0), px(self.painted_cut));
        if !self.visible {
            return;
        }
        let render = match self.render.take().map_or_else(RenderState::new, Ok) {
            Ok(render) => self.render.insert(render),
            Err(e) => return report(Err(e)),
        };
        let mut frame = match render.render(&mut self.term, now) {
            Ok(frame) => frame,
            Err(e) => return report(Err(e)),
        };
        let deadline = render.hold_deadline();
        if self.painted_cut == 0.0 {
            self.below = None;
        } else if !frame.held {
            self.below = match render.row_below(&mut self.term, self.below.as_ref()) {
                Ok(row) => row,
                Err(e) => return report(Err(e)),
            };
        }
        if let Some(below) = self.below.clone() {
            render.add_below(&mut frame, below);
        }
        self.schedule_hold(deadline, cx);
        let selection = match self.term.selection() {
            Ok(selection) => selection,
            Err(e) => return report(Err(e)),
        };
        let shown = self.shown_grid();
        let reselected = self.painter.set_selection(
            selection
                .map(|sel| terminal_input::selection_spans(&sel, self.painted_row, shown))
                .unwrap_or_default(),
        );
        // A held frame keeps the marks it was painted with.
        if !frame.held {
            let (marks, current) = self
                .find
                .as_mut()
                .map(|line| (std::mem::take(&mut line.marks), std::mem::take(&mut line.current)))
                .unwrap_or_default();
            // Less than a pixel of the row below is no row.
            let shows = |spans: Vec<Span>| spans.into_iter().filter(|s| s.row < usize::from(shown.1)).collect();
            self.painter.set_marks(shows(marks), shows(current));
        }
        let view = GridView {
            focused: self.focus.is_focused(window),
            scroll: Some(Scrollback {
                total: scrollbar.total,
                offset: scrollbar.offset,
                len: scrollbar.len,
            }),
            held: self.thumb_held(),
            cut: px(if self.below.is_some() { self.painted_cut } else { 0.0 }),
        };
        let pictures = self.drawn(&frame, &c, scale, cx);
        self.painter
            .paint_grid(bounds, &frame, &pictures, &c.grid, view, window, cx);
        self.paint_link(&c, frame.colors.foreground, frame.held && !reselected, window, cx);
        if let (Some(text), Some((x, y))) = (self.marked.as_deref(), frame.cursor.position) {
            let at = self.origin + point(c.grid.cell.width * f32::from(x), c.grid.cell.height * f32::from(y));
            let (fg, bg) = (hsla(frame.colors.foreground), hsla(frame.colors.background));
            paint_preedit(text, at, &c.grid, fg, bg, window, cx);
        }
        self.paints += 1;
        if let Some(w) = self.frame_rate.paint(Instant::now()) {
            tracing::debug!(
                target: "zookeepr::perf::frames",
                frames = w.frames,
                span_ms = w.span.as_millis() as u64,
                worst_gap_ms = w.worst_gap.as_millis() as u64,
                "terminal frames"
            );
        }
    }

    /// A frame at the end of a render hold (`deadline`), so held output shows without more bytes (PLAN §Rendering
    /// pipeline 2).
    fn schedule_hold(&mut self, deadline: Option<Instant>, cx: &mut Context<Self>) {
        if self.hold.as_ref().map(|(d, _)| *d) == deadline {
            return;
        }
        self.hold = deadline.map(|deadline| {
            let wait = deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(1);
            let task = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |this, cx| {
                    this.hold = None;
                    cx.notify();
                });
            });
            (deadline, task)
        });
    }
}

/// IME preedit over the cursor: the composition on the terminal background, underlined.
fn paint_preedit(
    text: &str,
    at: Point<Pixels>,
    m: &GridMetrics,
    fg: gpui::Hsla,
    bg: gpui::Hsla,
    window: &mut Window,
    cx: &mut App,
) {
    let run = TextRun {
        len: text.len(),
        font: fonts::mono_font(false),
        color: fg,
        background_color: None,
        underline: Some(UnderlineStyle {
            thickness: m.underline_thickness,
            color: Some(fg),
            wavy: false,
        }),
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(text.to_owned().into(), m.font_size, &[run], None);
    let cells = (f32::from(line.width) / f32::from(m.cell.width)).ceil().max(1.0);
    window.paint_quad(fill(Bounds::new(at, size(m.cell.width * cells, m.cell.height)), bg));
    let gpui_baseline = (m.cell.height - line.ascent - line.descent) / 2.0 + line.ascent;
    let origin = at + point(m.glyph_x, m.baseline - gpui_baseline);
    // A paint error only means the glyphs could not be rasterised this frame; the next frame tries again.
    let _ = line.paint(origin, m.cell.height, TextAlign::Left, None, window, cx);
}
