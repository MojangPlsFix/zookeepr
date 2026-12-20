//! The per-terminal files dir on a real temp directory: sanitized unique names, removal with the terminal, and
//! the start sweep that keeps only known terminals.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "zk-files-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn id(s: &str) -> TerminalId {
    TerminalId::try_from(s.to_owned()).expect("id")
}

/// A whole put: staged, then published.
fn put(root: &Path, id: &TerminalId, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let staged = stage(root, bytes)?;
    match publish(root, id, name, &staged) {
        Ok(path) => Ok(path),
        Err(PutError::Io(err)) => Err(err),
        Err(PutError::Full) => panic!("full"),
    }
}

fn staged(root: &Path) -> usize {
    fs::read_dir(root.join(STAGING)).map_or(0, Iterator::count)
}

#[test]
fn names_are_cleaned_to_a_safe_set() {
    assert_eq!(clean("image.png"), "image.png");
    assert_eq!(
        clean("Screen Shot 2026-12-19 at 10.00.png"),
        "Screen_Shot_2026-12-19_at_10.00.png"
    );
    assert_eq!(clean("../../etc/passwd"), "___.._etc_passwd");
    assert_eq!(clean(".."), "__");
    assert_eq!(clean(".bashrc"), "_bashrc");
    assert_eq!(clean("a/b\\c:d"), "a_b_c_d");
    assert_eq!(clean("东京.png"), "__.png");
    assert_eq!(clean("a\nb\x1b.png"), "a_b_.png");
    assert_eq!(clean(""), "file");
    let long = format!("{}.png", "x".repeat(200));
    let cut = clean(&long);
    assert_eq!(cut.len(), MAX_NAME);
    assert!(cut.ends_with("x.png"), "{cut}");
    let long_ext = format!("a.{}", "y".repeat(200));
    assert_eq!(clean(&long_ext), format!("a.{}", "y".repeat(MAX_NAME - 2)));
    assert_eq!(clean(&long_ext).len(), MAX_NAME);
    assert!(clean(&long_ext).ends_with(&"y".repeat(48)));
    let exact = format!("{}.png", "x".repeat(MAX_NAME - 4));
    assert_eq!(clean(&exact), exact, "at the cap nothing is cut");
    assert_eq!(clean("no_extension"), "no_extension");
    // Windows drops trailing dots, and takes a device name as the device whatever its extension or case.
    assert_eq!(clean("image."), "image_");
    assert_eq!(clean("a.png.."), "a.png__");
    for device in [
        "NUL.png",
        "nul",
        "Con.tar.gz",
        "prn.txt",
        "aux",
        "COM1.png",
        "lpt9",
        "com0.x",
    ] {
        assert_eq!(clean(device), format!("_{device}"), "{device}");
    }
    for name in [
        "NULL.png",
        "CONSOLE",
        "COM10.png",
        "COMX",
        "LPT.txt",
        "abc1.png",
        "nul_.png",
        "a.NUL",
    ] {
        assert_eq!(clean(name), name, "{name}");
    }
}

#[test]
fn candidates_number_before_the_extension() {
    assert_eq!(candidate("image.png", 1), "image.png");
    assert_eq!(candidate("image.png", 2), "image-2.png");
    assert_eq!(candidate("a.tar.gz", 3), "a.tar-3.gz");
    assert_eq!(candidate("file", 2), "file-2");
    assert_eq!(candidate("_bashrc", 2), "_bashrc-2");
}

#[test]
fn puts_land_in_the_terminals_dir_under_unique_names() {
    let tmp = TempDir::new();
    let root = tmp.0.join("files");
    let t = id("t_1a");
    let first = put(&root, &t, "image.png", b"one").expect("put");
    let second = put(&root, &t, "image.png", b"two").expect("put");
    let odd = put(&root, &t, "../x y.png", b"three").expect("put");
    assert_eq!(first, root.join("t_1a").join("image.png"));
    assert_eq!(second, root.join("t_1a").join("image-2.png"));
    assert_eq!(odd, root.join("t_1a").join("___x_y.png"));
    assert_eq!(fs::read(&first).expect("read"), b"one");
    assert_eq!(fs::read(&second).expect("read"), b"two");
    // Another terminal's dir is its own.
    let other = put(&root, &id("t_2b"), "image.png", b"four").expect("put");
    assert_eq!(other, root.join("t_2b").join("image.png"));
    assert_eq!(staged(&root), 0, "a published put leaves nothing staged");
}

