//! One file of the code view: its header, and the lines and notes below it.

use std::sync::Arc;

use zookeepr_proto::files::{Change, ChangeGroup, ChangeId, ChangeKind};

use super::changes;
use super::code::Dress;
use super::comments::Remark;
use super::compare::{Height, Shows};
use super::doc::{Doc, Found, Line, Row, Side};
use super::view::Folded;
use crate::vm::needle::Needle;

/// Unchanged lines around a change: at first, then more with every opened gap.
pub const CONTEXT: [u32; 4] = [3, 25, 200, 1_000_000];

/// A comment's height until the window measured it.
const UNMEASURED: f32 = 64.0;

pub const LOADING: &str = "Loading…";
pub const BINARY: &str = "Binary file";
pub const EMPTY: &str = "Empty file";
pub const NO_LINES: &str = "No lines changed";
/// Such a name is known only with marks for what it holds: nobody can ask for that file.
pub const NOT_UTF8: &str = "The name of this file is not UTF-8, so it cannot be opened or staged here";
/// Git would take the conflict marks in it for the resolved file.
pub const CONFLICT: &str = "In conflict: resolve it, then run git add. It cannot be staged here";
pub const CUT: &str = "The file is too large to show whole";

/// Why `path` could not be read or staged, or `why` where its name is not the reason.
pub(super) fn reason(path: &str, why: String) -> String {
    match path.contains(char::REPLACEMENT_CHARACTER) {
        true => NOT_UTF8.to_owned(),
        false => why,
    }
}

/// Logical px: a line of code, a line about it, a file's header.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub line: f32,
    pub note: f32,
    pub header: f32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// A file on its own, without a comparison.
    Plain(String),
    File(ChangeId),
    Endings(ChangeGroup),
}

