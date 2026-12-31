//! Terminal grid drawing decisions: a row's paint ops, which rows keep last frame's drawing, the cursor box and the
//! scroll thumb (M1.U7). `ui/grid_paint.rs` shapes the text ops and paints; every decision is here.
//!
//! Derived from herdr-app src/terminal.rs (`RowOp`, `row_ops`, `keep_rows`, `row_decorations`, `scrollbar_thumb`),
//! Apache-2.0; modified: no bidi, links, images, search, ligatures or icon fitting; colours stay plain RGB; the row
//! cache keys on `zookeepr_vt` row allocations and their dirty bit; the cursor and the thumb are pure functions.

use std::{collections::HashMap, sync::Arc};

use crate::vm::terminal_input::Span;
use zookeepr_vt::{
    CellWidth, Rgb,
    render::{Attrs, Cell, Cursor, CursorShape, Row, Underline},
};

/// A text or decoration colour: faint text keeps its colour and is drawn dimmed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ink {
    pub rgb: Rgb,
    pub faint: bool,
}

/// Which of the terminal's faces text is drawn with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
}

impl Style {
    pub fn of(cell: &Cell) -> Style {
        Style {
            bold: cell.attrs.contains(Attrs::BOLD),
            italic: cell.attrs.contains(Attrs::ITALIC),
        }
    }
}

/// One piece of a row's drawing, in cells from the row's start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowOp {
    /// Cells `from..to` share one non-default background.
    Bg { from: usize, to: usize, color: Rgb },
    /// One box-drawing, block, braille or powerline character, drawn as a shape filling its cell.
    Sprite { x: usize, text: String, color: Ink },
    /// A run of text in one style starting at cell `x`. A narrow run puts one grapheme per cell; a wide character
    /// is a run of its own, two cells wide.
    Text {
        x: usize,
        text: String,
        wide: bool,
        color: Ink,
        style: Style,
    },
    /// Cells `from..to` share one underline (style and colour) and one strikethrough (the text's colour).
    Decoration {
        from: usize,
        to: usize,
        underline: Option<(Underline, Ink)>,
        strike: Option<Ink>,
    },
}

/// Faint (SGR 2) text opacity (Herdr's).
pub const FAINT_ALPHA: f32 = 0.6;

/// The least contrast (WCAG) at which text counts as seen. Our darkest text, faint `#6b6b6b` on `#000`, has a little
/// more; our black, `#1e1e1e`, has 1.3.
const SEEN_CONTRAST: f32 = 2.0;

/// What is painted over a frame's cell backgrounds and under or in place of their text. The painter paints from it and
/// [`Over::seen`] reads through it, so nothing covers a cell in one of them alone.
#[derive(Clone, Debug, PartialEq)]
pub struct Over {
    /// The selected cells, and the matches of the find line; both in `fill`.
    pub selection: Vec<Span>,
    pub marks: Vec<Span>,
    pub fill: Rgb,
    /// The cursor and its colour.
    pub cursor: Option<(CursorBox, Rgb)>,
}

impl Over {
    /// The cells with a fill between their background and their text.
    pub fn filled(&self) -> impl Iterator<Item = &Span> {
        self.selection.iter().chain(&self.marks)
    }

    /// The text of cell `c`, in column `x` of viewport row `y`, as a reader sees it in a frame with `background`: empty
    /// when it is blank, concealed, or drawn in a colour that cannot be told from what is behind it.
    pub fn seen<'c>(&self, c: &'c Cell, x: usize, y: usize, background: Rgb) -> &'c str {
        let block = self.cursor.filter(|(cur, _)| {
            cur.style == CursorStyle::Block && cur.y == y && (cur.x..cur.x + cur.cells).contains(&x)
        });
        let plain = |rgb| Ink { rgb, faint: false };
        let (behind, ink) = if let Some((_, color)) = block {
            // A block cursor shows the character under it in the background colour.
            (color, plain(background))
        } else if self.filled().any(|s| s.row == y && (s.from..s.to).contains(&x)) {
            (self.fill, ink(c))
        } else {
            (c.bg.unwrap_or(background), ink(c))
        };
        if readable(ink, behind) { &c.text } else { "" }
    }
}

