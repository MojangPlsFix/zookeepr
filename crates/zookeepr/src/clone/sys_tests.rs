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
    let checkout = Path::new(&entry.work).join("zoo");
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
    fs::write(target.join("src"), "mine").unwrap();
    let err = place(&entry, &checkout).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(names(&checkout), [".git", "src"], "all of it is back");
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
    entry.filling = true;
    fs::rename(checkout.join("src"), target.join("src")).unwrap();
    assert!(recover(&entry, None));
    assert_eq!(names(&target), [".git", "src"]);
    // Again, as when it dies before it could forget it.
    assert!(recover(&entry, None));
    assert_eq!(names(&target), [".git", "src"]);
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
        let journal = Arc::new(Journal::default());
        journal.open(&store::Env::system(), &file);
        journal
    };
    let journal = open();
    journal.note_added("/p/zoo");
    assert_eq!(journal.added().as_deref(), Some("/p/zoo"), "known before it is on disk");
    journal.write_added();
    journal.note(&entry).unwrap();
    let next = open();
    assert_eq!(
        (next.left(), next.added().as_deref()),
        (vec![entry.clone()], Some("/p/zoo"))
    );
    next.forget(&entry);
    assert!(open().left().is_empty());

    let newer = r#"{"version":999}"#;
    fs::write(&file, newer).unwrap();
    open().note(&entry).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), newer);
}
