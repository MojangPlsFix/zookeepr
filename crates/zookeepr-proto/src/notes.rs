//! Notes on the changes of a worktree, in both directions (DECISIONS "Files and changes"): the user's for an agent, an
//! agent's for the user. The core keeps them with the worktree and sends the user's drafts; the app draws them. After
//! every change it sends the event `notes` to the apps. A core that has them lists [`CHANGES_NOTES`] in its features.

use serde::{Deserialize, Serialize};

use crate::files::{Against, ChangeGroup};
use crate::ids::TerminalId;
use crate::quote::Quote;

/// `changes.notes` [`NotesList`] → [`Notes`].
pub const CHANGES_NOTES: &str = "changes.notes";
/// `changes.note_add` [`NoteAdd`] → [`PlacedNote`].
pub const CHANGES_NOTE_ADD: &str = "changes.note_add";
/// `changes.note_edit` [`NoteEdit`] → `{}`. An agent edits its own notes only.
pub const CHANGES_NOTE_EDIT: &str = "changes.note_edit";
/// `changes.note_remove` [`NoteRemove`] → `{}`. An agent removes its own notes only.
pub const CHANGES_NOTE_REMOVE: &str = "changes.note_remove";
/// `changes.note_mark` [`NoteMark`] → `{}`. An agent marks the user's notes `done` only.
pub const CHANGES_NOTE_MARK: &str = "changes.note_mark";
/// `changes.send_notes` [`SendNotes`] → [`NotesSent`]: the user's drafts as one message into an agent. From the app
/// alone: sending is the user's click. `target_blocked` while the agent asks something.
pub const CHANGES_SEND_NOTES: &str = "changes.send_notes";
/// `changes.explain` [`Explain`] → `{}`: asks an agent to leave notes on the changes. From the app alone.
pub const CHANGES_EXPLAIN: &str = "changes.explain";

/// The most bytes of one note's text.
pub const MAX_NOTE_TEXT: usize = 4096;

/// Which of the two files of a comparison a note's lines are in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// The file as it was.
    Old,
    /// The file as it is now (the index for [`ChangeGroup::Staged`]).
    #[default]
    #[serde(other)]
    New,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteState {
    /// The user's, not sent yet.
    #[default]
    Draft,
    /// Delivered to an agent; an agent's note is, from the start.
    Sent,
    /// Dealt with; also a state of a newer build.
    #[serde(other)]
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum Author {
    User,
    Agent {
        terminal: TerminalId,
        harness: String,
    },
    /// Left by a command that no known agent ran: not the user's words, whoever typed it. Only the app writes those.
    Command {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        terminal: Option<TerminalId>,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    pub path: String,
    /// The old name, for a note on the old side of a renamed file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    /// The group and comparison it was made in: they say what `side` means.
    pub group: ChangeGroup,
    #[serde(default)]
    pub against: Against,
    #[serde(default)]
    pub side: Side,
    /// The first and last line when it was made, from 1.
    pub first: u32,
    pub last: u32,
    /// Those lines then, without endings; a long range only as far as is kept.
    pub code: Vec<String>,
    /// The lines beside them then, by which they are told from others that read the same.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
    pub text: String,
    pub author: Author,
    pub created_ms: u64,
    #[serde(default)]
    pub state: NoteState,
}

/// A note and where its lines are now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacedNote {
    #[serde(flatten)]
    pub note: Note,
    /// Its first and last line now; absent when they are gone (`outdated`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<(u32, u32)>,
}

/// `changes.notes` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotesList {
    pub worktree: String,
}

/// By path, then line.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notes {
    pub notes: Vec<PlacedNote>,
}

/// `changes.note_add` params: the lines `first..=last` of one side of a file as `changes.diff` shows it. The core takes
/// the author from the connection.
///
/// `quote` says how the lines read to who writes: the file may have changed since. The core finds them by it, and a note
/// whose lines are gone is `outdated` from the start, with the code of `quote`. Without it, and in a core that does not know
/// the field and ignores it (only builds before alpha 7 had `changes.notes` without it), the note is on whatever stands at
/// `first..=last` when it is made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteAdd {
    pub worktree: String,
    pub path: String,
    pub group: ChangeGroup,
    #[serde(default)]
    pub against: Against,
    #[serde(default)]
    pub side: Side,
    pub first: u32,
    pub last: u32,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<Quote>,
}

/// `changes.note_edit` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteEdit {
    pub worktree: String,
    pub id: String,
    pub text: String,
}

/// `changes.note_remove` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteRemove {
    pub worktree: String,
    pub id: String,
}

/// `changes.note_mark` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteMark {
    pub worktree: String,
    pub id: String,
    pub state: NoteState,
}

/// When a message goes into its agent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SendWhen {
    /// When the agent's turn ends; given up after ten minutes, and when the core restarts.
    Idle,
    /// At once, also into a working agent.
    #[default]
    #[serde(other)]
    Now,
}

/// `changes.send_notes` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendNotes {
    pub worktree: String,
    pub terminal: TerminalId,
    #[serde(default)]
    pub when: SendWhen,
}

/// The ids of the notes that were delivered; they are `sent` now.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotesSent {
    pub notes: Vec<String>,
}

/// `changes.explain` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Explain {
    pub worktree: String,
    pub terminal: TerminalId,
    #[serde(default)]
    pub when: SendWhen,
    #[serde(default)]
    pub against: Against,
}
