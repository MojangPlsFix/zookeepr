//! Terminal grid painting: row ops, device-pixel snapping, cursor styles (M1.U7).
//!
//! Derived from herdr-app src/terminal.rs (`paint_grid`, `paint_cell_text`, `text_origin`, the `RowOp::Icon` paint),
//! Apache-2.0; modified: no bidi, links, images, search, padding runs, ligatures or IME preedit (the terminal view
//! paints that); paints a `zookeepr_vt` frame; the row decisions live in `vm/grid_ops.rs` and the icon fit in
//! `vm/terminal_input.rs` (M1.U9); the scroll thumb is a paint-only indicator shown while scrolled back.
//!
//! Order (PLAN §Rendering pipeline 3): pictures far below → background runs → pictures below the text → selection and find
//! marks → text runs (shaped per style run, one grapheme
//! per cell; a grapheme JetBrains Mono lacks is drawn from the platform's fallback font, shrunk and centred into the
//! 1–2 cells the VT gave it) → sprites → Nerd Font icons (glyphs of the bundled symbols font fitted to 1–2 cells) →
//! decorations → pictures above the text → cursor (no blink) → scroll thumb. Every quad edge rounds to device pixels, so cells side by side
//! meet without seams at fractional scales.

use std::sync::Arc;

use gpui::{
    App, BorderStyle, Bounds, ContentMask, Corners, Font, FontId, GlyphId, Hsla, Pixels, Point, ShapedLine, Size,
    TextAlign, TextRun, UnderlineStyle, Window, fill, outline, point, px, size,
};
use zookeepr_vt::{
    Rgb,
    render::{Cell, Frame, Picture, Underline},
};

use crate::{
    ui::{fonts, pictures::Drawn, sprites, theme},
    vm::{
        grid_ops::{self, CursorStyle, Over, PaintedRow, RowOp, Scrollback, Style},
        scrollbar,
        terminal_input::{self, RunPiece, Span},
    },
};

/// `metrics.terminal.padding_x` (ui-spec).
pub const PADDING_X: f32 = 8.0;
/// `metrics.terminal.padding_y` (ui-spec).
pub const PADDING_Y: f32 = 8.0;
/// `metrics.terminal.scroll_thumb_width` (ui-spec).
pub const SCROLL_THUMB_WIDTH: f32 = 3.0;
/// Bar and underline cursor thickness in logical px (Herdr's).
pub const CURSOR_THICKNESS: f32 = 2.0;

/// The cell geometry the grid paints with, in logical px from the cell's top-left (M1.U8 cell metrics).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridMetrics {
    pub cell: Size<Pixels>,
    pub font_size: Pixels,
    /// How far glyphs move right in their cell (Ghostty's `glyph_x`).
    pub glyph_x: Pixels,
    pub baseline: Pixels,
    pub underline: Pixels,
    pub underline_thickness: Pixels,
    pub strike: Pixels,
    pub strike_thickness: Pixels,
}

/// What the grid shows beyond the frame: focus (a hollow cursor when unfocused) and the scrollback position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridView {
    pub focused: bool,
    /// `None` when the terminal has no scrollback to report.
    pub scroll: Option<Scrollback>,
    /// The pointer is on the thumb's lane, or drags the thumb: it shows, wherever the viewport stands.
    pub held: bool,
    /// How much of the first row is above the grid's edge; the frame has one row more then.
    pub cut: Pixels,
}

/// The thumb of a grid of `rows` rows: how high its lane is and how short it may be, for [`grid_ops::lane_thumb`].
pub fn thumb_lane(m: &GridMetrics, rows: u16) -> (f32, f32) {
    (f32::from(m.cell.height) * f32::from(rows), f32::from(m.cell.height))
}

/// One painted piece of a row: a [`RowOp`] with its colours resolved and its text shaped.
enum Op {
    Bg {
        from: usize,
        to: usize,
        color: Hsla,
    },
    Sprite {
        x: usize,
        text: String,
        color: Hsla,
    },
    /// Boxed: a shaped line carries its decoration runs inline, many times the other variants' size. The pen
    /// starts `dx` right of cell `x` (`glyph_x`, or the centring of a fallback glyph).
    Text {
        x: usize,
        dx: Pixels,
        line: Box<ShapedLine>,
    },
    /// A Nerd Font icon: the symbols font's glyph at its fitted size, pen `offset` from cell `x`'s top-left.
    Icon {
        x: usize,
        font: FontId,
        glyph: GlyphId,
        size: Pixels,
        offset: Point<Pixels>,
        color: Hsla,
    },
    Decoration {
        from: usize,
        to: usize,
        underline: Option<(Underline, Hsla)>,
        strike: Option<Hsla>,
    },
}

