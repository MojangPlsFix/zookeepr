//! The comments on the changes of a worktree, his for an agent and an agent's for him ("notes" to the core, which keeps
//! them and finds their lines again): which of them stand under which lines, folded or not, and what he writes.

use std::collections::{HashMap, HashSet};

use zookeepr_proto::files::{Against, ChangeGroup};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::notes::{self, Author, Note, NoteState, PlacedNote, SendWhen};

use zookeepr_proto::quote::Quote;

use super::block::Key;
use super::doc::{Doc, Side};

/// The core keeps so many characters of a line.
const KEPT_CHARS: usize = 500;

/// Lines of one side of a file: what a comment is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Anchor {
    pub path: String,
    pub group: ChangeGroup,
    pub side: Side,
    pub first: u32,
    pub last: u32,
}

/// A comment being written, or whose text was left standing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Writing {
    pub id: u32,
    pub anchor: Anchor,
    /// How its lines read when they were chosen: the file may change under the box, and these are the ones he means.
    pub quote: Quote,
    /// They are not in the file any more.
    pub gone: bool,
    /// The comment whose text this is to become; a new one without.
    pub note: Option<String>,
    pub text: String,
    /// The box is open; else one line says that something is not saved.
    pub open: bool,
    /// The text that went to the core, until it is known whether that was saved. He may have gone on writing since.
    pub sent: Option<String>,
    /// The connection ended before the core said so: its comments will tell.
    pub cut_off: bool,
    /// He saved once more since: what is in the box goes as soon as the first is known.
    pub again: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    /// A comment by the core's id.
    Note(String),
    /// A [`Writing`] by its id.
    Writing(u32),
}

/// Why a comment does not stand under its lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Apart {
    /// They are there and not shown.
    Hidden,
    /// They are gone or read otherwise now.
    Outdated,
    /// They are of a state of the file that is not compared here.
    Elsewhere,
}

/// A comment in a file of the code view.
#[derive(Clone, Debug, PartialEq)]
pub struct Remark {
    pub item: Item,
    /// The line it stands under, or why it stands at the top of the file.
    pub under: Result<(Side, u32), Apart>,
    /// Logical px, once the window measured it.
    pub height: Option<f32>,
}

/// A state of a file that one of the two sides of a comparison shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Files,
    Index,
    Commit,
    Base,
}

/// Whether lines of `group` and `side` are those of the file as it is in the folder.
pub(super) fn of_the_file(anchor: &Anchor) -> bool {
    state(anchor.group, anchor.side) == State::Files
}

fn state(group: ChangeGroup, side: Side) -> State {
    match (group, side) {
        (ChangeGroup::Unstaged | ChangeGroup::Branch, Side::New) => State::Files,
        (ChangeGroup::Unstaged, Side::Old) | (ChangeGroup::Staged, Side::New) => State::Index,
        (ChangeGroup::Staged, Side::Old) => State::Commit,
        (ChangeGroup::Branch, Side::Old) => State::Base,
    }
}

/// Whether two states of a file are the same because nothing changed between them. `groups` are those the file has
/// changes in, where the index and the last commit are compared.
fn alike(a: State, b: State, groups: Option<&[ChangeGroup]>) -> bool {
    let changed = |group| groups.is_none_or(|groups| groups.contains(&group));
    let (staged, unstaged) = (changed(ChangeGroup::Staged), changed(ChangeGroup::Unstaged));
    let either = |x, y| (a, b) == (x, y) || (b, a) == (x, y);
    a == b
        || !unstaged && either(State::Files, State::Index)
        || !staged && either(State::Index, State::Commit)
        || !staged && !unstaged && either(State::Files, State::Commit)
}

pub fn side(side: notes::Side) -> Side {
    match side {
        notes::Side::Old => Side::Old,
        notes::Side::New => Side::New,
    }
}

/// What the comments are placed in.
pub struct Shown<'a> {
    pub key: &'a Key,
    pub doc: Option<&'a Doc>,
    pub against: &'a Against,
    /// The groups the file has changes in, where they are known.
    pub groups: Option<&'a [ChangeGroup]>,
}