/// Whether text in `ink` can be told from `behind` it.
fn readable(ink: Ink, behind: Rgb) -> bool {
    let alpha = if ink.faint { FAINT_ALPHA } else { 1.0 };
    let drawn = |ink: u8, behind: u8| f32::from(behind) + (f32::from(ink) - f32::from(behind)) * alpha;
    let text = luminance([
        drawn(ink.rgb.r, behind.r),
        drawn(ink.rgb.g, behind.g),
        drawn(ink.rgb.b, behind.b),
    ]);
    let behind = luminance([behind.r, behind.g, behind.b].map(f32::from));
    let contrast = (text.max(behind) + 0.05) / (text.min(behind) + 0.05);
    contrast >= SEEN_CONTRAST
}

/// WCAG relative luminance of sRGB channels in 0..=255.
fn luminance(rgb: [f32; 3]) -> f32 {
    let [r, g, b] = rgb.map(|c| {
        let c = c / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// A cell's text colour.
fn ink(c: &Cell) -> Ink {
    Ink {
        rgb: c.fg,
        faint: c.attrs.contains(Attrs::FAINT),
    }
}

/// A row's drawing: its backgrounds merged into runs of one colour, then its text in runs of one style (wide
/// characters and sprites on their own), then its underlines and strikethroughs. `is_sprite` names the characters
/// drawn as shapes.
pub fn row_ops(row: &[Cell], is_sprite: impl Fn(&str) -> bool) -> Vec<RowOp> {
    let mut ops = Vec::new();
    let mut x = 0;
    while x < row.len() {
        let Some(bg) = row[x].bg else {
            x += 1;
            continue;
        };
        let start = x;
        while x < row.len() && row[x].bg == Some(bg) {
            x += 1;
        }
        ops.push(RowOp::Bg {
            from: start,
            to: x,
            color: bg,
        });
    }
    let mut x = 0;
    while x < row.len() {
        let start = x;
        let c = &row[start];
        x += 1;
        if c.text.is_empty() {
            continue;
        }
        let color = ink(c);
        if is_sprite(&c.text) {
            ops.push(RowOp::Sprite {
                x: start,
                text: c.text.clone(),
                color,
            });
            continue;
        }
        let wide = c.width == CellWidth::Wide;
        let mut text = c.text.clone();
        if !wide {
            while let Some(d) = row.get(x) {
                if d.width == CellWidth::Wide
                    || d.text.is_empty()
                    || ink(d) != color
                    || Style::of(d) != Style::of(c)
                    || is_sprite(&d.text)
                {
                    break;
                }
                text.push_str(&d.text);
                x += 1;
            }
        }
        if text.trim_matches(' ').is_empty() {
            continue;
        }
        ops.push(RowOp::Text {
            x: start,
            text,
            wide,
            color,
            style: Style::of(c),
        });
    }
    row_decorations(row, &mut ops);
    ops
}

/// A row's underlines and strikethroughs, from its cells alone, so sprites and blanks get them too. Neighbours that
/// look the same share one.
fn row_decorations(row: &[Cell], ops: &mut Vec<RowOp>) {
    let mut x = 0;
    while x < row.len() {
        let c = &row[x];
        let start = x;
        x += if c.width == CellWidth::Wide { 2 } else { 1 };
        let strike = c.attrs.contains(Attrs::STRIKETHROUGH);
        if c.underline == Underline::None && !strike {
            continue;
        }
        let color = ink(c);
        let underline = (c.underline != Underline::None).then(|| {
            let rgb = c.underline_color.unwrap_or(c.fg);
            (
                c.underline,
                Ink {
                    rgb,
                    faint: color.faint,
                },
            )
        });
        let strike = strike.then_some(color);
        match ops.last_mut() {
            Some(RowOp::Decoration {
                to,
                underline: u,
                strike: s,
                ..
            }) if *to == start && *u == underline && *s == strike => {
                *to = x;
            }
            _ => ops.push(RowOp::Decoration {
                from: start,
                to: x,
                underline,
                strike,
            }),
        }
    }
}

/// A row's drawing as last painted, with the cells it was built from.
#[derive(Debug)]
pub struct PaintedRow<T> {
    cells: Arc<[Cell]>,
    pub ops: T,
}

/// This frame's row drawings. A row whose cells are the same allocation as a row painted last frame
/// (`zookeepr_vt` keeps an unchanged row's `Arc`, also when the row moved) and that is not dirty keeps its drawing;
/// only the others are `build`. Drawings are in cells from the row's start, so they move with their row.
///
/// Identity is the allocation's address; `last` still holds last frame's rows, so no row of this frame can reuse
/// the address of one of them.
pub fn keep_rows<T>(last: Vec<PaintedRow<T>>, rows: &[Row], mut build: impl FnMut(&[Cell]) -> T) -> Vec<PaintedRow<T>> {
    let mut last: HashMap<*const Cell, PaintedRow<T>> = last.into_iter().map(|p| (key(&p.cells), p)).collect();
    rows.iter()
        .map(|row| {
            let kept = last.remove(&key(&row.cells)).filter(|_| !row.dirty);
            let ops = match kept {
                Some(p) => p.ops,
                None => build(&row.cells),
            };
            PaintedRow {
                cells: row.cells.clone(),
                ops,
            }
        })
        .collect()
}

/// A row allocation's address; `keep_rows` holds the allocations it compares, so equal addresses are one row.
fn key(cells: &Arc<[Cell]>) -> *const Cell {
    Arc::as_ptr(cells).cast()
}

/// How the cursor is drawn. zookeepr never blinks it (D23).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorStyle {
    /// A filled cell with the cell's text over it in the background colour.
    Block,
    /// A thin bar at the cell's left edge.
    Bar,
    /// A thin line at the cell's bottom.
    Underline,
    /// The cell's outline: a hollow block, and every shape while the terminal is not focused.
    Hollow,
}

/// Where and how to draw the cursor: cell `(x, y)`, `cells` wide (2 on a wide character).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorBox {
    pub x: usize,
    pub y: usize,
    pub cells: usize,
    pub style: CursorStyle,
}

/// The cursor's box in `rows`, or `None` when it is hidden or out of view.
pub fn cursor_box(cursor: &Cursor, rows: &[Row], focused: bool) -> Option<CursorBox> {
    let (x, y) = cursor.shown()?;
    let (x, y) = (usize::from(x), usize::from(y));
    let wide = rows
        .get(y)
        .and_then(|row| row.cells.get(x))
        .is_some_and(|c| c.width == CellWidth::Wide);
    let style = match (focused, cursor.shape) {
        (true, CursorShape::Block) => CursorStyle::Block,
        (true, CursorShape::Bar) => CursorStyle::Bar,
        (true, CursorShape::Underline) => CursorStyle::Underline,
        _ => CursorStyle::Hollow,
    };
    Some(CursorBox {
        x,
        y,
        cells: if wide { 2 } else { 1 },
        style,
    })
}

/// The scrollback position: `total` rows, the `len`-row viewport `offset` rows from the top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scrollback {
    pub total: u64,
    pub offset: u64,
    pub len: u64,
}

