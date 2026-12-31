//! The code view: files one below the other in a single scroll, each under its header. Only rows in sight are drawn, and
//! what a file far away is made of need not be known: until its diff is here it takes the room its line counts say.
//!
//! The place is kept by the line at the top, not by a distance from the beginning, so what arrives above or changes under
//! the reader does not move what he reads.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use zookeepr_proto::files::ChangeId;

use super::block::{Block, CONTEXT, Key, Metrics, NO_LINES, reason};
use super::changes::{self, ChangeList, Part};
use super::code::Dress;
use super::compare::Shows;
use super::doc::{Doc, Side};
use crate::vm::needle::Needle;

mod compare;
mod fold;
mod found;
mod part;
mod remarks;
mod select;
pub use fold::Folded;
pub use found::Tally;
pub use part::Taken;

/// Up to so many files and lines the whole comparison is asked for in one question.
const FEW_FILES: usize = 100;
const FEW_LINES: u64 = 5_000;
/// The files of one question about a larger one.
const AT_ONCE: usize = 8;

/// A line of a file, however its rows change: its number on a side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spot {
    pub key: Key,
    pub side: Side,
    pub number: u32,
}

/// A place in the text: a line and a byte of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pos {
    pub spot: Spot,
    pub byte: usize,
}

/// A selection from where it began to where the pointer is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    from: Pos,
    to: Pos,
}

/// The rows a selection covers, first to last, each with its block's index, and the bytes at its ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selected {
    pub first: (usize, usize, usize),
    pub last: (usize, usize, usize),
    /// Side by side it is on one side.
    pub side: Side,
}

/// A block in sight: its index, the distance of its top from the view's, and its rows in sight.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub block: usize,
    pub y: f32,
    pub rows: Range<usize>,
}