#[derive(Clone, Debug, Default)]
pub struct Comments {
    notes: Vec<PlacedNote>,
    writings: Vec<Writing>,
    /// Comments he folded or unfolded, with the state they had then: a new one counts afresh.
    turned: HashMap<String, NoteState>,
    /// The comment gone to.
    current: Option<Item>,
    /// No list is to be expected that tells whether a save arrived which the connection cut off.
    untold: bool,
    /// Changes with everything that may change which comments stand where.
    revision: u64,
}

impl Comments {
    pub fn notes(&self) -> &[PlacedNote] {
        &self.notes
    }

    pub fn note(&self, id: &str) -> Option<&PlacedNote> {
        self.notes.iter().find(|placed| placed.note.id == id)
    }

    pub fn writing(&self, id: u32) -> Option<&Writing> {
        self.writings.iter().find(|writing| writing.id == id)
    }

    /// The box that is open.
    pub fn open(&self) -> Option<&Writing> {
        self.writings.iter().find(|writing| writing.open)
    }

    pub(super) fn open_mut(&mut self) -> Option<&mut Writing> {
        self.revision += 1;
        self.writings.iter_mut().find(|writing| writing.open)
    }

    /// What he writes: nothing of where the comments stand follows from it.
    pub(super) fn set_text(&mut self, text: &str) {
        if let Some(writing) = self.writings.iter_mut().find(|writing| writing.open) {
            text.clone_into(&mut writing.text);
        }
    }

    /// The code of box `id` stood once in the file.
    pub(super) fn stood_alone(&mut self, id: u32) {
        if let Some(writing) = self.writings.iter_mut().find(|writing| writing.id == id) {
            writing.quote.alone = true;
        }
    }

    pub fn current(&self) -> Option<&Item> {
        self.current.as_ref()
    }

    pub(super) fn go(&mut self, item: Option<Item>) {
        self.current = item;
    }

    pub(super) fn revision(&self) -> u64 {
        self.revision
    }

