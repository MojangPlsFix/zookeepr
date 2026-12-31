//! What the find line looks for in the code view: every place in its files, and the one he went to. Lines that are left out
//! between two changes are not in it.

use super::{CodeView, Pos, Spot};
use crate::vm::drawn::columns;
use crate::vm::files::block::Block;
use crate::vm::files::doc::{Doc, Found, Line, Side};
use crate::vm::needle::Needle;

/// What there is of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub total: usize,
    /// The one he went to, counted from 0.
    pub at: Option<usize>,
    /// Files are still to be read.
    pub reading: bool,
    /// Of some file only the beginning is here.
    pub more: bool,
}

/// Where to go once the files on the way are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Seek {
    /// To the first one from this line of this block on.
    From(usize, u32, u32),
    Next,
    Before,
}

/// A block, a line of it by its place among all, and a byte of that.
type Place = (usize, u32, u32);

fn spot_of(block: &Block, line: &Line) -> Spot {
    let new = line.new > 0;
    Spot {
        key: block.key.clone(),
        side: if new { Side::New } else { Side::Old },
        number: if new { line.new } else { line.old },
    }
}

impl CodeView {
    /// Looks for `needle` from now on, and goes to the first place from where he is.
    pub fn look_for(&mut self, needle: Option<&Needle>) {
        if self.needle.as_ref() == needle {
            return;
        }
        let from = self.stands();
        self.needle = needle.cloned();
        self.blocks.iter_mut().for_each(|block| block.look_for(needle));
        self.hit = None;
        self.seek = needle.map(|_| Seek::From(from.0, from.1, from.2));
        self.go_on_seeking();
    }

    /// Whether a find line looks for something here.
    pub(super) fn looks(&self) -> bool {
        self.needle.is_some()
    }

    /// Goes to the next place, or the one before; from the last to the first.
    pub fn step_hit(&mut self, forward: bool) {
        if self.looks() {
            self.seek = Some(if forward { Seek::Next } else { Seek::Before });
            self.go_on_seeking();
        }
    }

    pub fn tally(&self) -> Tally {
        let before = |at: usize| self.blocks[..at].iter().map(|block| block.hits.len()).sum::<usize>();
        Tally {
            total: before(self.blocks.len()),
            at: self.gone_hit().map(|(at, hit)| before(at) + hit),
            reading: self.looks() && self.blocks.iter().any(Block::is_unread),
            more: self
                .blocks
                .iter()
                .any(|block| block.doc.as_ref().is_some_and(|doc| doc.more)),
        }
    }

    /// The places in line `line` of block `at`, and which of them he went to.
    pub fn hits(&self, at: usize, line: u32) -> (&[Found], Option<usize>) {
        let block = &self.blocks[at];
        let first = block.hits.partition_point(|hit| hit.line < line);
        let last = block.hits.partition_point(|hit| hit.line <= line);
        let hits = &block.hits[first..last];
        let of = |line: &Line, side: Side| if side == Side::Old { line.old } else { line.new };
        let line = block.doc.as_ref().and_then(|doc| doc.lines.get(line as usize));
        let gone = self.hit.as_ref().filter(|pos| {
            let spot = &pos.spot;
            spot.key == block.key && line.is_some_and(|line| of(line, spot.side) == spot.number)
        });
        let gone = gone.and_then(|pos| hits.binary_search_by_key(&pos.byte, |hit| hit.from as usize).ok());
        (hits, gone)
    }

    /// He is done with it: the place he went to is selected, so that it is not lost.
    pub fn select_hit(&mut self) {
        let Some((at, hit)) = self.gone_hit() else { return };
        let hit = self.blocks[at].hits[hit];
        let Some(from) = self.hit.clone() else { return };
        let to = Pos {
            byte: hit.to as usize,
            ..from.clone()
        };
        self.press(from);
        self.extend(to);
    }

    /// The block and the index of the place he went to, while it still reads so.
    fn gone_hit(&self) -> Option<(usize, usize)> {
        let pos = self.hit.as_ref()?;
        let at = self.blocks.iter().position(|block| block.key == pos.spot.key)?;
        let block = &self.blocks[at];
        let doc = block
            .doc
            .as_ref()
            .filter(|doc| doc.shows(pos.spot.side, pos.spot.number))?;
        let line = doc.at(pos.spot.side, pos.spot.number)?;
        let found = block
            .hits
            .binary_search_by_key(&(line, pos.byte), |hit| (hit.line, hit.from as usize));
        Some((at, found.ok()?))
    }

