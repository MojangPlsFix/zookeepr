//! The skill stub's IO on a real directory: a file changed between the read and the write or delete is left as
//! found, a symlink is never zookeepr's, and no scratch file outlives an operation.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::layout::SkillRoots;
#[cfg(unix)]
use zookeepr_proto::skill::SkillTarget;

use super::*;
use crate::skill::seal;

const EARLIER: &str = "---\nname: zookeepr\n---\n<!-- zookeepr:managed v1 -->\nRun `zookeepr skill`.\n";
const MINE: &str = "# my own skill\n";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "zk-skill-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        TempDir(dir)
    }

    /// The `zookeepr/` skill root and its `SKILL.md`, the root created.
    fn root(&self) -> (PathBuf, PathBuf) {
        let dir = self.0.join("zookeepr");
        fs::create_dir_all(&dir).expect("skill root");
        let file = dir.join(FILE);
        (dir, file)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `dir` opened: the handle every operation takes.
fn open(dir: &Path) -> PinnedDir {
    PinnedDir::open(dir).expect("open").expect("the skill root exists")
}

/// A `roots` whose two targets are both `dir`.
fn roots(dir: &Path) -> SkillRoots {
    SkillRoots {
        claude: dir.to_owned(),
        agents: dir.to_owned(),
    }
}

/// The names in `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("read dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn a_file_created_after_the_read_is_not_overwritten() {
    let tmp = TempDir::new();
    let (dir, file) = tmp.root();
    // Read as missing, then the user writes their own skill before the install publishes.
    fs::write(&file, MINE).unwrap();
    assert_eq!(publish(&open(&dir), stub().as_bytes()).unwrap(), Outcome::Changed);
    assert_eq!(fs::read_to_string(&file).unwrap(), MINE);
    assert_eq!(names(&dir), [FILE]);
}

#[test]
fn a_stub_edited_after_the_read_is_neither_replaced_nor_deleted() {
    let tmp = TempDir::new();
    let (dir, file) = tmp.root();
    let current = stub();
    // Read as an earlier stub (update) or this build's (remove), then edited by the user.
    let edited = seal(EARLIER).replace("Run", "Please run");
    fs::write(&file, &edited).unwrap();
    let held = open(&dir);
    assert_eq!(swap(&held, current.as_bytes(), &current).unwrap(), Outcome::Changed);
    assert_eq!(fs::read_to_string(&file).unwrap(), edited);
    // Without an atomic exchange too, whether the file is moved aside or held and renamed over.
    let tmp = staged(&held, current.as_bytes()).unwrap();
    assert_eq!(moved(&held, &tmp, &current).unwrap(), Outcome::Changed);
    assert_eq!(fs::read_to_string(&file).unwrap(), edited);
    #[cfg(windows)]
    {
        let tmp = staged(&held, current.as_bytes()).unwrap();
        assert_eq!(overwritten(&held, &tmp, &current).unwrap(), Outcome::Changed);
        assert_eq!(fs::read_to_string(&file).unwrap(), edited);
    }
    assert_eq!(delete(held, &current).unwrap(), Outcome::Changed);
    assert_eq!(fs::read_to_string(&file).unwrap(), edited);
    assert_eq!(names(&dir), [FILE]);
}

#[test]
fn a_stub_deleted_after_the_read_is_not_recreated() {
    let tmp = TempDir::new();
    let (dir, _) = tmp.root();
    let current = stub();
    let held = open(&dir);
    assert_eq!(swap(&held, current.as_bytes(), &current).unwrap(), Outcome::Changed);
    let tmp = staged(&held, current.as_bytes()).unwrap();
    assert_eq!(moved(&held, &tmp, &current).unwrap(), Outcome::Changed);
    #[cfg(windows)]
    {
        let tmp = staged(&held, current.as_bytes()).unwrap();
        assert_eq!(overwritten(&held, &tmp, &current).unwrap(), Outcome::Changed);
    }
    assert_eq!(delete(held, &current).unwrap(), Outcome::Changed);
    assert!(names(&dir).is_empty());
}

