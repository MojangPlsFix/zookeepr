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