    /// Where he is: at the place he went to, at what is selected, else at the first line in sight.
    fn stands(&self) -> Place {
        if let Some((at, hit)) = self.gone_hit() {
            let hit = self.blocks[at].hits[hit];
            return (at, hit.line, hit.from);
        }
        let line_at = |at: usize, row: usize| {
            let row = *self.blocks.get(at)?.rows.get(row)?;
            Doc::line_of(row, Side::New).or(Doc::line_of(row, Side::Old))
        };
        if let Some(selected) = self.selected() {
            let (at, row, byte) = selected.first;
            if let Some(line) = line_at(at, row) {
                return (at, line, byte as u32);
            }
        }
        let Some(block) = self.blocks.get(self.at) else {
            return (0, 0, 0);
        };
        let y = (self.above as f32).max(0.0) + block.header(self.metrics);
        let first = block.row_at(y, self.metrics).unwrap_or(block.rows.len());
        let line = (first..block.rows.len()).find_map(|row| line_at(self.at, row));
        // Below its last line the next file is the one he reads.
        line.map_or((self.at + usize::from(self.above > 0.0), 0, 0), |line| {
            (self.at, line, 0)
        })
    }

    /// Goes where he wanted to, unless a file on the way is still to be read.
    pub(super) fn go_on_seeking(&mut self) {
        let Some(seek) = self.seek else { return };
        let (from, forward, here) = match seek {
            Seek::From(at, line, byte) => ((at, line, byte), true, true),
            Seek::Next => (self.stands(), true, self.gone_hit().is_none()),
            Seek::Before => (self.stands(), false, false),
        };
        let Ok(found) = self.nearest(from, forward, here) else {
            return;
        };
        self.seek = None;
        if let Some((at, hit)) = found {
            let hit = self.blocks[at].hits[hit];
            let block = &self.blocks[at];
            let Some(doc) = &block.doc else { return };
            self.hit = Some(Pos {
                spot: spot_of(block, &doc.lines[hit.line as usize]),
                byte: hit.from as usize,
            });
            self.bring(at, hit);
        }
    }

    /// The place nearest to `from`, in itself when `here`; then on from the other end. `Err` where a file that nobody read
    /// yet comes first.
    fn nearest(&self, from: Place, forward: bool, here: bool) -> Result<Option<(usize, usize)>, ()> {
        let count = self.blocks.len();
        let (start, line, byte) = from;
        let start = start.min(count);
        let within = |at: usize| {
            let hits = &self.blocks[at].hits;
            let before = hits.partition_point(|hit| (hit.line, hit.from) < (line, byte));
            let through = hits.partition_point(|hit| (hit.line, hit.from) <= (line, byte));
            match forward {
                true => Some(if here { before } else { through }).filter(|hit| *hit < hits.len()),
                false => before.checked_sub(1),
            }
        };
        let whole = |at: usize| {
            let hits = &self.blocks[at].hits;
            let hit = if forward { Some(0) } else { hits.len().checked_sub(1) };
            hit.filter(|hit| *hit < hits.len())
        };
        // Its own file twice: from where he is, and at last all of it.
        let order: Box<dyn Iterator<Item = usize>> = match forward {
            true => Box::new((start..count).chain(0..(start + 1).min(count))),
            false => Box::new((0..(start + 1).min(count)).rev().chain((start.min(count)..count).rev())),
        };
        for (turn, at) in order.enumerate() {
            if self.blocks[at].is_unread() {
                return Err(());
            }
            let hit = if turn == 0 && at == start {
                within(at)
            } else {
                whole(at)
            };
            if let Some(hit) = hit {
                return Ok(Some((at, hit)));
            }
        }
        Ok(None)
    }

    /// Scrolls to `hit` of block `at`, when it is not in sight: to the middle, where nothing covers it.
    fn bring(&mut self, at: usize, hit: Found) {
        self.unfold(at);
        let (block, m) = (&self.blocks[at], self.metrics);
        let shows = |row: &super::super::doc::Row| {
            [Side::New, Side::Old]
                .iter()
                .any(|side| Doc::line_of(*row, *side) == Some(hit.line))
        };
        let Some(row) = block.rows.iter().position(shows) else {
            return;
        };
        let top = self.tops[at] + f64::from(block.top(row, m));
        let y = top - self.position();
        // The find line, as high as a header at most, and the file's own are over the first lines.
        let covered = f64::from(m.header + block.header(m));
        if y < covered || y + f64::from(m.line) > f64::from(self.height) {
            self.scroll_to(top - f64::from(self.height / 2.0));
        }
        let text = self.blocks[at].doc.as_ref().map_or("", |doc| doc.text(hit.line));
        let column = |byte: u32| text.get(..byte as usize).map_or(0, columns) as f32;
        let (from, to) = (column(hit.from), column(hit.to));
        if from < self.left || to > self.left + self.room {
            let left = if to <= self.room { 0.0 } else { from - self.room / 2.0 };
            self.scroll_left(left, self.room);
        }
    }
}

#[cfg(test)]
#[path = "found_tests.rs"]
mod tests;