/// What is under a point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Header(usize),
    Row(usize, usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct CodeView {
    pub blocks: Vec<Block>,
    /// Where each block begins, and the end of the last one.
    tops: Vec<f64>,
    metrics: Metrics,
    height: f32,
    /// The block at the top and how much of it is above.
    at: usize,
    above: f64,
    /// Columns scrolled to the right.
    pub left: f32,
    split: bool,
    selection: Option<Selection>,
    /// Changes with what comments are placed in.
    revision: u64,
    /// The change the user went to last; with the number 0 the beginning of its file.
    current: Option<Spot>,
    /// The file he went to, to stay at the top while the length of others is a guess: there may be no room for that yet.
    aim: Option<Key>,
    /// The line at the top and how much of it is above, while blocks change ([`CodeView::keeping`]).
    reading: Option<(Spot, f32)>,
    /// What of the changes is shown as pictures.
    shows: Shows,
    folds: fold::Folds,
    /// What the find line looks for, the place he went to and where he is still to go.
    needle: Option<Needle>,
    hit: Option<Pos>,
    seek: Option<found::Seek>,
    /// The columns in sight.
    room: f32,
}

impl Default for CodeView {
    fn default() -> CodeView {
        CodeView {
            blocks: Vec::new(),
            tops: vec![0.0],
            metrics: Metrics {
                line: 20.0,
                note: 28.0,
                header: 32.0,
            },
            height: 0.0,
            at: 0,
            above: 0.0,
            left: 0.0,
            split: false,
            selection: None,
            revision: 0,
            current: None,
            aim: None,
            reading: None,
            shows: Shows::default(),
            folds: fold::Folds::default(),
            needle: None,
            hit: None,
            seek: None,
            room: 0.0,
        }
    }
}

impl CodeView {
    pub fn metrics(&self) -> Metrics {
        self.metrics
    }

    pub fn split(&self) -> bool {
        self.split
    }

    /// Runs `change`, which may move or resize blocks, with the line at the top staying where it is.
    fn keeping<R>(&mut self, change: impl FnOnce(&mut Self) -> R) -> R {
        let before = self.blocks.get(self.at).map(|block| block.key.clone());
        self.reading = self.blocks.get(self.at).and_then(|block| {
            let row = block.row_at(self.above as f32, self.metrics)?;
            // In a gap or a comment it is the line before.
            let (row, (side, number)) = (0..=row).rev().find_map(|row| Some((row, block.line_at(row)?)))?;
            let spot = Spot {
                key: block.key.clone(),
                side,
                number,
            };
            Some((spot, self.above as f32 - block.top(row, self.metrics)))
        });
        let after: Vec<Key> = self
            .blocks
            .iter()
            .skip(self.at)
            .map(|block| block.key.clone())
            .collect();
        let result = change(self);
        self.measure();
        let reading = self.reading.take();
        let Some(key) = before else {
            return result;
        };
        let find = |key: &Key| self.blocks.iter().position(|block| block.key == *key);
        match find(&key) {
            Some(at) => {
                self.at = at;
                let block = &self.blocks[at];
                if let Some((spot, over)) = reading
                    && let Some(row) = block.row_of(spot.side, spot.number)
                {
                    self.above = f64::from(block.top(row, self.metrics) + over);
                }
                // It was folded under him: its header stays in sight.
                if block.folded.is_some() && self.above >= f64::from(block.height(self.metrics)) {
                    self.above = 0.0;
                }
            }
            // It is gone: what followed it moves up.
            None => {
                self.at = after
                    .iter()
                    .find_map(find)
                    .unwrap_or(self.blocks.len().saturating_sub(1));
                self.above = 0.0;
            }
        }
        self.place(self.position());
        self.reach_aim();
        result
    }

    /// `doc` is what the file at `at` is made of now. The places in it go along with their lines.
    fn put(&mut self, at: usize, doc: Arc<Doc>) {
        let split = self.split;
        let block = &mut self.blocks[at];
        if block.doc.as_ref() == Some(&doc) {
            return;
        }
        self.revision += 1;
        let old = block.doc.replace(Arc::clone(&doc));
        (block.dress, block.say) = (None, None);
        block.look_for(self.needle.as_ref());
        block.lay_out(split && !matches!(block.key, Key::Plain(_)));
        let Some(old) = old else { return };
        let selected = self
            .selection
            .as_mut()
            .map(|selection| [&mut selection.from.spot, &mut selection.to.spot]);
        let spots = selected.into_iter().flatten().chain(self.current.as_mut());
        let spots = spots.chain(self.hit.as_mut().map(|hit| &mut hit.spot));
        for spot in spots.chain(self.reading.as_mut().map(|(spot, _)| spot)) {
            if spot.key == self.blocks[at].key
                && let Some(now) = doc.follow(&old, spot.side, spot.number)
            {
                spot.number = now;
            }
        }
    }

    fn measure(&mut self) {
        let mut top = 0.0;
        self.tops.clear();
        for block in &self.blocks {
            self.tops.push(top);
            top += f64::from(block.height(self.metrics));
        }
        self.tops.push(top);
    }

    pub fn set_size(&mut self, metrics: Metrics, height: f32) {
        if (self.metrics, self.height) != (metrics, height) {
            self.keeping(|view| (view.metrics, view.height) = (metrics, height));
        }
    }

    /// One column, or the old lines beside the new ones.
    pub fn set_split(&mut self, split: bool) {
        if self.split != split {
            self.selection = None;
            self.keeping(|view| {
                view.split = split;
                view.blocks.iter_mut().for_each(|block| block.lay_out(split));
            });
        }
    }

    /// Shows the file `path` alone; what is known of it stays.
    pub fn show_file(&mut self, path: &str) {
        let key = Key::Plain(path.to_owned());
        if self.blocks.iter().map(|block| &block.key).ne([&key]) {
            *self = CodeView {
                blocks: vec![Block::new(key, None)],
                revision: self.revision + 1,
                metrics: self.metrics,
                height: self.height,
                ..CodeView::default()
            };
            self.measure();
        }
    }

    /// Shows the files of `list`. What is known of a file stays until its new diff is here, which is asked for once it is
    /// near.
    pub fn show_changes(&mut self, list: &ChangeList) {
        self.revision += 1;
        self.keeping(|view| {
            let split = view.split;
            let mut old: HashMap<Key, Block> = std::mem::take(&mut view.blocks)
                .into_iter()
                .map(|block| (block.key.clone(), block))
                .collect();
            let blocks = list.parts().into_iter().map(|part| match part {
                Part::File(at) => {
                    let change = list.files()[at].clone();
                    let key = Key::File(changes::id(&change));
                    match old.remove(&key) {
                        Some(mut block) => {
                            block.stale = true;
                            let endings = block.change.as_ref().and_then(|old| old.endings) != change.endings;
                            block.change = Some(change);
                            if endings {
                                block.lay_out(split);
                            }
                            block
                        }
                        None => {
                            let mut block = Block::new(key, Some(change));
                            block.shows = view.shows;
                            block
                        }
                    }
                }
                Part::Endings(group, count) => {
                    let mut block = Block::new(Key::Endings(group), None);
                    block.say(changes::endings_row(count));
                    block
                }
            });
            view.blocks = blocks.collect();
        });
        self.refold();
    }

    /// Every file may differ from what is here, and no question is on its way any more.
    pub fn outdate(&mut self) {
        for block in &mut self.blocks {
            (block.asked, block.stale) = (None, true);
        }
    }

    /// Another comparison: nothing that is here counts any more.
    pub fn forget(&mut self) {
        let old = std::mem::take(self);
        *self = CodeView {
            metrics: old.metrics,
            height: old.height,
            split: old.split,
            revision: old.revision + 1,
            shows: old.shows,
            folds: old.folds,
            ..CodeView::default()
        };
    }

    // The scroll.

    /// How far the view is scrolled.
    pub fn position(&self) -> f64 {
        self.tops.get(self.at).copied().unwrap_or(0.0) + self.above
    }

    pub fn total(&self) -> f64 {
        self.tops.last().copied().unwrap_or(0.0)
    }

    pub fn height(&self) -> f32 {
        self.height
    }

    /// The last file can be read at the top too: the view goes on past the end once it scrolls at all.
    pub fn furthest(&self) -> f64 {
        let (total, height) = (self.total(), f64::from(self.height));
        let single = matches!(self.blocks.first().map(|block| &block.key), Some(Key::Plain(_)));
        match total > height {
            true if single => total - height,
            true => total - height * 0.4,
            false => 0.0,
        }
    }

    pub fn scroll_to(&mut self, y: f64) {
        (self.aim, self.seek) = (None, None);
        self.place(y);
    }

    /// Brings the file of a jump to the top again, until the length of every file is known.
    fn reach_aim(&mut self) {
        let Some(key) = self.aim.take() else { return };
        let Some(at) = self.blocks.iter().position(|block| block.key == key) else {
            return;
        };
        self.place(self.tops[at]);
        let guessed = self
            .blocks
            .iter()
            .any(|block| block.folded.is_none() && block.doc.is_none() && block.say.is_none());
        self.aim = guessed.then_some(key);
    }

    fn place(&mut self, y: f64) {
        let y = y.min(self.furthest()).max(0.0);
        self.at = self
            .tops
            .partition_point(|top| *top <= y)
            .saturating_sub(1)
            .min(self.blocks.len().saturating_sub(1));
        self.above = y - self.tops.get(self.at).copied().unwrap_or(0.0);
    }

    pub fn scroll_by(&mut self, delta: f64) {
        self.scroll_to(self.position() + delta);
    }

    /// The widest line of the files here, in columns.
    pub fn columns(&self) -> u32 {
        self.blocks
            .iter()
            .filter_map(|block| Some(block.doc.as_ref()?.columns))
            .max()
            .unwrap_or(0)
    }

    /// The digits of the highest line number here, three at least so that the code rarely moves.
    pub fn digits(&self) -> usize {
        self.blocks
            .iter()
            .filter_map(|block| Some(block.doc.as_ref()?.digits()))
            .max()
            .unwrap_or(0)
            .max(3)
    }

    /// Scrolls sideways to `left` with `room` columns in sight.
    pub fn scroll_left(&mut self, left: f32, room: f32) {
        self.room = room;
        self.left = left.min(self.columns() as f32 + 2.0 - room).max(0.0);
    }

    /// The header of the file at `at` to the top; `line` of its new side below it.
    pub fn jump(&mut self, key: &Key, line: Option<u32>) -> bool {
        let Some(at) = self.blocks.iter().position(|block| block.key == *key) else {
            return false;
        };
        let block = &self.blocks[at];
        let row = line.and_then(|line| block.row_of(Side::New, line));
        let within = row.map_or(0.0, |row| self.over_row(block, row));
        self.scroll_to(self.tops[at] + within);
        if within == 0.0 {
            self.aim = Some(key.clone());
            self.reach_aim();
        }
        // A short file near the end does not reach the top: its first change is the next one all the same.
        self.current = Some(Spot {
            key: key.clone(),
            side: Side::New,
            number: 0,
        });
        true
    }

    /// Marks line `line` of the file shown alone and goes there.
    pub fn show_line(&mut self, line: u32) {
        let Some(key) = self.blocks.first().map(|block| block.key.clone()) else {
            return;
        };
        self.jump(&key, Some(line));
        self.current = Some(Spot {
            key,
            side: Side::New,
            number: line,
        });
    }

    /// The number of the first line in sight.
    pub fn top_line(&self) -> u32 {
        let path = self.blocks.first().map(|block| block.path().to_owned());
        path.and_then(|path| self.line_below(&path, 0.0)).unwrap_or(1)
    }

    /// Line `line` of the file shown alone comes to the top, without being marked.
    pub fn show_from(&mut self, line: u32) {
        let row = self
            .blocks
            .first()
            .and_then(|block| Some(block.top(block.row_of(Side::New, line)?, self.metrics)));
        self.scroll_to(f64::from(row.unwrap_or(0.0)));
    }

    /// `why` stands over the code of the file shown alone.
    pub(super) fn tell(&mut self, why: Option<String>) {
        if self.blocks.first().is_some_and(|block| block.told != why) {
            self.keeping(|view| {
                let block = &mut view.blocks[0];
                block.told = why;
                block.lay_out(false);
            });
        }
    }

    /// The line `why` stands in the place of every file in sight, of which nothing is looked at any more: it may be what broke.
    pub(super) fn give_up(&mut self, why: &str) {
        let (from, to) = (self.position(), self.position() + f64::from(self.height));
        let ends = self.tops.iter().skip(1);
        for ((block, top), end) in self.blocks.iter_mut().zip(&self.tops).zip(ends) {
            if *end > from && *top <= to {
                *block = Block::new(block.key.clone(), block.change.take());
                block.say(why.to_owned());
            }
        }
        (self.selection, self.current, self.hit) = (None, None, None);
        self.measure();
        self.place(from);
    }

    /// How far into `block` the view begins for `row` to stand below the header with two lines before it.
    fn over_row(&self, block: &Block, row: usize) -> f64 {
        let lead = self.metrics.header + 2.0 * self.metrics.line;
        f64::from((block.top(row, self.metrics) - lead).max(0.0))
    }

    /// The blocks in sight, with their rows.
    pub fn seen(&self) -> Vec<Seen> {
        let mut seen = Vec::new();
        let start = self.position();
        for (at, block) in self.blocks.iter().enumerate().skip(self.at) {
            let y = (self.tops[at] - start) as f32;
            if y >= self.height {
                break;
            }
            let m = self.metrics;
            let end = block.top(block.rows.len(), m);
            let first = if -y >= end {
                block.rows.len()
            } else {
                block.row_at((-y).max(block.header(m)), m).unwrap_or(0)
            };
            let last = block
                .row_at(self.height - y - 0.5, m)
                .map_or(block.rows.len(), |row| row + 1);
            let last = if self.height - y <= block.header(m) { 0 } else { last };
            seen.push(Seen {
                block: at,
                y,
                rows: first.min(last)..last,
            });
        }
        seen
    }

    /// Whether a line that only moved is among those in sight.
    pub fn moved_in_sight(&self) -> bool {
        self.seen().into_iter().any(|seen| {
            let block = &self.blocks[seen.block];
            let moved = |line: Option<u32>| {
                let doc = block.doc.as_ref();
                line.zip(doc).is_some_and(|(line, doc)| doc.lines[line as usize].moved)
            };
            let mut rows = block.rows[seen.rows].iter();
            rows.any(|row| moved(Doc::line_of(*row, Side::Old)) || moved(Doc::line_of(*row, Side::New)))
        })
    }

    /// The block whose header stands at the top, and how far the next one pushes it up.
    pub fn sticky(&self) -> Option<(usize, f32)> {
        let block = self.blocks.get(self.at)?;
        let left = (self.tops[self.at + 1] - self.position()) as f32;
        let header = block.header(self.metrics);
        (header > 0.0).then_some((self.at, (left - header).min(0.0)))
    }

    /// What is `y` below the view's top.
    pub fn hit(&self, y: f32) -> Option<Hit> {
        if let Some((block, up)) = self.sticky()
            && y < self.metrics.header + up
        {
            return Some(Hit::Header(block));
        }
        let at = self.position() + f64::from(y);
        let block = self
            .tops
            .partition_point(|top| *top <= at)
            .checked_sub(1)
            .filter(|at| *at < self.blocks.len())?;
        let within = (at - self.tops[block]) as f32;
        if within < self.blocks[block].header(self.metrics) {
            return Some(Hit::Header(block));
        }
        Some(Hit::Row(block, self.blocks[block].row_at(within, self.metrics)?))
    }

    /// The number of the first line that file `path` has now, `y` below the view's top or further down.
    pub fn line_below(&self, path: &str, mut y: f32) -> Option<u32> {
        while y < self.height {
            if let Some(Hit::Row(block, row)) = self.hit(y)
                && self.blocks[block].key.path() == path
                && let Some((Side::New, line)) = self.blocks[block].line_at(row)
            {
                return Some(line);
            }
            y += self.metrics.line;
        }
        None
    }

    // What to ask for.

    /// The files whose diff is to be asked for now, all with the same context, those in sight first: of a few changes
    /// every one, so that the core finds what moved between them, of many those that come near.
    pub fn wanted(&self) -> Option<(Vec<ChangeId>, u32)> {
        let (start, height) = (self.position(), f64::from(self.height));
        let open = |block: &&Block| block.folded.is_none();
        let lines: u64 = self
            .blocks
            .iter()
            .filter(open)
            .map(|block| u64::from(block.guess))
            .sum();
        let few = self.blocks.len() <= FEW_FILES && lines <= FEW_LINES;
        let far = |at: usize| {
            let (top, end) = (self.tops[at] - start, self.tops[at + 1] - start);
            // Below comes before above, and beyond one view above or two below nothing is needed.
            if end <= 0.0 {
                height - end
            } else {
                (top - height).max(0.0)
            }
        };
        let mut near: Vec<(usize, f64)> = (0..self.blocks.len())
            .filter(|at| {
                let block = &self.blocks[*at];
                let open = block.folded.is_none() || self.reads_folded(block);
                // One that could not be compared is asked for again when the list is there anew.
                open && block.id().is_some() && block.asked.is_none() && (block.is_unread() || block.stale)
            })
            .map(|at| (at, far(at)))
            // What is looked for may be in any of them.
            .filter(|(at, far)| few || *far <= 2.0 * height || self.looks() && self.blocks[*at].is_unread())
            .collect();
        near.sort_by(|a, b| a.1.total_cmp(&b.1));
        let first = &self.blocks[near.first()?.0];
        if first.alone {
            return Some((vec![first.id()?.clone()], CONTEXT[first.context]));
        }
        let context = first.context;
        let same = near
            .iter()
            .map(|(at, _)| &self.blocks[*at])
            .filter(|block| block.context == context && !block.alone);
        Some((
            same.filter_map(|block| block.id().cloned())
                .take(if few { FEW_FILES } else { AT_ONCE })
                .collect(),
            CONTEXT[context],
        ))
    }

    pub fn asked(&mut self, ids: &[ChangeId], serial: u64) {
        for block in &mut self.blocks {
            if block.id().is_some_and(|id| ids.contains(id)) {
                block.asked = Some(serial);
                block.stale = false;
            }
        }
    }

    /// The answer `serial` will not be heard.
    pub fn unheard(&mut self, serial: u64) {
        for block in self.blocks.iter_mut().filter(|block| block.asked == Some(serial)) {
            (block.asked, block.stale) = (None, true);
        }
    }

    /// The answer `serial` about `ids`: the diffs of them that came, the others are gone or could not be made (`why`).
    pub fn compared(&mut self, ids: &[ChangeId], serial: u64, docs: Vec<(ChangeId, Arc<Doc>)>, why: Option<&str>) {
        self.keeping(|view| {
            let mut docs: HashMap<ChangeId, Arc<Doc>> = docs.into_iter().collect();
            let open = view.blocks.iter().filter(|block| block.folded.is_none());
            let whole = open.filter_map(Block::id).all(|id| ids.contains(id));
            for at in 0..view.blocks.len() {
                let block = &mut view.blocks[at];
                let Some(id) = block.id().filter(|id| ids.contains(id)).cloned() else {
                    continue;
                };
                if block.asked != Some(serial) {
                    continue;
                }
                block.asked = None;
                match docs.remove(&id) {
                    Some(doc) if doc.more && ids.len() > 1 => (block.stale, block.alone) = (true, true),
                    Some(mut doc) => {
                        // Moved lines are found among the files of one question.
                        if let Some(old) = block.doc.as_ref().filter(|_| !whole) {
                            Arc::make_mut(&mut doc).keep_moved(old);
                        }
                        view.put(at, doc);
                    }
                    // What was read before stays; without it the reason stands there.
                    None if block.doc.is_none() => block.say(reason(&id.path, why.unwrap_or(NO_LINES).to_owned())),
                    None => {}
                }
            }
        });
        self.go_on_seeking();
    }

    /// The text of the file shown alone, or the line that stands for it.
    pub fn read(&mut self, content: Result<Arc<Doc>, String>) {
        self.keeping(|view| {
            view.revision += 1;
            let Some(block) = view.blocks.first_mut() else { return };
            match content {
                Ok(doc) => view.put(0, doc),
                Err(note) => block.say(note),
            }
        });
        self.go_on_seeking();
    }

    /// The first file without its colours, those in sight before the others.
    pub fn undressed(&self) -> Option<(Key, Arc<Doc>)> {
        let bare =
            |block: &&Block| block.dress.is_none() && block.doc.as_ref().is_some_and(|doc| !doc.lines.is_empty());
        let block = self
            .blocks
            .iter()
            .skip(self.at)
            .find(bare)
            .or_else(|| self.blocks.iter().find(bare))?;
        Some((block.key.clone(), block.doc.clone()?))
    }

    pub fn dress(&mut self, key: &Key, doc: &Arc<Doc>, dress: Dress) {
        let same =
            |block: &&mut Block| block.key == *key && block.doc.as_ref().is_some_and(|now| Arc::ptr_eq(now, doc));
        if let Some(block) = self.blocks.iter_mut().find(same) {
            block.dress = Some(Arc::new(dress));
        }
    }

    /// Opens the unchanged lines around the changes of block `at` further; false when there is no more of them.
    pub fn widen(&mut self, at: usize) -> bool {
        let Some(block) = self.blocks.get_mut(at) else {
            return false;
        };
        if block.context + 1 >= CONTEXT.len() {
            return false;
        }
        block.context += 1;
        // An answer with less is not heard.
        (block.asked, block.stale) = (None, true);
        true
    }

    // Changes.

    /// Goes to the next change or the one before; false at the last.
    pub fn step(&mut self, forward: bool) -> bool {
        let m = self.metrics;
        // Every change with its distance from the beginning; a file whose diff is not here is one.
        let mut stops: Vec<(f64, usize, Option<usize>)> = Vec::new();
        for (at, block) in self.blocks.iter().enumerate() {
            if block.stops.is_empty() && matches!(block.key, Key::File(_)) {
                stops.push((self.tops[at], at, None));
            }
            let rows = block.stops.iter().map(|row| *row as usize);
            stops.extend(rows.map(|row| (self.tops[at] + f64::from(block.top(row, m)), at, Some(row))));
        }
        let start = self.position();
        let in_sight = |y: f64| (start - 1.0..start + f64::from(self.height)).contains(&y);
        // From the change he went to, or where it was before it was staged; from the top once he scrolled away.
        let here = self.current.as_ref().and_then(|spot| {
            let (at, row) = self.resolve(spot)?;
            let y = self.tops[at] + f64::from(self.blocks[at].top(row, m));
            in_sight(y).then_some((at, (spot.number > 0).then_some(row)))
        });
        let place = |(_, at, row): &(f64, usize, Option<usize>)| (*at, *row);
        let next = match (here, forward) {
            (Some(here), true) => stops.iter().find(|stop| place(stop) > here),
            (Some(here), false) => stops.iter().rev().find(|stop| place(stop) < here),
            (None, true) => stops.iter().find(|(y, ..)| *y >= start),
            (None, false) => stops.iter().rev().find(|(y, ..)| *y < start),
        };
        let Some(&(_, at, row)) = next else { return false };
        let block = &self.blocks[at];
        let (side, number) = row.and_then(|row| block.line_at(row)).unwrap_or((Side::New, 0));
        let y = self.tops[at] + row.map_or(0.0, |row| self.over_row(block, row));
        self.current = Some(Spot {
            key: block.key.clone(),
            side,
            number,
        });
        self.scroll_to(y);
        true
    }

    /// The file the user went to last.
    pub fn gone_to(&self) -> Option<usize> {
        let spot = self.current.as_ref()?;
        self.blocks.iter().position(|block| block.key == spot.key)
    }

    /// The block and the rows of the change the user went to.
    pub fn current(&self) -> Option<(usize, Range<usize>)> {
        let (at, row) = self.resolve(self.current.as_ref().filter(|spot| spot.number > 0)?)?;
        if matches!(self.blocks[at].key, Key::Plain(_)) {
            return Some((at, row..row + 1));
        }
        Some((at, self.change_at(at, row)?))
    }

    /// The block and row of `spot`; a line before the first shown one is the first row.
    fn resolve(&self, spot: &Spot) -> Option<(usize, usize)> {
        let at = self.blocks.iter().position(|block| block.key == spot.key)?;
        Some((at, self.blocks[at].row_of(spot.side, spot.number).unwrap_or(0)))
    }
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;
