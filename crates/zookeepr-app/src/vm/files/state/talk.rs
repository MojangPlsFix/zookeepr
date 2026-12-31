//! The comments of the worktree: asked for, written, sent, and gone through one after the other.

use std::collections::{HashMap, HashSet};

use zookeepr_proto::files::{Against, ChangeGroup};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::notes::{NoteState, PlacedNote, SendWhen};
use zookeepr_proto::quote::Quote;

use super::{Files, Page};
use crate::vm::files::ask::{Ask, Call};
use crate::vm::files::block::{Block, Key};
use crate::vm::files::comments::{Anchor, Comments, Item, Message, Now, Shown, Writing, of_the_file};
use crate::vm::files::doc::Side;
use crate::vm::files::reply::{Content, Reply};
use crate::vm::files::view::CodeView;

/// The files comments are in, for a path that has several blocks: the one of the comment's own group; else, of what is not
/// staged where a file is as it stands now, else the first.
fn block_of(groups: &[ChangeGroup], group: ChangeGroup) -> Option<ChangeGroup> {
    let has = |group: ChangeGroup| groups.contains(&group).then_some(group);
    has(group)
        .or_else(|| has(ChangeGroup::Unstaged))
        .or_else(|| groups.first().copied())
}

impl Files {
    /// Whether comments can be made here.
    pub fn commentable(&self) -> bool {
        self.status.git && self.status.comments
    }

    pub(super) fn want_comments(&mut self, now: u64) {
        let shown = self.showing.list.is_some() || self.showing.page;
        if self.live && self.commentable() && shown && self.commenting.want() {
            let serial = self.ask(Call::Comments);
            self.commenting.sent(serial, now);
        }
    }

    /// One of them is another by now: what was read before that is not heard any more.
    fn read_anew(&mut self, now: u64) {
        self.commenting.replace();
        self.want_comments(now);
    }

    /// The core says that they changed.
    pub fn comments_changed(&mut self, now: u64) {
        self.want_comments(now);
    }

    /// The view of the files as they are written, which comments quote.
    fn code_view(&self) -> Option<&CodeView> {
        match self.page.as_ref()? {
            Page::File(_) => Some(&self.file),
            Page::Changes => Some(&self.changes),
        }
    }

    /// Puts the comments under their lines, after either changed.
    pub(super) fn place_comments(&mut self) {
        let now = (
            self.comments.revision(),
            self.changes.revision(),
            self.file.revision(),
            self.page == Some(Page::Changes),
        );
        if self.placed == now {
            return;
        }
        self.placed = now;
        self.follow_lines();
        // Of thousands of files a few have comments.
        let commented: HashSet<&str> = self.comments.paths().collect();
        let waiting = self.comments.files();
        self.changes.set_commented(waiting.iter().copied());
        let mut of_path: HashMap<&str, Vec<ChangeGroup>> = HashMap::new();
        for file in self.list.files() {
            if commented.contains(file.path.as_str()) {
                of_path.entry(&file.path).or_default().push(file.group);
            }
        }
        let groups = |path: &str| of_path.get(path).map_or(&[][..], Vec::as_slice);
        let comments = &self.comments;
        let against = &self.of.against;
        let committed = *against == Against::Commit;
        self.changes.set_remarks(|block| {
            let Key::File(id) = &block.key else { return Vec::new() };
            if !commented.contains(id.path.as_str()) {
                return Vec::new();
            }
            let groups = groups(&id.path);
            let shown = Shown {
                key: &block.key,
                doc: block.doc.as_deref(),
                against,
                groups: committed.then_some(groups),
            };
            comments.remarks(&shown, |group| block_of(groups, group) == Some(id.group))
        });
        self.file.set_remarks(|block| {
            let groups = groups(block.path());
            let shown = Shown {
                key: &block.key,
                doc: block.doc.as_deref(),
                against,
                groups: committed.then_some(groups),
            };
            comments.remarks(&shown, |_| true)
        });
        self.colour_remarks();
    }

