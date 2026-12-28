//! Text laid out: which byte is where.

use std::ops::Range;

use gpui::{Bounds, Pixels, TextAlign, WrappedLine, point, px, size};

use crate::vm::drawn::Drawn;
use crate::vm::markdown::Align;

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
    /// Nothing of the text: what stands for a picture that is not there.
    pub(super) foreign: bool,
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

    /// The bytes of each row of what is drawn, with where it begins and ends in the unbroken line.
    fn rows(&self) -> impl Iterator<Item = (Range<usize>, f32, f32)> + '_ {
        let whole = &self.shaped.unwrapped_layout;
        let begin = |at: usize| {
            let boundary = self.shaped.wrap_boundaries.get(at)?;
            let glyph = whole.runs.get(boundary.run_ix)?.glyphs.get(boundary.glyph_ix)?;
            Some((glyph.index, f32::from(glyph.position.x)))
        };
        (0..=self.shaped.wrap_boundaries.len()).map(move |row| {
            let from = row.checked_sub(1).and_then(begin).unwrap_or((0, 0.0));
            let to = begin(row).unwrap_or((whole.len, f32::from(whole.width)));
            (from.0..to.0, from.1, to.1)
        })
    }

    /// Where the bytes `range` of the block's text are, a box in each row.
    pub(super) fn boxes(&self, range: &Range<usize>) -> Vec<Bounds<Pixels>> {
        if self.foreign || range.start > self.start + self.len || range.end < self.start {
            return Vec::new();
        }
        let place = |byte: usize| {
            let byte = byte.clamp(self.start, self.start + self.len) - self.start;
            self.drawn.as_ref().map_or(byte, |drawn| drawn.place(byte))
        };
        let (from, to) = (place(range.start), place(range.end));
        let mut boxes = Vec::new();
        let last = self.shaped.wrap_boundaries.len();
        for (row, (mut bytes, left, full)) in self.rows().enumerate() {
            let mut right = full;
            // The space a row is broken at hangs over its end.
            if row < last {
                let kept = self.shaped.text[bytes.clone()].trim_end_matches(' ').len();
                bytes.end = bytes.start + kept;
                right = f32::from(self.shaped.unwrapped_layout.x_for_index(bytes.end));
            }
            let (from, to) = (from.max(bytes.start), to.min(bytes.end));
            if from >= to {
                continue;
            }
            let x = |byte: usize| f32::from(self.shaped.unwrapped_layout.x_for_index(byte));
            let (start, end) = (x(from), if to == bytes.end { right } else { x(to) });
            let moved = self.x + shift(self.align, full - left, self.width) - left;
            boxes.push(Bounds::new(
                point(px(moved + start), px(self.y + row as f32 * self.row)),
                size(px(end - start), px(self.row)),
            ));
        }
        boxes
    }

    /// The byte of the block's text nearest to `x`, `y` from the block's top left, and whether something is written there.
    pub(super) fn byte_at(&self, x: f32, y: f32) -> (usize, bool) {
        let row = ((y - self.y) / self.row).floor().max(0.0) as usize;
        let last = self.shaped.wrap_boundaries.len();
        let Some((bytes, left, right)) = self.rows().nth(row.min(last)) else {
            return (self.start, false);
        };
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
