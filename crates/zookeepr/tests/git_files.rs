//! `files.list|read|find` against real folders, with git and without: what is listed and greyed, what is read as what,
//! nothing that waits on a FIFO or leads out of the worktree, and the best match first.

mod view_repo;

use std::fs;

use view_repo::Repo;
use zookeepr::files;
use zookeepr_proto::base64;
use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::files::{EntryKind, FileContent, FileEntries, FilePart, FilesIcon, FilesPart, ICON_PART};

fn rows(entries: &FileEntries) -> Vec<(&str, EntryKind, bool)> {
    entries
        .entries
        .iter()
        .map(|e| (e.name.as_str(), e.kind, e.ignored))
        .collect()
}

#[test]
fn a_folder_is_listed_folders_first_with_the_ignored_marked() {
    use EntryKind::{Dir, File};
    let repo = Repo::with(&[
        (".gitignore", "target/\n*.log\n"),
        ("src/main.rs", "m\n"),
        ("tracked.log", "t\n"),
    ]);
    // A tracked file is not ignored, whatever the patterns say.
    repo.git(&["add", "-f", "tracked.log"]);
    repo.write("target/debug/app", "x");
    repo.write("src/debug.log", "x");
    repo.write("Zed.txt", "x");
    repo.write("abc.log", "x");
    let root = files::list(&repo.root, "", Some(&repo.view())).unwrap();
    assert_eq!(
        rows(&root),
        [
            ("src", Dir, false),
            ("target", Dir, true),
            (".gitignore", File, false),
            ("abc.log", File, true),
            ("tracked.log", File, false),
            ("Zed.txt", File, false),
        ],
        "and no .git"
    );
    assert!(!root.more);
    let src = files::list(&repo.root, "src/", Some(&repo.view())).unwrap();
    assert_eq!(rows(&src), [("debug.log", File, true), ("main.rs", File, false)]);
    let inside_ignored = files::list(&repo.root, "target/debug", Some(&repo.view())).unwrap();
    assert_eq!(rows(&inside_ignored), [("app", File, true)]);
    let plain = files::list(&repo.root, "", None).unwrap();
    assert!(plain.entries.iter().all(|e| !e.ignored));
    for (dir, code) in [
        ("nowhere", ErrorCode::PathNotFound),
        ("Zed.txt", ErrorCode::PathNotFound),
        ("..", ErrorCode::BadRequest),
        ("src/../..", ErrorCode::BadRequest),
        ("/", ErrorCode::BadRequest),
    ] {
        let err = files::list(&repo.root, dir, None).unwrap_err();
        assert_eq!(err.code, code, "{dir}: {}", err.message);
    }
}

#[cfg(unix)]
#[test]
fn names_that_are_not_text_or_look_like_patterns() {
    use std::os::unix::ffi::OsStrExt;
    let repo = Repo::with(&[(".gitignore", "a?b\n:x\n")]);
    repo.write("a\nb", "x");
    repo.write(":x", "x");
    repo.write(":(top)y", "x");
    fs::write(repo.path("").join(std::ffi::OsStr::from_bytes(b"caf\xe9")), "x").unwrap();
    std::os::unix::fs::symlink("nowhere", repo.path("broken")).unwrap();
    std::os::unix::fs::symlink(".git", repo.path("link")).unwrap();
    let listed = files::list(&repo.root, "", Some(&repo.view())).unwrap();
    let found: Vec<(&str, bool)> = listed.entries.iter().map(|e| (e.name.as_str(), e.ignored)).collect();
    assert_eq!(
        found,
        [
            ("link", false),
            (".gitignore", false),
            (":(top)y", false),
            (":x", true),
            ("a\nb", true),
            ("caf\u{fffd}", false),
            ("broken", false),
        ]
    );
    assert_eq!(listed.entries[6].kind, EntryKind::Other);
}