    /// The boxes go with their lines in what he looks at.
    fn follow_lines(&mut self) {
        let Some(view) = self.code_view().filter(|_| !self.comments.is_empty()) else {
            return;
        };
        let committed = self.of.against == Against::Commit;
        let now = |writing: &Writing| {
            let path = &writing.anchor.path;
            let files = self.list.files().iter().filter(|file| file.path == *path);
            let groups: Vec<ChangeGroup> = files.map(|file| file.group).collect();
            let own = |block: &&Block| match &block.key {
                Key::File(id) => id.path == *path && block_of(&groups, writing.anchor.group) == Some(id.group),
                Key::Plain(_) | Key::Endings(_) => block.path() == path,
            };
            let block = view.blocks.iter().find(own)?;
            // There is no such file any more.
            if matches!(block.key, Key::Plain(_)) && block.say.is_some() {
                return Some(Now::Gone);
            }
            writing.now(&Shown {
                key: &block.key,
                doc: block.doc.as_deref(),
                against: &self.of.against,
                groups: committed.then_some(&groups),
            })
        };
        let found: Vec<(u32, Option<Now>)> = self.comments.writings().map(|of| (of.id, now(of))).collect();
        self.comments.follow(found);
    }

    /// How the lines `anchor` read in what he looks at, `None` when its ends are not both shown.
    fn quoted(&self, anchor: &Anchor) -> Option<Quote> {
        let of = |block: &&Block| {
            let group = block.id().map_or(ChangeGroup::Unstaged, |id| id.group);
            block.path() == anchor.path && group == anchor.group
        };
        let doc = self.code_view()?.blocks.iter().find(of)?.doc.as_ref()?;
        let shown = doc.shows(anchor.side, anchor.first) && doc.shows(anchor.side, anchor.last);
        shown.then(|| Quote::of(&doc.numbered(anchor.side), anchor.first, anchor.last, doc.is_whole()))
    }

    /// The box of the comment that was opened last is in sight.
    fn show_current(&mut self) {
        self.place_comments();
        let Some(item) = self.comments.current().cloned() else {
            return;
        };
        self.name_line(false);
        let Some(view) = self.view_mut() else { return };
        view.open_for(&item);
        if let Some((at, row)) = view.find_remark(&item) {
            view.show_row(at, row);
        }
    }

    // Writing.

    /// Opens the box under the lines `anchor`.
    pub fn comment_on(&mut self, anchor: Anchor) {
        if self.commentable() {
            let quote = self.quoted(&anchor).unwrap_or_default();
            self.comments.write(anchor, quote, None);
            self.ask_alone();
            self.show_current();
        }
    }

    /// Opens it for what is selected, else for the change gone to or the first line in sight; false without any.
    pub fn comment_here(&mut self) -> bool {
        if self.commentable() {
            self.name_line(true);
        }
        let anchor = self.view().and_then(CodeView::commented).filter(|_| self.commentable());
        let Some(anchor) = anchor else { return false };
        if let Some(view) = self.view_mut() {
            view.deselect();
        }
        self.comment_on(anchor);
        true
    }

    /// What stands in the open box.
    pub fn write(&mut self, text: &str) {
        if self.comments.open().is_some_and(|open| open.text != text) {
            self.comments.set_text(text);
            self.show_current();
        }
    }

    /// The lines of the open box begin (`begin`) or end one line further down, or up.
    pub fn stretch(&mut self, begin: bool, down: bool) {
        let Some(open) = self.comments.open().filter(|open| open.note.is_none() && !open.gone) else {
            return;
        };
        let mut anchor = open.anchor.clone();
        let line = if begin { &mut anchor.first } else { &mut anchor.last };
        *line = if down { *line + 1 } else { line.saturating_sub(1).max(1) };
        if anchor.first <= anchor.last
            && let Some(quote) = self.quoted(&anchor)
            && let Some(open) = self.comments.open_mut()
        {
            (open.anchor, open.quote) = (anchor, quote);
            self.ask_alone();
        }
    }

    /// A comparison shows a part of the file, and whether the code of the open box stands in it once decides how far it can
    /// be followed: the file is read for that, now, before it changes.
    fn ask_alone(&mut self) {
        let of = |open: &&Writing| self.live && !open.quote.alone && of_the_file(&open.anchor);
        if let Some(open) = self.comments.open().filter(of) {
            let (of, path) = (open.id, open.anchor.path.clone());
            self.ask(Call::Stands { of, path });
        }
    }

