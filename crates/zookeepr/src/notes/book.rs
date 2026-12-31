//! The notes of an environment's worktrees, `notes.json`: how many are kept, and who may change which. The user, who
//! writes through the app, may change any; a command, an agent's or another, edits and removes its own only, and marks
//! the user's `done`. Pure.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::notes::{Author, MAX_NOTE_TEXT, Note, NoteState};
use zookeepr_proto::statefile::{Schema, StateFile};

use super::message::clean;

/// The most notes one worktree has: the oldest that is done gives way to a new one.
pub const MAX_NOTES: usize = 200;

/// The versioning contract of `notes.json` (no history yet).
pub const SCHEMA: Schema = Schema::new(StateFile::Notes.version());

/// The bytes of `notes.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Book {
    pub version: u32,
    /// The number of the last id given out.
    pub last: u64,
    /// By worktree id, each in the order they were made.
    #[serde(default)]
    pub worktrees: BTreeMap<String, Vec<Note>>,
}

impl Default for Book {
    fn default() -> Self {
        Book {
            version: SCHEMA.current,
            last: 0,
            worktrees: BTreeMap::new(),
        }
    }
}

/// A note's text as it is kept: without what a terminal or a screen would act on, not empty, within the bound.
///
/// # Errors
/// `bad_request`.
pub fn text(text: &str) -> Result<String, ErrorBody> {
    let text = clean(text);
    let text = text.trim();
    if text.is_empty() {
        return Err(ErrorBody::bad_request("the comment is empty"));
    }
    if text.len() > MAX_NOTE_TEXT {
        return Err(ErrorBody::bad_request(format!(
            "a comment has at most {MAX_NOTE_TEXT} bytes"
        )));
    }
    Ok(text.to_owned())
}

fn not_yours(what: &str) -> ErrorBody {
    ErrorBody::new(ErrorCode::Conflict, format!("a command {what}"))
}

/// Whether `by` wrote `note`.
fn wrote(by: &Author, note: &Note) -> bool {
    match (by, &note.author) {
        (Author::Agent { terminal: a, .. }, Author::Agent { terminal: b, .. }) => a == b,
        (Author::Command { terminal: a }, Author::Command { terminal: b }) => a == b,
        _ => false,
    }
}

impl Book {
    #[must_use]
    pub fn of(&self, worktree: &str) -> &[Note] {
        self.worktrees.get(worktree).map_or(&[], Vec::as_slice)
    }

    /// Keeps `note` under a new id and returns it.
    ///
    /// # Errors
    /// `bad_request` when the worktree is full of notes that are not done.
    pub fn add(&mut self, worktree: &str, mut note: Note) -> Result<Note, ErrorBody> {
        let notes = self.worktrees.entry(worktree.to_owned()).or_default();
        if notes.len() >= MAX_NOTES {
            let Some(done) = notes.iter().position(|note| note.state == NoteState::Done) else {
                return Err(ErrorBody::bad_request(format!(
                    "this worktree has {MAX_NOTES} comments: remove some first"
                )));
            };
            notes.remove(done);
        }
        self.last += 1;
        note.id = format!("n{}", self.last);
        notes.push(note.clone());
        Ok(note)
    }

    /// The notes of a worktree that is in the list again, with their ids.
    pub fn put_back(&mut self, worktree: &str, notes: Vec<Note>) {
        self.worktrees
            .entry(worktree.to_owned())
            .or_default()
            .splice(..0, notes);
    }

    fn at(&mut self, worktree: &str, id: &str) -> Result<(&mut Vec<Note>, usize), ErrorBody> {
        let notes = self.worktrees.get_mut(worktree);
        notes
            .and_then(|notes| notes.iter().position(|note| note.id == id).map(|at| (notes, at)))
            .ok_or_else(|| ErrorBody::bad_request(format!("this worktree has no comment {id}")))
    }

    /// # Errors
    /// An unknown id, or an agent with a note that is not its own.
    pub fn edit(&mut self, worktree: &str, id: &str, new: String, by: &Author) -> Result<(), ErrorBody> {
        let (notes, at) = self.at(worktree, id)?;
        if *by != Author::User && !wrote(by, &notes[at]) {
            return Err(not_yours("edits its own comments only"));
        }
        notes[at].text = new;
        Ok(())
    }

    /// # Errors
    /// As [`Book::edit`].
    pub fn remove(&mut self, worktree: &str, id: &str, by: &Author) -> Result<(), ErrorBody> {
        let (notes, at) = self.at(worktree, id)?;
        if *by != Author::User && !wrote(by, &notes[at]) {
            return Err(not_yours("removes its own comments only; it can mark the user's done"));
        }
        notes.remove(at);
        Ok(())
    }

    /// # Errors
    /// An unknown id, or an agent with another state than `done` for a note that is not its own, or with another
    /// agent's note.
    pub fn mark(&mut self, worktree: &str, id: &str, state: NoteState, by: &Author) -> Result<(), ErrorBody> {
        let (notes, at) = self.at(worktree, id)?;
        let note = &mut notes[at];
        let users = note.author == Author::User && state == NoteState::Done;
        if *by != Author::User && !wrote(by, note) && !users {
            return Err(not_yours("only marks the user's comments done"));
        }
        note.state = state;
        Ok(())
    }

