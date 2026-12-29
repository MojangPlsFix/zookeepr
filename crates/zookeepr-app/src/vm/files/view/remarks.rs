//! The comments in the code view: rows of their own height under their lines.

use std::ops::Range;

use zookeepr_proto::files::ChangeGroup;

use super::{CodeView, Hit};
use crate::vm::files::block::{Block, Key};
use crate::vm::files::comments::{Anchor, Item, Remark};
use crate::vm::files::doc::{Doc, Row, Side};

impl CodeView {
    pub(in crate::vm::files) fn revision(&self) -> u64 {
        self.revision
    }

    /// Every file has the comments `of` says; one that stays keeps its height.
    pub(in crate::vm::files) fn set_remarks(&mut self, of: impl Fn(&Block) -> Vec<Remark>) {
        let mut found: Vec<(usize, Vec<Remark>)> = Vec::new();
        for (at, block) in self.blocks.iter().enumerate() {
            let mut remarks = of(block);
            for remark in &mut remarks {
                let was = block.remarks.iter().find(|was| was.item == remark.item);
                remark.height = was.and_then(|was| was.height);
            }
            if remarks != block.remarks {
                found.push((at, remarks));
            }
        }
        if found.is_empty() {
            return;
        }
        self.keeping(|view| {
            for (at, remarks) in found {
                let block = &mut view.blocks[at];
                block.remarks = remarks;
                block.lay_out(view.split && !matches!(block.key, Key::Plain(_)));
            }
        });
        // One is being written in a file that was folded.
        self.refold();
    }

    /// The comments are as high as `height` says.
    pub fn measure_remarks(&mut self, height: impl Fn(&Remark) -> f32) {
        let of = |remark: &Remark| Some(height(remark));
        let differs = |block: &Block| block.remarks.iter().any(|remark| remark.height != of(remark));
        if !self.blocks.iter().any(differs) {
            return;
        }
        self.keeping(|view| {
            for block in view.blocks.iter_mut().filter(|block| !block.remarks.is_empty()) {
                for remark in &mut block.remarks {
                    remark.height = of(remark);
                }
                block.measure_remarks();
            }
        });
    }

    /// The block and row of the comment `item`.
    pub fn find_remark(&self, item: &Item) -> Option<(usize, usize)> {
        self.blocks.iter().enumerate().find_map(|(at, block)| {
            let remark = block.remarks.iter().position(|remark| remark.item == *item)? as u32;
            Some((at, block.rows.iter().position(|row| *row == Row::Remark(remark))?))
        })
    }

    /// The comments from the first to the last.
    pub fn remarks(&self) -> impl Iterator<Item = &Remark> + '_ {
        self.blocks.iter().flat_map(|block| {
            let folded = block.remarks.iter().filter(|_| block.folded.is_some());
            let open = block.rows.iter().filter_map(|row| match row {
                Row::Remark(at) => block.remarks.get(*at as usize),
                _ => None,
            });
            folded.chain(open)
        })
    }

    /// How far below the view's top row `row` of block `at` begins, in sight or not.
    pub fn row_top(&self, at: usize, row: usize) -> f32 {
        (self.tops[at] - self.position()) as f32 + self.blocks[at].top(row, self.metrics)
    }

    /// Scrolls no more than it takes for row `row` of block `at` to be in sight, with what is above it when both fit.
    pub fn show_row(&mut self, at: usize, row: usize) {
        let (block, m) = (&self.blocks[at], self.metrics);
        let before = row.saturating_sub(2);
        let top = self.tops[at] + f64::from(block.top(before, m) - block.header(m));
        let end = self.tops[at] + f64::from(block.top(row + 1, m)) + f64::from(m.line);
        if top < self.position() || end - top > f64::from(self.height) {
            self.scroll_to(top);
        } else if end > self.position() + f64::from(self.height) {
            self.scroll_to(end - f64::from(self.height));
        }
    }

    /// The lines of rows `rows` of block `at` on `side`, for a comment.
    pub fn anchor(&self, at: usize, rows: Range<usize>, side: Side) -> Option<Anchor> {
        let block = self.blocks.get(at)?;
        let doc = block.doc.as_ref()?;
        let number = |row: &Row| {
            let line = &doc.lines[Doc::line_of(*row, side)? as usize];
            let number = if side == Side::Old { line.old } else { line.new };
            (number > 0).then_some(number)
        };
        let numbers = || block.rows.get(rows.clone()).into_iter().flatten().filter_map(number);
        let (first, last) = (numbers().min()?, numbers().max()?);
        Some(Anchor {
            path: block.path().to_owned(),
            group: block.id().map_or(ChangeGroup::Unstaged, |id| id.group),
            side,
            first,
            last,
        })
    }

    /// What row `row` is commented on at: its new side, or the old one of a line that is gone.
    pub fn side_of(&self, at: usize, row: usize) -> Option<Side> {
        let block = self.blocks.get(at)?;
        let doc = block.doc.as_ref()?;
        let row = *block.rows.get(row)?;
        match row {
            Row::Both(Some(_), None) => Some(Side::Old),
            _ => {
                let line = &doc.lines[Doc::line_of(row, Side::New)? as usize];
                Some(if line.new > 0 { Side::New } else { Side::Old })
            }
        }
    }

    /// Lines to comment on without pointing at any: those selected, the change gone to, or the first line in sight.
    pub fn commented(&self) -> Option<Anchor> {
        if let Some(selected) = self.selected() {
            let at = selected.first.0;
            // Of one file; an end that has nothing of its line does not mean it.
            let mut end = if selected.last.0 == at {
                selected.last.1
            } else {
                self.blocks[at].rows.len() - 1
            };
            if selected.last.0 == at && selected.last.2 == 0 && end > selected.first.1 {
                end -= 1;
            }
            let rows = selected.first.1..end + 1;
            let side = match self.split() {
                true => Some(selected.side),
                false => rows
                    .clone()
                    .filter_map(|row| self.side_of(at, row))
                    .max_by_key(|side| *side == Side::New),
            };
            return self.anchor(at, rows, side?);
        }
        if let Some((at, rows)) = self.current() {
            let side = |row| self.side_of(at, row);
            let side = rows.clone().filter_map(side).max_by_key(|side| *side == Side::New)?;
            return self.anchor(at, rows, side);
        }
        let m = self.metrics;
        let Some(Hit::Row(at, first)) = self.hit(self.sticky().map_or(0.0, |_| m.header) + m.line / 2.0) else {
            return None;
        };
        let rows = first..self.blocks[at].rows.len();
        let (row, side) = rows.into_iter().find_map(|row| Some((row, self.side_of(at, row)?)))?;
        self.anchor(at, row..row + 1, side)
    }

    /// Whether row `row` of block `at` is among the lines `anchor` is on.
    pub fn anchored(&self, anchor: &Anchor, at: usize, row: usize) -> bool {
        let block = &self.blocks[at];
        let group = block.id().map_or(ChangeGroup::Unstaged, |id| id.group);
        if block.path() != anchor.path || group != anchor.group {
            return false;
        }
        self.anchor(at, row..row + 1, anchor.side)
            .is_some_and(|line| (anchor.first..=anchor.last).contains(&line.first))
    }
}
