//! A file as the code view shows it: its lines with their numbers on both sides, which removed line became which added
//! one, and the rows they make in one column or side by side. A file without a comparison is one whose lines are all the
//! same.

use std::collections::HashMap;
use std::ops::Range;

use zookeepr_proto::files::{FileDiff, LineKind};

use crate::vm::drawn::columns;
use crate::vm::needle::Needle;

/// Removed times added lines of one change up to which each looks for the line it became; above, they pair in order.
const PAIRING_MAX: usize = 400;
/// The part of two lines that has to be the same at their ends for one to have become the other.
const ALIKE: f32 = 0.3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Old,
    New,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    start: u32,
    end: u32,
    /// Its number on each side, 0 where it is not.
    pub old: u32,
    pub new: u32,
    pub kind: LineKind,
    pub moved: bool,
    /// The file ends behind it without a line ending.
    pub no_newline: bool,
    /// The line it became, or was.
    pub pair: Option<u32>,
}

/// Bytes of a line that read as what is looked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub line: u32,
    pub from: u32,
    pub to: u32,
}

/// Unchanged lines that are left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gap {
    /// The line it stands before; the number of lines for the one at the end.
    before: u32,
    /// How many there are; `None` at the end, where the file may go on.
    pub lines: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    /// Index into the lines.
    Line(u32),
    /// Side by side: the old line, the new line.
    Both(Option<u32>, Option<u32>),
    /// Index into [`Doc::gaps`].
    Gap(u32),
    /// A line about the file, by its place among its notes.
    Note(u32),
    /// A comment, by its place among the file's.
    Remark(u32),
    /// The old and the new picture of the file.
    Pictures,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Doc {
    /// Every line, each with `\n` behind it.
    text: String,
    pub lines: Vec<Line>,
    pub gaps: Vec<Gap>,
    /// The first line of each run that can be read on its own.
    starts: Vec<u32>,
    /// The width of the widest line.
    pub columns: u32,
    pub binary: bool,
    /// Only the beginning is here.
    pub more: bool,
    /// What the core knows this comparison by, where lines of it can be staged alone.
    pub stamp: Option<String>,
}

impl Doc {
    /// The text of a file, without a comparison.
    pub fn plain(text: &str, more: bool) -> Doc {
        let mut doc = Doc {
            more,
            starts: vec![0],
            ..Doc::default()
        };
        for (at, line) in text.lines().enumerate() {
            let number = at as u32 + 1;
            doc.push(line, number, number, LineKind::Same);
        }
        if let Some(last) = doc.lines.last_mut().filter(|_| !more) {
            last.no_newline = !text.ends_with('\n');
        }
        doc
    }

    /// `diff` made with `context` unchanged lines around a change.
    pub fn compared(diff: &FileDiff, context: u32) -> Doc {
        let mut doc = Doc {
            binary: diff.binary,
            more: diff.more,
            stamp: diff.stamp.clone(),
            ..Doc::default()
        };
        let mut seen = 1;
        for hunk in &diff.hunks {
            let before = doc.lines.len() as u32;
            // A file that is new or gone starts at 0 on the side it is not.
            let left_out = hunk.old_start.max(1).saturating_sub(seen);
            if left_out > 0 && hunk.old_start > 0 {
                doc.gaps.push(Gap {
                    before,
                    lines: Some(left_out),
                });
            }
            doc.starts.push(before);
            let (mut old, mut new) = (hunk.old_start, hunk.new_start);
            for line in &hunk.lines {
                let (is_old, is_new) = (line.kind != LineKind::Added, line.kind != LineKind::Removed);
                doc.push(
                    &line.text,
                    if is_old { old } else { 0 },
                    if is_new { new } else { 0 },
                    line.kind,
                );
                if let Some(last) = doc.lines.last_mut() {
                    (last.moved, last.no_newline) = (line.moved, line.no_newline);
                }
                old += u32::from(is_old);
                new += u32::from(is_new);
            }
            seen = old.max(1);
        }
        let tail = doc
            .lines
            .iter()
            .rev()
            .take_while(|line| line.kind == LineKind::Same)
            .count();
        let ended = diff.ended || doc.lines.last().is_some_and(|line| line.no_newline);
        // More of them than asked for are all there are: the core shows a few lines rather than to leave them out.
        if tail > 0 && tail as u32 == context && !ended && !doc.more {
            doc.gaps.push(Gap {
                before: doc.lines.len() as u32,
                lines: None,
            });
        }
        doc.pair();
        doc
    }