#[test]
fn an_unchanged_stub_is_replaced_and_deleted() {
    let tmp = TempDir::new();
    let (dir, file) = tmp.root();
    let current = stub();
    let held = open(&dir);
    fs::write(&file, seal(EARLIER)).unwrap();
    assert_eq!(swap(&held, current.as_bytes(), &current).unwrap(), Outcome::Done);
    assert_eq!(fs::read_to_string(&file).unwrap(), current);
    assert_eq!(names(&dir), [FILE]);
    fs::write(&file, seal(EARLIER)).unwrap();
    let tmp = staged(&held, current.as_bytes()).unwrap();
    assert_eq!(moved(&held, &tmp, &current).unwrap(), Outcome::Done);
    assert_eq!(fs::read_to_string(&file).unwrap(), current);
    assert_eq!(names(&dir), [FILE]);
    #[cfg(windows)]
    {
        fs::write(&file, seal(EARLIER)).unwrap();
        let tmp = staged(&held, current.as_bytes()).unwrap();
        assert_eq!(overwritten(&held, &tmp, &current).unwrap(), Outcome::Done);
        assert_eq!(fs::read_to_string(&file).unwrap(), current);
        assert_eq!(names(&dir), [FILE]);
    }
    assert_eq!(delete(held, &current).unwrap(), Outcome::Done);
    assert!(!dir.exists(), "the emptied skill root is removed");
}

/// A scratch name something already has (a stale file of an earlier process with the same pid, or anyone's) is
/// passed over: neither the exclusive create of a temp file nor the move aside replaces or removes it.
#[test]
fn scratch_names_in_use_are_passed_over_and_kept() {
    let tmp = TempDir::new();
    let (dir, file) = tmp.root();
    let held = open(&dir);
    let (a, b) = (dir.join("a"), dir.join("b"));
    fs::write(&a, MINE).unwrap();
    let names = || ["a", "b"].map(str::to_owned);
    assert_eq!(
        claim(names(), |name| held.create_new_synced(name, b"new")).unwrap(),
        "b"
    );
    assert_eq!(fs::read_to_string(&a).unwrap(), MINE);
    assert_eq!(fs::read_to_string(&b).unwrap(), "new");
    fs::remove_file(&b).unwrap();
    fs::write(&file, EARLIER).unwrap();
    assert_eq!(claim(names(), |name| held.rename_noreplace(FILE, name)).unwrap(), "b");
    assert_eq!(fs::read_to_string(&a).unwrap(), MINE);
    assert_eq!(fs::read_to_string(&b).unwrap(), EARLIER);
    // Every name in use: the claim fails and touches nothing.
    let err = claim(names(), |name| held.create_new_synced(name, b"x")).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read_to_string(&a).unwrap(), MINE);
    assert_eq!(fs::read_to_string(&b).unwrap(), EARLIER);
    // Another error ends the search at once: the source is gone, so no later name is tried.
    let tried = std::cell::Cell::new(0);
    let err = claim(["c", "d"].map(str::to_owned), |name| {
        tried.set(tried.get() + 1);
        held.rename_noreplace(FILE, name)
    })
    .unwrap_err();
    assert_eq!((err.kind(), tried.get()), (io::ErrorKind::NotFound, 1));
}

/// A held file cannot be opened for writing but can still be read, and one renamed over meanwhile (an editor's
/// atomic save) is not replaced: the rename goes ahead only while the name is still the held file.
#[cfg(windows)]
#[test]
fn a_held_file_is_not_written_and_one_renamed_over_is_not_replaced() {
    let tmp = TempDir::new();
    let (dir, file) = tmp.root();
    fs::write(&file, EARLIER).unwrap();
    let pinned = open(&dir);
    let held = pinned.hold(FILE).unwrap().expect("the file exists");
    assert!(
        fs::OpenOptions::new().write(true).open(&file).is_err(),
        "written while held"
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), EARLIER);
    assert_eq!(held.read(READ_LIMIT).unwrap(), EARLIER.as_bytes());
    let saved = dir.join("saved");
    fs::write(&saved, MINE).unwrap();
    fs::rename(&saved, &file).unwrap();
    let new = staged(&pinned, b"new").unwrap();
    assert!(!pinned.replace_held(&held, &new, FILE).unwrap());
    assert_eq!(fs::read_to_string(&file).unwrap(), MINE);
    drop(held);
    let held = pinned.hold(FILE).unwrap().expect("the file exists");
    assert!(pinned.replace_held(&held, &new, FILE).unwrap());
    assert_eq!(fs::read_to_string(&file).unwrap(), "new");
    drop(held);
    assert_eq!(names(&dir), [FILE]);
    assert!(pinned.hold("missing").unwrap().is_none());
}

