//! What a clone puts on the disk and takes off it again, without git.

use std::fs;

use zookeepr_proto::repo_address::{Parsed, parse};

use super::*;
use crate::agent::scratch::Scratch;

fn address(text: &str) -> Address {
    match parse(text) {
        Parsed::Address(address) => address,
        other => panic!("{other:?}"),
    }
}

/// A finished checkout as git leaves it in the working folder of `entry`.
fn cloned(entry: &Entry) -> PathBuf {
    let checkout = Path::new(&entry.work).join(journal::CHECKOUT);
    fs::create_dir_all(checkout.join(".git/refs")).unwrap();
    fs::create_dir_all(checkout.join("src")).unwrap();
    fs::write(checkout.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(checkout.join("src/main.rs"), "fn main() {}\n").unwrap();
    checkout
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn a_clone_works_beside_its_target_and_takes_its_place() {
    let t = Scratch::new("clone-beside");
    let target = t.path().join("a/b/zoo");
    let entry = planned(&target, 7);
    let made = [t.path().join("a"), t.path().join("a/b")];
    assert_eq!(entry.made, made.map(|dir| dir.to_string_lossy().into_owned()));
    make(&entry).unwrap();
    let checkout = cloned(&entry);
    assert!(!target.exists());
    place(&entry, &checkout).unwrap();
    assert!(clean(&entry));
    assert_eq!(names(&t.path().join("a/b")), ["zoo"]);
    assert_eq!(names(&target), [".git", "src"]);
}

#[test]
fn a_failed_clone_takes_away_what_it_made_and_nothing_else() {
    let t = Scratch::new("clone-failed");
    let entry = planned(&t.path().join("a/b/zoo"), 7);
    make(&entry).unwrap();
    cloned(&entry);
    assert!(clean(&entry));
    assert_eq!(names(t.path()), Vec::<String>::new());

    // Somebody used one of the folders meanwhile; and one that was there before stays though it is empty.
    let entry = planned(&t.path().join("a/b/zoo"), 8);
    make(&entry).unwrap();
    fs::write(t.path().join("a/notes"), "mine").unwrap();
    assert!(clean(&entry));
    assert_eq!(names(&t.path().join("a")), ["notes"]);
    let empty = t.path().join("empty");
    fs::create_dir(&empty).unwrap();
    let entry = planned(&empty, 9);
    assert!(entry.made.is_empty());
    assert_eq!(
        Path::new(&entry.work).parent(),
        Some(empty.as_path()),
        "it may be a disk of its own"
    );
    make(&entry).unwrap();
    cloned(&entry);
    assert!(clean(&entry));
    assert_eq!(names(&empty), Vec::<String>::new());
}

#[test]
fn an_empty_folder_is_filled_and_gives_back_what_did_not_fit() {
    let t = Scratch::new("clone-fill");
    let target = t.path().join("zoo");
    fs::create_dir(&target).unwrap();
    let mut entry = planned(&target, 7);
    make(&entry).unwrap();
    let checkout = cloned(&entry);
    entry.filling = true;
    // Written there while git ran: it is the user's, and the clone gives up without a trace.
    for name in ["other", "src"] {
        fs::write(target.join(name), "mine").unwrap();
        let err = place(&entry, &checkout).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists, "{name}");
        assert_eq!(names(&checkout), [".git", "src"], "all of it stays there");
        if name == "other" {
            fs::remove_file(target.join(name)).unwrap();
        }
    }
    assert!(clean(&entry));
    assert_eq!(names(&target), ["src"]);
    assert_eq!(fs::read_to_string(target.join("src")).unwrap(), "mine");

    fs::remove_file(target.join("src")).unwrap();
    make(&entry).unwrap();
    place(&entry, &cloned(&entry)).unwrap();
    assert!(clean(&entry));
    assert_eq!(names(&target), [".git", "src"]);
}

#[test]
fn a_target_that_came_meanwhile_is_left_alone() {
    let t = Scratch::new("clone-came");
    let target = t.path().join("zoo");
    let entry = planned(&target, 7);
    make(&entry).unwrap();
    let checkout = cloned(&entry);
    fs::create_dir(&target).unwrap();
    assert_eq!(
        place(&entry, &checkout).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert!(clean(&entry));
    assert_eq!(names(t.path()), ["zoo"]);
}

/// The core died in the middle of a clone: before git was done nothing of it stays, after that it is finished.
#[test]
fn the_next_core_ends_what_the_last_one_began() {
    let t = Scratch::new("clone-recover");
    let entry = planned(&t.path().join("a/zoo"), 7);
    make(&entry).unwrap();
    cloned(&entry);
    assert!(recover(&entry, None));
    assert_eq!(names(t.path()), Vec::<String>::new());

    let target = t.path().join("zoo");
    fs::create_dir(&target).unwrap();
    let mut entry = planned(&target, 8);
    make(&entry).unwrap();
    let checkout = cloned(&entry);
    // The repository git's configuration was read from is none that was cloned.
    let probe = Path::new(&entry.work).join(journal::PROBE).join(".git");
    fs::create_dir_all(&probe).unwrap();
    fs::write(probe.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    entry.filling = true;
    fs::rename(checkout.join("src"), target.join("src")).unwrap();
    assert!(recover(&entry, None));
    assert_eq!(names(&target), [".git", "src"]);
    // Again, as when it dies before it could forget it.
    assert!(recover(&entry, None));
    assert_eq!(names(&target), [".git", "src"]);
}

/// Whatever names the folder, and through a link: what a checkout brings along never becomes the configuration of a
/// repository that git reads.
#[test]
fn nothing_is_cloned_into_a_git_directory() {
    let t = Scratch::new("clone-git-dir");
    let dir = |name: &str| t.path().join(name);
    for made in ["app/.git/hooks", "app/src", "bare/objects", "bare/refs", "half/objects"] {
        fs::create_dir_all(dir(made)).unwrap();
    }
    for made in ["bare/HEAD", "half/HEAD"] {
        fs::write(dir(made), "ref: refs/heads/main\n").unwrap();
    }
    for refused in [
        "app/.git",
        "app/.git/zoo",
        "app/.git/hooks/new/zoo",
        "new/.git",
        "new/.GIT",
        "new/.git. ",
        "new/.git::$INDEX_ALLOCATION/zoo",
        "new/git~1",
        "bare",
        "bare/zoo",
        "bare/new/zoo",
    ] {
        assert!(in_git_dir(&dir(refused)), "{refused}");
        let entry = planned(&dir(refused), 7);
        assert_eq!(
            make(&entry).unwrap_err().kind(),
            io::ErrorKind::InvalidInput,
            "{refused}"
        );
        assert!(!Path::new(&entry.work).exists() && !dir("new").exists(), "{refused}");
    }
    for fine in [
        "app/zoo",
        "app/src/zoo",
        "half/zoo",
        "new/.github",
        "new/zoo.git",
        "new/a.git.b",
    ] {
        assert!(!in_git_dir(&dir(fine)), "{fine}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir("app/.git"), dir("link")).unwrap();
        assert!(in_git_dir(&dir("link")) && in_git_dir(&dir("link/new/zoo")));
    }
}

/// A virus scanner reads a file that was just written: Windows moves no folder with an open file in it.
#[cfg(windows)]
#[test]
fn a_file_that_is_held_for_a_moment_does_not_end_the_clone() {
    let t = Scratch::new("clone-held");
    let fill = t.path().join("fill");
    fs::create_dir(&fill).unwrap();
    for (target, filling) in [(t.path().join("zoo"), false), (fill, true)] {
        let mut entry = planned(&target, 7);
        make(&entry).unwrap();
        let checkout = cloned(&entry);
        entry.filling = filling;
        let held = fs::File::open(checkout.join("src/main.rs")).unwrap();
        assert!(
            fs::rename(checkout.join("src"), checkout.join("moved")).is_err(),
            "it is held"
        );
        let scanner = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            drop(held);
        });
        place(&entry, &checkout).unwrap();
        scanner.join().unwrap();
        assert!(clean(&entry));
        assert_eq!(names(&target), [".git", "src"]);
    }
}

/// `clones.json` may say anything: only a folder with a name of ours goes, and no link is followed.
#[test]
fn nothing_but_a_working_folder_is_ever_deleted() {
    let t = Scratch::new("clone-guard");
    let mine = t.path().join("mine");
    fs::create_dir(&mine).unwrap();
    fs::write(mine.join("file"), "mine").unwrap();
    let entry = |work: &Path| Entry {
        work: work.to_string_lossy().into_owned(),
        target: t.path().join("zoo").to_string_lossy().into_owned(),
        ..Entry::default()
    };
    assert!(!recover(&entry(&mine), None));
    let file = t.path().join(journal::work_name(1));
    fs::write(&file, "mine").unwrap();
    assert!(!recover(&entry(&file), None));
    #[cfg(unix)]
    {
        let link = t.path().join(journal::work_name(2));
        std::os::unix::fs::symlink(&mine, &link).unwrap();
        assert!(!recover(&entry(&link), None));
    }
    assert_eq!(names(&mine), ["file"]);
    assert!(file.exists());
}

#[test]
fn a_place_is_free_the_same_or_taken() {
    let t = Scratch::new("clone-look");
    let zoo = address("https://github.com/o/zoo");
    let remotes = |url: &'static str| move || Some(format!("remote.origin.url {url}\n"));
    let at = t.path().join("zoo");
    assert_eq!(look(&at, &zoo, || panic!("no git runs for nothing")), Place::Free);
    fs::create_dir(&at).unwrap();
    assert_eq!(look(&at, &zoo, || panic!("nor for an empty folder")), Place::Free);
    fs::write(at.join("file"), "").unwrap();
    assert_eq!(look(&at, &zoo, || panic!("nor for a plain one")), Place::Taken);
    fs::create_dir(at.join(".git")).unwrap();
    fs::write(at.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    assert_eq!(look(&at, &zoo, remotes("git@github.com:o/zoo.git")), Place::Same);
    assert_eq!(look(&at, &zoo, remotes("git@github.com:o/other.git")), Place::Taken);
    assert_eq!(look(&at, &zoo, || None), Place::Taken);
    assert_eq!(look(&at.join("file"), &zoo, || None), Place::Taken, "a file");
}

#[test]
fn the_journal_is_on_disk_and_leaves_a_newer_one_alone() {
    let t = Scratch::new("clone-journal");
    let file = t.path().join(journal::FILE);
    let entry = planned(&t.path().join("zoo"), 7);
    let open = || {
        let journal = Journal::default();
        journal.open(&store::Env::system(), &file);
        journal
    };
    let journal = open();
    journal.note(&entry).unwrap();
    let next = open();
    assert_eq!(next.left(), vec![entry.clone()]);
    next.forget(&entry);
    assert!(open().left().is_empty());

    let newer = r#"{"version":999}"#;
    fs::write(&file, newer).unwrap();
    open().note(&entry).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), newer);
}