    fn push(&mut self, text: &str, old: u32, new: u32, kind: LineKind) {
        let start = self.text.len() as u32;
        self.text.push_str(text);
        self.columns = self.columns.max(columns(text));
        self.lines.push(Line {
            start,
            end: self.text.len() as u32,
            old,
            new,
            kind,
            moved: false,
            no_newline: false,
            pair: None,
        });
        self.text.push('\n');
    }

    pub fn text(&self, line: u32) -> &str {
        self.lines
            .get(line as usize)
            .map_or("", |line| &self.text[line.start as usize..line.end as usize])
    }

    /// The whole text of a file without a comparison, each line with `\n` behind it.
    pub fn whole(&self) -> &str {
        &self.text
    }

    /// Where it reads as `needle`, line by line.
    pub fn find(&self, needle: &Needle) -> Vec<Found> {
        let mut at = 0;
        let place = |found: Range<usize>| {
            while self.lines.get(at).is_some_and(|line| line.end as usize <= found.start) {
                at += 1;
            }
            let line = self.lines.get(at)?;
            let within = found.start >= line.start as usize && found.end <= line.end as usize;
            within.then(|| Found {
                line: at as u32,
                from: found.start as u32 - line.start,
                to: found.end as u32 - line.start,
            })
        };
        needle.find(&self.text).into_iter().filter_map(place).collect()
    }

    /// The runs of lines that can be read on their own.
    pub(super) fn runs(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        let ends = self.starts.iter().skip(1).copied().chain([self.lines.len() as u32]);
        self.starts
            .iter()
            .zip(ends)
            .map(|(start, end)| *start as usize..end as usize)
    }

    /// The digits of the highest line number.
    pub fn digits(&self) -> usize {
        let highest = self.lines.iter().rev().map(|line| line.old.max(line.new)).take(2).max();
        highest.unwrap_or(0).max(1).ilog10() as usize + 1
    }

    /// The line numbered `number` on `side`, or the last one before it.
    pub fn at(&self, side: Side, number: u32) -> Option<u32> {
        let of = |line: &Line| match side {
            Side::Old => line.old,
            Side::New => line.new,
        };
        // Of a whole file it is where its number says.
        let own = (number as usize).checked_sub(1);
        if let Some(own) = own.filter(|own| self.lines.get(*own).is_some_and(|line| of(line) == number)) {
            return Some(own as u32);
        }
        let found = self.lines.iter().rposition(|line| (1..=number).contains(&of(line)));
        found.map(|at| at as u32)
    }

    /// Every line of the file is here.
    pub fn is_whole(&self) -> bool {
        self.gaps.is_empty() && !self.more
    }

    /// The lines of `side` by their number less one; `None` for those that are not here.
    pub fn numbered(&self, side: Side) -> Vec<Option<&str>> {
        let mut lines = Vec::new();
        for (at, line) in (0..).zip(&self.lines) {
            let number = if side == Side::Old { line.old } else { line.new } as usize;
            if number > 0 {
                lines.resize(lines.len().max(number), None);
                lines[number - 1] = Some(self.text(at));
            }
        }
        lines
    }

    /// Whether line `number` of `side` is among the lines here.
    pub fn shows(&self, side: Side, number: u32) -> bool {
        let line = self.at(side, number).map(|line| &self.lines[line as usize]);
        line.is_some_and(|line| number == if side == Side::Old { line.old } else { line.new })
    }

