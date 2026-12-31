//! `files.*` and `changes.*` as [`super::on_msg`] decodes them.

use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::files::{
    CHANGES_BASES, CHANGES_DIFF, CHANGES_FILE, CHANGES_LIST, CHANGES_STAGE, ChangesBases, ChangesDiff, ChangesFile,
    ChangesList, ChangesStage, FILES_FIND, FILES_ICON, FILES_LIST, FILES_PART, FILES_READ, FilesFind, FilesIcon,
    FilesList, FilesPart, FilesRead,
};
use zookeepr_proto::msg::Request;
use zookeepr_proto::notes::{
    CHANGES_EXPLAIN, CHANGES_NOTE_ADD, CHANGES_NOTE_EDIT, CHANGES_NOTE_MARK, CHANGES_NOTE_REMOVE, CHANGES_NOTES,
    CHANGES_SEND_NOTES, Explain, NoteAdd, NoteEdit, NoteMark, NoteRemove, NotesList, SendNotes,
};

use super::{Action, Conn, caller, send};
use crate::core::app;

/// A decoded request about a worktree's files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilesOp {
    List(FilesList),
    Read(FilesRead),
    Part(FilesPart),
    Icon(FilesIcon),
    Find(FilesFind),
    Changes(ChangesList),
    Diff(ChangesDiff),
    Version(ChangesFile),
    Bases(ChangesBases),
    Stage(ChangesStage),
    /// The flag: asked by the app, whose notes are the user's.
    Note(NoteOp, bool),
}

/// A decoded request about the notes on a worktree's changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoteOp {
    List(NotesList),
    Add(NoteAdd),
    Edit(NoteEdit),
    Remove(NoteRemove),
    Mark(NoteMark),
    Send(SendNotes),
    Explain(Explain),
}

impl FilesOp {
    /// Whether it writes something a restart waits for: the index, or the notes. A send waits for an agent's turn
    /// and holds nothing up.
    pub(super) fn writes(&self) -> bool {
        matches!(
            self,
            FilesOp::Stage(_)
                | FilesOp::Note(
                    NoteOp::Add(_) | NoteOp::Edit(_) | NoteOp::Remove(_) | NoteOp::Mark(_),
                    _
                )
        )
    }
}

pub(super) fn on_request(conn: &Conn, req: &Request) -> Action {
    let op: Result<FilesOp, ErrorBody> = match req.m.as_str() {
        FILES_LIST => req.params().map(FilesOp::List),
        FILES_READ => req.params().map(FilesOp::Read),
        FILES_PART => req.params().map(FilesOp::Part),
        FILES_ICON => req.params().map(FilesOp::Icon),
        FILES_FIND => req.params().map(FilesOp::Find),
        CHANGES_LIST => req.params().map(FilesOp::Changes),
        CHANGES_DIFF => req.params().map(FilesOp::Diff),
        CHANGES_FILE => req.params().map(FilesOp::Version),
        CHANGES_BASES => req.params().map(FilesOp::Bases),
        CHANGES_STAGE => req.params().map(FilesOp::Stage),
        CHANGES_NOTES => req
            .params()
            .map(|p| FilesOp::Note(NoteOp::List(p), app::may_view(conn.role()))),
        CHANGES_NOTE_ADD => req
            .params()
            .map(|p| FilesOp::Note(NoteOp::Add(p), app::may_view(conn.role()))),
        CHANGES_NOTE_EDIT => req
            .params()
            .map(|p| FilesOp::Note(NoteOp::Edit(p), app::may_view(conn.role()))),
        CHANGES_NOTE_REMOVE => req
            .params()
            .map(|p| FilesOp::Note(NoteOp::Remove(p), app::may_view(conn.role()))),
        CHANGES_NOTE_MARK => req
            .params()
            .map(|p| FilesOp::Note(NoteOp::Mark(p), app::may_view(conn.role()))),
        // Sending is the user's click.
        CHANGES_SEND_NOTES | CHANGES_EXPLAIN if !app::may_view(conn.role()) => Err(ErrorBody::bad_request(format!(
            "{} is accepted only on an app connection",
            req.m
        ))),
        CHANGES_SEND_NOTES => req
            .params()
            .map(|p| FilesOp::Note(NoteOp::Send(p), app::may_view(conn.role()))),
        CHANGES_EXPLAIN => req
            .params()
            .map(|p| FilesOp::Note(NoteOp::Explain(p), app::may_view(conn.role()))),
        other => Err(ErrorBody::bad_request(format!("unknown method {other}"))),
    };
    match op {
        Ok(op) => Action::Files(req.id, Box::new(op), caller(conn)),
        Err(err) => send(req.id, Err(err)),
    }
}