    /// The drafts of `delivered` (id and text) are sent; one the user changed meanwhile stays a draft. Returns the ids.
    pub fn sent(&mut self, worktree: &str, delivered: &[(String, String)]) -> Vec<String> {
        let mut sent = Vec::new();
        for note in self.worktrees.get_mut(worktree).into_iter().flatten() {
            let same = delivered.iter().any(|(id, text)| note.id == *id && note.text == *text);
            if same && note.state == NoteState::Draft {
                note.state = NoteState::Sent;
                sent.push(note.id.clone());
            }
        }
        sent
    }

    /// The worktree is gone, its notes with it. Whether it had any.
    pub fn forget(&mut self, worktree: &str) -> bool {
        self.worktrees.remove(worktree).is_some()
    }
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::files::{Against, ChangeGroup};
    use zookeepr_proto::ids::TerminalId;
    use zookeepr_proto::notes::Side;
    use zookeepr_proto::quote::Quote;

    use super::*;

    fn agent(terminal: &str) -> Author {
        Author::Agent {
            terminal: terminal.parse::<TerminalId>().unwrap(),
            harness: "claude".into(),
        }
    }

    fn note(author: Author, words: &str) -> Note {
        Note {
            id: String::new(),
            path: "a".into(),
            old_path: None,
            group: ChangeGroup::Unstaged,
            against: Against::Commit,
            side: Side::New,
            first: 1,
            last: 1,
            quote: Quote {
                code: vec!["x".into()],
                ..Quote::default()
            },
            text: words.into(),
            author,
            created_ms: 0,
            state: NoteState::Draft,
        }
    }

    /// AC-PROJ-42
    #[test]
    fn notes_that_come_back_are_the_ones_that_went() {
        let mut book = Book::default();
        let gone: Vec<Note> = ["a", "b"]
            .map(|words| book.add("w", note(Author::User, words)).unwrap())
            .into();
        book.forget("w");
        let new = book.add("w", note(Author::User, "c")).unwrap();
        book.put_back("w", gone.clone());
        assert_eq!(book.of("w"), [&gone[..], &[new]].concat());
    }

    #[test]
    fn an_agent_changes_its_own_and_marks_the_users_done() {
        let mut book = Book::default();
        let users = book.add("w", note(Author::User, "u")).unwrap().id;
        let mine = book.add("w", note(agent("t_1"), "m")).unwrap().id;
        let other = book.add("w", note(agent("t_2"), "o")).unwrap().id;
        let me = agent("t_1");
        for id in [&users, &other] {
            assert!(book.edit("w", id, "changed".into(), &me).is_err(), "{id}");
            assert!(book.remove("w", id, &me).is_err(), "{id}");
            assert!(book.mark("w", id, NoteState::Sent, &me).is_err(), "{id}");
        }
        assert!(book.mark("w", &other, NoteState::Done, &me).is_err());
        book.mark("w", &users, NoteState::Done, &me).unwrap();
        book.edit("w", &mine, "new".into(), &me).unwrap();
        book.remove("w", &mine, &me).unwrap();
        book.remove("w", &other, &Author::User).unwrap();
        let left: Vec<_> = book
            .of("w")
            .iter()
            .map(|note| (note.text.as_str(), note.state))
            .collect();
        assert_eq!(left, [("u", NoteState::Done)]);
        assert!(book.forget("w") && !book.forget("w"));
    }

    #[test]
    fn a_command_that_is_no_agent_is_not_the_user() {
        let mut book = Book::default();
        let users = book.add("w", note(Author::User, "u")).unwrap().id;
        let shell = Author::Command {
            terminal: Some("t_1".parse().unwrap()),
        };
        let mine = book.add("w", note(shell.clone(), "c")).unwrap().id;
        assert!(book.edit("w", &users, "planted".into(), &shell).is_err());
        assert!(book.remove("w", &users, &shell).is_err());
        assert!(book.remove("w", &mine, &Author::Command { terminal: None }).is_err());
        assert!(book.remove("w", &mine, &agent("t_1")).is_err());
        book.remove("w", &mine, &shell).unwrap();
    }

    #[test]
    fn only_what_was_delivered_unchanged_is_sent() {
        let mut book = Book::default();
        let a = book.add("w", note(Author::User, "a")).unwrap().id;
        let b = book.add("w", note(Author::User, "b")).unwrap().id;
        book.edit("w", &b, "b, edited while it was on its way".into(), &Author::User)
            .unwrap();
        let delivered = [(a.clone(), "a".to_owned()), (b, "b".to_owned())];
        assert_eq!(book.sent("w", &delivered), [a]);
        assert_eq!(book.of("w")[1].state, NoteState::Draft);
    }

    #[test]
    fn the_oldest_done_note_gives_way_and_ids_are_not_reused() {
        let mut book = Book::default();
        for _ in 0..MAX_NOTES {
            book.add("w", note(Author::User, "x")).unwrap();
        }
        assert!(book.add("w", note(Author::User, "y")).is_err());
        book.mark("w", "n7", NoteState::Done, &Author::User).unwrap();
        assert_eq!(
            book.add("w", note(Author::User, "y")).unwrap().id,
            format!("n{}", MAX_NOTES + 1)
        );
        assert_eq!(book.of("w").len(), MAX_NOTES);
        assert!(!book.of("w").iter().any(|note| note.id == "n7"));
    }

    #[test]
    fn text_is_cleaned_and_bounded() {
        assert_eq!(text(" a\x1b[31mb\x07\n").unwrap(), "ab");
        assert!(text(" \n ").is_err());
        assert!(text(&"x".repeat(MAX_NOTE_TEXT)).is_ok());
        assert!(text(&"x".repeat(MAX_NOTE_TEXT + 1)).is_err());
    }
}
