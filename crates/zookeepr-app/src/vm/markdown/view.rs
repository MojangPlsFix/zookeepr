//! Where a page is scrolled and what is selected in it. Only blocks in sight are laid out; the height of any other is a
//! guess until it was in sight once. The place is a block and how much of it is above, not a distance from the beginning,
//! so neither a guess that was wrong nor a text that changed elsewhere moves what he reads.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use super::diagrams::Diagrams;
use super::{Block, Inks, Kind, Marker, Page};
use crate::vm::drawn::word_at;

/// What lays the blocks out.
pub trait Measure {
    /// The height of block `at`, laid out.
    fn measure(&mut self, at: usize) -> f32;
    /// About how high it is.
    fn guess(&self, at: usize) -> f32;
}

/// The room a page has, and the size of its text: with another one every height is another.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Room {
    pub width: f32,
    pub height: f32,
    pub text: f32,
}

/// A place in the text: a block and a byte of its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub block: usize,
    pub byte: usize,
}

/// Where to go once the blocks are laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Goal {
    Block(usize),
    Position(f64),
}

#[derive(Clone, Debug, Default)]
pub struct View {
    page: Arc<Page>,
    /// The colours of its code, once they are there.
    inks: Arc<Inks>,
    diagrams: Arc<Diagrams>,
    heights: Vec<Height>,
    /// Where each block begins, and the end of the last one.
    tops: Vec<f64>,
    room: Room,
    at: usize,
    above: f32,
    goal: Option<Goal>,
    selection: Option<(Pos, Pos)>,
    /// How far each wide code or table is scrolled to the right, by its first block.
    left: HashMap<usize, f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Height {
    Unknown,
    Guess(f32),
    Known(f32),
}

impl Height {
    fn px(self) -> f32 {
        match self {
            Height::Unknown => 0.0,
            Height::Guess(px) | Height::Known(px) => px,
        }
    }
}

impl View {
    pub fn page(&self) -> &Arc<Page> {
        &self.page
    }

    pub fn inks(&self) -> &Arc<Inks> {
        &self.inks
    }

    pub fn diagrams(&self) -> &Arc<Diagrams> {
        &self.diagrams
    }

    /// The colours of the code of `page`, unless another one is shown by now.
    pub fn dress(&mut self, page: &Arc<Page>, inks: Inks) {
        if Arc::ptr_eq(&self.page, page) {
            self.inks = Arc::new(inks);
        }
    }

    /// Shows `page` in the place of the one before, with what he reads and what he selected where it was.
    pub fn read(&mut self, page: Arc<Page>) {
        let old = std::mem::replace(&mut self.page, page);
        self.diagrams = Arc::new(self.diagrams.follow(&self.page));
        let (before, now) = (&old.blocks, &self.page.blocks);
        if before.is_empty() {
            *self = View {
                room: self.room,
                heights: vec![Height::Unknown; now.len()],
                goal: self.goal,
                page: std::mem::take(&mut self.page),
                diagrams: std::mem::take(&mut self.diagrams),
                ..View::default()
            };
            return;
        }
        let same = |a: &Block, b: &Block| a.hash == b.hash && a.text == b.text;
        let head = before.iter().zip(now).take_while(|(a, b)| same(a, b)).count();
        let shorter = before.len().min(now.len()) - head;
        let ends = before.iter().rev().zip(now.iter().rev()).take(shorter);
        let tail = ends.take_while(|(a, b)| same(a, b)).count();
        let (old_end, new_end) = (before.len() - tail, now.len() - tail);
        // Where a block is now: in what changed the nearest that reads the same.
        let follow = |at: usize| {
            if at < head {
                return Some(at);
            }
            if at >= old_end {
                return Some(at - old_end + new_end);
            }
            let same = (head..new_end).filter(|now_at| same(&before[at], &now[*now_at]));
            same.min_by_key(|now_at| now_at.abs_diff(at))
        };
        let mut heights = vec![Height::Unknown; now.len()];
        heights[..head].copy_from_slice(self.heights.get(..head).unwrap_or(&vec![Height::Unknown; head]));
        if self.heights.len() == before.len() {
            heights[new_end..].copy_from_slice(&self.heights[old_end..]);
        }
        self.heights = heights;
        self.at = match follow(self.at) {
            Some(at) => at,
            // It changed itself: what stands in its place now.
            None => (head + (self.at - head).min((new_end - head).saturating_sub(1))).min(now.len().saturating_sub(1)),
        };
        self.selection = self.selection.and_then(|(from, to)| {
            let follow = |pos: Pos| {
                let block = follow(pos.block)?;
                Some(Pos { block, ..pos })
            };
            Some((follow(from)?, follow(to)?))
        });
        self.left = self
            .left
            .drain()
            .filter_map(|(at, left)| Some((follow(at)?, left)))
            .collect();
        if self.page.codes != old.codes {
            self.inks = Arc::default();
        }
        self.goal = None;
        self.tops.clear();
    }