    /// The open box is where he can see it. Its file may have left the comparison, as by a commit: then its own page opens.
    pub(super) fn keep_box(&mut self, now: u64) {
        self.place_comments();
        let Some(open) = self.comments.open().filter(|_| self.page == Some(Page::Changes)) else {
            return;
        };
        if !self.changes.holds(&Item::Writing(open.id))
            && !self.list.files().iter().any(|file| file.path == open.anchor.path)
        {
            let (path, line) = (open.anchor.path.clone(), open.anchor.first);
            self.open_file(&path, Some(line), now);
        }
    }

    /// The box closes; what is in it stays there, not saved.
    pub fn close_writing(&mut self) {
        self.comments.close();
    }

    /// Makes a comment of what is in the open box; false when there is nothing to make one of.
    pub fn save_writing(&mut self) -> bool {
        let Some(open) = self.comments.open().filter(|open| self.live && Comments::savable(open)) else {
            return false;
        };
        let id = open.id;
        self.save_box(id);
        true
    }

    fn save_box(&mut self, of: u32) {
        let Some(writing) = self.comments.save(of) else { return };
        let Writing {
            anchor,
            quote,
            note,
            sent: Some(text),
            ..
        } = writing
        else {
            return;
        };
        self.ask(match note {
            Some(id) => Call::EditComment { of, id, text },
            None => Call::AddComment {
                of,
                against: match anchor.group {
                    ChangeGroup::Branch => self.of.against.clone(),
                    _ => Against::Commit,
                },
                anchor,
                quote,
                text,
            },
        });
    }

    /// Opens the box with the text of `item`: a comment of his, or one not saved yet.
    pub fn edit(&mut self, item: &Item) {
        match item {
            Item::Writing(id) => self.comments.reopen(*id),
            Item::Note(id) => {
                let Some(placed) = self.comments.note(id) else { return };
                if !matches!(placed.note.author, zookeepr_proto::notes::Author::User) {
                    return;
                }
                let note = &placed.note;
                let (first, last) = placed.at.unwrap_or((note.first, note.last));
                let anchor = Anchor {
                    path: note.path.clone(),
                    group: note.group,
                    side: crate::vm::files::comments::side(note.side),
                    first,
                    last,
                };
                let quote = note.quote.clone();
                let id = id.clone();
                self.comments.write(anchor, quote, Some(&id));
            }
        }
        self.show_current();
    }

    /// The lines of the open box go on to `line`, on the same side of the same file; else a new box opens there.
    pub fn reach(&mut self, line: &Anchor) {
        let Some(open) = self.comments.open().filter(|open| open.note.is_none() && !open.gone) else {
            return self.comment_on(line.clone());
        };
        let of = &open.anchor;
        if (&of.path, of.group, of.side) != (&line.path, line.group, line.side) {
            return self.comment_on(line.clone());
        }
        let anchor = Anchor {
            first: of.first.min(line.first),
            last: line.last.max(of.first),
            ..of.clone()
        };
        if let Some(quote) = self.quoted(&anchor)
            && let Some(open) = self.comments.open_mut()
        {
            (open.anchor, open.quote) = (anchor, quote);
            self.ask_alone();
        }
        self.show_current();
    }

    /// `Enter` on a comment: his draft is changed, any other folds or unfolds.
    pub fn open_or_turn(&mut self, item: &Item) {
        let draft = |placed: &zookeepr_proto::notes::PlacedNote| Comments::is_draft(&placed.note);
        match item {
            Item::Note(id) if !self.comments.note(id).is_some_and(draft) => self.turn(id),
            _ => self.edit(item),
        }
    }

    pub fn remove(&mut self, item: &Item) {
        match item {
            Item::Writing(id) => self.comments.drop_writing(*id),
            Item::Note(id) if self.live => {
                self.ask(Call::RemoveComment(id.clone()));
            }
            Item::Note(_) => {}
        }
    }

