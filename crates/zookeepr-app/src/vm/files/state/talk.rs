//! The comments of the worktree: asked for, written, sent, and gone through one after the other.

use zookeepr_proto::files::{Against, ChangeGroup};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::notes::{NoteState, SendWhen};

use super::{Files, Page};
use crate::vm::files::ask::{Ask, Call};
use crate::vm::files::block::Key;
use crate::vm::files::comments::{Anchor, Comments, Item, Message, Shown, Writing};
use crate::vm::files::reply::Reply;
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

    /// The core says that they changed.
    pub fn comments_changed(&mut self, now: u64) {
        self.want_comments(now);
    }

    /// Puts the comments under their lines, after either changed.
    pub(super) fn place_comments(&mut self) {
        let now = (self.comments.revision(), self.changes.revision(), self.file.revision());
        if self.placed == now {
            return;
        }
        self.placed = now;
        let groups = |path: &str| -> Vec<ChangeGroup> {
            let files = self.list.files().iter().filter(|file| file.path == path);
            files.map(|file| file.group).collect()
        };
        let comments = &self.comments;
        let against = &self.of.against;
        let committed = *against == Against::Commit;
        self.changes.set_remarks(|block| {
            let Key::File(id) = &block.key else { return Vec::new() };
            if comments.is_empty() {
                return Vec::new();
            }
            let groups = groups(&id.path);
            let shown = Shown {
                key: &block.key,
                doc: block.doc.as_deref(),
                against,
                groups: committed.then_some(&groups),
            };
            comments.remarks(&shown, |group| block_of(&groups, group) == Some(id.group))
        });
        self.file.set_remarks(|block| {
            let groups = groups(block.path());
            let shown = Shown {
                key: &block.key,
                doc: block.doc.as_deref(),
                against,
                groups: committed.then_some(&groups),
            };
            comments.remarks(&shown, |_| true)
        });
    }

    /// The box of the comment that was opened last is in sight.
    fn show_current(&mut self) {
        self.place_comments();
        let Some(item) = self.comments.current().cloned() else {
            return;
        };
        let Some(view) = self.view_mut() else { return };
        if let Some((at, row)) = view.find_remark(&item) {
            view.show_row(at, row);
        }
    }

    // Writing.

    /// Opens the box under the lines `anchor`.
    pub fn comment_on(&mut self, anchor: Anchor) {
        if self.commentable() {
            self.comments.write(anchor, None);
            self.show_current();
        }
    }

    /// Opens it for what is selected, else for the change gone to or the first line in sight; false without any.
    pub fn comment_here(&mut self) -> bool {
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
        if self.comments.open().is_some_and(|open| open.text != text)
            && let Some(open) = self.comments.open_mut()
        {
            text.clone_into(&mut open.text);
            self.show_current();
        }
    }

    /// The lines of the open box begin (`begin`) or end one line further down, or up.
    pub fn stretch(&mut self, begin: bool, down: bool) {
        let Some(open) = self.comments.open().filter(|open| open.note.is_none()) else {
            return;
        };
        let mut anchor = open.anchor.clone();
        let line = if begin { &mut anchor.first } else { &mut anchor.last };
        *line = if down { *line + 1 } else { line.saturating_sub(1).max(1) };
        let there = |view: &CodeView| {
            let of = |block: &&crate::vm::files::block::Block| block.path() == anchor.path;
            let mut docs = view.blocks.iter().filter(of).filter_map(|block| block.doc.as_ref());
            docs.any(|doc| doc.shows(anchor.side, anchor.first) && doc.shows(anchor.side, anchor.last))
        };
        if anchor.first <= anchor.last
            && self.view().is_some_and(there)
            && let Some(open) = self.comments.open_mut()
        {
            open.anchor = anchor;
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
        let Writing {
            id: of,
            anchor,
            note,
            text,
            ..
        } = open.clone();
        let text = text.trim().to_owned();
        if let Some(open) = self.comments.open_mut() {
            (open.saving, open.open) = (true, false);
        }
        self.ask(match note {
            Some(id) => Call::EditComment { of, id, text },
            None => Call::AddComment {
                of,
                against: match anchor.group {
                    ChangeGroup::Branch => self.of.against.clone(),
                    _ => Against::Commit,
                },
                anchor,
                text,
            },
        });
        true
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
                self.comments.write(anchor, Some(id));
            }
        }
        self.show_current();
    }

    /// The lines of the open box go on to `line`, on the same side of the same file; else a new box opens there.
    pub fn reach(&mut self, line: &Anchor) {
        let Some(open) = self.comments.open().filter(|open| open.note.is_none()) else {
            return self.comment_on(line.clone());
        };
        let of = &open.anchor;
        if (&of.path, of.group, of.side) != (&line.path, line.group, line.side) {
            return self.comment_on(line.clone());
        }
        let (first, last) = (of.first.min(line.first), line.last.max(of.first));
        if let Some(open) = self.comments.open_mut() {
            (open.anchor.first, open.anchor.last) = (first, last);
        }
        self.show_current();
    }

    /// `Enter` on a comment: his draft is changed, any other folds or unfolds.
    pub fn open_or_turn(&mut self, item: &Item) {
        let draft = |placed: &zookeepr_proto::notes::PlacedNote| {
            placed.note.author == zookeepr_proto::notes::Author::User && placed.note.state == NoteState::Draft
        };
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
        let own = |note: &zookeepr_proto::notes::Note| {
            note.author == zookeepr_proto::notes::Author::User && note.state == NoteState::Draft
        };
        match (item, note) {
            (Item::Note(id), Some(note)) if !own(note) => {
                if note.state != NoteState::Done {
                    self.mark(&id.clone());
                }
            }
            _ => self.remove(item),
        }
    }

    /// Done with a comment, or not after all.
    pub fn mark(&mut self, id: &str) {
        let Some(placed) = self.comments.note(id).filter(|_| self.live) else {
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
        self.place_comments();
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
        let Some(item) = next.cloned() else { return false };
        let there = self.view().is_some_and(|view| view.find_remark(&item).is_some());
        if !there {
            let Item::Note(id) = &item else { return false };
            let Some(placed) = self.comments.note(id) else {
                return false;
            };
            let (path, line) = (placed.note.path.clone(), placed.at.map(|at| at.0));
            self.open_file(&path, line, now);
        }
        self.comments.go(Some(item));
        self.show_current();
        true
    }

    // Into an agent.

    /// A message is on its way: it may wait for the end of the agent's turn.
    pub fn sending(&self) -> Option<&Message> {
        self.sending.as_ref().map(|(_, message)| message)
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
        self.sending = Some((serial, message));
    }

    /// The answers to what is asked here.
    pub(super) fn talked(&mut self, ask: &Ask, reply: Result<Reply, String>, now: u64) -> Option<String> {
        match (&ask.call, reply) {
            (Call::Comments, reply) => {
                let heard = self.commenting.answered(ask.serial, now);
                if let (super::Heard::Fresh { again }, reply) = (heard, reply) {
                    if let Ok(Reply::Comments(notes)) = reply {
                        self.comments.set(notes);
                    }
                    if again {
                        self.want_comments(now);
                    }
                }
                None
            }
            (Call::AddComment { of, .. }, Ok(Reply::Comment(placed))) => {
                self.comments.drop_writing(*of);
                self.comments.add(*placed);
                None
            }
            (Call::AddComment { of, .. } | Call::EditComment { of, .. }, reply) => {
                let why = reply.err();
                if why.is_none() {
                    let note = self.comments.writing(*of).and_then(|writing| writing.note.clone());
                    self.comments.drop_writing(*of);
                    self.comments.go(note.map(Item::Note));
                } else {
                    // What he wrote stays in the box.
                    self.comments.dropped();
                    self.comments.reopen(*of);
                }
                self.want_comments(now);
                why
            }
            (Call::Send { .. }, reply) => {
                self.sent(ask.serial);
                self.want_comments(now);
                reply.err()
            }
            (_, reply) => {
                self.want_comments(now);
                reply.err()
            }
        }
    }
}

#[cfg(test)]
#[path = "talk_tests.rs"]
mod tests;
