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
}

#[test]
fn a_terminals_files_go_with_it_and_the_sweep_keeps_known_ones() {
    let tmp = TempDir::new();
    let root = tmp.0.join("files");
    for t in ["t_1", "t_2", "t_3"] {
        put(&root, &id(t), "a.png", b"x").expect("put");
    }
    fs::write(root.join("notes.txt"), b"not a terminal").expect("write");
    fs::create_dir_all(root.join("other")).expect("dir");
    forget(&root, &id("t_1")).expect("forgotten");
    assert!(!root.join("t_1").exists());
    // Forgetting a terminal without files is no error.
    forget(&root, &id("t_9")).expect("nothing to forget");
    sweep(&root, &[id("t_3")]);
    assert!(!root.join("t_2").exists());
    assert!(root.join("t_3").join("a.png").is_file());
    assert!(root.join("notes.txt").is_file() && root.join("other").is_dir());
    // A missing root sweeps nothing.
    sweep(&tmp.0.join("missing"), &[]);
}

/// An error other than a taken name ends the put at once, and a dir that cannot be removed is an error (a missing
/// one is not).
#[cfg(unix)]
#[test]
fn io_errors_are_reported_not_retried() {
    use std::os::unix::fs::PermissionsExt as _;
    let tmp = TempDir::new();
    let root = tmp.0.join("files");
    let t = id("t_1");
    put(&root, &t, "a.png", b"x").expect("put");
    let locked = root.join("t_1");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).expect("chmod");
    let denied = put(&root, &t, "b.png", b"y").expect_err("read-only dir");
    fs::set_permissions(&root, fs::Permissions::from_mode(0o555)).expect("chmod");
    let stuck = forget(&root, &t).expect_err("read-only parent");
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).expect("chmod");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("chmod");
    // Root ignores permissions: the check then has nothing to prove.
    if denied.kind() == io::ErrorKind::PermissionDenied {
        assert_eq!(stuck.kind(), io::ErrorKind::PermissionDenied);
    }
    assert_ne!(
        denied.kind(),
        io::ErrorKind::AlreadyExists,
        "not retried as a taken name"
    );
}