    /// The number that line `number` of `side` in `old` has now, after what was put in or taken out before it.
    pub fn follow(&self, old: &Doc, side: Side, number: u32) -> Option<u32> {
        let was = old.at(side, number)?;
        let text = old.text(was);
        let of = |line: &Line| if side == Side::Old { line.old } else { line.new };
        let same = |a: u32, b: u32| {
            let (a_line, b_line) = (&old.lines[a as usize], &self.lines[b as usize]);
            a_line.kind == b_line.kind && old.text(a) == self.text(b)
        };
        let (before, now) = (old.lines.len() as u32, self.lines.len() as u32);
        let shorter = before.min(now);
        let head = (0..shorter).take_while(|at| same(*at, *at)).count() as u32;
        let tail = (1..=shorter - head)
            .take_while(|back| same(before - back, now - back))
            .count() as u32;
        let at = if was < head {
            Some(was)
        } else if was >= before - tail {
            Some(now - (before - was))
        } else {
            let far = |at: &u32| of(&self.lines[*at as usize]).abs_diff(number);
            let shows = |at: &u32| of(&self.lines[*at as usize]) > 0 && self.text(*at) == text;
            (0..now).filter(shows).min_by_key(far)
        };
        at.map(|at| of(&self.lines[at as usize]))
    }

    /// Which removed line became which added one, change by change.
    fn pair(&mut self) {
        let mut at = 0;
        while at < self.lines.len() {
            let run = |from: usize, kind| self.lines[from..].iter().take_while(|line| line.kind == kind).count();
            let removed = at..at + run(at, LineKind::Removed);
            let added = removed.end..removed.end + run(removed.end, LineKind::Added);
            let next = added.end.max(at + 1);
            let pairs = if removed.len() * added.len() > PAIRING_MAX {
                removed.zip(added).collect()
            } else {
                self.alike(removed, added)
            };
            for (old, new) in pairs {
                self.lines[old].pair = Some(new as u32);
                self.lines[new].pair = Some(old as u32);
            }
            at = next;
        }
    }

    /// The pairs of `removed` and `added` lines, in order, that have the most in common.
    fn alike(&self, removed: Range<usize>, added: Range<usize>) -> Vec<(usize, usize)> {
        let (height, width) = (removed.len(), added.len());
        // best[r][a]: how much the lines from r and a on have in common.
        let mut best = vec![0.0f32; (height + 1) * (width + 1)];
        let cell = |r: usize, a: usize| r * (width + 1) + a;
        let mut same = vec![0.0f32; height * width];
        for r in (0..height).rev() {
            for a in (0..width).rev() {
                let (old, new) = (
                    self.text((removed.start + r) as u32),
                    self.text((added.start + a) as u32),
                );
                let alike = likeness(old, new);
                same[r * width + a] = alike;
                let paired = if alike >= ALIKE {
                    alike + best[cell(r + 1, a + 1)]
                } else {
                    0.0
                };
                best[cell(r, a)] = paired.max(best[cell(r + 1, a)]).max(best[cell(r, a + 1)]);
            }
        }
        let (mut r, mut a, mut pairs) = (0, 0, Vec::new());
        while r < height && a < width {
            let alike = same[r * width + a];
            if alike >= ALIKE && best[cell(r, a)] <= alike + best[cell(r + 1, a + 1)] {
                pairs.push((removed.start + r, added.start + a));
                (r, a) = (r + 1, a + 1);
            } else if best[cell(r + 1, a)] >= best[cell(r, a + 1)] {
                r += 1;
            } else {
                a += 1;
            }
        }
        pairs
    }

    /// The lines that `old` knew as moved still are, where they stand unchanged.
    pub fn keep_moved(&mut self, old: &Doc) {
        let place = |line: &Line| (line.kind == LineKind::Added, line.old.max(line.new));
        let moved = old.lines.iter().enumerate().filter(|(_, line)| line.moved);
        let moved: HashMap<_, _> = moved.map(|(at, line)| (place(line), old.text(at as u32))).collect();
        for at in 0..self.lines.len() {
            let line = &self.lines[at];
            if line.kind != LineKind::Same
                && moved
                    .get(&place(line))
                    .is_some_and(|text| *text == self.text(at as u32))
            {
                self.lines[at].moved = true;
            }
        }
    }