/// An update on Windows never replaces a stub that an editor, holding it open for writing (without
/// `FILE_SHARE_DELETE`) across the update's read, changes before it lets go (D47, AC-SKILL-16): the hold waits for
/// the editor's handle, so the file is read only once the edit is in.
#[cfg(windows)]
#[test]
fn a_stub_edited_through_a_held_handle_during_an_update_is_kept() {
    use std::io::{Seek, Write};
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};

    let tmp = TempDir::new();
    let (dir, file) = tmp.root();
    let current = stub();
    fs::write(&file, seal(EARLIER)).unwrap();
    let edited = seal(EARLIER).replace("Run", "Please run");
    let mut editor = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(&file)
        .unwrap();
    let held = open(&dir);
    let outcome = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(60));
            editor.set_len(0).unwrap();
            editor.rewind().unwrap();
            editor.write_all(edited.as_bytes()).unwrap();
            drop(editor);
        });
        swap(&held, current.as_bytes(), &current)
    });
    assert!(!matches!(outcome, Ok(Outcome::Done)), "{outcome:?}");
    assert_eq!(fs::read_to_string(&file).unwrap(), edited);
    assert_eq!(names(&dir), [FILE]);
}

#[test]
fn a_skill_root_with_other_files_is_kept_by_a_delete() {
    let tmp = TempDir::new();
    let (dir, file) = tmp.root();
    let current = stub();
    fs::write(&file, &current).unwrap();
    fs::write(dir.join("notes.txt"), MINE).unwrap();
    assert_eq!(delete(open(&dir), &current).unwrap(), Outcome::Done);
    assert_eq!(names(&dir), ["notes.txt"]);
}

#[test]
fn reads_refuse_what_is_not_a_small_regular_file() {
    let tmp = TempDir::new();
    let (dir, file) = tmp.root();
    assert!(PinnedDir::open(&tmp.0.join("missing")).unwrap().is_none());
    let held = open(&dir);
    assert_eq!(held.read(FILE, READ_LIMIT).unwrap(), None);
    let limit = usize::try_from(READ_LIMIT).unwrap();
    fs::write(&file, "x".repeat(limit)).unwrap();
    assert_eq!(held.read(FILE, READ_LIMIT).unwrap().map(|b| b.len()), Some(limit));
    fs::write(&file, "x".repeat(limit + 1)).unwrap();
    assert!(held.read(FILE, READ_LIMIT).is_err());
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert!(held.read(FILE, READ_LIMIT).is_err());
    let not_dir = tmp.0.join("plain");
    fs::write(&not_dir, "").unwrap();
    assert!(PinnedDir::open(&not_dir).is_err());
    assert!(!matches!(PinnedDir::open(&not_dir.join("below")), Ok(Some(_))));
}

#[test]
fn create_makes_the_missing_root_and_its_parents() {
    let tmp = TempDir::new();
    let dir = tmp.0.join("a").join("b").join("zookeepr");
    let held = PinnedDir::create(&dir).unwrap();
    assert!(dir.is_dir());
    assert_eq!(publish(&held, stub().as_bytes()).unwrap(), Outcome::Done);
    assert_eq!(fs::read_to_string(dir.join(FILE)).unwrap(), stub());
    // An existing root is opened as it is.
    drop(held);
    assert!(PinnedDir::create(&dir).is_ok());
}

/// Requests from several clients at once each see a whole answer: none finds the root held by another (Windows
/// refuses a second open of a pinned root) or a file half way through another's replacement.
#[test]
fn concurrent_requests_all_succeed() {
    let tmp = TempDir::new();
    let dir = tmp.0.join("zookeepr");
    let roots = roots(&dir);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..25 {
                    run(Op::Install(None), &roots).expect("install");
                    run(Op::Remove(None), &roots).expect("remove");
                }
            });
        }
    });
    assert!(!dir.exists());
}