    // The scroll.

    /// How far the view is scrolled, as far as the heights above are known.
    pub fn position(&self) -> f64 {
        self.tops.get(self.at).copied().unwrap_or(0.0) + f64::from(self.above)
    }

    /// How far it can be scrolled.
    pub fn furthest(&self) -> f64 {
        (self.tops.last().copied().unwrap_or(0.0) - f64::from(self.room.height)).max(0.0)
    }

    pub fn height(&self) -> f32 {
        self.room.height
    }

    pub fn scroll_by(&mut self, delta: f32) {
        self.above += delta;
    }

    pub fn scroll_to(&mut self, position: f64) {
        self.goal = Some(Goal::Position(position));
    }

    /// Block `at` comes to the top.
    pub fn show(&mut self, at: usize) {
        self.goal = Some(Goal::Block(at));
    }

    /// The line of the source he reads: that of the first block in sight.
    pub fn line(&self) -> u32 {
        self.page.blocks.get(self.at).map_or(1, |block| block.line)
    }

    /// The block with line `line` of the source comes to the top.
    pub fn show_line(&mut self, line: u32) {
        // Those of footnotes stand at the end, whatever their lines.
        let ordered = self.page.blocks.iter().position(|block| block.kind == Kind::Notes);
        let blocks = &self.page.blocks[..ordered.unwrap_or(self.page.blocks.len())];
        self.show(blocks.iter().rposition(|block| block.line <= line).unwrap_or(0));
    }

    /// Lays out what is in sight in `room`: the blocks, each with the distance of its top from the view's.
    pub fn lay_out(&mut self, room: Room, m: &mut impl Measure) -> Vec<(usize, f32)> {
        let count = self.page.blocks.len();
        if (room.width, room.text) != (self.room.width, self.room.text) {
            // The same part of the first block stays above.
            let part = self.above / self.heights.get(self.at).map_or(1.0, |height| height.px().max(1.0));
            self.heights = vec![Height::Unknown; count];
            if self.above > 0.0 && self.at < count {
                self.above = part.min(1.0) * m.measure(self.at);
            }
            self.tops.clear();
        }
        self.room = room;
        if count == 0 {
            return Vec::new();
        }
        if self.tops.is_empty() {
            for (at, height) in self.heights.iter_mut().enumerate() {
                if *height == Height::Unknown {
                    *height = Height::Guess(m.guess(at));
                }
            }
            self.add_up();
        }
        self.at = self.at.min(count - 1);
        match self.goal.take() {
            Some(Goal::Block(at)) => (self.at, self.above) = (at.min(count - 1), 0.0),
            Some(Goal::Position(to)) => {
                let to = to.clamp(0.0, self.furthest());
                self.at = self
                    .tops
                    .partition_point(|top| *top <= to)
                    .saturating_sub(1)
                    .min(count - 1);
                self.above = (to - self.tops[self.at]) as f32;
            }
            None => {}
        }
        let mut changed = false;
        let mut measured = |view: &mut View, at: usize| {
            let height = Height::Known(m.measure(at));
            changed |= std::mem::replace(&mut view.heights[at], height) != height;
            height.px()
        };
        let mut seen = Vec::new();
        // A second time when the last block ended before the view did.
        for _ in 0..2 {
            while self.above < 0.0 && self.at > 0 {
                self.at -= 1;
                self.above += measured(self, self.at);
            }
            self.above = self.above.max(0.0);
            while self.at + 1 < count {
                let height = measured(self, self.at);
                if self.above < height {
                    break;
                }
                self.above -= height;
                self.at += 1;
            }
            seen.clear();
            let (mut at, mut y) = (self.at, -self.above);
            while at < count && y < room.height {
                seen.push((at, y));
                y += measured(self, at);
                at += 1;
            }
            if y >= room.height || (self.at == 0 && self.above == 0.0) {
                break;
            }
            self.above -= room.height - y;
        }
        if changed {
            self.add_up();
        }
        seen
    }

    fn add_up(&mut self) {
        let mut top = 0.0;
        self.tops.clear();
        for height in &self.heights {
            self.tops.push(top);
            top += f64::from(height.px());
        }
        self.tops.push(top);
    }