    /// The files that have some.
    pub(super) fn paths(&self) -> impl Iterator<Item = &str> + '_ {
        let notes = self.notes.iter().map(|placed| placed.note.path.as_str());
        notes.chain(self.writings.iter().map(|writing| writing.anchor.path.as_str()))
    }

    pub fn is_empty(&self) -> bool {
        self.notes.is_empty() && self.writings.is_empty()
    }

    /// He wrote something that the core does not have, in the open box or in one he left.
    pub fn has_unsaved(&self) -> bool {
        self.writings.iter().any(|writing| !writing.text.trim().is_empty())
    }

    /// The core's comments are `notes` now. Returned are the boxes that are to be saved now ([`Writing::again`]).
    pub(super) fn set(&mut self, notes: Vec<PlacedNote>) -> Vec<u32> {
        let mut known: HashSet<String> = self.notes.drain(..).map(|placed| placed.note.id).collect();
        self.notes = notes;
        let ids: Vec<u32> = self.writings.iter().map(|writing| writing.id).collect();
        let mut again = Vec::new();
        for id in ids {
            let Some(writing) = self.writing(id).filter(|writing| writing.sent.is_some()) else {
                continue;
            };
            let next = match self.kept_of(writing, &known) {
                // It may be here before the answer that says so. A change waits for that: two may be on their way.
                Some(note) if writing.cut_off || writing.note.is_none() => {
                    known.insert(note.clone());
                    self.saved(id, &note)
                }
                None if writing.cut_off => self.unsaved(id),
                _ => false,
            };
            if next {
                again.push(id);
            }
        }
        self.turned.retain(|id, was| {
            self.notes
                .iter()
                .any(|placed| placed.note.id == *id && placed.note.state == *was)
        });
        if let Some(Item::Note(id)) = &self.current
            && self.note(id).is_none()
        {
            self.current = None;
        }
        self.revision += 1;
        again
    }

    /// The comment that the core made of what was sent from `writing`: a new one is none of `known`.
    fn kept_of(&self, writing: &Writing, known: &HashSet<String>) -> Option<String> {
        let made = |placed: &&PlacedNote| {
            let note = &placed.note;
            let of = match &writing.note {
                Some(id) => note.id == *id,
                None => note.path == writing.anchor.path && note.author == Author::User && !known.contains(&note.id),
            };
            of && Some(&note.text) == writing.sent.as_ref()
        };
        self.notes.iter().find(made).map(|placed| placed.note.id.clone())
    }

    /// What was sent from box `id` is the comment `note` now. The box is done with, unless he is in it or wrote more: then it
    /// changes that comment. Whether it is to be saved now.
    pub(super) fn saved(&mut self, id: u32, note: &str) -> bool {
        let Some(at) = self.writings.iter().position(|writing| writing.id == id) else {
            return false;
        };
        self.revision += 1;
        let writing = &mut self.writings[at];
        writing.cut_off = false;
        let sent = writing.sent.take();
        let again = std::mem::take(&mut writing.again);
        writing.note = Some(note.to_owned());
        let more = sent.as_deref() != Some(writing.text.trim());
        if !more && !writing.open {
            self.writings.remove(at);
            self.current = Some(Item::Note(note.to_owned()));
        }
        if let (Some(sent), Some(placed)) = (sent, self.notes.iter_mut().find(|placed| placed.note.id == note)) {
            placed.note.text = sent;
        }
        again && more
    }

    /// What was sent from box `id` was not saved. Whether it is to be sent as it is now.
    pub(super) fn unsaved(&mut self, id: u32) -> bool {
        let Some(writing) = self.writings.iter_mut().find(|writing| writing.id == id) else {
            return false;
        };
        (writing.sent, writing.cut_off) = (None, false);
        self.revision += 1;
        std::mem::take(&mut writing.again)
    }

    /// Box `id` closes and is to be saved: what goes to the core now, `None` while that does not know of the last time.
    pub(super) fn save(&mut self, id: u32) -> Option<Writing> {
        self.revision += 1;
        let writing = self.writings.iter_mut().find(|writing| writing.id == id)?;
        writing.open = false;
        let text = writing.text.trim();
        if let Some(sent) = &writing.sent {
            writing.again = sent != text;
            return None;
        }
        writing.sent = Some(text.to_owned());
        Some(writing.clone())
    }

    /// A comment the core just made of what was written.
    pub(super) fn add(&mut self, placed: PlacedNote) {
        self.notes.retain(|known| known.note.id != placed.note.id);
        self.current = Some(Item::Note(placed.note.id.clone()));
        self.notes.push(placed);
        self.revision += 1;
    }

    /// His, and no agent has it yet.
    pub fn is_draft(note: &Note) -> bool {
        note.author == Author::User && note.state == NoteState::Draft
    }

    /// Whether `note` is one line alone: what is dealt with, and his once an agent has it.
    pub fn folded(&self, note: &Note) -> bool {
        let done = match note.author {
            Author::User => note.state != NoteState::Draft,
            Author::Agent { .. } | Author::Command { .. } | Author::Unknown => note.state == NoteState::Done,
        };
        done != self.turned.contains_key(&note.id)
    }

    pub(super) fn turn(&mut self, id: &str) {
        let Some(state) = self.note(id).map(|placed| placed.note.state) else {
            return;
        };
        if self.turned.remove(id).is_none() {
            self.turned.insert(id.to_owned(), state);
        }
        self.current = Some(Item::Note(id.to_owned()));
    }

    /// His that no agent has yet.
    pub fn drafts(&self) -> usize {
        self.notes.iter().filter(|placed| Self::is_draft(&placed.note)).count()
    }

    fn waits(note: &Note) -> bool {
        match note.author {
            Author::User => note.state == NoteState::Draft,
            Author::Agent { .. } | Author::Command { .. } | Author::Unknown => note.state != NoteState::Done,
        }
    }

    /// Those that wait for him: his drafts and what an agent left that is not done.
    pub fn waiting(&self) -> usize {
        self.notes.iter().filter(|placed| Self::waits(&placed.note)).count()
    }

    /// The files with one that waits.
    pub fn files(&self) -> HashSet<&str> {
        let waits = self.notes.iter().filter(|placed| Self::waits(&placed.note));
        waits.map(|placed| placed.note.path.as_str()).collect()
    }

    /// The file `old` is `new` now, and what is written for it goes along.
    pub(super) fn renamed(&mut self, old: &str, new: &str) {
        let mut of = self
            .writings
            .iter_mut()
            .filter(|writing| writing.anchor.path == old)
            .peekable();
        if of.peek().is_some() {
            self.revision += 1;
        }
        of.for_each(|writing| new.clone_into(&mut writing.anchor.path));
    }

    pub(super) fn writings(&self) -> impl Iterator<Item = &Writing> + '_ {
        self.writings.iter()
    }

    /// The boxes go with their lines, whose places `now` has by the box's id: `None` as far as cannot be told. A comment
    /// being changed goes with the core's word for it.
    pub(super) fn follow(&mut self, now: Vec<(u32, Option<Now>)>) {
        for (id, now) in now {
            let Some(writing) = self.writings.iter_mut().find(|of| of.id == id && of.note.is_none()) else {
                continue;
            };
            match now {
                Some(Now::At((first, last), quote)) => {
                    (writing.anchor.first, writing.anchor.last) = (first, last);
                    writing.gone = false;
                    // Nothing is forgotten because less is shown.
                    let known = |quote: &Quote| quote.before.len() + quote.after.len();
                    if known(&quote) >= known(&writing.quote) {
                        let alone = writing.quote.alone;
                        writing.quote = quote;
                        writing.quote.alone |= alone;
                    }
                }
                Some(Now::Gone) => writing.gone = true,
                None => {}
            }
        }
    }

    // Writing.

    /// Opens the box for `anchor`, whose lines read `quote`, with what was left standing there; `note` is the comment to be changed.
    pub(super) fn write(&mut self, anchor: Anchor, quote: Quote, note: Option<&str>) -> u32 {
        self.close();
        self.revision += 1;
        let same = |writing: &&mut Writing| match note {
            Some(note) => writing.note.as_deref() == Some(note),
            None => writing.note.is_none() && writing.anchor == anchor && !writing.gone,
        };
        if let Some(writing) = self.writings.iter_mut().find(same) {
            writing.open = true;
            self.current = Some(Item::Writing(writing.id));
            return writing.id;
        }
        // The page has one field for all of them.
        let id = super::ask::unique() as u32;
        let text = note.and_then(|id| self.note(id)).map(|placed| placed.note.text.clone());
        self.writings.push(Writing {
            id,
            anchor,
            quote,
            gone: false,
            note: note.map(str::to_owned),
            text: text.unwrap_or_default(),
            open: true,
            sent: None,
            cut_off: false,
            again: false,
        });
        self.current = Some(Item::Writing(id));
        id
    }

    /// The box closes; its text stays while there is something of his in it.
    pub(super) fn close(&mut self) {
        let Some(writing) = self.open_mut() else { return };
        writing.open = false;
        let on_its_way = writing.sent.is_some();
        let (id, note, text) = (writing.id, writing.note.clone(), writing.text.trim().to_owned());
        let as_it_was = note
            .as_deref()
            .and_then(|note| self.note(note))
            .is_some_and(|placed| placed.note.text == text && !on_its_way);
        if text.is_empty() || as_it_was {
            self.drop_writing(id);
        }
        self.current = match note {
            Some(note) => Some(Item::Note(note)),
            None => self.writing(id).map(|_| Item::Writing(id)),
        };
    }

    pub(super) fn reopen(&mut self, id: u32) {
        self.close();
        self.revision += 1;
        if let Some(writing) = self.writings.iter_mut().find(|writing| writing.id == id) {
            writing.open = true;
            self.current = Some(Item::Writing(id));
        }
    }

    pub(super) fn drop_writing(&mut self, id: u32) {
        self.writings.retain(|writing| writing.id != id);
        if self.current == Some(Item::Writing(id)) {
            self.current = None;
        }
        self.revision += 1;
    }

    pub(super) fn set_untold(&mut self, untold: bool) {
        self.untold = untold;
    }

    /// Whether all of `writing` is on its way to the core, or goes there next, as far as is known.
    pub fn is_saving(&self, writing: &Writing) -> bool {
        let sent = writing.again || writing.sent.as_deref() == Some(writing.text.trim());
        sent && !(writing.cut_off && self.untold)
    }

    /// What was on its way is not answered any more.
    pub(super) fn dropped(&mut self) {
        for writing in &mut self.writings {
            writing.cut_off = writing.sent.is_some();
        }
    }

    /// Whether what is written could be saved: something is in it, and not too much.
    pub fn savable(writing: &Writing) -> bool {
        !writing.text.trim().is_empty() && writing.text.trim().len() <= notes::MAX_NOTE_TEXT
    }

    // Where they stand.

    /// The comments of the file `of`, those at its top first, `own` being whether it is the block of the file they belong to
    /// when it has several.
    pub fn remarks(&self, of: &Shown<'_>, own: impl Fn(ChangeGroup) -> bool) -> Vec<Remark> {
        let path = of.key.path();
        let mut remarks: Vec<Remark> = Vec::new();
        for placed in self.notes.iter().filter(|placed| placed.note.path == path) {
            let note = &placed.note;
            let written = self
                .writings
                .iter()
                .any(|writing| writing.note.as_deref() == Some(&note.id));
            if written || !own(note.group) {
                continue;
            }
            remarks.push(Remark {
                item: Item::Note(note.id.clone()),
                under: place(placed, of),
                height: None,
            });
        }
        for writing in self.writings.iter().filter(|writing| writing.anchor.path == path) {
            if !own(writing.anchor.group) {
                continue;
            }
            let kept = writing.note.as_deref().and_then(|note| self.note(note));
            let under = match kept {
                Some(placed) => place(placed, of),
                None if writing.gone => Err(Apart::Outdated),
                None => {
                    let Anchor {
                        group,
                        side,
                        first,
                        last,
                        ..
                    } = writing.anchor;
                    under(state(group, side), (first, last), of, |_, _| true)
                }
            };
            remarks.push(Remark {
                item: Item::Writing(writing.id),
                under,
                height: None,
            });
        }
        remarks
    }
}

