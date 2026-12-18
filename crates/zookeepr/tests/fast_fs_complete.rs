//! `fs.complete` against a real directory (M2.U2, AC-STATE-24 daemon half): the planned listing read by the IO
//! shell, on Linux with POSIX paths and on Windows with drive-letter paths in either separator and case; every
//! UNC form is refused before any IO.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use zookeepr::core::fs_complete::plan;
use zookeepr::ipc::fs_list::complete;
use zookeepr_proto::error::ErrorCode;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "zk-fs-complete-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        TempDir(fs::canonicalize(&dir).unwrap())
    }

    /// The directory as plain text, without a Windows `\\?\` verbatim prefix.
    fn text(&self) -> String {
        let s = self.0.to_str().unwrap();
        s.strip_prefix(r"\\?\").unwrap_or(s).to_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The completions of `prefix` in an environment whose home folder is `home`.
fn completions_at(home: &str, prefix: &str) -> Vec<String> {
    complete(&plan(cfg!(windows), home, prefix).unwrap())
}

/// The completions of an absolute `prefix`.
fn completions(prefix: &str) -> Vec<String> {
    completions_at("", prefix)
}

fn tree() -> TempDir {
    let tmp = TempDir::new();
    for dir in ["zookeepr", "Zed", "zebra", "other", ".zcache"] {
        fs::create_dir(tmp.0.join(dir)).unwrap();
    }
    fs::write(tmp.0.join("zoo.txt"), b"x").unwrap();
    tmp
}

#[test]
fn lists_matching_subdirectories_only() {
    let tmp = tree();
    let sep = std::path::MAIN_SEPARATOR;
    let root = tmp.text();
    let under = |name: &str| format!("{root}{sep}{name}");
    let found = completions(&under("z"));
    if cfg!(windows) {
        assert_eq!(
            found,
            [under("zebra"), under("Zed"), under("zookeepr")],
            "case-insensitive"
        );
    } else {
        assert_eq!(found, [under("zebra"), under("zookeepr")], "case-sensitive");
    }
    assert_eq!(completions(&under(".z")), [under(".zcache")]);
    assert_eq!(completions(&under("none")), Vec::<String>::new());
    assert_eq!(completions(&format!("{root}{sep}missing{sep}x")), Vec::<String>::new());
}

#[test]
fn home_relative_and_empty_prefixes_list_the_home_folders() {
    let tmp = tree();
    let home = tmp.text();
    let sep = std::path::MAIN_SEPARATOR;
    let at = |prefix: &str| completions_at(&home, prefix);
    // Nothing typed: home's folders (the hidden one stays out), spelled as bare names.
    assert_eq!(at(""), ["other", "zebra", "Zed", "zookeepr"]);
    // A bare name: the folders of home that start with it.
    assert_eq!(at("zoo"), ["zookeepr"]);
    assert_eq!(at(".z"), [".zcache"]);
    assert_eq!(at("none"), Vec::<String>::new());
    // `~` completes to `~/`, and `~/zo` keeps the `~/`.
    assert_eq!(
        at("~"),
        [
            format!("~{sep}other"),
            format!("~{sep}zebra"),
            format!("~{sep}Zed"),
            format!("~{sep}zookeepr")
        ]
    );
    assert_eq!(at("~/zoo"), ["~/zookeepr"]);
    // A relative path goes down from home.
    fs::create_dir_all(tmp.0.join("zookeepr").join("crates")).unwrap();
    assert_eq!(at("zookeepr/c"), ["zookeepr/crates"]);
    assert_eq!(at("~/zookeepr/"), ["~/zookeepr/crates"]);
}

#[cfg(unix)]
#[test]
fn links_are_never_followed() {
    // A link may lead onto a share or a hung volume: completion offers real directories only.
    let tmp = tree();
    std::os::unix::fs::symlink(tmp.0.join("zookeepr"), tmp.0.join("zlink")).unwrap();
    std::os::unix::fs::symlink(tmp.0.join("zoo.txt"), tmp.0.join("zfile")).unwrap();
    let root = tmp.text();
    assert_eq!(completions(&format!("{root}/zl")), Vec::<String>::new());
    assert_eq!(completions(&format!("{root}/zf")), Vec::<String>::new());
    assert_eq!(completions(&format!("{root}/zoo")), [format!("{root}/zookeepr")]);
}

#[cfg(windows)]
#[test]
fn junctions_are_never_followed() {
    let tmp = tree();
    let root = tmp.text();
    let made = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(format!(r"{root}\zjunction"))
        .arg(format!(r"{root}\zookeepr"))
        .output()
        .unwrap();
    assert!(made.status.success(), "mklink /J: {made:?}");
    assert_eq!(
        completions(&format!(r"{root}\zj")),
        Vec::<String>::new(),
        "a junction is a reparse point"
    );
    assert_eq!(completions(&format!(r"{root}\zoo")), [format!(r"{root}\zookeepr")]);
}

#[cfg(windows)]
#[test]
fn drive_letter_spellings_are_kept() {
    let tmp = tree();
    let root = tmp.text();
    // `C:\Users\…\Temp\…` typed as `c:/Users/…/Temp/…/zo`.
    let forward = format!("{}{}", root[..1].to_lowercase(), root[1..].replace('\\', "/"));
    assert_eq!(completions(&format!("{forward}/zo")), [format!("{forward}/zookeepr")]);
    assert_eq!(completions(&format!("{root}\\ZOO")), [format!("{root}\\zookeepr")]);
    // A bare drive lists its root.
    let drive = &root[..2];
    let top = completions(drive);
    assert!(top.iter().all(|p| p.starts_with(&format!("{drive}\\"))), "{top:?}");
    assert!(!top.is_empty(), "the drive root has folders");
}

#[test]
fn unc_and_driveless_prefixes_are_refused_on_windows_rules() {
    for prefix in [
        r"\\wsl$\Ubuntu\home",
        r"\\wsl.localhost\Ubuntu\",
        r"\\server\share\x",
        r"\\?\C:\x",
        r"C:src\a",
        "c:x/y",
    ] {
        let err = plan(true, r"C:\Users\u", prefix).expect_err(prefix);
        assert_eq!(err.code, ErrorCode::BadRequest, "{prefix}");
    }
    assert_eq!(
        plan(true, r"C:\Users\u", r"\\wsl$\Ubuntu\home")
            .unwrap_err()
            .hint
            .as_deref(),
        Some("add it in environment wsl:Ubuntu")
    );
}
