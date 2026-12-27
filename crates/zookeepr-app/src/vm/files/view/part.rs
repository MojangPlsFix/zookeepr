//! Which changed lines `+` and `−` take: a change, or the selected lines of some.

use std::ops::Range;

use zookeepr_proto::files::{Block as Lines, ChangeGroup, ChangeId, LineKind, Part};

use super::CodeView;
use crate::vm::files::doc::{Doc, Row, Side};

/// Lines of one file that go into the next commit, or out of it, without the others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Taken {
    pub id: ChangeId,
    pub part: Part,
}

impl CodeView {
    /// The rows of the change that row `row` of block `at` is in.
    pub fn change_at(&self, at: usize, row: usize) -> Option<Range<usize>> {
        let block = self.blocks.get(at)?;
        let doc = block.doc.as_ref()?;
        let first = *block.stops.iter().rev().find(|stop| **stop as usize <= row)? as usize;
        let of = |row: &&Row| doc.changed(**row) || matches!(row, Row::Remark(_));
        let rows = block.rows[first..].iter().take_while(of);
        // The comments behind its last line are not in it.
        let last = rows.enumerate().filter(|(_, row)| doc.changed(**row)).last()?.0;
        Some(first..first + last + 1).filter(|rows| rows.contains(&row))
    }

    /// Whether lines of block `at` can go into the next commit alone (true) or out of it (false).
    pub fn takes(&self, at: usize) -> Option<bool> {
        let block = self.blocks.get(at)?;
        block.doc.as_ref()?.stamp.as_ref()?;
        match block.id()?.group {
            ChangeGroup::Unstaged => Some(true),
            ChangeGroup::Staged => Some(false),
            ChangeGroup::Branch => None,
        }
    }

    /// The change in `rows` of block `at`, made with spacing left out or not.
    pub fn take(&self, at: usize, rows: Range<usize>, ignore_spacing: bool) -> Option<Taken> {
        self.taken(at, [rows], ignore_spacing, |_, _| true)
    }

    /// What is taken when `stage` is asked for without pointing at anything: the selected lines, else the change the user
    /// went to.
    pub fn chosen(&self, stage: bool, ignore_spacing: bool) -> Vec<Taken> {
        let Some(selected) = self.selected() else {
            let current = self.current().filter(|(at, _)| self.takes(*at) == Some(stage));
            return current
                .and_then(|(at, rows)| self.take(at, rows, ignore_spacing))
                .into_iter()
                .collect();
        };
        let files = (selected.first.0..=selected.last.0).filter(|at| self.takes(*at) == Some(stage));
        let taken = files.filter_map(|at| {
            let end = self.blocks[at].rows.len();
            let from = if at == selected.first.0 { selected.first.1 } else { 0 };
            let to = if at == selected.last.0 {
                selected.last.1 + 1
            } else {
                end
            };
            let changes = self.blocks[at]
                .stops
                .iter()
                .filter_map(|stop| self.change_at(at, *stop as usize));
            let changes: Vec<_> = changes
                .map(|rows| rows.start.max(from)..rows.end.min(to))
                .filter(|rows| !rows.is_empty())
                .collect();
            // An end that has nothing of its line does not mean it.
            let (first, last) = ((selected.first.0, selected.first.1), (selected.last.0, selected.last.1));
            let reached = |row: usize, side: Side| {
                let Some(bytes) = self.covers(&selected, at, row, side) else {
                    return false;
                };
                let line = self.text_of(at, row, side).map_or(0, str::len);
                !((at, row) == last && bytes.end == 0 || (at, row) == first && bytes.start == line && line > 0)
            };
            self.taken(at, changes, ignore_spacing, reached)
        });
        taken.collect()
    }