    /// `Delete` on a comment, which asks nothing: only his own that nobody has read yet goes, any other is done with.
    pub fn put_away(&mut self, item: &Item) {
        let note = match item {
            Item::Note(id) => self.comments.note(id).map(|placed| &placed.note),
            Item::Writing(_) => None,
        };
        match (item, note) {
            (Item::Note(id), Some(note)) if !Comments::is_draft(note) => {
                if note.state != NoteState::Done {
                    self.mark(&id.clone());
                }
            }
            _ => self.remove(item),
        }
    }

    /// Done with a comment, or not after all. A draft of his is nobody's yet: it is removed instead.
    pub fn mark(&mut self, id: &str) {
        let placed = self.comments.note(id).filter(|_| self.live);
        let Some(placed) = placed.filter(|placed| !Comments::is_draft(&placed.note)) else {
            return;
        };
        let state = match placed.note.state {
            NoteState::Done => NoteState::Sent,
            NoteState::Draft | NoteState::Sent => NoteState::Done,
        };
        self.ask(Call::MarkComment(id.to_owned(), state));
    }

    /// A comment is one line, or whole.
    pub fn turn(&mut self, id: &str) {
        self.comments.turn(id);
    }

    pub fn go_to(&mut self, item: Item) {
        self.comments.go(Some(item));
    }

    // One after the other.

    /// Goes to the next comment that is not folded, or the one before. In the changes those come in the order they stand
    /// in, then the ones in files that are not among them, which are opened. False without any.
    pub fn step_comment(&mut self, forward: bool, now: u64) -> bool {
        self.place_comments();
        let mut all: Vec<Item> = Vec::new();
        let unfolded = |item: &Item| match item {
            Item::Writing(_) => true,
            Item::Note(id) => self
                .comments
                .note(id)
                .is_some_and(|placed| !self.comments.folded(&placed.note)),
        };
        if self.page == Some(Page::Changes) {
            all.extend(self.changes.remarks().map(|remark| remark.item.clone()));
        }
        for placed in self.comments.notes() {
            let item = Item::Note(placed.note.id.clone());
            if !all.contains(&item) {
                all.push(item);
            }
        }
        for writing in self.comments.writings() {
            let item = Item::Writing(writing.id);
            // A comment that is being changed is the comment.
            if writing.note.is_none() && !all.contains(&item) {
                all.push(item);
            }
        }
        all.retain(unfolded);
        let here = self
            .comments
            .current()
            .and_then(|current| all.iter().position(|item| item == current));
        let next = match (here, forward) {
            (Some(at), true) => all.get(at + 1),
            (Some(at), false) => at.checked_sub(1).and_then(|at| all.get(at)),
            (None, true) => all.first(),
            (None, false) => all.last(),
        };
        // The one gone to last may have left the page.
        let left = |item: &&Item| self.view().is_none_or(|view| !view.holds(item));
        let next = next.or_else(|| all.get(here?).filter(left));
        let Some(item) = next.cloned() else {
            // The last one may be out of sight.
            let before = self.view().map(CodeView::position);
            self.show_current();
            return here.is_some() && self.view().map(CodeView::position) != before;
        };
        let there = self.view().is_some_and(|view| view.holds(&item));
        if !there {
            let place = match &item {
                Item::Note(id) => (self.comments.note(id)).map(|of| (of.note.path.clone(), of.at.map(|at| at.0))),
                Item::Writing(id) => {
                    (self.comments.writing(*id)).map(|of| (of.anchor.path.clone(), Some(of.anchor.first)))
                }
            };
            let Some((path, line)) = place else { return false };
            self.open_file(&path, line, now);
        }
        self.comments.go(Some(item));
        self.show_current();
        true
    }

    // Into an agent.

    /// A message is on its way: it may wait for the end of the agent's turn.
    pub fn sending(&self) -> Option<&Message> {
        self.sending.as_ref().map(|(_, message, _)| message)
    }

    pub fn send(&mut self, message: Message, terminal: TerminalId, when: SendWhen) {
        if !self.live || self.sending.is_some() {
            return;
        }
        let serial = self.ask(Call::Send {
            message: message.clone(),
            terminal,
            when,
            against: self.of.against.clone(),
        });
        self.sending = Some((serial, message, when));
    }

