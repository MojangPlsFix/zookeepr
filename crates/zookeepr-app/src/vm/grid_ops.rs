//! Terminal grid drawing decisions: a row's paint ops, which rows keep last frame's drawing, the cursor box and the
//! scroll thumb (M1.U7). `ui/grid_paint.rs` shapes the text ops and paints; every decision is here.
//!
//! Derived from herdr-app src/terminal.rs (`RowOp`, `row_ops`, `keep_rows`, `row_decorations`, `scrollbar_thumb`),
//! Apache-2.0; modified: no bidi, links, images, search, ligatures or icon fitting; colours stay plain RGB; the row
//! cache keys on `zookeepr_vt` row allocations and their dirty bit; the cursor and the thumb are pure functions.

#![cfg(target_os = "linux")]

use std::{collections::HashMap, sync::Arc};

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
        italic: bool,
    },
    /// Cells `from..to` share one underline (style and colour) and one strikethrough (the text's colour).
    Decoration {
        from: usize,
        to: usize,
        underline: Option<(Underline, Ink)>,
        strike: Option<Ink>,
    },
}

/// A cell's text colour.
fn ink(c: &Cell) -> Ink {
    Ink {
        rgb: c.fg,
        faint: c.attrs.contains(Attrs::FAINT),
    }
}

fn italic(c: &Cell) -> bool {
    c.attrs.contains(Attrs::ITALIC)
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
                    || italic(d) != italic(c)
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
            italic: italic(c),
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
/// is scrolled back from the bottom (PLAN §Rendering pipeline 3: the thumb shows only while scrolled).
pub fn scroll_thumb(sb: Scrollback, track: f32, min: f32) -> Option<(f32, f32)> {
    if sb.len == 0 || track <= 0.0 || sb.offset.saturating_add(sb.len) >= sb.total {
        return None;
    }
    let thumb = (track * sb.len as f32 / sb.total as f32).clamp(min.min(track), track);
    let travel = track - thumb;
    let top = sb.offset as f32 / (sb.total - sb.len) as f32 * travel;
    Some((top, thumb))
}