#[cfg(unix)]
#[test]
fn symlinks_are_never_followed_or_replaced() {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new();
    let current = stub();
    // A dangling `SKILL.md` link: not missing, so install leaves it and fails with `conflict`.
    let (dir, file) = tmp.root();
    let elsewhere = tmp.0.join("elsewhere.md");
    symlink(&elsewhere, &file).unwrap();
    let err = run(Op::Install(Some(SkillTarget::Claude)), &roots(&dir)).unwrap_err();
    assert_eq!(err.code, ErrorCode::Conflict);
    assert!(fs::symlink_metadata(&file).unwrap().is_symlink());
    assert!(!elsewhere.exists());
    // A link to this build's stub is not this build's stub: remove leaves both.
    fs::write(&elsewhere, &current).unwrap();
    let err = run(Op::Remove(Some(SkillTarget::Claude)), &roots(&dir)).unwrap_err();
    assert_eq!(err.code, ErrorCode::Conflict);
    assert_eq!(fs::read_to_string(&elsewhere).unwrap(), current);
    assert!(fs::symlink_metadata(&file).unwrap().is_symlink());
    // A skill root that is a link is not written through.
    let target = tmp.0.join("target");
    fs::create_dir(&target).unwrap();
    let linked = tmp.0.join("linked");
    symlink(&target, &linked).unwrap();
    let err = run(Op::Install(None), &roots(&linked)).unwrap_err();
    assert_eq!(err.code, ErrorCode::Conflict);
    assert!(names(&target).is_empty());
}

/// Every operation of a request goes through the root as it was opened: when the directory is replaced by a link
/// to another one right after the check, the install, update and remove all act on the directory that was checked
/// and leave the link's target alone.
#[cfg(unix)]
#[test]
fn a_root_swapped_for_a_link_after_the_check_is_not_written_through() {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new();
    let current = stub();
    let target = tmp.0.join("target");
    fs::create_dir(&target).unwrap();
    let (dir, file) = tmp.root();
    let aside = tmp.0.join("aside");
    let path = file.to_string_lossy().into_owned();
    // The swap happens after the open and before the step.
    let swapped = |op: Op| {
        let held = PinnedDir::open(&dir);
        fs::rename(&dir, &aside).unwrap();
        symlink(&target, &dir).unwrap();
        let done = process(op, held, &dir, &path, &current);
        fs::remove_file(&dir).unwrap();
        fs::rename(&aside, &dir).unwrap();
        done
    };
    // Install into an existing root without a file.
    assert_eq!(swapped(Op::Install(None)), (SkillState::Installed, None));
    assert_eq!(fs::read_to_string(&file).unwrap(), current);
    assert!(names(&target).is_empty());
    // Update of an earlier stub.
    fs::write(&file, seal(EARLIER)).unwrap();
    assert_eq!(swapped(Op::Install(None)), (SkillState::Installed, None));
    assert_eq!(fs::read_to_string(&file).unwrap(), current);
    assert_eq!(names(&dir), [FILE]);
    assert!(names(&target).is_empty());
    // Remove: the stub goes from the checked directory; the link is not removed in its place.
    fs::write(target.join(FILE), MINE).unwrap();
    assert_eq!(swapped(Op::Remove(None)), (SkillState::NotInstalled, None));
    assert!(names(&dir).is_empty());
    assert_eq!(fs::read_to_string(target.join(FILE)).unwrap(), MINE);
}

/// A root opened as a link is refused, and the handle a Windows request holds keeps the directory from being
/// renamed or removed, so its path cannot be pointed elsewhere meanwhile.
#[cfg(windows)]
#[test]
fn a_junction_root_is_refused_and_an_open_root_cannot_be_replaced() {
    let tmp = TempDir::new();
    let (dir, file) = tmp.root();
    let held = open(&dir);
    let aside = tmp.0.join("aside");
    assert!(fs::rename(&dir, &aside).is_err(), "the held root was renamed");
    assert!(
        fs::remove_dir(&dir).is_err() || dir.exists(),
        "the held root was removed"
    );
    assert!(dir.is_dir());
    assert_eq!(publish(&held, stub().as_bytes()).unwrap(), Outcome::Done);
    assert_eq!(fs::read_to_string(&file).unwrap(), stub());
    drop(held);

    let target = tmp.0.join("target");
    fs::create_dir(&target).unwrap();
    let linked = tmp.0.join("linked");
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&linked)
        .arg(&target)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    assert!(PinnedDir::open(&linked).is_err());
    let err = run(Op::Install(None), &roots(&linked)).unwrap_err();
    assert_eq!(err.code, ErrorCode::Conflict);
    assert!(names(&target).is_empty());
    // Removing the junction itself leaves its target.
    fs::remove_dir(&linked).unwrap();
    assert!(target.is_dir());
}