/// Where the lines of a box are now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Now {
    /// With how they read there.
    At((u32, u32), Quote),
    Gone,
}

impl Writing {
    /// Where its lines are in `of`; `None` when those are not shown there.
    pub(super) fn now(&self, of: &Shown<'_>) -> Option<Now> {
        let Anchor {
            path,
            group,
            side,
            first,
            last,
        } = &self.anchor;
        if of.key.path() != path || self.quote.code.is_empty() {
            return None;
        }
        let side = side_of(state(*group, *side), of)?;
        let doc = of.doc?;
        let lines = doc.numbered(side);
        if let Some((first, last)) = self.quote.find(*first, *last, &lines) {
            return Some(Now::At((first, last), Quote::of(&lines, first, last, doc.is_whole())));
        }
        // Text he did not mean is shown there, or it is not in the file at all.
        let there = lines.get(*first as usize - 1).copied().flatten();
        (there.is_some() || doc.is_whole()).then_some(Now::Gone)
    }
}

/// The side of `of` that shows the lines of `state`.
fn side_of(of_state: State, of: &Shown<'_>) -> Option<Side> {
    let sides: &[(Side, State)] = &match of.key {
        Key::File(id) => [Side::New, Side::Old].map(|side| (side, state(id.group, side))),
        // The file itself has one side.
        Key::Plain(_) | Key::Endings(_) => [(Side::New, State::Files), (Side::New, State::Files)],
    };
    let shown = sides.iter().find(|(_, shown)| alike(of_state, *shown, of.groups));
    shown.map(|(side, _)| *side)
}