#[test]
fn a_file_is_text_a_picture_or_binary() {
    let repo = Repo::with(&[("crlf", "a\r\nb\r\n"), ("sub/empty", "")]);
    let text = |text: &str, size, more| FileContent::Text {
        text: text.into(),
        size,
        more,
    };
    let read = |path: &str| files::read(&repo.root, path);
    assert_eq!(read("crlf").unwrap(), text("a\r\nb\r\n", 6, false));
    assert_eq!(read("sub/empty").unwrap(), text("", 0, false));
    repo.write("latin1", b"caf\xe9\n");
    assert_eq!(read("latin1").unwrap(), text("caf\u{fffd}\n", 5, false));
    repo.write("pic.dat", b"\x89PNG\r\n\x1a\n\0\0\0");
    assert_eq!(
        read("pic.dat").unwrap(),
        FileContent::Picture {
            data: "iVBORw0KGgoAAAA=".into(),
            size: 11
        }
    );
    repo.write("bin", b"ab\0cd");
    assert_eq!(read("bin").unwrap(), FileContent::Binary { size: 5 });
    // Cut in the middle of a two-byte letter: the half is left out, not replaced.
    let long = format!("x{}", "é".repeat(files::MAX_TEXT / 2));
    repo.write("long", &long);
    let FileContent::Text { text, size, more } = read("long").unwrap() else {
        panic!("text");
    };
    assert_eq!((text.len(), size, more), (files::MAX_TEXT - 1, long.len() as u64, true));
    assert!(text.ends_with('é'));
    for (path, code) in [
        ("nowhere", ErrorCode::PathNotFound),
        ("sub", ErrorCode::BadRequest),
        ("sub/", ErrorCode::BadRequest),
        ("", ErrorCode::BadRequest),
        ("../gitconfig", ErrorCode::BadRequest),
        ("/etc/hostname", ErrorCode::BadRequest),
    ] {
        let err = read(path).unwrap_err();
        assert_eq!(err.code, code, "{path}: {}", err.message);
    }
}

/// Windows signs in at the server that a link names as soon as something looks at what is behind it. Here it is this computer, so
/// that a look costs nothing; one that follows the link would tell a file that is not there from one that is refused.
#[cfg(windows)]
#[test]
fn a_link_to_a_share_is_refused_behind_other_links_too() {
    use std::os::windows::fs::{symlink_dir, symlink_file};
    let repo = Repo::with(&[("a.txt", "a\n"), ("old/x", "x\n")]);
    let at = |name: &str| std::path::Path::new(&repo.root).join(name);
    let share = r"\\localhost\zk-no-share\x";
    symlink_file(share, at("far")).expect("a link: it needs an administrator, as the runners are, or developer mode");
    symlink_file("far", at("near")).unwrap();
    symlink_file("a.txt", at("own")).unwrap();
    fs::remove_dir_all(at("old")).unwrap();
    symlink_dir(r"\\localhost\zk-no-share", at("old")).unwrap();
    let listed = files::list(&repo.root, "", None).unwrap();
    use EntryKind::{File, Other};
    assert_eq!(
        rows(&listed),
        [
            ("a.txt", File, false),
            ("own", File, false),
            ("far", Other, false),
            ("near", Other, false),
            ("old", Other, false)
        ]
    );
    for path in ["far", "near", "old/x"] {
        let err = files::read(&repo.root, path).unwrap_err();
        assert_eq!(err.code, ErrorCode::BadRequest, "{path}: {}", err.message);
        assert_eq!(files::locate::locate(&repo.root, None, None, &[path.to_owned()]), None);
    }
    // git still knows `old/x`.
    let found = files::find(&repo.root, "x", Some(&repo.view())).unwrap();
    assert!(!found.paths.contains(&"old/x".to_owned()), "{found:?}");
}

/// Every other look at what a repository names: the share is there and holds what is asked for, so that a look that got to it
/// would find it. It is this computer's own drive, which an administrator reaches that way.
#[cfg(windows)]
#[test]
fn nothing_of_a_repository_leads_to_a_share() {
    use std::os::windows::fs::{symlink_dir, symlink_file};
    use zookeepr::files::here::{Entry, Here};
    use zookeepr::git::find;
    let repo = Repo::with(&[("a.png", "a\n"), ("real/x", "x\n")]);
    let at = |name: &str| std::path::Path::new(&repo.root).join(name);
    let share = |name: &str| format!(r"\\localhost\{}", at(name).display().to_string().replacen(':', "$", 1));
    assert_eq!(fs::read(share("a.png")).expect("the share of the drive"), b"a\n");
    symlink_dir(share("real"), at("far")).unwrap();
    symlink_dir("far", at("near")).unwrap();
    symlink_file(share("a.png"), at("logo.png")).unwrap();
    for name in ["far/x", "near/x"] {
        assert!(
            Here::inside(&repo.root, name).is_err() && Here::named(&at(name)).is_err(),
            "{name}"
        );
        assert!(Entry::at(&repo.root, name).is_none(), "{name}");
    }
    let link = Entry::at(&repo.root, "logo.png").expect("a link is what stands there");
    assert!(link.link().is_some() && link.file().is_none());
    let icon = |path: String| {
        let (from, stamp) = (0, String::new());
        files::icon(FilesIcon { path, from, stamp }).map_err(|err| err.code)
    };
    assert_eq!(icon(at("logo.png").display().to_string()), Err(ErrorCode::BadRequest));
    // Who chose a file on a share gets it.
    assert!(icon(share("a.png")).is_ok());

    // A `.git` that is a link to a repository there, and one whose text names it.
    fs::create_dir(at("linked")).unwrap();
    symlink_dir(share(".git"), at("linked/.git")).unwrap();
    assert!(find::has_git(&at("")) && !find::has_git(&at("linked")));
    fs::create_dir(at("named")).unwrap();
    fs::write(at("named/.git"), format!("gitdir: {}\n", share(".git/worktrees/x"))).unwrap();
    let nowhere = std::path::Path::new(r"C:\nowhere");
    let found = find::checkout_above(&at("named"), nowhere, &[]);
    assert_eq!(found.as_deref(), Some(&*at("named")));
}