    /// The rows in one column, or side by side.
    pub fn rows(&self, split: bool) -> Vec<Row> {
        let mut rows = Vec::with_capacity(self.lines.len() + self.gaps.len());
        let mut gaps = self.gaps.iter().enumerate().peekable();
        let mut at = 0;
        while at < self.lines.len() {
            while let Some((gap, _)) = gaps.next_if(|(_, gap)| gap.before as usize <= at) {
                rows.push(Row::Gap(gap as u32));
            }
            let end = gaps.peek().map_or(self.lines.len(), |(_, gap)| gap.before as usize);
            if split {
                self.rows_beside(at..end, &mut rows);
            } else {
                rows.extend((at..end).map(|line| Row::Line(line as u32)));
            }
            at = end;
        }
        rows.extend(gaps.map(|(gap, _)| Row::Gap(gap as u32)));
        rows
    }

    /// The lines of `range` side by side: a line beside the one it became, the others of a change beside each other.
    fn rows_beside(&self, range: Range<usize>, rows: &mut Vec<Row>) {
        let mut at = range.start;
        while at < range.end {
            if self.lines[at].kind == LineKind::Same {
                rows.push(Row::Both(Some(at as u32), Some(at as u32)));
                at += 1;
                continue;
            }
            let run = |from: usize, kind| {
                let lines = self.lines[from..range.end].iter();
                lines.take_while(|line| line.kind == kind).count()
            };
            let removed = at..at + run(at, LineKind::Removed);
            let added = removed.end..removed.end + run(removed.end, LineKind::Added);
            at = added.end;
            let (mut old, mut new) = (removed.start, added.start);
            while old < removed.end || new < added.end {
                // Up to the next line that became another one.
                let next = (old..removed.end).find(|line| self.lines[*line].pair.is_some());
                let to = next.map_or((removed.end, added.end), |line| {
                    (line, self.lines[line].pair.map_or(added.end, |pair| pair as usize))
                });
                while old < to.0 || new < to.1 {
                    let left = (old < to.0).then_some(old as u32);
                    let right = (new < to.1).then_some(new as u32);
                    rows.push(Row::Both(left, right));
                    old += usize::from(left.is_some());
                    new += usize::from(right.is_some());
                }
                if next.is_some() {
                    rows.push(Row::Both(Some(old as u32), Some(new as u32)));
                    (old, new) = (old + 1, new + 1);
                }
            }
        }
    }

    /// Whether `row` shows something that changed.
    pub fn changed(&self, row: Row) -> bool {
        let of = |line: u32| self.lines[line as usize].kind != LineKind::Same;
        match row {
            Row::Line(line) => of(line),
            Row::Both(old, new) => old.is_some_and(of) || new.is_some_and(of),
            Row::Gap(_) | Row::Note(_) | Row::Remark(_) | Row::Pictures => false,
        }
    }

    /// The line of `row` on `side`; in one column the line itself.
    pub fn line_of(row: Row, side: Side) -> Option<u32> {
        match row {
            Row::Line(line) => Some(line),
            Row::Both(old, new) => match side {
                Side::Old => old,
                Side::New => new,
            },
            Row::Gap(_) | Row::Note(_) | Row::Remark(_) | Row::Pictures => None,
        }
    }
}

/// How much of the longer line the two have in common at their ends, spacing in front not counted.
fn likeness(old: &str, new: &str) -> f32 {
    let (old, new) = (old.trim().as_bytes(), new.trim().as_bytes());
    let longer = old.len().max(new.len());
    if longer == 0 {
        return 1.0;
    }
    let shorter = old.len().min(new.len());
    let front = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let back = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    (front + back.min(shorter - front)) as f32 / longer as f32
}

#[cfg(test)]
#[path = "doc_tests.rs"]
pub(crate) mod tests;