    /// The core is gone with what was on its way; whether that was a message still waiting for the end of the agent's turn.
    pub fn lose_message(&mut self) -> bool {
        let waited = matches!(self.sending, Some((_, _, SendWhen::Idle)));
        self.lose_asked();
        waited
    }

    /// The core made a comment of box `of`, or changed one, or refused to; what he wrote since goes there next, or stays.
    fn saved(&mut self, of: u32, reply: Result<Option<PlacedNote>, String>) -> Option<String> {
        match reply {
            Ok(made) => {
                let changed = self.comments.writing(of).and_then(|writing| writing.note.clone());
                let note = match made {
                    // A list had it before: that was the answer.
                    Some(made) if self.comments.note(&made.note.id).is_some() => return None,
                    Some(made) => {
                        let id = made.note.id.clone();
                        self.comments.add(made);
                        Some(id)
                    }
                    None => changed,
                };
                if note.is_some_and(|note| self.comments.saved(of, &note)) {
                    self.save_box(of);
                }
                None
            }
            Err(why) => {
                // He reads why before it goes there once more.
                self.comments.unsaved(of);
                Some(why)
            }
        }
    }

    /// The answer to `ask` came while he looks at another worktree: what of it is not read anew when he comes back. What
    /// that asks for is in [`Files::take_asks`].
    pub fn answer_away(&mut self, ask: &Ask, reply: Result<Reply, String>) {
        match (&ask.call, reply) {
            (Call::Send { .. }, _) => self.sent(ask.serial),
            (Call::Stage { part, .. }, reply) => self.staged(part.as_ref(), reply.is_ok()),
            (Call::AddComment { of, .. } | Call::EditComment { of, .. }, reply) => {
                self.saved(*of, reply.map(Reply::comment));
            }
            _ => {}
        }
    }

    /// The answers to what is asked here.
    pub(super) fn talked(&mut self, ask: &Ask, reply: Result<Reply, String>, now: u64) -> Option<String> {
        match (&ask.call, reply) {
            (Call::Comments, reply) => {
                let heard = self.commenting.answered(ask.serial, now);
                if let (super::Heard::Fresh { again }, reply) = (heard, reply) {
                    // One that is refused decides nothing, and he is not to wait for the next.
                    self.comments.set_untold(reply.is_err());
                    if let Ok(Reply::Comments(notes)) = reply {
                        for of in self.comments.set(notes) {
                            self.save_box(of);
                        }
                    }
                    if again {
                        self.want_comments(now);
                    }
                }
                None
            }
            (Call::AddComment { of, anchor, .. }, Ok(Reply::Comment(placed))) => {
                // Its lines are elsewhere than on the screen: that is old.
                let moved = placed.at != Some((anchor.first, anchor.last));
                self.saved(*of, Ok(Some(*placed)));
                // A list that is on its way does not have it.
                if self.commenting.waits() {
                    self.read_anew(now);
                }
                if moved {
                    self.refresh(now);
                }
                None
            }
            (Call::AddComment { of, .. } | Call::EditComment { of, .. }, reply) => {
                let why = self.saved(*of, reply.map(Reply::comment));
                // What he wrote stays in the box, which opens again unless he writes in another one.
                if why.is_some() && self.comments.open().is_none() && self.comments.writing(*of).is_some() {
                    self.comments.reopen(*of);
                }
                self.read_anew(now);
                why
            }
            (Call::Stands { of, .. }, reply) => {
                if let (Ok(Reply::Read(Content::Text(doc))), Some(writing)) = (reply, self.comments.writing(*of)) {
                    let (lines, at) = (doc.numbered(Side::New), &writing.anchor);
                    let there = Quote::of(&lines, at.first, at.last, doc.is_whole());
                    let same = there.code == writing.quote.code;
                    if there.alone && same && writing.quote.is_whole(at.first, at.last, &lines) {
                        self.comments.stood_alone(*of);
                    }
                }
                None
            }
            (Call::Send { .. }, reply) => {
                self.sent(ask.serial);
                self.want_comments(now);
                reply.err()
            }
            (_, reply) => {
                self.read_anew(now);
                reply.err()
            }
        }
    }
}

#[cfg(test)]
#[path = "talk_tests.rs"]
mod tests;