/// Where `placed` stands in `of`.
fn place(placed: &PlacedNote, of: &Shown<'_>) -> Result<(Side, u32), Apart> {
    let note = &placed.note;
    let same_base = note.group != ChangeGroup::Branch || side(note.side) == Side::New || note.against == *of.against;
    if !same_base {
        return Err(Apart::Elsewhere);
    }
    let Some(at) = placed.at else {
        return Err(Apart::Outdated);
    };
    // The diff may be older or newer than the place: under a line that reads otherwise it does not go.
    let reads = |number: u32, text: &str| {
        // A long range and a long line are kept in part.
        let Some(kept) = note.quote.code.get((number - at.0) as usize) else {
            return true;
        };
        let whole = kept.chars().count() < KEPT_CHARS;
        bare(kept).eq(bare(text).take(if whole { usize::MAX } else { bare(kept).count() }))
    };
    under(state(note.group, side(note.side)), at, of, reads)
}

fn bare(line: &str) -> impl Iterator<Item = char> + '_ {
    line.chars().filter(|c| !c.is_whitespace())
}

/// Under the last line of `at` that `of` shows, the lines being of `state`.
fn under(
    of_state: State,
    at: (u32, u32),
    of: &Shown<'_>,
    reads: impl Fn(u32, &str) -> bool,
) -> Result<(Side, u32), Apart> {
    let Some(side) = side_of(of_state, of) else {
        return Err(Apart::Elsewhere);
    };
    let Some(doc) = of.doc else { return Err(Apart::Hidden) };
    let line = doc.at(side, at.1).map(|line| (line, &doc.lines[line as usize]));
    let number = |line: &super::doc::Line| if side == Side::Old { line.old } else { line.new };
    match line {
        Some((index, line)) if number(line) >= at.0 && number(line) <= at.1 => {
            if reads(number(line), doc.text(index)) {
                Ok((side, number(line)))
            } else {
                Err(Apart::Hidden)
            }
        }
        _ => Err(Apart::Hidden),
    }
}

