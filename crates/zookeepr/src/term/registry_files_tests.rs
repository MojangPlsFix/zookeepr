//! `terminal.put_file` on the registry: the files dir lives and dies with its terminal.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

/// A fresh `files` root per fixture, under the temp dir.
pub(super) fn files_root() -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("zk-reg-files-{}-{n}", std::process::id()))
}

fn put(f: &Fixture, id: &TerminalId, bytes: &[u8]) -> Result<String, ErrorBody> {
    let params = zookeepr_proto::terminal::TerminalPutFile {
        id: id.clone(),
        name: "image.png".to_owned(),
        data: zookeepr_proto::base64::encode(bytes),
    };
    f.terms.put_file(&params).map(|put| put.path)
}

/// Base64 of `len` zero bytes, written directly: the encoder takes seconds for megabytes in a debug build, and this
/// module runs once per mutant.
fn zeros(len: usize) -> String {
    let padding = (3 - len % 3) % 3;
    "A".repeat(len.div_ceil(3) * 4 - padding) + &"=".repeat(padding)
}

/// `terminal.put_file` writes into the terminal's own files dir, refuses an unknown terminal, data that is not
/// base64 and a file over the cap, and the dir goes when the terminal is closed or no longer known at a start.
#[test]
fn put_files_live_and_die_with_their_terminal() {
    let one = earlier(1, TermKind::Shell, &["/bin/bash"], TermState::Lost);
    let two = earlier(2, TermKind::Shell, &["/bin/bash"], TermState::Lost);
    let f = fixture(vec![one.clone(), two.clone()], None);
    let root = f.terms.facts.files.clone().expect("files root");
    let path = put(&f, &one.id, b"png").expect("put");
    assert_eq!(PathBuf::from(&path), root.join("t_00000001").join("image.png"));
    assert_eq!(std::fs::read(&path).expect("read"), b"png");
    let second = put(&f, &one.id, b"png2").expect("put");
    assert!(second.ends_with("image-2.png"), "{second}");
    put(&f, &two.id, b"x").expect("put");
    let unknown = put(&f, &TermId::from_u32(9), b"x").expect_err("unknown terminal");
    assert_eq!(unknown.code, ErrorCode::TerminalNotFound);
    let mut bad = zookeepr_proto::terminal::TerminalPutFile {
        id: one.id.clone(),
        name: "a.png".to_owned(),
        data: "not base64!".to_owned(),
    };
    assert_eq!(f.terms.put_file(&bad).expect_err("bad").code, ErrorCode::BadRequest);
    let max = zookeepr_proto::terminal::PUT_FILE_MAX;
    assert_eq!(zeros(4), zookeepr_proto::base64::encode(&[0; 4]));
    for over in [max + 1, max + 3] {
        bad.data = zeros(over);
        assert_eq!(
            f.terms.put_file(&bad).expect_err("too large").code,
            ErrorCode::BadRequest,
            "{over} bytes"
        );
    }
    bad.data = zeros(max);
    f.terms.put_file(&bad).expect("exactly the cap");
    f.terms.close(&target(&one.id)).expect("closed");
    assert!(
        !root.join("t_00000001").exists(),
        "closing the terminal removes its files"
    );
    std::fs::create_dir_all(root.join("t_00000007")).expect("stale dir");
    f.terms.sweep_files();
    assert!(
        !root.join("t_00000007").exists(),
        "the start sweep removes unknown terminals' files"
    );
    assert!(
        root.join("t_00000002").join("image.png").is_file(),
        "a known terminal keeps its files"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// One list looks at the processes of the machine once, however many terminals run; a list without the programs in
/// front and the start sweep not at all.
#[cfg(windows)]
#[test]
fn a_list_takes_one_process_snapshot() {
    use crate::pty::snapshots;

    let f = fixture(Vec::new(), None);
    let ids: Vec<_> = (0..4)
        .map(|_| create(&f, &["cmd", "/q"]).expect("created").id)
        .collect();
    let before = snapshots();
    assert_eq!(f.terms.list().iter().filter(|t| t.running).count(), 4);
    let listed = snapshots() - before;
    assert_eq!(f.terms.list_without_foreground().len(), 4);
    f.terms.sweep_files();
    let others = snapshots() - before - listed;
    for id in &ids {
        f.terms.close(&target(id)).expect("closed");
    }
    assert_eq!((listed, others), (1, 0), "snapshots of the list and of the others");
}

/// A daemon without a files root refuses the request.
#[test]
fn put_file_needs_a_files_root() {
    let one = earlier(1, TermKind::Shell, &["/bin/bash"], TermState::Lost);
    let mut f = fixture(vec![one.clone()], None);
    f.terms.facts.files = None;
    assert_eq!(
        put(&f, &one.id, b"x").expect_err("no root").code,
        ErrorCode::Unavailable
    );
    f.terms.sweep_files();
}

/// A close racing a put lands before the put's check (the put is refused and leaves nothing) or after its
/// publication (the file goes with the terminal): here the close comes while the file is staged.
#[test]
fn a_close_while_a_put_is_staged_leaves_no_file() {
    let one = earlier(1, TermKind::Shell, &["/bin/bash"], TermState::Lost);
    let f = fixture(vec![one.clone()], None);
    let root = f.terms.facts.files.clone().expect("files root");
    let params = zookeepr_proto::terminal::TerminalPutFile {
        id: one.id.clone(),
        name: "image.png".to_owned(),
        data: zookeepr_proto::base64::encode(b"png"),
    };
    let refused = f
        .terms
        .put_file_staged(&params, || {
            f.terms.close(&target(&one.id)).expect("closed");
        })
        .expect_err("the terminal is gone");
    assert_eq!(refused.code, ErrorCode::TerminalNotFound);
    assert!(!root.join("t_00000001").exists(), "no files dir outlives the terminal");
    let staged = std::fs::read_dir(root.join(".staging")).map_or(0, Iterator::count);
    assert_eq!(staged, 0, "the refused put is unstaged");
    let _ = std::fs::remove_dir_all(&root);
}