/// A terminal's grid painter: keeps each row's drawing while the row is unchanged.
pub struct GridPainter {
    painted: Vec<PaintedRow<Vec<Op>>>,
    /// The font size, cell and scale the kept drawings were shaped and fitted with.
    with: Option<(Pixels, Size<Pixels>, f32)>,
    /// The selection, the find line's marks and the cursor of the last paint.
    over: Over,
    /// The match the find line stepped to, outlined.
    current: Vec<Span>,
}

impl Default for GridPainter {
    fn default() -> Self {
        let [r, g, b] = theme::INPUT_SELECTION.rgb();
        Self {
            painted: Vec::new(),
            with: None,
            over: Over {
                selection: Vec::new(),
                marks: Vec::new(),
                fill: Rgb { r, g, b },
                cursor: None,
            },
            current: Vec::new(),
        }
    }
}

fn hsla(c: Rgb, faint: bool) -> Hsla {
    let color = theme::Color::hex(u32::from(c.r) << 16 | u32::from(c.g) << 8 | u32::from(c.b));
    color.alpha(if faint { grid_ops::FAINT_ALPHA } else { 1.0 })
}

fn ink(i: grid_ops::Ink) -> Hsla {
    hsla(i.rgb, i.faint)
}

/// `v` rounded to the device pixel grid at `scale`.
fn snap(v: Pixels, scale: f32) -> Pixels {
    px((f32::from(v) * scale).round() / scale)
}

/// `b` with every edge on the device pixel grid.
pub(crate) fn snap_box(b: Bounds<Pixels>, scale: f32) -> Bounds<Pixels> {
    let (x0, x1) = (snap(b.origin.x, scale), snap(b.origin.x + b.size.width, scale));
    let (y0, y1) = (snap(b.origin.y, scale), snap(b.origin.y + b.size.height, scale));
    Bounds::new(point(x0, y0), size(x1 - x0, y1 - y0))
}

/// The top-left of cell (0, 0) for a terminal painted into `bounds`, on the device pixel grid.
pub fn grid_origin(bounds: Bounds<Pixels>, scale: f32) -> Point<Pixels> {
    let origin = bounds.origin + point(px(PADDING_X), px(PADDING_Y));
    point(snap(origin.x, scale), snap(origin.y, scale))
}

fn shape(
    text: String,
    font: Font,
    color: Hsla,
    force_width: Option<Pixels>,
    font_size: Pixels,
    window: &Window,
) -> ShapedLine {
    let run = TextRun {
        len: text.len(),
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text.into(), font_size, &[run], force_width)
}

/// The cell size in whole device px.
fn device_cell(m: &GridMetrics, scale: f32) -> (u32, u32) {
    let dev = |v: Pixels| (f32::from(v) * scale).round().max(1.0) as u32;
    (dev(m.cell.width), dev(m.cell.height))
}

/// Icon `c` fitted into `cells` cells from cell `x` (M1.U9): the glyph the text system picks for it through the
/// mono font's symbols fallback, at the size and pen position `vm/terminal_input.rs` fits its outline to.
fn icon(x: usize, c: char, cells: usize, color: Hsla, m: &GridMetrics, window: &Window) -> Option<Op> {
    let scale = window.scale_factor();
    let fit = terminal_input::fit_icon(c, cells, device_cell(m, scale), scale)?;
    let line = shape(c.to_string(), fonts::mono_font(false), color, None, m.font_size, window);
    let run = line.runs.first()?;
    let glyph = run.glyphs.first()?;
    Some(Op::Icon {
        x,
        font: run.font_id,
        glyph: glyph.id,
        size: px(fit.size),
        offset: point(px(fit.x), px(fit.baseline)),
        color,
    })
}