/// A terminal's files hold at most `MAX_TOTAL` bytes: a put that would pass it is refused and unstaged.
#[test]
fn a_terminals_files_are_capped_in_total() {
    let tmp = TempDir::new();
    let root = tmp.0.join("files");
    let t = id("t_1");
    let first = put(&root, &t, "a.png", b"x").expect("put");
    fs::OpenOptions::new()
        .write(true)
        .open(&first)
        .and_then(|f| f.set_len(MAX_TOTAL - 1))
        .expect("grown");
    let at_cap = put(&root, &t, "b.png", b"y").expect("exactly the cap");
    assert_eq!(fs::read(&at_cap).expect("read"), b"y");
    let over = stage(&root, b"z").expect("staged");
    assert!(matches!(publish(&root, &t, "c.png", &over), Err(PutError::Full)));
    assert!(!over.exists(), "a refused put is unstaged");
    assert!(!root.join("t_1").join("c.png").exists());
    // Another terminal has its own budget.
    put(&root, &id("t_2"), "a.png", b"x").expect("put");
}

#[test]
fn a_terminals_files_go_with_it_and_the_sweep_keeps_known_ones() {
    let tmp = TempDir::new();
    let root = tmp.0.join("files");
    for t in ["t_1", "t_2", "t_3"] {
        put(&root, &id(t), "a.png", b"x").expect("put");
    }
    fs::write(root.join("notes.txt"), b"not a terminal").expect("write");
    stage(&root, b"left by a stopped daemon").expect("staged");
    fs::create_dir_all(root.join("other")).expect("dir");
    forget(&root, &id("t_1")).expect("forgotten");
    assert!(!root.join("t_1").exists());
    // Forgetting a terminal without files is no error.
    forget(&root, &id("t_9")).expect("nothing to forget");
    sweep(&root, &[id("t_3")]);
    assert!(!root.join("t_2").exists());
    assert!(root.join("t_3").join("a.png").is_file());
    assert!(root.join("notes.txt").is_file() && root.join("other").is_dir());
    assert!(!root.join(STAGING).exists(), "the sweep removes staged puts");
    // A missing root sweeps nothing.
    sweep(&tmp.0.join("missing"), &[]);
}

/// An error other than a taken name ends the put at once, and a dir that cannot be removed is an error (a missing
/// one is not).
#[test]
fn io_errors_are_reported_not_retried() {
    // A file where the terminal's dir belongs fails for every user, root and admin included.
    let tmp = TempDir::new();
    let root = tmp.0.join("files");
    let t = id("t_1");
    fs::create_dir_all(&root).expect("root");
    fs::write(root.join("t_1"), b"in the way").expect("blocker");
    put(&root, &t, "a.png", b"x").expect_err("no dir to publish into");
    assert_eq!(staged(&root), 0, "a refused put removes its staged file");
    let stuck = forget(&root, &t).expect_err("not a dir");
    assert_ne!(stuck.kind(), io::ErrorKind::NotFound);
    assert!(root.join("t_1").is_file());

    // Only a taken name moves on to the next one; any other error ends the claim at once, as is.
    let mut tries = 0;
    let denied = create_first(
        |n| PathBuf::from(format!("f-{n}")),
        |_| -> io::Result<()> {
            tries += 1;
            Err(io::Error::from(io::ErrorKind::PermissionDenied))
        },
    )
    .expect_err("denied");
    assert_eq!((denied.kind(), tries), (io::ErrorKind::PermissionDenied, 1));
    let (taken, ()) = create_first(
        |n| PathBuf::from(format!("f-{n}")),
        |path| match path.to_str() {
            Some("f-1" | "f-2") => Err(io::Error::from(io::ErrorKind::AlreadyExists)),
            _ => Ok(()),
        },
    )
    .expect("free name");
    assert_eq!(taken, PathBuf::from("f-3"));
    let full = create_first(
        |n| PathBuf::from(format!("f-{n}")),
        |_| -> io::Result<()> { Err(io::Error::from(io::ErrorKind::AlreadyExists)) },
    )
    .expect_err("every name taken");
    assert_eq!(full.kind(), io::ErrorKind::AlreadyExists);
}

/// A staged name another put (or a stopped daemon) left is skipped, never overwritten.
#[test]
fn a_taken_staging_name_is_skipped() {
    let tmp = TempDir::new();
    let root = tmp.0.join("files");
    let first = root.join(STAGING).join(format!("put-{}-1", std::process::id()));
    fs::create_dir_all(root.join(STAGING)).expect("staging");
    fs::write(&first, b"older").expect("older put");
    let path = stage(&root, b"new").expect("stage");
    assert_ne!(path, first);
    assert_eq!(fs::read(&first).expect("older put"), b"older");
    assert_eq!(fs::read(&path).expect("staged"), b"new");
}