    /// How far the code or table that begins with block `first` is scrolled to the right.
    pub fn left(&self, first: usize) -> f32 {
        self.left.get(&first).copied().unwrap_or(0.0)
    }

    /// All that are.
    pub fn all_left(&self) -> impl Iterator<Item = (usize, f32)> + '_ {
        self.left.iter().map(|(first, left)| (*first, *left))
    }

    /// Scrolls it by `delta`, `most` at most.
    pub fn scroll_left(&mut self, first: usize, delta: f32, most: f32) {
        let left = (self.left(first) + delta).min(most).max(0.0);
        self.left.insert(first, left);
    }

    // What is selected.

    /// The place `pos` in the text as it is now.
    fn pos(&self, pos: Pos) -> Option<Pos> {
        let text = &self.page.blocks.get(pos.block)?.text;
        let byte = text.floor_char_boundary(pos.byte.min(text.len()));
        Some(Pos { byte, ..pos })
    }

    pub fn press(&mut self, pos: Pos) {
        self.selection = self.pos(pos).map(|pos| (pos, pos));
    }

    /// The selection goes on to `pos`.
    pub fn extend(&mut self, pos: Pos) {
        if let (Some(pos), Some((_, to))) = (self.pos(pos), &mut self.selection) {
            *to = pos;
        }
    }

    /// The word at `pos`, or its whole line of code, paragraph or row.
    pub fn select(&mut self, pos: Pos, whole: bool) {
        let Some(pos) = self.pos(pos) else { return };
        let text = &self.page.blocks[pos.block].text;
        let range = if whole {
            let from = text[..pos.byte].rfind('\n').map_or(0, |at| at + 1);
            from..text[pos.byte..].find('\n').map_or(text.len(), |at| pos.byte + at)
        } else {
            word_at(text, pos.byte)
        };
        let end = |byte| Pos { byte, ..pos };
        self.selection = Some((end(range.start), end(range.end)));
    }

    /// All between two places.
    pub fn select_between(&mut self, from: Pos, to: Pos) {
        self.selection = self.pos(from).zip(self.pos(to));
    }

    pub fn select_all(&mut self) {
        let last = self.page.blocks.len().checked_sub(1);
        self.selection = last.map(|block| {
            let byte = self.page.blocks[block].text.len();
            (Pos { block: 0, byte: 0 }, Pos { block, byte })
        });
    }

    pub fn deselect(&mut self) {
        self.selection = None;
    }

    fn ends(&self) -> Option<(Pos, Pos)> {
        let (from, to) = self.selection.filter(|(from, to)| from != to)?;
        Some((self.pos(from.min(to))?, self.pos(from.max(to))?))
    }

    /// The bytes of block `at` that are selected.
    pub fn selected(&self, at: usize) -> Option<Range<usize>> {
        let (from, to) = self.ends()?;
        if !(from.block..=to.block).contains(&at) {
            return None;
        }
        let start = if at == from.block { from.byte } else { 0 };
        let end = if at == to.block {
            to.byte
        } else {
            self.page.blocks[at].text.len()
        };
        Some(start..end)
    }

    /// What is selected as plain text; `None` without a selection.
    pub fn copy(&self) -> Option<String> {
        let (from, to) = self.ends()?;
        let mut out = String::new();
        for at in from.block..=to.block {
            let block = &self.page.blocks[at];
            if matches!(block.kind, Kind::Rule | Kind::Notes) {
                continue;
            }
            if !out.is_empty() {
                let long = matches!(block.kind, Kind::Text) && block.joined;
                out.push_str(if long {
                    " "
                } else if block.close_to(&self.page.blocks[at - 1]) {
                    "\n"
                } else {
                    "\n\n"
                });
            }
            let range = self.selected(at)?;
            // Of a part of one item only the words.
            if range.start == 0 && from.block != to.block {
                let deep = block
                    .within
                    .iter()
                    .filter(|frame| matches!(frame, super::Frame::Item(_)))
                    .count();
                (1..deep).for_each(|_| out.push_str("  "));
                match block.marker {
                    Some(Marker::Bullet(_)) => out.push_str("- "),
                    Some(Marker::Number(number)) => out.push_str(&format!("{number}. ")),
                    Some(Marker::Task(done)) => out.push_str(if done { "[x] " } else { "[ ] " }),
                    None => {}
                }
            }
            out.extend(block.text[range].chars().filter(|c| *c != super::flow::PAD));
        }
        Some(out)
    }
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;