/// Grapheme `text` in `style`, which the terminal font lacks, fitted into `cells` cells from cell `x` (the
/// VT's width, not the fallback glyph's advance): shrunk by [`terminal_input::fallback_shrink`], centred across
/// the cells, its baseline on the cell's. GPUI paints a colour glyph in its own colours and any other in `color`, as
/// Ghostty's colour and grayscale atlases do; a grapheme in text presentation
/// ([`terminal_input::text_presentation`]) asks for a monochrome symbol font before the system fallback's emoji.
fn fallback(x: usize, text: &str, cells: usize, style: Style, color: Hsla, m: &GridMetrics, window: &Window) -> Op {
    let (scale, ts) = (window.scale_factor(), window.text_system());
    let font = if terminal_input::text_presentation(text, cells) {
        fonts::grid_text_font(style)
    } else {
        fonts::grid_font(style)
    };
    let mut line = shape(text.to_owned(), font.clone(), color, None, m.font_size, window);
    let (ascent, descent) = line.runs.iter().fold((0f32, 0f32), |(a, d), run| {
        let (ra, rd) = (
            ts.ascent(run.font_id, m.font_size),
            ts.descent(run.font_id, m.font_size),
        );
        (a.max(f32::from(ra)), d.max(-f32::from(rd)))
    });
    let shrink = terminal_input::fallback_shrink(
        f32::from(line.width()) * scale,
        ascent * scale,
        descent * scale,
        cells,
        device_cell(m, scale),
        (f32::from(m.baseline) * scale).round() as u32,
    );
    if shrink < 1.0 {
        line = shape(text.to_owned(), font, color, None, m.font_size * shrink, window);
    }
    Op::Text {
        x,
        dx: (m.cell.width * cells as f32 - line.width()) / 2.0,
        line: Box::new(line),
    }
}

/// The op that paints cell `x` of `row` alone in `color` (the cell under a block cursor): its icon, sprite,
/// fallback glyph or text; `None` for an empty cell.
fn cell_op(row: &[Cell], x: usize, color: Hsla, m: &GridMetrics, window: &Window) -> Option<Op> {
    let c = row.get(x).filter(|c| !c.text.is_empty())?;
    let style = Style::of(c);
    let icon = terminal_input::icon_cells(row, x, sprites::is_sprite)
        .zip(c.text.chars().next())
        .and_then(|(cells, ch)| icon(x, ch, cells, color, m, window));
    Some(if let Some(op) = icon {
        op
    } else if sprites::is_sprite(&c.text) {
        Op::Sprite {
            x,
            text: c.text.clone(),
            color,
        }
    } else if let Some(cells) = terminal_input::fallback_cells(row, x, style, sprites::is_sprite) {
        fallback(x, &c.text, cells, style, color, m, window)
    } else {
        Op::Text {
            x,
            dx: m.glyph_x,
            line: Box::new(shape(
                c.text.clone(),
                fonts::grid_font(style),
                color,
                None,
                m.font_size,
                window,
            )),
        }
    })
}

/// A row's ops, coloured and shaped, with its icons and fallback glyphs split out of their text runs and fitted.
fn build(row: &[Cell], m: &GridMetrics, window: &Window) -> Vec<Op> {
    let mut out = Vec::new();
    for op in grid_ops::row_ops(row, sprites::is_sprite) {
        match op {
            RowOp::Bg { from, to, color } => out.push(Op::Bg {
                from,
                to,
                color: hsla(color, false),
            }),
            RowOp::Sprite { x, text, color } => out.push(Op::Sprite {
                x,
                text,
                color: ink(color),
            }),
            RowOp::Text {
                x,
                mut text,
                wide,
                color,
                style,
            } => {
                let (force, color) = ((!wide).then_some(m.cell.width), ink(color));
                for piece in terminal_input::split_run(row, x, &text, style, sprites::is_sprite) {
                    let (x, piece_text) = match piece {
                        RunPiece::Icon { x, c, cells } => match icon(x, c, cells, color, m, window) {
                            Some(op) => {
                                out.push(op);
                                continue;
                            }
                            None => (x, c.to_string()),
                        },
                        RunPiece::Fallback { x, range, cells } => {
                            out.push(fallback(x, &text[range], cells, style, color, m, window));
                            continue;
                        }
                        RunPiece::Text { x, range } if range.start == 0 && range.end == text.len() => {
                            (x, std::mem::take(&mut text))
                        }
                        RunPiece::Text { x, range } => (x, text[range].to_string()),
                    };
                    out.push(Op::Text {
                        x,
                        dx: m.glyph_x,
                        line: Box::new(shape(
                            piece_text,
                            fonts::grid_font(style),
                            color,
                            force,
                            m.font_size,
                            window,
                        )),
                    });
                }
            }
            RowOp::Decoration {
                from,
                to,
                underline,
                strike,
            } => out.push(Op::Decoration {
                from,
                to,
                underline: underline.map(|(style, color)| (style, ink(color))),
                strike: strike.map(ink),
            }),
        }
    }
    out
}

