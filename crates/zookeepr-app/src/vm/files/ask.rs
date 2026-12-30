//! What the sidebar asks of a core, and what comes back (`files.*`, `changes.*`).

use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::files::{
    Against, Bases, CHANGES_BASES, CHANGES_DIFF, CHANGES_FILE, CHANGES_LIST, CHANGES_STAGE, ChangeId, Changes,
    ChangesBases, ChangesDiff, ChangesFile, ChangesList, ChangesStage, FILES_FIND, FILES_ICON, FILES_LIST, FILES_PART,
    FILES_READ, FileContent, FileDiff, FileEntries, FilePart, FilesFind, FilesIcon, FilesList, FilesPart, FilesRead,
    FoundFiles, Part,
};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::json::Json;
use zookeepr_proto::notes::{
    CHANGES_EXPLAIN, CHANGES_NOTE_ADD, CHANGES_NOTE_EDIT, CHANGES_NOTE_MARK, CHANGES_NOTE_REMOVE, CHANGES_NOTES,
    CHANGES_SEND_NOTES, Explain, NoteAdd, NoteEdit, NoteMark, NoteRemove, NoteState, Notes, NotesList, PlacedNote,
    SendNotes, SendWhen, Side,
};
use zookeepr_proto::quote::Quote;

use super::comments::{Anchor, Message};
use super::doc;
use crate::vm::notice::NoticeKind;

/// A number nothing else in the app has: boxes and questions of every worktree and environment go through one page and one
/// field, and an answer may come after its place was left, forgotten and opened again.
pub(super) fn unique() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

/// What two states are compared, and how.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comparison {
    pub against: Against,
    /// Leave out what differs only in spacing.
    pub ignore_spacing: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    /// The folder, empty for the worktree's root.
    List(String),
    Read(String),
    /// The bytes of the file `path` from `from` on, of its state `stamp`.
    Part {
        path: String,
        from: u64,
        stamp: String,
    },
    /// Of a picture that is an icon ([`crate::vm::far_picture`]); of no worktree.
    Icon(FilesIcon),
    /// The picture `path`, which a text in the worktree names.
    Picture(String),
    /// What the changed file `id` was (`old`) or is, as `against` compares it; `of` counts the comparisons.
    Version {
        against: Against,
        id: ChangeId,
        old: bool,
        of: u32,
    },
    /// The file `path`, to know whether the code of box `of` stands in it once.
    Stands {
        of: u32,
        path: String,
    },
    Find(String),
    Changes(Comparison),
    Diff {
        of: Comparison,
        files: Vec<ChangeId>,
        /// Unchanged lines around a change.
        context: u32,
    },
    /// What can be compared with, and how old this branch of them is here.
    Bases(Option<String>),
    Stage {
        paths: Vec<String>,
        stage: bool,
        /// Of the one file in `paths` these lines alone.
        part: Option<Part>,
    },
    Comments,
    /// `of` is the box it was written in; the core makes a comment of `text` on `anchor`.
    AddComment {
        of: u32,
        anchor: Anchor,
        /// How those lines read to him.
        quote: Quote,
        against: Against,
        text: String,
    },
    /// The comment `id` reads `text`, as written in the box `of`.
    EditComment {
        of: u32,
        id: String,
        text: String,
    },
    RemoveComment(String),
    MarkComment(String, NoteState),
    /// His drafts, or the request to explain what is compared, into the agent `terminal`.
    Send {
        message: Message,
        terminal: TerminalId,
        when: SendWhen,
        against: Against,
    },
}

/// A question about `worktree` (its id). `serial` tells an answer to an older question of the same kind apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub worktree: String,
    pub serial: u64,
    pub call: Call,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    List(FileEntries),
    Read(FileContent),
    Part(FilePart),
    Find(FoundFiles),
    Changes(Changes),
    Diff(Vec<FileDiff>),
    Bases(Bases),
    Comments(Vec<PlacedNote>),
    Comment(Box<PlacedNote>),
    /// It is done; there is nothing more to it.
    Done,
}

fn json(params: impl serde::Serialize) -> Value {
    serde_json::to_value(params).unwrap_or(Value::Null)
}

fn read<T: Json>(value: Value) -> Result<T, String> {
    T::from_json(value).map_err(|err| format!("the core's answer: {err}"))
}