    fn taken(
        &self,
        at: usize,
        changes: impl IntoIterator<Item = Range<usize>>,
        ignore_spacing: bool,
        reached: impl Fn(usize, Side) -> bool,
    ) -> Option<Taken> {
        let block = self.blocks.get(at)?;
        let doc = block.doc.as_ref()?;
        let lines = |rows: Range<usize>| {
            let mut lines = Lines::default();
            let sides = |row: usize| [Side::Old, Side::New].map(|side| (row, side));
            for (row, side) in rows.flat_map(sides).filter(|(row, side)| reached(*row, *side)) {
                let Some(line) = Doc::line_of(block.rows[row], side).map(|line| &doc.lines[line as usize]) else {
                    continue;
                };
                let (span, number) = match line.kind {
                    LineKind::Removed => (&mut lines.old, line.old),
                    LineKind::Added => (&mut lines.new, line.new),
                    LineKind::Same => continue,
                };
                *span = Some(span.map_or((number, number), |(first, last)| (first.min(number), last.max(number))));
            }
            lines
        };
        let blocks: Vec<Lines> = changes
            .into_iter()
            .map(lines)
            .filter(|of| *of != Lines::default())
            .collect();
        (!blocks.is_empty()).then_some(Taken {
            id: block.id()?.clone(),
            part: Part {
                stamp: doc.stamp.clone()?,
                ignore_spacing,
                blocks,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{arrive, id, three};
    use super::*;
    use crate::vm::files::doc::tests::stamped;

    /// Lines 3 to 4 became 3 to 5, and line 9 is gone.
    const TEXT: &str =
        "@@ 1 1\n one\n two\n-three\n-four\n+drei\n+vier\n+mehr\n five\n six\n seven\n eight\n-nine\n ten\n";

    fn lines(old: Option<(u32, u32)>, new: Option<(u32, u32)>) -> Lines {
        Lines { old, new }
    }

    fn view() -> CodeView {
        let mut view = three(4);
        arrive(&mut view, "a", &stamped(TEXT));
        view
    }

    fn blocks(taken: &[Taken]) -> Vec<Lines> {
        taken.iter().flat_map(|taken| taken.part.blocks.clone()).collect()
    }

    /// Whichever of its lines is pointed at, a change is taken whole, by its numbers on both sides.
    #[test]
    fn a_change_is_taken_whole() {
        for split in [false, true] {
            let mut view = view();
            view.set_split(split);
            let changes: Vec<_> = (0..view.blocks[0].rows.len())
                .filter_map(|row| view.change_at(0, row))
                .collect();
            let first = changes.first().expect("a change").clone();
            let taken = view.take(0, first, true).expect("lines");
            assert_eq!(taken.id, id("a"));
            assert!(taken.part.ignore_spacing && taken.part.stamp == "s");
            assert_eq!(blocks(&[taken]), [lines(Some((3, 4)), Some((3, 5)))]);
            let last = changes.last().expect("a change").clone();
            assert_eq!(
                blocks(&[view.take(0, last, false).expect("lines")]),
                [lines(Some((9, 9)), None)]
            );
        }
    }

    #[test]
    fn selected_lines_are_taken_alone() {
        let mut view = view();
        let mut select = |from: (usize, usize), to: (usize, usize)| {
            view.press(view.pos(0, from.0, Side::New, from.1).expect("a place"));
            view.extend(view.pos(0, to.0, Side::New, to.1).expect("a place"));
            blocks(&view.chosen(true, false))
        };
        // From the second removed line into the first added one.
        assert_eq!(select((3, 0), (4, 2)), [lines(Some((4, 4)), Some((3, 3)))]);
        // The end of the line before and the beginning of the one after are not in it, whichever way it was drawn.
        assert_eq!(select((6, 0), (4, 4)), [lines(None, Some((4, 4)))]);
        // Unchanged lines between two changes are no matter.
        assert_eq!(
            select((6, 0), (11, 4)),
            [lines(None, Some((5, 5))), lines(Some((9, 9)), None)]
        );
        assert_eq!(select((7, 0), (9, 2)), []);
    }

    /// An empty line has no end to begin behind: selected, it is taken with the others.
    #[test]
    fn an_empty_line_that_is_selected_is_taken() {
        let mut view = three(4);
        arrive(&mut view, "a", &stamped("@@ 1 1\n one\n+\n+two\n three\n"));
        view.press(view.pos(0, 1, Side::New, 0).expect("a place"));
        view.extend(view.pos(0, 2, Side::New, 3).expect("a place"));
        assert_eq!(blocks(&view.chosen(true, false)), [lines(None, Some((2, 3)))]);
    }

    /// Without a selection it is the change he went to; the other way round, and where the core said nothing to know the
    /// lines by, there is nothing to take.
    #[test]
    fn nothing_is_taken_that_cannot_go() {
        let mut view = view();
        assert_eq!(view.chosen(true, false), []);
        view.step(true);
        assert_eq!(blocks(&view.chosen(true, false)), [lines(Some((3, 4)), Some((3, 5)))]);
        assert_eq!(view.chosen(false, false), []);
        arrive(&mut view, "a", TEXT);
        assert_eq!(view.takes(0), None);
        assert_eq!(view.chosen(true, false), []);
    }
}