/// Paints `line` with its baseline on the cell's, `dx` across.
fn paint_text(line: &ShapedLine, at: Point<Pixels>, dx: Pixels, m: &GridMetrics, window: &mut Window, cx: &mut App) {
    let gpui_baseline = (m.cell.height - line.ascent - line.descent) / 2.0 + line.ascent;
    let origin = at + point(dx, m.baseline - gpui_baseline);
    // A paint error only means the glyphs could not be rasterised this frame; the next frame tries again.
    let _ = line.paint(origin, m.cell.height, TextAlign::Left, None, window, cx);
}

/// Paints the foreground op `op` of the row whose first cell is at `row` (backgrounds paint in their own pass).
fn paint_op(op: &Op, row: Point<Pixels>, m: &GridMetrics, window: &mut Window, cx: &mut App) {
    let at = |x: usize| row + point(m.cell.width * x as f32, px(0.0));
    match op {
        Op::Bg { .. } => {}
        Op::Sprite { x, text, color } => sprites::paint(text, Bounds::new(at(*x), m.cell), *color, window),
        Op::Text { x, dx, line } => paint_text(line, at(*x), *dx, m, window, cx),
        Op::Icon {
            x,
            font,
            glyph,
            size,
            offset,
            color,
        } => {
            // A glyph that cannot be rasterised this frame is tried again on the next.
            let _ = window.paint_glyph(at(*x) + *offset, *font, *glyph, *size, *color);
        }
        Op::Decoration {
            from,
            to,
            underline,
            strike,
        } => {
            let scale = window.scale_factor();
            paint_decoration(at(*from), to - from, *underline, *strike, m, scale, window);
        }
    }
}

impl GridPainter {
    /// The selected cells to fill under the text from the next paint on (empty: no selection); true when they changed.
    pub fn set_selection(&mut self, spans: Vec<Span>) -> bool {
        let changed = self.over.selection != spans;
        self.over.selection = spans;
        changed
    }

    /// What the last paint has over the cells of its frame.
    pub fn over(&self) -> &Over {
        &self.over
    }

    /// The matches to mark from the next paint on, and the one stepped to.
    pub fn set_marks(&mut self, marks: Vec<Span>, current: Vec<Span>) {
        self.over.marks = marks;
        self.current = current;
    }

    /// Paints `frame` with its `pictures` into `bounds` (the terminal area, padding included).
    #[allow(clippy::too_many_arguments)]
    pub fn paint_grid(
        &mut self,
        bounds: Bounds<Pixels>,
        frame: &Frame,
        pictures: &[Drawn],
        m: &GridMetrics,
        view: GridView,
        window: &mut Window,
        cx: &mut App,
    ) {
        let scale = window.scale_factor();
        window.paint_quad(fill(snap_box(bounds, scale), hsla(frame.colors.background, false)));
        let origin = grid_origin(bounds, scale);
        let rows = frame.rows.len() - usize::from(view.cut > px(0.0));
        let grid = Bounds::from_corners(
            point(bounds.left(), origin.y),
            point(bounds.right(), origin.y + m.cell.height * rows as f32),
        );
        // Between two rows the first and the last one end at the grid's edges.
        let shows = (view.cut > px(0.0)).then_some(ContentMask { bounds: grid });
        window.with_content_mask(shows, |window| {
            self.paint_rows(
                origin - point(px(0.0), view.cut),
                frame,
                pictures,
                m,
                view.focused,
                window,
                cx,
            );
        });
        self.paint_thumb(grid, m, rows as u16, view, window);
    }