impl Ask {
    pub fn method(&self) -> &'static str {
        match self.call {
            Call::List(_) => FILES_LIST,
            Call::Read(_) | Call::Picture(_) | Call::Stands { .. } => FILES_READ,
            Call::Part { .. } => FILES_PART,
            Call::Icon(_) => FILES_ICON,
            Call::Find(_) => FILES_FIND,
            Call::Changes(..) => CHANGES_LIST,
            Call::Diff { .. } => CHANGES_DIFF,
            Call::Version { .. } => CHANGES_FILE,
            Call::Bases(_) => CHANGES_BASES,
            Call::Stage { .. } => CHANGES_STAGE,
            Call::Comments => CHANGES_NOTES,
            Call::AddComment { .. } => CHANGES_NOTE_ADD,
            Call::EditComment { .. } => CHANGES_NOTE_EDIT,
            Call::RemoveComment(_) => CHANGES_NOTE_REMOVE,
            Call::MarkComment(..) => CHANGES_NOTE_MARK,
            Call::Send {
                message: Message::Comments,
                ..
            } => CHANGES_SEND_NOTES,
            Call::Send {
                message: Message::Explain,
                ..
            } => CHANGES_EXPLAIN,
        }
    }

    pub fn params(&self) -> Value {
        let worktree = self.worktree.clone();
        match self.call.clone() {
            Call::List(dir) => json(FilesList { worktree, dir }),
            Call::Read(path) | Call::Stands { path, .. } => json(FilesRead {
                worktree,
                path,
                own: false,
            }),
            Call::Picture(path) => json(FilesRead {
                worktree,
                path,
                own: true,
            }),
            Call::Part { path, from, stamp } => json(FilesPart {
                worktree,
                path,
                from,
                stamp,
            }),
            Call::Icon(part) => json(part),
            Call::Find(text) => json(FilesFind { worktree, text }),
            Call::Changes(of) => json(ChangesList {
                worktree,
                against: of.against,
                ignore_spacing: of.ignore_spacing,
            }),
            Call::Diff { of, files, context } => json(ChangesDiff {
                worktree,
                against: of.against,
                ignore_spacing: of.ignore_spacing,
                files,
                context: Some(context),
            }),
            Call::Version { against, id, old, .. } => json(ChangesFile {
                worktree,
                against,
                file: id,
                old,
            }),
            Call::Bases(against) => json(ChangesBases { worktree, against }),
            Call::Stage { paths, stage, part } => json(ChangesStage {
                worktree,
                paths,
                stage,
                part,
            }),
            Call::Comments => json(NotesList { worktree }),
            Call::AddComment {
                anchor,
                quote,
                against,
                text,
                ..
            } => json(NoteAdd {
                worktree,
                path: anchor.path,
                group: anchor.group,
                against,
                side: match anchor.side {
                    doc::Side::Old => Side::Old,
                    doc::Side::New => Side::New,
                },
                first: anchor.first,
                last: anchor.last,
                text,
                quote: (!quote.code.is_empty()).then_some(quote),
            }),
            Call::EditComment { id, text, .. } => json(NoteEdit { worktree, id, text }),
            Call::RemoveComment(id) => json(NoteRemove { worktree, id }),
            Call::MarkComment(id, state) => json(NoteMark { worktree, id, state }),
            Call::Send {
                message: Message::Comments,
                terminal,
                when,
                ..
            } => json(SendNotes {
                worktree,
                terminal,
                when,
            }),
            Call::Send {
                message: Message::Explain,
                terminal,
                when,
                against,
            } => json(Explain {
                worktree,
                terminal,
                when,
                against,
            }),
        }
    }

    /// The core's `value` as the answer to this question.
    pub fn answer(&self, value: Value) -> Result<Answer, String> {
        Ok(match self.call {
            Call::List(_) => Answer::List(read(value)?),
            Call::Read(_) | Call::Picture(_) | Call::Stands { .. } | Call::Version { .. } => Answer::Read(read(value)?),
            Call::Part { .. } | Call::Icon(_) => Answer::Part(read(value)?),
            Call::Find(_) => Answer::Find(read(value)?),
            Call::Changes(..) => Answer::Changes(read(value)?),
            Call::Diff { .. } => Answer::Diff(read(value)?),
            Call::Bases(_) => Answer::Bases(read(value)?),
            Call::Comments => Answer::Comments(read::<Notes>(value)?.notes),
            Call::AddComment { .. } => Answer::Comment(Box::new(read(value)?)),
            Call::Stage { .. }
            | Call::EditComment { .. }
            | Call::RemoveComment(_)
            | Call::MarkComment(..)
            | Call::Send { .. } => Answer::Done,
        })
    }
}

/// What helps where the core is from before the question; `restart`: a newer one is on offer.
pub fn older_core(restart: bool) -> &'static str {
    match restart {
        true => "The core that runs is older than this window. Restart core brings the one that can show this file.",
        false => "The zookeepr there is older than this window. Update it to see this file.",
    }
}

/// An agent that waits for the user takes no message.
pub const WAITS: &str = "This agent waits for you first.";
pub const NO_AGENT: &str = "No agent runs in this worktree.";

/// What kind of notice a refusal of the files is.
pub fn kind(why: &str) -> NoticeKind {
    if why == WAITS {
        NoticeKind::Waits
    } else {
        NoticeKind::Error
    }
}

/// What he asked for himself with `call`, as the words of a notice that says why it could not be done; `None` for what the app
/// reads by itself, and for a message, whose reasons are whole sentences.
pub fn wanted(call: &Call) -> Option<String> {
    Some(match call {
        Call::Stage { paths, stage, .. } => {
            let verb = if *stage { "stage" } else { "unstage" };
            match paths.as_slice() {
                [path] => format!("{verb} {path}"),
                paths => format!("{verb} {} files", paths.len()),
            }
        }
        Call::AddComment { anchor, .. } => format!("save the comment on {}", anchor.path),
        Call::EditComment { .. } => "save the comment".to_owned(),
        Call::RemoveComment(_) => "remove the comment".to_owned(),
        Call::MarkComment(..) => "mark the comment".to_owned(),
        _ => return None,
    })
}

/// What the user is told of the core's `err`: in the app's words where the core speaks of how a terminal takes text.
pub fn refusal(ask: &Ask, err: ErrorBody) -> String {
    match (&ask.call, err.code) {
        (Call::Send { .. }, ErrorCode::PromptUnencodable) => {
            "Not sent: this agent is not at its prompt. Try again once it is.".to_owned()
        }
        (Call::Send { .. }, ErrorCode::TargetBlocked) => WAITS.to_owned(),
        _ => err.message,
    }
}
