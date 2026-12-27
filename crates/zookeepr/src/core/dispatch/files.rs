//! `files.*` and `changes.*` as [`super::on_msg`] decodes them.

use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::files::{
    CHANGES_BASES, CHANGES_DIFF, CHANGES_LIST, CHANGES_STAGE, ChangesBases, ChangesDiff, ChangesList, ChangesStage,
    FILES_FIND, FILES_LIST, FILES_READ, FilesFind, FilesList, FilesRead,
};
use zookeepr_proto::msg::Request;

use super::{Action, Conn, caller, send};

/// A decoded request about a worktree's files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilesOp {
    List(FilesList),
    Read(FilesRead),
    Find(FilesFind),
    Changes(ChangesList),
    Diff(ChangesDiff),
    Bases(ChangesBases),
    Stage(ChangesStage),
}

pub(super) fn on_request(conn: &Conn, req: &Request) -> Action {
    let op: Result<FilesOp, ErrorBody> = match req.m.as_str() {
        FILES_LIST => req.params().map(FilesOp::List),
        FILES_READ => req.params().map(FilesOp::Read),
        FILES_FIND => req.params().map(FilesOp::Find),
        CHANGES_LIST => req.params().map(FilesOp::Changes),
        CHANGES_DIFF => req.params().map(FilesOp::Diff),
        CHANGES_BASES => req.params().map(FilesOp::Bases),
        CHANGES_STAGE => req.params().map(FilesOp::Stage),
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

    /// A stage is a change a restart waits for, and each of the seven names reaches this module.
    #[test]
    fn the_seven_methods_are_routed_and_only_a_stage_is_work() {
        use super::super::Admission;
        let conn = Conn::default();
        for (name, params) in [
            (FILES_LIST, serde_json::json!({"worktree": "w"})),
            (FILES_READ, serde_json::json!({"worktree": "w", "path": "a"})),
            (FILES_FIND, serde_json::json!({"worktree": "w", "text": "a"})),
            (CHANGES_LIST, serde_json::json!({"worktree": "w"})),
            (CHANGES_DIFF, serde_json::json!({"worktree": "w", "files": []})),
            (CHANGES_BASES, serde_json::json!({"worktree": "w"})),
            (
                CHANGES_STAGE,
                serde_json::json!({"worktree": "w", "paths": ["a"], "stage": true}),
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
            let stage = name == CHANGES_STAGE;
            assert_eq!(action.admission() == Admission::Work, stage, "{name}");
        }
    }
}