    /// The scroll thumb at the right end of `grid`.
    fn paint_thumb(&self, grid: Bounds<Pixels>, m: &GridMetrics, rows: u16, view: GridView, window: &mut Window) {
        let (track, min) = thumb_lane(m, rows);
        // Under the pointer it is the thumb of every other scrollbar while that has the pointer.
        let (thumb, width, inset, color) = if view.held {
            let thumb = grid_ops::lane_thumb as fn(_, _, _) -> _;
            (thumb, scrollbar::THUMB_WIDTH, scrollbar::INSET, theme::MUTED)
        } else {
            let thumb = grid_ops::scroll_thumb as fn(_, _, _) -> _;
            (thumb, SCROLL_THUMB_WIDTH, 0.0, theme::SCROLL_THUMB)
        };
        if let Some((top, len)) = view.scroll.and_then(|sb| thumb(sb, track, min)) {
            let b = Bounds::new(
                point(grid.right() - px(inset + width), grid.top() + px(top)),
                size(px(width), px(len)),
            );
            window.paint_quad(fill(snap_box(b, window.scale_factor()), color));
        }
    }

    /// Everything of `frame` from its first row at `origin` on.
    #[allow(clippy::too_many_arguments)]
    fn paint_rows(
        &mut self,
        origin: Point<Pixels>,
        frame: &Frame,
        pictures: &[Drawn],
        m: &GridMetrics,
        focused: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let scale = window.scale_factor();
        let cell = m.cell;
        let at = |x: usize, y: usize| origin + point(cell.width * x as f32, cell.height * y as f32);
        let quad = |b: Bounds<Pixels>| snap_box(b, scale);

        let with = Some((m.font_size, cell, scale));
        let mut last = std::mem::take(&mut self.painted);
        if self.with != with {
            last.clear();
        }
        let painted = grid_ops::keep_rows(last, &frame.rows, |row| build(row, m, window));

        let (below, above) = pictures.split_at(pictures.partition_point(|picture| picture.z < 0));
        let (lowest, below) = below.split_at(below.partition_point(|picture| picture.z <= Picture::BELOW_BACKGROUND));
        paint_pictures(lowest, window);
        for (y, row) in painted.iter().enumerate() {
            for op in &row.ops {
                if let Op::Bg { from, to, color } = op {
                    let b = Bounds::new(at(*from, y), size(cell.width * (to - from) as f32, cell.height));
                    window.paint_quad(fill(quad(b), *color));
                }
            }
        }
        let cells = |s: &Span| {
            quad(Bounds::new(
                at(s.from, s.row),
                size(cell.width * (s.to - s.from) as f32, cell.height),
            ))
        };
        paint_pictures(below, window);
        for s in self.over.filled() {
            window.paint_quad(fill(cells(s), hsla(self.over.fill, false)));
        }
        for (y, row) in painted.iter().enumerate() {
            for op in &row.ops {
                paint_op(op, at(0, y), m, window, cx);
            }
        }
        paint_pictures(above, window);
        self.painted = painted;
        self.with = with;
        for s in &self.current {
            window.paint_quad(outline(cells(s), theme::FG_STRONG, BorderStyle::Solid));
        }

        self.over.cursor =
            grid_ops::cursor_box(&frame.cursor, &frame.rows, focused).map(|cur| (cur, frame.cursor.color));
        if let Some((cur, color)) = self.over.cursor {
            let p = at(cur.x, cur.y);
            let w = cell.width * cur.cells as f32;
            let color = hsla(color, false);
            let thick = px(CURSOR_THICKNESS);
            match cur.style {
                CursorStyle::Block => {
                    window.paint_quad(fill(quad(Bounds::new(p, size(w, cell.height))), color));
                    // The cell under the block shows in the background colour (the palette's cursor text).
                    let row = frame.rows.get(cur.y).map(|row| &row.cells[..]).unwrap_or_default();
                    let ink = hsla(frame.colors.background, false);
                    if let Some(op) = cell_op(row, cur.x, ink, m, window) {
                        paint_op(&op, at(0, cur.y), m, window, cx);
                    }
                }
                CursorStyle::Bar => window.paint_quad(fill(quad(Bounds::new(p, size(thick, cell.height))), color)),
                CursorStyle::Underline => {
                    let b = Bounds::new(p + point(px(0.0), cell.height - thick), size(w, thick));
                    window.paint_quad(fill(quad(b), color));
                }
                CursorStyle::Hollow => {
                    window.paint_quad(outline(
                        quad(Bounds::new(p, size(w, cell.height))),
                        color,
                        BorderStyle::Solid,
                    ));
                }
            }
        }
    }
}