/// A large file comes in parts, begins anew when it is written meanwhile, and one that did not change is not sent again.
#[test]
fn a_file_comes_in_parts() {
    let repo = Repo::with(&[("sub/empty", "")]);
    let bytes: Vec<u8> = (0..files::MAX_PART + 100).map(|at| (at % 251) as u8).collect();
    repo.write("big.pdf", &bytes);
    let part = |path: &str, from: u64, stamp: &str| {
        files::part(
            &repo.root,
            &FilesPart {
                worktree: String::new(),
                path: path.into(),
                from,
                stamp: stamp.into(),
            },
        )
    };
    let data = |part: &FilePart| zookeepr_proto::base64::decode(&part.data).unwrap();
    let first = part("big.pdf", 0, "").unwrap();
    assert_eq!((first.from, first.size), (0, bytes.len() as u64));
    let second = part("big.pdf", files::MAX_PART as u64, &first.stamp).unwrap();
    assert_eq!((second.from, &second.stamp), (files::MAX_PART as u64, &first.stamp));
    assert!([data(&first), data(&second)].concat() == bytes, "whole again");
    for from in [bytes.len() as u64, u64::MAX] {
        let end = part("big.pdf", from, &first.stamp).unwrap();
        assert_eq!((end.from, end.data.as_str()), (bytes.len() as u64, ""), "nothing new");
    }
    repo.write("big.pdf", b"other");
    let anew = part("big.pdf", 3, &first.stamp).unwrap();
    assert_eq!((anew.from, data(&anew)), (0, b"other".to_vec()));
    assert_eq!(part("sub/empty", 0, "").unwrap().size, 0);
    for (path, code) in [
        ("nowhere", ErrorCode::PathNotFound),
        ("sub", ErrorCode::BadRequest),
        ("../gitconfig", ErrorCode::BadRequest),
    ] {
        assert_eq!(part(path, 0, "").unwrap_err().code, code, "{path}");
    }
}

/// What a text names is read only where the worktree has it itself; the user's own click goes wherever a link does.
#[cfg(unix)]
#[test]
fn a_picture_a_text_names_is_not_read_through_a_link_out_of_the_worktree() {
    let repo = Repo::with(&[("docs/a.txt", "own\n")]);
    let outside = repo.path("..").join("outside.txt");
    fs::write(&outside, "secret\n").unwrap();
    let link = |target: &std::path::Path, name: &str| std::os::unix::fs::symlink(target, repo.path(name)).unwrap();
    link("docs".as_ref(), "in");
    link(&outside, "out");
    link("../..".as_ref(), "docs/up");
    let text = |read: Result<FileContent, _>| match read {
        Ok(FileContent::Text { text, .. }) => Ok(text),
        Ok(other) => panic!("{other:?}"),
        Err(err) => {
            let err: zookeepr_proto::error::ErrorBody = err;
            Err(err.code)
        }
    };
    let own = |path: &str| text(files::read_own(&repo.root, path));
    assert_eq!(own("docs/a.txt").as_deref(), Ok("own\n"));
    assert_eq!(own("in/a.txt").as_deref(), Ok("own\n"));
    for path in ["out", "docs/up/outside.txt", "in/up/outside.txt"] {
        assert_eq!(own(path), Err(ErrorCode::BadRequest), "{path}");
        assert_eq!(text(files::read(&repo.root, path)).as_deref(), Ok("secret\n"), "{path}");
    }
}