#[cfg(test)]
mod tests {
    use super::super::Method;
    use super::*;

    /// What writes is waited for by a restart, and every name reaches this module.
    #[test]
    fn the_methods_are_routed_and_only_what_writes_is_work() {
        use super::super::Admission;
        let conn = Conn::default();
        for (name, params) in [
            (FILES_LIST, serde_json::json!({"worktree": "w"})),
            (FILES_READ, serde_json::json!({"worktree": "w", "path": "a"})),
            (FILES_PART, serde_json::json!({"worktree": "w", "path": "a"})),
            (FILES_ICON, serde_json::json!({"path": "/a.png"})),
            (FILES_FIND, serde_json::json!({"worktree": "w", "text": "a"})),
            (CHANGES_LIST, serde_json::json!({"worktree": "w"})),
            (CHANGES_DIFF, serde_json::json!({"worktree": "w", "files": []})),
            (CHANGES_BASES, serde_json::json!({"worktree": "w"})),
            (
                CHANGES_FILE,
                serde_json::json!({"worktree": "w", "file": {"group": "unstaged", "path": "a"}, "old": true}),
            ),
            (
                CHANGES_STAGE,
                serde_json::json!({"worktree": "w", "paths": ["a"], "stage": true}),
            ),
            (CHANGES_NOTES, serde_json::json!({"worktree": "w"})),
            (
                CHANGES_NOTE_ADD,
                serde_json::json!({"worktree": "w", "path": "a", "group": "unstaged", "first": 1, "last": 1,
                    "text": "t"}),
            ),
            (
                CHANGES_NOTE_EDIT,
                serde_json::json!({"worktree": "w", "id": "n1", "text": "t"}),
            ),
            (CHANGES_NOTE_REMOVE, serde_json::json!({"worktree": "w", "id": "n1"})),
            (
                CHANGES_NOTE_MARK,
                serde_json::json!({"worktree": "w", "id": "n1", "state": "done"}),
            ),
        ] {
            assert_eq!(Method::route(name), Some(Method::Files), "{name}");
            let req = Request {
                id: 1,
                m: name.into(),
                p: params,
            };
            let action = on_request(&conn, &req);
            assert!(matches!(action, Action::Files(..)), "{name}: {action:?}");
            let writes = ![
                FILES_LIST,
                FILES_READ,
                FILES_PART,
                FILES_ICON,
                FILES_FIND,
                CHANGES_LIST,
                CHANGES_DIFF,
                CHANGES_FILE,
                CHANGES_BASES,
                CHANGES_NOTES,
            ]
            .contains(&name);
            assert_eq!(action.admission() == Admission::Work, writes, "{name}");
        }
        // Only the app sends: any other connection is refused.
        for name in [CHANGES_SEND_NOTES, CHANGES_EXPLAIN] {
            let req = Request {
                id: 1,
                m: name.into(),
                p: serde_json::json!({"worktree": "w", "terminal": "t_1"}),
            };
            assert_eq!(Method::route(name), Some(Method::Files), "{name}");
            assert!(matches!(on_request(&conn, &req), Action::Send(_)), "{name}");
        }
    }
}
