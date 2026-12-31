//! Text laid out: which byte is where.

use std::cell::OnceCell;
use std::ops::Range;

use gpui::{Bounds, LineLayout, Pixels, TextAlign, WrappedLine, point, px, size};

use crate::vm::drawn::Drawn;
use crate::vm::markdown::Align;

/// Where the bytes of a line are, from its left. GPUI goes through the whole line for every byte it is asked for, and a line has
/// as many pieces to be marked as somebody wrote into it.
pub struct Places {
    /// The first glyph of each byte that none before it reached.
    at: Vec<(usize, f32)>,
    width: f32,
}

impl Places {
    pub fn of(line: &LineLayout) -> Places {
        #[cfg(feature = "ui-test")]
        crate::ui::guard::work::add(line.len);
        let mut at: Vec<(usize, f32)> = Vec::with_capacity(line.len);
        for glyph in line.runs.iter().flat_map(|run| run.glyphs.iter()) {
            if at.last().is_none_or(|(last, _)| glyph.index > *last) {
                at.push((glyph.index, f32::from(glyph.position.x)));
            }
        }
        Places {
            at,
            width: f32::from(line.width),
        }
    }

    /// [`LineLayout::x_for_index`].
    pub fn x(&self, byte: usize) -> f32 {
        let next = self.at.partition_point(|(index, _)| *index < byte);
        self.at.get(next).map_or(self.width, |(_, x)| *x)
    }
}

/// A row of a line that is broken.
struct Row {
    /// Of what is drawn; `kept` is the end without the space it is broken at, which hangs over.
    bytes: Range<usize>,
    kept: usize,
    /// In the unbroken line, `right` with that space.
    left: f32,
    right: f32,
}

pub(super) struct Rows {
    places: Places,
    all: Vec<Row>,
    /// Each row has the bytes behind those of the one before, as no text has that runs to the left.
    ordered: bool,
}

/// A line of the text, which may be several rows.
pub(super) struct Line {
    /// The first byte of the block's text in it.
    pub(super) start: usize,
    /// How many bytes of the text it is.
    pub(super) len: usize,
    /// From the block's top left.
    pub(super) x: f32,
    pub(super) y: f32,
    /// What it is aligned in.
    pub(super) width: f32,
    pub(super) align: Align,
    pub(super) row: f32,
    pub(super) shaped: WrappedLine,
    /// Of code, how what is drawn differs from the text.
    pub(super) drawn: Option<Drawn>,
    pub(super) rows: OnceCell<Rows>,
}

pub(super) fn text_align(align: Align) -> TextAlign {
    match align {
        Align::Left => TextAlign::Left,
        Align::Center => TextAlign::Center,
        Align::Right => TextAlign::Right,
    }
}

/// How far something `width` wide is moved in `room`.
pub(super) fn shift(align: Align, width: f32, room: f32) -> f32 {
    match align {
        Align::Left => 0.0,
        Align::Center => ((room - width) / 2.0).max(0.0),
        Align::Right => (room - width).max(0.0),
    }
}

impl Line {
    pub(super) fn height(&self) -> f32 {
        (self.shaped.wrap_boundaries.len() + 1) as f32 * self.row
    }

    /// A line of nothing in the text, as what stands for a picture that is not there, `width` wide at `x`, `y`.
    pub(super) fn beside(shaped: WrappedLine, (x, y): (f32, f32), width: f32, row: f32, align: Align) -> Line {
        Line::new(shaped, (0, 0), (x, y), width, row, align)
    }

    /// The `len` bytes of the block's text from `start` on.
    pub(super) fn new(
        shaped: WrappedLine,
        (start, len): (usize, usize),
        (x, y): (f32, f32),
        width: f32,
        row: f32,
        align: Align,
    ) -> Line {
        Line {
            start,
            len,
            x,
            y,
            width,
            align,
            row,
            shaped,
            drawn: None,
            rows: OnceCell::new(),
        }
    }

    fn rows(&self) -> &Rows {
        self.rows.get_or_init(|| {
            let whole = &self.shaped.unwrapped_layout;
            let begins = self.shaped.wrap_boundaries.iter().filter_map(|boundary| {
                let glyph = whole.runs.get(boundary.run_ix)?.glyphs.get(boundary.glyph_ix)?;
                Some((glyph.index, f32::from(glyph.position.x)))
            });
            let ends = begins.chain([(whole.len, f32::from(whole.width))]);
            let last = self.shaped.wrap_boundaries.len();
            let mut from = (0, 0.0);
            let rows: Vec<Row> = ends
                .enumerate()
                .map(|(row, to)| {
                    let before = std::mem::replace(&mut from, to);
                    let bytes = before.0.min(to.0)..before.0.max(to.0);
                    let text = self.shaped.text.get(bytes.clone()).filter(|_| row < last);
                    Row {
                        kept: text.map_or(bytes.end, |text| bytes.start + text.trim_end_matches(' ').len()),
                        bytes,
                        left: before.1,
                        right: to.1,
                    }
                })
                .collect();
            Rows {
                places: Places::of(whole),
                ordered: rows.is_sorted_by_key(|row| row.bytes.start),
                all: rows,
            }
        })
    }

    /// Where the bytes `range` of the block's text are, a box in each row.
    pub(super) fn boxes(&self, range: &Range<usize>) -> Vec<Bounds<Pixels>> {
        if range.start > self.start + self.len || range.end < self.start {
            return Vec::new();
        }
        let place = |byte: usize| {
            let byte = byte.clamp(self.start, self.start + self.len) - self.start;
            self.drawn.as_ref().map_or(byte, |drawn| drawn.place(byte))
        };
        let (from, to) = (place(range.start), place(range.end));
        let rows = self.rows();
        let mut boxes = Vec::new();
        let first = match rows.ordered {
            true => rows.all.partition_point(|row| row.bytes.end <= from),
            false => 0,
        };
        for (at, row) in rows.all.iter().enumerate().skip(first) {
            #[cfg(feature = "ui-test")]
            crate::ui::guard::work::add(1);
            if rows.ordered && row.bytes.start >= to {
                break;
            }
            let (from, to) = (from.max(row.bytes.start), to.min(row.kept));
            if from >= to {
                continue;
            }
            let whole = to == row.bytes.end;
            let (start, end) = (rows.places.x(from), if whole { row.right } else { rows.places.x(to) });
            let moved = self.x + shift(self.align, row.right - row.left, self.width) - row.left;
            boxes.push(Bounds::new(
                point(px(moved + start), px(self.y + at as f32 * self.row)),
                size(px(end - start), px(self.row)),
            ));
        }
        boxes
    }

    /// The byte of the block's text nearest to `x`, `y` from the block's top left, and whether something is written there.
    pub(super) fn byte_at(&self, x: f32, y: f32) -> (usize, bool) {
        let row = ((y - self.y) / self.row).floor().max(0.0) as usize;
        let last = self.shaped.wrap_boundaries.len();
        let Some(Row { bytes, left, right, .. }) = self.rows().all.get(row.min(last)) else {
            return (self.start, false);
        };
        let (left, right) = (*left, *right);
        let into = x - self.x - shift(self.align, right - left, self.width);
        let on = into >= 0.0 && into < right - left && row <= last && y >= self.y;
        let place = if into <= 0.0 {
            bytes.start
        } else if into >= right - left {
            bytes.end
        } else {
            let near = self.shaped.unwrapped_layout.closest_index_for_x(px(into + left));
            near.clamp(bytes.start, bytes.end)
        };
        let byte = self.drawn.as_ref().map_or(place, |drawn| drawn.byte(place));
        (self.start + byte.min(self.len), on)
    }
}