impl Key {
    /// The file's path; empty for a row that stands for several.
    pub fn path(&self) -> &str {
        match self {
            Key::Plain(path) => path,
            Key::File(id) => &id.path,
            Key::Endings(_) => "",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub key: Key,
    pub change: Option<Change>,
    pub doc: Option<Arc<Doc>>,
    pub dress: Option<Arc<Dress>>,
    /// The one line that stands for what cannot be shown.
    pub(super) say: Option<String>,
    /// Why its code is shown and not what it is for.
    pub(super) told: Option<String>,
    /// Lines about the file; [`Row::Note`] names them.
    pub notes: Vec<String>,
    pub rows: Vec<Row>,
    /// The rows that are [`Metrics::note`] high.
    pub(super) low: Vec<u32>,
    /// The comments in it; [`Row::Remark`] names them.
    pub remarks: Vec<Remark>,
    /// The rows of comments, each with the height of all of them up to it.
    tall: Vec<(u32, f32)>,
    /// The first row of each change.
    pub(super) stops: Vec<u32>,
    /// Lines it takes until its diff is here.
    pub(super) guess: u32,
    /// The serial of the question about it that is on its way.
    pub(super) asked: Option<u64>,
    /// It may have changed since its diff was made.
    pub(super) stale: bool,
    /// Index into [`CONTEXT`].
    pub(super) context: usize,
    /// Beside others it did not fit into the answer.
    pub(super) alone: bool,
    /// What the view shows as pictures, and how high these are here.
    pub(super) shows: Shows,
    pub(super) pictures: Height,
    /// Only its header shows, and why.
    pub folded: Option<Folded>,
    /// Where it reads as what is looked for.
    pub(super) hits: Vec<Found>,
}

impl Block {
    pub(super) fn new(key: Key, change: Option<Change>) -> Block {
        let lines = change
            .as_ref()
            .map_or(0, |of| of.added.unwrap_or(0).saturating_add(of.removed.unwrap_or(0)));
        Block {
            key,
            change,
            doc: None,
            dress: None,
            say: None,
            told: None,
            notes: vec![LOADING.to_owned()],
            rows: vec![Row::Note(0)],
            low: vec![0],
            remarks: Vec::new(),
            tall: Vec::new(),
            stops: Vec::new(),
            guess: lines,
            asked: None,
            stale: false,
            context: 0,
            alone: false,
            shows: Shows::default(),
            pictures: Height::default(),
            folded: None,
            hits: Vec::new(),
        }
    }

    /// Nobody knows yet what is in it.
    pub(super) fn is_unread(&self) -> bool {
        !matches!(self.key, Key::Endings(_)) && self.doc.is_none() && self.say.is_none()
    }

    pub(super) fn look_for(&mut self, needle: Option<&Needle>) {
        let found = needle.zip(self.doc.as_ref()).map(|(needle, doc)| doc.find(needle));
        self.hits = found.unwrap_or_default();
    }

    /// Of a file whose comparison is asked for.
    pub fn id(&self) -> Option<&ChangeId> {
        match &self.key {
            Key::File(id) => Some(id),
            Key::Plain(_) | Key::Endings(_) => None,
        }
    }

    pub fn path(&self) -> &str {
        self.key.path()
    }

    /// The distance of row `row` from the block's top.
    pub fn top(&self, row: usize, m: Metrics) -> f32 {
        let low = self.low.partition_point(|low| (*low as usize) < row);
        let tall = self.tall.partition_point(|(tall, _)| (*tall as usize) < row);
        let above = tall.checked_sub(1).map_or(0.0, |last| self.tall[last].1);
        self.header(m) + (row - low - tall) as f32 * m.line + low as f32 * m.note + above
    }

    pub(super) fn header(&self, m: Metrics) -> f32 {
        match self.key {
            Key::Plain(_) => 0.0,
            Key::File(_) | Key::Endings(_) => m.header,
        }
    }

    pub(super) fn height(&self, m: Metrics) -> f32 {
        let known = self.top(self.rows.len(), m);
        if self.folded.is_some() || self.doc.is_some() || self.say.is_some() || self.guess == 0 {
            return known;
        }
        known.max(self.header(m) + self.guess as f32 * m.line)
    }

    /// The row at `y` from the block's top; `None` in the header and below the last one.
    pub fn row_at(&self, y: f32, m: Metrics) -> Option<usize> {
        if y < self.header(m) || y >= self.top(self.rows.len(), m) {
            return None;
        }
        // The last row that starts at or above it.
        let (mut low, mut high) = (0, self.rows.len());
        while high - low > 1 {
            let mid = low + (high - low) / 2;
            if self.top(mid, m) <= y { low = mid } else { high = mid }
        }
        Some(low)
    }

    /// Nothing but the line `text` stands here.
    pub(super) fn say(&mut self, text: String) {
        (self.doc, self.dress, self.say) = (None, None, Some(text));
        self.hits.clear();
        self.lay_out(false);
    }

    pub(super) fn lay_out(&mut self, split: bool) {
        self.notes.clear();
        if self.folded.is_some() {
            self.rows.clear();
            self.low.clear();
            self.tall.clear();
            self.stops.clear();
            return;
        }
        if let Some(say) = &self.say {
            self.notes.push(say.clone());
            self.rows = vec![Row::Note(0)];
            self.put_remarks();
            return;
        }
        self.notes.extend(self.told.clone());
        if let Some(of) = &self.change
            && let Some(endings) = of.endings
        {
            self.notes
                .push(changes::endings_note(endings, changes::only_endings(of)));
        }
        if let Some(of) = &self.change {
            if of.kind == ChangeKind::Conflicted && of.group != ChangeGroup::Branch {
                self.notes.push(CONFLICT.to_owned());
            }
            self.notes
                .extend(of.only.and_then(changes::only_note).map(str::to_owned));
        }
        let Some(doc) = &self.doc else {
            self.notes.push(LOADING.to_owned());
            self.rows = (0..self.notes.len() as u32).map(Row::Note).collect();
            self.put_remarks();
            return;
        };
        if self.is_pictured() {
            self.rows = (0..self.notes.len() as u32).map(Row::Note).collect();
            self.rows.push(Row::Pictures);
            self.put_remarks();
            return;
        }
        if doc.binary {
            self.notes.push(BINARY.to_owned());
        } else if doc.lines.is_empty() && !doc.more && self.notes.is_empty() && !matches!(self.key, Key::Plain(_)) {
            let whole = |of: &Change| matches!(of.kind, ChangeKind::Added | ChangeKind::Deleted);
            let empty = self.change.as_ref().is_some_and(whole);
            self.notes.push(if empty { EMPTY } else { NO_LINES }.to_owned());
        }
        self.rows = (0..self.notes.len() as u32).map(Row::Note).collect();
        self.rows.extend(doc.rows(split));
        if doc.more {
            self.rows.push(Row::Note(self.notes.len() as u32));
            self.notes.push(CUT.to_owned());
        }
        self.put_remarks();
    }

    /// The comments into the rows, each under its line, and what follows from where the rows are.
    fn put_remarks(&mut self) {
        let head = self.rows.iter().take_while(|row| matches!(row, Row::Note(_))).count();
        let place = |remark: &Remark| match remark.under {
            Ok((side, number)) => self.row_of(side, number).map_or(head, |row| row + 1),
            Err(_) => head,
        };
        let mut places: Vec<(usize, u32)> = (0..).zip(&self.remarks).map(|(at, of)| (place(of), at)).collect();
        places.sort_unstable();
        for (row, at) in places.into_iter().rev() {
            self.rows.insert(row, Row::Remark(at));
        }
        self.measure_remarks();
        let low = |row: &Row| matches!(row, Row::Gap(_) | Row::Note(_));
        self.low = (0..self.rows.len() as u32)
            .filter(|at| low(&self.rows[*at as usize]))
            .collect();
        // A comment in the middle of a change does not make two of it.
        let mut before = false;
        self.stops.clear();
        for (at, row) in (0..).zip(&self.rows) {
            if matches!(row, Row::Remark(_)) {
                continue;
            }
            let changed = self.doc.as_ref().is_some_and(|doc| doc.changed(*row));
            if changed && !before {
                self.stops.push(at);
            }
            before = changed;
        }
    }

    /// The heights of the rows of comments and pictures after one of them changed.
    pub(super) fn measure_remarks(&mut self) {
        let mut sum = 0.0;
        self.tall.clear();
        for (at, row) in (0..).zip(&self.rows) {
            sum += match row {
                Row::Remark(of) => self.remarks[*of as usize].height.unwrap_or(UNMEASURED),
                Row::Pictures => self.pictures.0,
                _ => continue,
            };
            self.tall.push((at, sum));
        }
    }

    /// The line that `row` shows first, as a [`Spot`]'s side and number.
    pub(super) fn line_at(&self, row: usize) -> Option<(Side, u32)> {
        let doc = self.doc.as_ref()?;
        let row = *self.rows.get(row)?;
        let line = Doc::line_of(row, Side::New).or(Doc::line_of(row, Side::Old))?;
        let line = &doc.lines[line as usize];
        Some(if line.new > 0 {
            (Side::New, line.new)
        } else {
            (Side::Old, line.old)
        })
    }

    /// The line that `row` shows on `side`, else on the other.
    pub fn line(&self, row: usize, side: Side) -> Option<&Line> {
        let (doc, row) = (self.doc.as_ref()?, *self.rows.get(row)?);
        let line = Doc::line_of(row, side).or(Doc::line_of(row, Side::Old))?;
        doc.lines.get(line as usize)
    }

    /// The row of line `number` of `side`, or of the last line before it that is shown.
    pub(super) fn row_of(&self, side: Side, number: u32) -> Option<usize> {
        let line = self.doc.as_ref()?.at(side, number)?;
        let shows = |row: &Row| Doc::line_of(*row, side) == Some(line) || Doc::line_of(*row, Side::Old) == Some(line);
        self.rows.iter().position(shows)
    }
}