fn paint_pictures(pictures: &[Drawn], window: &mut Window) {
    for picture in pictures {
        let image = Arc::clone(&picture.image);
        // Cut by the mask, not by `paint_image`, which cuts at whole pixels of the image: parts of an enlarged one would not
        // meet.
        let shows = ContentMask { bounds: picture.shows };
        let painted = window.with_content_mask(Some(shows), |window| {
            window.paint_image(picture.whole, picture.whole, Corners::default(), image, 0, false)
        });
        // One the graphics card takes no more of stays empty.
        if let Err(error) = painted {
            tracing::debug!(%error, "a picture was not painted");
        }
    }
}

/// Paints one decoration run of `cells` cells from `origin`, as Ghostty draws each underline style.
fn paint_decoration(
    origin: Point<Pixels>,
    cells: usize,
    underline: Option<(Underline, Hsla)>,
    strike: Option<Hsla>,
    m: &GridMetrics,
    scale: f32,
    window: &mut Window,
) {
    let cell = m.cell;
    let width = cell.width * cells as f32;
    let line = |offset: Pixels, thickness: Pixels| {
        snap_box(
            Bounds::new(origin + point(px(0.0), offset), size(width, thickness)),
            scale,
        )
    };
    let (top, thick) = (m.underline, m.underline_thickness);
    match underline {
        None | Some((Underline::None, _)) => {}
        Some((Underline::Single, color)) => window.paint_quad(fill(line(top, thick), color)),
        Some((Underline::Double, color)) => {
            // A line above and a line below where the single one is.
            let top = top.min(cell.height - thick * 2.0);
            window.paint_quad(fill(line(top - thick, thick), color));
            window.paint_quad(fill(line(top + thick, thick), color));
        }
        Some((Underline::Curly, color)) => {
            // GPUI's wave is three thicknesses tall, around its middle.
            let offset = (top - thick).min(cell.height - thick * 3.0);
            let style = UnderlineStyle {
                thickness: thick,
                color: Some(color),
                wavy: true,
            };
            window.paint_underline(origin + point(px(0.0), offset), width, &style);
        }
        Some((Underline::Dotted, color)) => {
            // Dots wider than the line and about a dot apart, at least one a cell.
            let (w, radius) = (
                f32::from(cell.width) * scale,
                std::f32::consts::FRAC_1_SQRT_2 * f32::from(thick) * scale,
            );
            let count = (w / (4.0 * radius))
                .ceil()
                .min((w / (3.0 * radius)).floor())
                .min((w / (2.0 * radius + 1.0)).floor())
                .max(1.0);
            let (step, dot) = (cell.width / count, px(2.0 * radius / scale));
            let offset = (top + (thick - dot) / 2.0).min(cell.height - dot);
            for i in 0..cells * count as usize {
                let at = origin + point(step * (i as f32 + 0.5) - dot / 2.0, offset);
                window.paint_quad(fill(Bounds::new(at, size(dot, dot)), color).corner_radii(dot / 2.0));
            }
        }
        Some((Underline::Dashed, color)) => {
            // In every cell a dash, a gap, and the start of the next dash.
            let w = f32::from(cell.width) * scale;
            let dash = (w / 3.0).floor() + 1.0;
            for x in 0..cells {
                for (start, len) in [(0.0, dash.min(w)), (2.0 * dash, (w - 2.0 * dash).max(0.0))] {
                    let at = origin + point(cell.width * x as f32 + px(start / scale), top);
                    window.paint_quad(fill(
                        snap_box(Bounds::new(at, size(px(len / scale), thick)), scale),
                        color,
                    ));
                }
            }
        }
    }
    if let Some(color) = strike {
        window.paint_quad(fill(line(m.strike, m.strike_thickness), color));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec_terminal(key: &str) -> f32 {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let text = std::fs::read_to_string(&path).expect("read ui-spec.toml");
        let spec: toml::Table = toml::from_str(&text).expect("parse ui-spec.toml");
        match &spec["metrics"]["terminal"][key] {
            toml::Value::Integer(i) => *i as f32,
            toml::Value::Float(f) => *f as f32,
            other => panic!("{key}: {other:?}"),
        }
    }

    #[test]
    fn terminal_metrics_equal_ui_spec() {
        assert_eq!(PADDING_X, spec_terminal("padding_x"));
        assert_eq!(PADDING_Y, spec_terminal("padding_y"));
        assert_eq!(SCROLL_THUMB_WIDTH, spec_terminal("scroll_thumb_width"));
    }
}
