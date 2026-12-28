//! `changes.file` against real git: each side of a changed file byte for byte, as each comparison names it.

mod view_repo;

use view_repo::Repo;
use zookeepr::changes;
use zookeepr_proto::base64;
use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::files::{Against, ChangeGroup, ChangeId, ChangesFile, FileContent};

use ChangeGroup::{Branch, Staged, Unstaged};

/// The beginning of a PNG, a NUL and a byte that is no UTF-8, then `tail`.
fn picture(tail: &str) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\xff".to_vec();
    bytes.extend_from_slice(tail.as_bytes());
    bytes
}

fn side(repo: &Repo, against: Against, group: ChangeGroup, path: &str, old: bool) -> Result<FileContent, ErrorCode> {
    let params = ChangesFile {
        worktree: String::new(),
        against,
        file: ChangeId {
            group,
            path: path.into(),
        },
        old,
    };
    changes::file(&repo.view(), &params).map_err(|err| err.code)
}

fn bytes(content: Result<FileContent, ErrorCode>) -> Vec<u8> {
    match content.expect("a side") {
        FileContent::Picture { data, .. } => base64::decode(&data).expect("base64"),
        other => panic!("no picture: {other:?}"),
    }
}

#[test]
fn not_committed_is_the_commit_the_index_and_the_file() {
    let repo = Repo::unborn();
    repo.write("a.png", picture("committed"));
    repo.commit("first");
    repo.write("a.png", picture("staged"));
    repo.git(&["add", "a.png"]);
    repo.write("a.png", picture("written"));

    let of = |group, old| bytes(side(&repo, Against::Commit, group, "a.png", old));
    assert_eq!(of(Staged, true), picture("committed"));
    assert_eq!(of(Staged, false), picture("staged"));
    assert_eq!(of(Unstaged, true), picture("staged"));
    assert_eq!(of(Unstaged, false), picture("written"));
}

#[test]
fn a_branch_is_compared_from_where_it_left_and_a_renamed_file_under_its_old_name() {
    let repo = Repo::unborn();
    repo.write("old.png", picture("left"));
    repo.commit("first");
    repo.git(&["switch", "-qc", "topic"]);
    repo.git(&["switch", "-q", "main"]);
    repo.write("old.png", picture("main went on"));
    repo.commit("main");
    repo.git(&["switch", "-q", "topic"]);
    repo.git(&["mv", "old.png", "new.png"]);
    repo.commit("renamed");

    let of = |old| bytes(side(&repo, Against::Branch("main".into()), Branch, "new.png", old));
    assert_eq!(of(true), picture("left"));
    assert_eq!(of(false), picture("left"));
}

#[test]
fn a_side_that_is_not_there_and_a_path_out_of_the_worktree_are_refused() {
    let repo = Repo::with(&[("kept", "a\n")]);
    repo.write("new.png", picture("new"));
    let of = |group, path: &str, old| side(&repo, Against::Commit, group, path, old);
    assert_eq!(of(Unstaged, "new.png", true), Err(ErrorCode::PathNotFound));
    assert_eq!(bytes(of(Unstaged, "new.png", false)), picture("new"));
    assert_eq!(of(Unstaged, "../new.png", false), Err(ErrorCode::BadRequest));
    assert_eq!(of(Branch, "new.png", false), Err(ErrorCode::BadRequest));
}