/// `Line 4`, `Lines 4–7`.
pub fn lines((first, last): (u32, u32)) -> String {
    if first == last {
        format!("Line {first}")
    } else {
        format!("Lines {first}–{last}")
    }
}

/// `Send 1 comment`, `Send 3 comments`.
pub fn send_label(drafts: usize) -> String {
    match drafts {
        1 => "Send 1 comment".to_owned(),
        _ => format!("Send {drafts} comments"),
    }
}

/// What goes into an agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// His drafts.
    Comments,
    /// The request to leave comments on the changes.
    Explain,
}

/// A row of the menu that chooses the agent and the time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Taker {
    pub terminal: TerminalId,
    pub title: String,
    /// Behind the name: its state, or when the message goes.
    pub told: &'static str,
    /// `None`: it takes none now.
    pub when: Option<SendWhen>,
}

/// How an agent of the worktree stands, for [`takers`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stands {
    Free,
    Works,
    Asks,
}

/// The rows for the agents `agents`: one that works has two, one that asks has a reason instead.
pub fn takers(agents: Vec<(TerminalId, String, Stands)>) -> Vec<Taker> {
    let rows = agents.into_iter().flat_map(|(terminal, title, stands)| {
        let row = |told, when| Taker {
            terminal: terminal.clone(),
            title: title.clone(),
            told,
            when,
        };
        match stands {
            Stands::Free => vec![row("Now", Some(SendWhen::Now))],
            Stands::Works => vec![
                row("Working · when it is done", Some(SendWhen::Idle)),
                row("Working · now", Some(SendWhen::Now)),
            ],
            Stands::Asks => vec![row("Waits for you", None)],
        }
    });
    let mut rows: Vec<Taker> = rows.collect();
    // The one chosen first is one that takes it.
    rows.sort_by_key(|row| row.when.is_none());
    rows
}

#[cfg(test)]
#[path = "comments_tests.rs"]
pub(crate) mod tests;