/// The scroll thumb's top and length in px inside a `track` px lane, `min` px at least; `None` unless the viewport
/// is scrolled back from the bottom (PLAN §Rendering pipeline 3: at rest the thumb shows only while scrolled).
pub fn scroll_thumb(sb: Scrollback, track: f32, min: f32) -> Option<(f32, f32)> {
    let scrolled = sb.offset.saturating_add(sb.len) < sb.total;
    lane_thumb(sb, track, min).filter(|_| scrolled)
}

/// [`scroll_thumb`] wherever the viewport stands, `None` without a history: what the pointer finds in the lane.
pub fn lane_thumb(sb: Scrollback, track: f32, min: f32) -> Option<(f32, f32)> {
    if sb.len == 0 || track <= 0.0 || sb.len >= sb.total {
        return None;
    }
    let thumb = (track * sb.len as f32 / sb.total as f32).clamp(min.min(track), track);
    let last = sb.total - sb.len;
    let top = sb.offset.min(last) as f32 / last as f32 * (track - thumb);
    Some((top, thumb))
}

/// The first row to show with the thumb's top dragged to `top` px in its lane.
pub fn dragged_row(sb: Scrollback, track: f32, min: f32, top: f32) -> u64 {
    let Some((_, thumb)) = lane_thumb(sb, track, min) else {
        return sb.offset;
    };
    let travel = track - thumb;
    if travel <= 0.0 {
        return sb.offset;
    }
    let last = sb.total - sb.len;
    (((top / travel).clamp(0.0, 1.0) * last as f32).round() as u64).min(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn over(selection: Vec<Span>, marks: Vec<Span>, cursor: Option<(CursorBox, Rgb)>) -> Over {
        Over {
            selection,
            marks,
            fill: Rgb::hex(0x3a3a3a),
            cursor,
        }
    }

    #[test]
    fn a_fill_and_a_block_cursor_are_behind_the_text() {
        let cell = |fg| Cell {
            text: "x".into(),
            width: CellWidth::Narrow,
            fg: Rgb::hex(fg),
            bg: Some(Rgb::hex(0xffffff)),
            attrs: Attrs::default(),
            underline: Underline::None,
            underline_color: None,
        };
        let black = Rgb::hex(0);
        // Dark text on white, which the fill takes away, and white on white, which it shows.
        let span = || vec![Span { row: 1, from: 2, to: 4 }];
        for over in [over(span(), vec![], None), over(vec![], span(), None)] {
            for (x, y, under) in [(1, 1, false), (2, 1, true), (3, 1, true), (4, 1, false), (2, 0, false)] {
                assert_eq!(over.seen(&cell(0x3a3a3a), x, y, black).is_empty(), under, "{x} {y}");
                assert_eq!(over.seen(&cell(0xffffff), x, y, black).is_empty(), !under, "{x} {y}");
            }
        }
        // The cursor is over the fill, and here two cells wide: on the last filled one and the next.
        let cursor = |style, color| {
            let at = CursorBox {
                x: 3,
                y: 1,
                cells: 2,
                style,
            };
            over(span(), vec![], Some((at, Rgb::hex(color))))
        };
        for (x, y, under) in [(1, 1, false), (3, 1, true), (4, 1, true), (5, 1, false), (4, 0, false)] {
            let seen = cursor(CursorStyle::Block, 0).seen(&cell(0), x, y, black).to_owned();
            assert_eq!(seen.is_empty(), under, "{x} {y}");
        }
        assert_eq!(cursor(CursorStyle::Block, 0xd0d0d0).seen(&cell(0), 3, 1, black), "x");
        for style in [CursorStyle::Bar, CursorStyle::Underline, CursorStyle::Hollow] {
            assert_eq!(cursor(style, 0).seen(&cell(0xffffff), 3, 1, black), "x", "{style:?}");
        }
    }

    #[test]
    fn text_is_seen_by_its_painted_contrast() {
        let is_seen = |fg, bg: Option<u32>, background, attrs| {
            let cell = Cell {
                text: "x".into(),
                width: CellWidth::Narrow,
                fg: Rgb::hex(fg),
                bg: bg.map(Rgb::hex),
                attrs,
                underline: Underline::None,
                underline_color: None,
            };
            over(vec![], vec![], None).seen(&cell, 0, 0, Rgb::hex(background)) == "x"
        };
        let (plain, faint) = (Attrs::default(), Attrs::FAINT);
        for (fg, bg, background, attrs, want) in [
            (0xd0d0d0, None, 0x000000, plain, true),
            (0x6b6b6b, None, 0x000000, plain, true),
            (0x6b6b6b, None, 0x000000, faint, true),
            (0x606060, None, 0x000000, faint, false),
            (0x606060, None, 0x000000, plain, true),
            (0x1e1e1e, None, 0x000000, plain, false),
            // Full blue is dim but read; a dark one is not, although it is as far from black as a grey that is.
            (0x0000ff, None, 0x000000, plain, true),
            (0x000064, None, 0x000000, plain, false),
            (0x00ff00, None, 0xffffff, plain, false),
            (0xff0000, None, 0xffffff, plain, true),
            // The cell's own background counts, else the frame's.
            (0xd0d0d0, Some(0xd0d0d0), 0x000000, plain, false),
            (0xd0d0d0, None, 0xd0d0d0, plain, false),
            (0x000000, Some(0xd0d0d0), 0x000000, plain, true),
            (0x000000, None, 0xd0d0d0, plain, true),
        ] {
            assert_eq!(
                is_seen(fg, bg, background, attrs),
                want,
                "{fg:06x} on {bg:?} {background:06x} {attrs:?}"
            );
        }
        // The values of WCAG 2.1: white, black, and mid grey.
        assert_eq!((luminance([255.0; 3]), luminance([0.0; 3])), (1.0, 0.0));
        assert!((luminance([119.0; 3]) - 0.1845).abs() < 0.0005);
        assert!((luminance([255.0, 0.0, 0.0]) - 0.2126).abs() < 0.0005);
        assert!((luminance([5.0; 3]) - 5.0 / 255.0 / 12.92).abs() < 1e-6);
    }
}
