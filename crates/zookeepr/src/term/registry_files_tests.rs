//! `terminal.put_file` on the registry: the files dir lives and dies with its terminal.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use zookeepr_proto::terminal::TerminalPutPart;

use super::*;
use crate::term::files;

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

fn part(id: &TerminalId, total: Option<u64>, name: Option<&str>, bytes: &[u8], last: bool) -> TerminalPutPart {
    TerminalPutPart {
        id: id.clone(),
        total,
        name: name.map(str::to_owned),
        data: zookeepr_proto::base64::encode(bytes),
        last,
    }
}

/// Every part as connection `conn` sends it; the last answer.
fn send(f: &Fixture, conn: u64, parts: &[TerminalPutPart]) -> Result<Vec<String>, ErrorBody> {
    parts.iter().try_fold(Vec::new(), |_, part| {
        let upload = f.terms.upload_of(conn, part);
        f.terms.put_part(conn, upload, part).map(|put| put.paths)
    })
}

fn staged(root: &std::path::Path) -> usize {
    std::fs::read_dir(root.join(".staging")).map_or(0, Iterator::count)
}

/// AC-SSH-58: files that come in parts are the terminal's together with the last one, whole, under safe names, and only
/// this user can read them.
#[test]
fn files_in_parts_become_the_terminals_together() {
    let one = earlier(1, TermKind::Shell, &["/bin/bash"], TermState::Lost);
    let f = fixture(vec![one.clone()], None);
    let root = f.terms.facts.files.clone().expect("files root");
    let id = &one.id;
    let first = [
        part(id, Some(7), Some("a b (1).png"), b"one", false),
        part(id, None, None, b"two", false),
        part(id, None, Some("a_b__1_.png"), b"", false),
    ];
    assert_eq!(send(&f, 1, &first), Ok(Vec::new()));
    assert!(!root.join("t_00000001").exists(), "nothing before the last part");
    let paths = send(&f, 1, &[part(id, None, Some("ж.txt"), b"x", true)]).expect("put");
    let dir = root.join("t_00000001");
    let want = ["a_b__1_.png", "a_b__1_-2.png", "_.txt"].map(|name| dir.join(name).to_string_lossy().into_owned());
    assert_eq!(paths, want);
    let read = |path: &String| std::fs::read(path).expect("read");
    assert_eq!(paths.iter().map(read).collect::<Vec<_>>(), [&b"onetwo"[..], b"", b"x"]);
    assert_eq!(staged(&root), 0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |path: &std::path::Path| std::fs::metadata(path).expect("metadata").permissions().mode() & 0o777;
        assert_eq!((mode(&dir), mode(&root.join(".staging"))), (0o700, 0o700));
        assert!(paths.iter().all(|path| mode(path.as_ref()) == 0o600));
    }
    let again = send(&f, 1, &[part(id, None, None, b"y", true)]).expect_err("the upload is over");
    assert_eq!(again.code, ErrorCode::BadRequest);
    f.terms.close(&target(id)).expect("closed");
    assert!(!dir.exists(), "the files go with the terminal");
    let _ = std::fs::remove_dir_all(&root);
}

/// AC-SSH-58: what is still to be written of an upload that was given up, a part of it or the word that ends it, neither
/// gets into the next one nor ends it.
#[test]
fn a_late_part_stays_out_of_the_next_upload() {
    let one = earlier(1, TermKind::Shell, &["/bin/bash"], TermState::Lost);
    let f = fixture(vec![one.clone()], None);
    let root = f.terms.facts.files.clone().expect("files root");
    let id = &one.id;
    send(&f, 1, &[part(id, Some(9), Some("a"), b"abc", false)]).expect("open");
    let mut end = part(id, None, None, b"", false);
    end.data = "-".to_owned();
    let late = [part(id, None, None, b"OLD", false), end];
    let of_late = late.each_ref().map(|part| f.terms.upload_of(1, part));
    send(&f, 1, &[part(id, Some(6), Some("b"), b"new", false)]).expect("the next");
    for (part, upload) in late.iter().zip(of_late) {
        assert!(f.terms.put_part(1, upload, part).is_err());
    }
    let paths = send(&f, 1, &[part(id, None, None, b"est", true)]).expect("put");
    assert_eq!(std::fs::read(&paths[0]).expect("read"), b"newest");
    assert_eq!(staged(&root), 0);
    let _ = std::fs::remove_dir_all(&root);
}

/// AC-SSH-58: a connection or a terminal that ends in the middle, a new start and every refusal leave nothing of the
/// upload, and nothing of another's is touched.
#[test]
fn an_unfinished_upload_leaves_nothing() {
    let [one, two] = [1, 2].map(|n| earlier(n, TermKind::Shell, &["/bin/bash"], TermState::Lost));
    let f = fixture(vec![one.clone(), two.clone()], None);
    let root = f.terms.facts.files.clone().expect("files root");
    let open = |conn, id| send(&f, conn, &[part(id, Some(9), Some("a"), b"abc", false)]).expect("open");
    open(1, &one.id);
    open(1, &two.id);
    open(2, &one.id);
    assert_eq!(staged(&root), 3);
    open(1, &one.id);
    assert_eq!(staged(&root), 3, "the one started again is gone");
    f.terms.disconnect(1);
    assert_eq!(staged(&root), 1, "the other connection's stays");
    assert!(send(&f, 1, &[part(&one.id, None, None, b"d", false)]).is_err());
    f.terms.close(&target(&one.id)).expect("closed");
    assert_eq!(staged(&root), 0, "the terminal's go with it");

    let id = &two.id;
    let cases = [
        ("without a start", vec![part(id, None, Some("a"), b"x", true)]),
        ("without a name", vec![part(id, Some(1), None, b"x", true)]),
        ("too many bytes", vec![part(id, Some(1), Some("a"), b"xy", true)]),
        ("too few bytes", vec![part(id, Some(3), Some("a"), b"xy", true)]),
        (
            "no such terminal",
            vec![part(&TermId::from_u32(9), Some(1), Some("a"), b"x", true)],
        ),
        (
            "no room",
            vec![part(id, Some(files::MAX_TOTAL + 1), Some("a"), b"x", false)],
        ),
        (
            "a bad second part",
            vec![
                part(id, Some(2), Some("a"), b"x", false),
                part(id, None, None, b"xy", false),
            ],
        ),
    ];
    // What the app sends to give one up, also when only an empty file was still to come (AC-SSH-87).
    let mut given_up = part(id, None, None, b"", false);
    given_up.data = "-".to_owned();
    let given_up = vec![part(id, Some(1), Some("a"), b"x", false), given_up];
    for (what, parts) in cases.into_iter().chain([("given up", given_up)]) {
        send(&f, 3, &parts).expect_err(what);
        assert_eq!(staged(&root), 0, "{what}");
        assert!(f.terms.uploads.lock().expect("lock").is_empty(), "{what}");
    }
    assert!(!root.join("t_00000002").exists() || std::fs::read_dir(root.join("t_00000002")).unwrap().next().is_none());
    let _ = std::fs::remove_dir_all(&root);
}
