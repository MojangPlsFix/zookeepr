//! The skill stub's IO on a real directory: a file changed between the read and the write or delete is left as
//! found, a symlink is never zookeepr's, and no scratch file outlives an operation.

use std::sync::atomic::{AtomicU32, Ordering};

#[cfg(unix)]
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
    assert_eq!(publish(&dir, &file, stub().as_bytes()).unwrap(), Outcome::Changed);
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
    assert_eq!(
        swap(&dir, &file, current.as_bytes(), &current).unwrap(),
        Outcome::Changed
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), edited);
    // Without an atomic exchange too.
    let tmp = staged(&dir, current.as_bytes()).unwrap();
    assert_eq!(moved(&dir, &tmp, &file, &current).unwrap(), Outcome::Changed);
    assert_eq!(fs::read_to_string(&file).unwrap(), edited);
    assert_eq!(delete(&dir, &file, &current).unwrap(), Outcome::Changed);
    assert_eq!(fs::read_to_string(&file).unwrap(), edited);
    assert_eq!(names(&dir), [FILE]);
}

#[test]
fn a_stub_deleted_after_the_read_is_not_recreated() {
    let tmp = TempDir::new();
    let (dir, file) = tmp.root();
    let current = stub();
    assert_eq!(
        swap(&dir, &file, current.as_bytes(), &current).unwrap(),
        Outcome::Changed
    );
    assert_eq!(delete(&dir, &file, &current).unwrap(), Outcome::Changed);
    let tmp = staged(&dir, current.as_bytes()).unwrap();
    assert_eq!(moved(&dir, &tmp, &file, &current).unwrap(), Outcome::Changed);
    assert!(names(&dir).is_empty());
}

#[test]
fn an_unchanged_stub_is_replaced_and_deleted() {
    let tmp = TempDir::new();
    let (dir, file) = tmp.root();
    let current = stub();
    fs::write(&file, seal(EARLIER)).unwrap();
    assert_eq!(swap(&dir, &file, current.as_bytes(), &current).unwrap(), Outcome::Done);
    assert_eq!(fs::read_to_string(&file).unwrap(), current);
    assert_eq!(names(&dir), [FILE]);
    fs::write(&file, seal(EARLIER)).unwrap();
    let tmp = staged(&dir, current.as_bytes()).unwrap();
    assert_eq!(moved(&dir, &tmp, &file, &current).unwrap(), Outcome::Done);
    assert_eq!(fs::read_to_string(&file).unwrap(), current);
    assert_eq!(names(&dir), [FILE]);
    assert_eq!(delete(&dir, &file, &current).unwrap(), Outcome::Done);
    assert!(!dir.exists(), "the emptied skill root is removed");
}

#[test]
fn reads_refuse_what_is_not_a_small_regular_file() {
    let tmp = TempDir::new();
    let (dir, file) = tmp.root();
    assert_eq!(read(&tmp.0.join("missing"), &file).unwrap(), None);
    assert_eq!(read(&dir, &file).unwrap(), None);
    let limit = usize::try_from(READ_LIMIT).unwrap();
    fs::write(&file, "x".repeat(limit)).unwrap();
    assert_eq!(read(&dir, &file).unwrap().map(|b| b.len()), Some(limit));
    fs::write(&file, "x".repeat(limit + 1)).unwrap();
    assert!(read(&dir, &file).is_err());
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert!(read(&dir, &file).is_err());
    let not_dir = tmp.0.join("plain");
    fs::write(&not_dir, "").unwrap();
    assert!(read(&not_dir, &not_dir.join(FILE)).is_err());
}

#[cfg(unix)]
#[test]
fn symlinks_are_never_followed_or_replaced() {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new();
    let current = stub();
    let roots = |dir: &Path| SkillRoots {
        claude: dir.to_owned(),
        agents: dir.to_owned(),
    };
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