/// Opening a FIFO waits for a writer that never comes.
#[cfg(unix)]
#[test]
fn a_fifo_and_a_device_are_refused_at_once() {
    let repo = Repo::with(&[("f", "x\n")]);
    let made = std::process::Command::new("mkfifo")
        .arg(repo.path("fifo"))
        .status()
        .unwrap();
    assert!(made.success());
    std::os::unix::fs::symlink("/dev/zero", repo.path("zero")).unwrap();
    for path in ["fifo", "zero"] {
        let err = files::read(&repo.root, path).unwrap_err();
        assert_eq!(err.code, ErrorCode::BadRequest, "{path}: {}", err.message);
    }
    let listed = files::list(&repo.root, "", None).unwrap();
    assert!(
        listed
            .entries
            .iter()
            .any(|e| e.name == "fifo" && e.kind == EntryKind::Other)
    );
}

#[test]
fn find_looks_at_what_git_has_and_does_not_ignore() {
    let repo = Repo::with(&[
        (".gitignore", "build/\n"),
        ("src/ipc/conn.rs", "c"),
        ("src/conn_pool.rs", "c"),
        ("docs/conn.md", "c"),
        ("gone/conn.rs", "c"),
    ]);
    repo.write("src/new_conn.rs", "c");
    repo.write("build/conn.o", "c");
    fs::remove_file(repo.path("gone/conn.rs")).unwrap();
    let found = files::find(&repo.root, "conn", Some(&repo.view())).unwrap();
    assert_eq!(
        found.paths,
        ["docs/conn.md", "src/ipc/conn.rs", "src/conn_pool.rs", "src/new_conn.rs"]
    );
    assert!(!found.partial);
    for n in 0..150 {
        repo.write(&format!("many/file{n:03}"), "x");
    }
    let many = files::find(&repo.root, "file", Some(&repo.view())).unwrap();
    assert_eq!(many.paths.len(), zookeepr_proto::files::FOUND_MAX);
}

#[test]
fn without_git_find_walks() {
    let repo = Repo::unborn();
    repo.write("a/b/needle.txt", "x");
    repo.write("needle", "x");
    repo.write(".git/needle", "x");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&repo.root, repo.path("a/loop")).unwrap();
    let found = files::find(&repo.root, "NEEDLE", None).unwrap();
    assert_eq!(found.paths, ["needle", "a/b/needle.txt"]);
    assert!(!found.partial);
}

/// The rights of a folder are no fault of zookeepr: containers leave folders of root in many a repository.
#[cfg(unix)]
#[test]
fn a_folder_one_may_not_read_is_refused() {
    use std::os::unix::fs::PermissionsExt as _;
    let repo = Repo::with(&[("d/f", "x")]);
    let rights = |mode| fs::set_permissions(repo.path("d"), fs::Permissions::from_mode(mode)).unwrap();
    rights(0o000);
    let refused = files::list(&repo.root, "d", None);
    let read = files::read(&repo.root, "d/f");
    rights(0o755);
    assert_eq!(refused.unwrap_err().code, ErrorCode::NotAvailable);
    assert_eq!(read.unwrap_err().code, ErrorCode::NotAvailable);
}

/// AC-PROJ-44: a picture that is an icon comes in small parts from wherever it is; nothing else is given out this way.
#[test]
fn an_icon_is_given_out_and_nothing_else() {
    let repo = Repo::with(&[("a", "a\n")]);
    let at = |name: &str| repo.path(name).to_string_lossy().into_owned();
    let ask = |path: String, from: u64, stamp: &str| {
        files::icon(FilesIcon {
            path,
            from,
            stamp: stamp.to_owned(),
        })
    };
    let file: Vec<u8> = (0..ICON_PART + 5).map(|n| n as u8).collect();
    std::fs::write(at("a.png"), &file).expect("a picture");
    let first = ask(at("a.png"), 0, "").expect("the beginning");
    let last = ask(at("a.png"), ICON_PART as u64, &first.stamp).expect("the end");
    assert_eq!((first.size, last.from), (file.len() as u64, ICON_PART as u64));
    let read = [&first.data, &last.data].map(|data| base64::decode(data).expect("base64"));
    assert_eq!(read.concat(), file);
    std::fs::write(at("key"), "secret").expect("another file");
    std::fs::create_dir(at("dir.png")).expect("a folder");
    let large = std::fs::File::create(at("large.png")).expect("a file");
    large.set_len(files::MAX_PICTURE as u64 + 1).expect("sparse");
    for (path, code) in [
        (at("key"), ErrorCode::BadRequest),
        ("a.png".to_owned(), ErrorCode::BadRequest),
        (at("dir.png"), ErrorCode::BadRequest),
        (at("large.png"), ErrorCode::BadRequest),
        (at("gone.png"), ErrorCode::PathNotFound),
    ] {
        assert_eq!(ask(path.clone(), 0, "").map_err(|err| err.code), Err(code), "{path}");
    }
}
