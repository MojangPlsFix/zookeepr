//! Unit tests for M1.D3: AC-PERSIST-02 to 09, 16, 17 and 25, over a recording in-memory filesystem.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::memfs::{FaultKind, ManualClock, MemFs, env};
use super::recover::{Plan, bak_path, decide};
use super::replace::{self, Win32};
use super::schema::{Kind, Migration, Schema, has_envelope, to_bytes, version_of};
use super::*;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
struct Doc {
    version: u32,
    projects: Vec<String>,
}

fn doc(projects: &[&str]) -> Doc {
    Doc {
        version: 1,
        projects: projects.iter().map(|s| (*s).to_owned()).collect(),
    }
}

fn bytes(projects: &[&str]) -> Vec<u8> {
    to_bytes(&doc(projects)).expect("serialize")
}

const V1: Schema = Schema::new(1);

/// Arms one injected fault on a fresh filesystem.
type Arm = Box<dyn Fn(&MemFs)>;

fn file() -> PathBuf {
    PathBuf::from("/s/workspace.json")
}

fn setup() -> (Arc<MemFs>, Arc<ManualClock>, Env) {
    let fs = MemFs::new();
    let clock = ManualClock::new(1000);
    let e = env(&fs, &clock);
    (fs, clock, e)
}

fn load_doc(e: &Env) -> Loaded<Doc> {
    load(e, &file(), &V1).expect("load")
}

fn tmp_leftovers(fs: &MemFs) -> bool {
    fs.has_tmp()
}

// ---- AC-PERSIST-02 ----

#[test]
fn publication_order_unix() {
    let (fs, _clock, e) = setup();
    fs.put(&file(), &bytes(&["old"]));
    publish(&e, &file(), &bytes(&["new"])).expect("publish");
    let expected = [
        "create_new workspace.json.tmp.77",
        "write workspace.json.tmp.77",
        "fsync workspace.json.tmp.77",
        "create_new workspace.json.bak.tmp.77",
        "write workspace.json.bak.tmp.77",
        "fsync workspace.json.bak.tmp.77",
        "rename workspace.json.bak.tmp.77 workspace.json.bak",
        "rename workspace.json.tmp.77 workspace.json",
        "fsync_dir s",
    ];
    assert_eq!(fs.log(), expected);
    // `f` is never removed or renamed away; it is only ever the destination.
    assert!(
        fs.log()
            .iter()
            .all(|l| !l.starts_with("remove") && !l.starts_with("rename workspace.json "))
    );
    assert_eq!(fs.get(&file()), Some(bytes(&["new"])));
    assert_eq!(fs.get(&bak_path(&file())), Some(bytes(&["old"])));
    assert!(!tmp_leftovers(&fs));
}

#[test]
fn first_publication_has_no_backup_step() {
    let (fs, _clock, e) = setup();
    publish(&e, &file(), &bytes(&["a"])).expect("publish");
    assert_eq!(
        fs.log(),
        [
            "create_new workspace.json.tmp.77",
            "write workspace.json.tmp.77",
            "fsync workspace.json.tmp.77",
            "rename workspace.json.tmp.77 workspace.json",
            "fsync_dir s",
        ]
    );
    assert!(!fs.exists(&bak_path(&file())));
}

#[test]
fn stale_tmp_of_a_reused_pid_does_not_block_publishing() {
    let (fs, _clock, e) = setup();
    fs.put(Path::new("/s/workspace.json.tmp.77"), b"leftover from a crash");
    fs.put(Path::new("/s/workspace.json.bak.tmp.77"), b"leftover from a crash");
    fs.put(&file(), &bytes(&["old"]));
    publish(&e, &file(), &bytes(&["new"])).expect("publish");
    assert_eq!(fs.get(&file()), Some(bytes(&["new"])));
    assert_eq!(fs.get(&bak_path(&file())), Some(bytes(&["old"])));
    assert!(!tmp_leftovers(&fs));
}

// ---- AC-PERSIST-03 ----

/// Operations a clean publication of `new` over an existing file performs.
fn clean_publish_ops(atomic: bool, with_bak: bool) -> usize {
    let (fs, _clock, e) = setup();
    if !atomic {
        fs.non_atomic_replace();
    }
    fs.put(&file(), &bytes(&["old"]));
    if with_bak {
        fs.put(&bak_path(&file()), &bytes(&["older"]));
    }
    publish(&e, &file(), &bytes(&["new"])).expect("publish");
    fs.ops()
}

fn assert_old_or_new(e: &Env, context: &str) -> bool {
    let loaded = load_doc(e);
    let value = loaded
        .value
        .unwrap_or_else(|| panic!("{context}: loaded empty ({:?})", loaded.report));
    let is_new = value == doc(&["new"]);
    assert!(is_new || value == doc(&["old"]), "{context}: loaded {value:?}");
    is_new
}

#[test]
fn crash_at_every_step_old_or_new() {
    for atomic in [true, false] {
        for with_bak in [false, true] {
            let total = clean_publish_ops(atomic, with_bak);
            let mut results = Vec::new();
            let mut scenarios: Vec<(String, Arm)> = (0..total)
                .map(|i| (format!("op {i}"), Box::new(move |fs: &MemFs| fs.crash_at_op(i)) as Arm))
                .collect();
            for point in FaultPoint::ALL {
                scenarios.push((
                    point.name().to_owned(),
                    Box::new(move |fs: &MemFs| fs.fault_at(point, FaultKind::Crash)),
                ));
            }
            for (label, arm) in &scenarios {
                let context = format!("atomic={atomic} bak={with_bak} {label}");
                let (fs, _clock, e) = setup();
                if !atomic {
                    fs.non_atomic_replace();
                }
                fs.put(&file(), &bytes(&["old"]));
                if with_bak {
                    fs.put(&bak_path(&file()), &bytes(&["older"]));
                }
                arm(fs.as_ref());
                let r = publish(&e, &file(), &bytes(&["new"]));
                assert!(r.is_err(), "{context}: crash must surface as an error");
                fs.reboot();
                results.push(assert_old_or_new(&e, &context));
            }
            // The first step crashes before anything is published; the last (dir fsync) is after the commit.
            assert!(
                !results[0],
                "atomic={atomic} bak={with_bak}: crash at op 0 must still load old"
            );
            assert!(
                results[total - 1],
                "atomic={atomic} bak={with_bak}: crash at the dir fsync must load new"
            );
        }
    }
}

#[test]
fn a_store_that_held_projects_never_loads_empty_after_a_crash() {
    // Non-atomic replace crashing between the unlink and the move: the primary is gone, `.bak` has the old content.
    let (fs, _clock, e) = setup();
    fs.non_atomic_replace();
    fs.put(&file(), &bytes(&["a", "b"]));
    fs.crash_at_op(4); // ops: tmp 0, bak tmp 1, bak rename 2, unlink 3, move 4: die after the unlink
    assert!(publish(&e, &file(), &bytes(&["c"])).is_err());
    fs.reboot();
    assert!(!fs.exists(&file()));
    let loaded = load_doc(&e);
    assert_eq!(loaded.report.source, Source::Backup);
    assert_eq!(loaded.value, Some(doc(&["a", "b"])));
}

// ---- AC-PERSIST-04 ----

#[test]
fn failure_cleans_temp() {
    let old = bytes(&["old"]);
    let total = clean_publish_ops(true, true);
    let mut arms: Vec<(String, Arm)> = (0..total)
        .map(|i| {
            (
                format!("io error at op {i}"),
                Box::new(move |fs: &MemFs| fs.err_at_op(i)) as Arm,
            )
        })
        .collect();
    for point in FaultPoint::ALL {
        arms.push((
            point.name().to_owned(),
            Box::new(move |fs: &MemFs| fs.fault_at(point, FaultKind::Error)),
        ));
    }
    let mut before_commit_failures = 0;
    for (label, arm) in &arms {
        let (fs, _clock, e) = setup();
        fs.put(&file(), &old);
        fs.put(&bak_path(&file()), &bytes(&["older"]));
        arm(fs.as_ref());
        let err = publish(&e, &file(), &bytes(&["new"])).expect_err(label);
        assert!(!tmp_leftovers(&fs), "{label}: temp files remain: {:?}", fs.names());
        if err.committed() {
            assert_eq!(fs.get(&file()), Some(bytes(&["new"])), "{label}");
        } else {
            before_commit_failures += 1;
            assert_eq!(
                fs.get(&file()),
                Some(old.clone()),
                "{label}: primary changed by a failed publish"
            );
            assert_ne!(err.stage, Stage::DirSync);
        }
    }
    // Every operation before the final directory fsync, and three of the four points, fail before the commit.
    assert_eq!(before_commit_failures, (total - 1) + 3);
}

#[test]
fn failure_reports_its_stage() {
    for (point, stage) in [
        (FaultPoint::AfterTmp, Stage::Temp),
        (FaultPoint::AfterBak, Stage::Backup),
        (FaultPoint::MidReplace, Stage::Replace),
        (FaultPoint::BeforeDirSync, Stage::DirSync),
    ] {
        let (fs, _clock, e) = setup();
        fs.put(&file(), &bytes(&["old"]));
        fs.fault_at(point, FaultKind::Error);
        let err = publish(&e, &file(), &bytes(&["new"])).expect_err("fault");
        assert_eq!(err.stage, stage, "{}", point.name());
        assert_eq!(err.committed(), stage == Stage::DirSync);
    }
}

#[test]
fn a_corrupt_current_file_never_replaces_a_good_bak() {
    let (fs, _clock, e) = setup();
    fs.put(&file(), b"{ torn");
    fs.put(&bak_path(&file()), &bytes(&["good"]));
    publish(&e, &file(), &bytes(&["new"])).expect("publish");
    assert_eq!(fs.get(&bak_path(&file())), Some(bytes(&["good"])));
    assert_eq!(fs.get(&file()), Some(bytes(&["new"])));
    assert_eq!(
        fs.get(Path::new("/s/workspace.json.corrupt-1000")),
        Some(b"{ torn".to_vec())
    );
}

// ---- AC-PERSIST-05 (fake Win32) ----

struct FakeWin32 {
    exists: RefCell<bool>,
    /// Results for successive `replace_file` calls; `Ok` once exhausted.
    replace_results: RefCell<VecDeque<Result<(), u32>>>,
    move_results: RefCell<VecDeque<Result<(), u32>>>,
    /// A failed `replace_file` leaves the original's name vacated (the documented partial states).
    failure_vacates_original: bool,
    calls: RefCell<Vec<String>>,
}

impl FakeWin32 {
    fn new(exists: bool, replace: &[Result<(), u32>], mv: &[Result<(), u32>], vacates: bool) -> Self {
        Self {
            exists: RefCell::new(exists),
            replace_results: RefCell::new(replace.iter().copied().collect()),
            move_results: RefCell::new(mv.iter().copied().collect()),
            failure_vacates_original: vacates,
            calls: RefCell::default(),
        }
    }
}

impl Win32 for FakeWin32 {
    fn exists(&self, _path: &Path) -> bool {
        *self.exists.borrow()
    }

    fn replace_file(&self, _file: &Path, _tmp: &Path, flags: u32) -> Result<(), u32> {
        self.calls.borrow_mut().push(format!("ReplaceFileW flags={flags:#x}"));
        let r = self.replace_results.borrow_mut().pop_front().unwrap_or(Ok(()));
        if r.is_err() && self.failure_vacates_original {
            *self.exists.borrow_mut() = false;
        }
        r
    }

    fn move_file_ex(&self, _tmp: &Path, _file: &Path, flags: u32) -> Result<(), u32> {
        self.calls.borrow_mut().push(format!("MoveFileExW flags={flags:#x}"));
        let r = self.move_results.borrow_mut().pop_front().unwrap_or(Ok(()));
        if r.is_ok() {
            *self.exists.borrow_mut() = true;
        }
        r
    }
}

fn run_replace(w: &FakeWin32) -> Result<(), u32> {
    replace::replace(w, Path::new("f.tmp.1"), Path::new("f"))
}

#[test]
fn replacefilew_partial_failures() {
    use replace::{ERROR_UNABLE_TO_MOVE_REPLACEMENT as P1, ERROR_UNABLE_TO_MOVE_REPLACEMENT_2 as P2};
    let replace_call = "ReplaceFileW flags=0x2";
    let move_call = "MoveFileExW flags=0x9";

    // Existing file: ReplaceFileW with IGNORE_MERGE_ERRORS.
    let w = FakeWin32::new(true, &[], &[], false);
    assert_eq!(run_replace(&w), Ok(()));
    assert_eq!(*w.calls.borrow(), [replace_call]);

    // Missing file: MoveFileExW(REPLACE_EXISTING | WRITE_THROUGH).
    let w = FakeWin32::new(false, &[], &[], false);
    assert_eq!(run_replace(&w), Ok(()));
    assert_eq!(*w.calls.borrow(), [move_call]);

    // Each documented partial failure is retried exactly once; the original is still in place so ReplaceFileW again.
    for code in [P1, P2] {
        let w = FakeWin32::new(true, &[Err(code)], &[], false);
        assert_eq!(run_replace(&w), Ok(()), "code {code}");
        assert_eq!(*w.calls.borrow(), [replace_call, replace_call], "code {code}");
    }

    // The failure vacated the original's name: the retry republishes with MoveFileExW.
    let w = FakeWin32::new(true, &[Err(P1)], &[], true);
    assert_eq!(run_replace(&w), Ok(()));
    assert_eq!(*w.calls.borrow(), [replace_call, move_call]);

    // A second failure is returned, with no third attempt.
    for code in [P1, P2] {
        let w = FakeWin32::new(true, &[Err(code), Err(code)], &[], false);
        assert_eq!(run_replace(&w), Err(code));
        assert_eq!(w.calls.borrow().len(), 2);
    }
    let w = FakeWin32::new(true, &[Err(P2)], &[Err(32)], true);
    assert_eq!(run_replace(&w), Err(32));
    assert_eq!(*w.calls.borrow(), [replace_call, move_call]);

    // Any other error (access denied) is not retried.
    let w = FakeWin32::new(true, &[Err(5)], &[], false);
    assert_eq!(run_replace(&w), Err(5));
    assert_eq!(w.calls.borrow().len(), 1);
    let w = FakeWin32::new(false, &[], &[Err(5)], false);
    assert_eq!(run_replace(&w), Err(5));
    assert_eq!(w.calls.borrow().len(), 1);
}

#[test]
fn partial_windows_replacement_loads_old_or_new_complete() {
    // `ReplaceFileW` gave up after the retry with the original's name vacated: `.bak` still has the old content.
    let (fs, _clock, e) = setup();
    fs.non_atomic_replace();
    fs.put(&file(), &bytes(&["old"]));
    // ops: tmp(0) bak_tmp(1) bak rename(2) unlink(3) rename(4) fsync_dir(5); fail the move after the unlink.
    fs.err_at_op(4);
    let err = publish(&e, &file(), &bytes(&["new"])).expect_err("replace fails");
    assert_eq!(err.stage, Stage::Replace);
    assert!(!tmp_leftovers(&fs));
    assert!(!fs.exists(&file()));
    let loaded = load_doc(&e);
    assert_eq!(
        (loaded.report.source, loaded.value),
        (Source::Backup, Some(doc(&["old"])))
    );
}

// ---- AC-PERSIST-06 ----

#[test]
fn missing_primary_uses_bak() {
    let (fs, _clock, e) = setup();
    fs.put(&bak_path(&file()), &bytes(&["a", "b"]));
    let loaded = load_doc(&e);
    assert_eq!(loaded.value, Some(doc(&["a", "b"])));
    assert_eq!(loaded.report.source, Source::Backup);
    assert!(loaded.report.quarantined.is_empty());
    assert!(fs.log().is_empty(), "recovery from .bak must not write: {:?}", fs.log());
    assert!(!fs.exists(&file()));

    // The next write republishes the primary and leaves the good `.bak` alone (there was nothing to copy).
    publish(&e, &file(), &bytes(&["a", "b", "c"])).expect("publish");
    assert_eq!(fs.get(&file()), Some(bytes(&["a", "b", "c"])));
    assert_eq!(fs.get(&bak_path(&file())), Some(bytes(&["a", "b"])));
    assert_eq!(load_doc(&e).report.source, Source::Primary);
}

// ---- AC-PERSIST-07 ----

#[test]
fn corrupt_primary_quarantined() {
    let (fs, _clock, e) = setup();
    fs.put(&bak_path(&file()), &bytes(&["good"]));
    let garbage = b"{\"version\":1,\"projects\":[".to_vec();
    fs.put(&file(), &garbage);
    let loaded = load_doc(&e);
    assert_eq!(loaded.value, Some(doc(&["good"])));
    assert_eq!(loaded.report.source, Source::Backup);
    let first = PathBuf::from("/s/workspace.json.corrupt-1000");
    assert_eq!(loaded.report.quarantined, std::slice::from_ref(&first));
    assert_eq!(fs.get(&first), Some(garbage.clone()));
    assert!(!fs.exists(&file()));

    // A second corruption within the same second gets a distinct name; nothing existing is overwritten.
    let garbage2 = b"\x00\x00 not json".to_vec();
    fs.put(&file(), &garbage2);
    let loaded = load_doc(&e);
    let second = PathBuf::from("/s/workspace.json.corrupt-1000-1");
    assert_eq!(loaded.report.quarantined, std::slice::from_ref(&second));
    assert_eq!(fs.get(&first), Some(garbage));
    assert_eq!(fs.get(&second), Some(garbage2.clone()));

    fs.put(&file(), b"third");
    let loaded = load_doc(&e);
    assert_eq!(
        loaded.report.quarantined,
        [PathBuf::from("/s/workspace.json.corrupt-1000-2")]
    );
    assert_eq!(fs.get(&second), Some(garbage2));
}

#[test]
fn wrong_shape_is_unusable_not_silently_defaulted() {
    let (fs, _clock, e) = setup();
    fs.put(&file(), br#"{"version":1,"projects":"nope"}"#);
    fs.put(&bak_path(&file()), &bytes(&["good"]));
    let loaded = load_doc(&e);
    assert_eq!(loaded.report.source, Source::Backup);
    assert_eq!(loaded.report.quarantined.len(), 1);
}

// ---- AC-PERSIST-08 ----

#[test]
fn both_bad_start_empty_loudly() {
    let (fs, _clock, e) = setup();
    fs.put(&file(), b"garbage one");
    fs.put(&bak_path(&file()), b"garbage two");
    let loaded = load_doc(&e);
    assert!(loaded.value.is_none());
    assert_eq!(loaded.report.source, Source::Empty);
    let problems = loaded.report.problems.join("\n");
    assert!(problems.contains("/s/workspace.json "), "{problems}");
    assert!(problems.contains("/s/workspace.json.bak "), "{problems}");
    assert_eq!(loaded.report.quarantined.len(), 2);
    assert_eq!(
        fs.get(Path::new("/s/workspace.json.corrupt-1000")),
        Some(b"garbage one".to_vec())
    );
    assert_eq!(
        fs.get(Path::new("/s/workspace.json.bak.corrupt-1000")),
        Some(b"garbage two".to_vec())
    );
    assert!(!fs.exists(&file()) && !fs.exists(&bak_path(&file())));
}

#[test]
fn fresh_install_is_empty_and_quiet() {
    let (fs, _clock, e) = setup();
    let loaded = load_doc(&e);
    assert!(loaded.value.is_none());
    assert_eq!(loaded.report.source, Source::Empty);
    assert!(loaded.report.problems.is_empty() && loaded.report.quarantined.is_empty());
    assert!(fs.log().is_empty());
}

#[test]
fn bad_primary_with_no_bak_is_quarantined_and_reported() {
    let (fs, _clock, e) = setup();
    fs.put(&file(), b"garbage");
    let loaded = load_doc(&e);
    assert!(loaded.value.is_none());
    assert_eq!(loaded.report.quarantined.len(), 1);
    assert!(loaded.report.problems.iter().any(|p| p.contains("/s/workspace.json ")));
    assert_eq!(
        fs.get(Path::new("/s/workspace.json.corrupt-1000")),
        Some(b"garbage".to_vec())
    );
}

#[test]
fn recovery_decision_table() {
    use Kind::{Missing, Ok as Good, TooNew, Unusable};
    let cases = [
        (Good, Missing, Plan::UsePrimary),
        (Good, Unusable, Plan::UsePrimary),
        (Good, Good, Plan::UsePrimary),
        (Good, TooNew(9), Plan::UsePrimary),
        (TooNew(9), Good, Plan::Refuse { version: 9 }),
        (TooNew(9), Missing, Plan::Refuse { version: 9 }),
        (
            Missing,
            Good,
            Plan::UseBackup {
                quarantine_primary: false,
            },
        ),
        (
            Unusable,
            Good,
            Plan::UseBackup {
                quarantine_primary: true,
            },
        ),
        (Missing, TooNew(7), Plan::Refuse { version: 7 }),
        (Unusable, TooNew(7), Plan::Refuse { version: 7 }),
        (
            Missing,
            Missing,
            Plan::Empty {
                quarantine_primary: false,
                quarantine_bak: false,
            },
        ),
        (
            Unusable,
            Missing,
            Plan::Empty {
                quarantine_primary: true,
                quarantine_bak: false,
            },
        ),
        (
            Missing,
            Unusable,
            Plan::Empty {
                quarantine_primary: false,
                quarantine_bak: true,
            },
        ),
        (
            Unusable,
            Unusable,
            Plan::Empty {
                quarantine_primary: true,
                quarantine_bak: true,
            },
        ),
    ];
    for (primary, bak, plan) in cases {
        assert_eq!(decide(primary, bak), plan, "primary {primary:?} bak {bak:?}");
    }
}

#[test]
fn a_newer_version_is_refused_and_nothing_is_touched() {
    let (fs, _clock, e) = setup();
    let newer = br#"{"version":2,"projects":[]}"#;
    fs.put(&file(), newer);
    fs.put(&bak_path(&file()), &bytes(&["x"]));
    match load::<Doc>(&e, &file(), &V1) {
        Err(LoadError::TooNew {
            path,
            found: 2,
            supported: 1,
        }) => assert_eq!(path, file()),
        other => panic!("{other:?}"),
    }
    assert!(fs.log().is_empty());
    assert_eq!(fs.get(&file()), Some(newer.to_vec()));

    // A newer `.bak` behind a missing primary is refused too, not quarantined as corrupt.
    let (fs, _clock, e) = setup();
    fs.put(&bak_path(&file()), newer);
    match load::<Doc>(&e, &file(), &V1) {
        Err(LoadError::TooNew { path, .. }) => assert_eq!(path, bak_path(&file())),
        other => panic!("{other:?}"),
    }
    assert!(fs.log().is_empty());
}

// ---- AC-PERSIST-09 ----

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Doc3 {
    version: u32,
    name: String,
    items: Vec<String>,
}

fn v1_to_v2(mut doc: Value) -> Result<Value, String> {
    let obj = doc.as_object_mut().ok_or("not an object")?;
    let title = obj.remove("title").ok_or("no title")?;
    obj.insert("name".to_owned(), title);
    Ok(doc)
}

fn v2_to_v3(mut doc: Value) -> Result<Value, String> {
    doc.as_object_mut()
        .ok_or("not an object")?
        .insert("items".to_owned(), Value::Array(Vec::new()));
    Ok(doc)
}

const LADDER: &[Migration] = &[
    Migration {
        from: 1,
        apply: v1_to_v2,
    },
    Migration {
        from: 2,
        apply: v2_to_v3,
    },
];
const V3: Schema = Schema {
    current: 3,
    ladder: LADDER,
};

#[test]
fn migration_ladder_once() {
    let (fs, _clock, e) = setup();
    let v1 = br#"{"version":1,"title":"zoo"}"#.to_vec();
    fs.put(&file(), &v1);
    let loaded = load::<Doc3>(&e, &file(), &V3).expect("load");
    assert_eq!(
        loaded.value,
        Some(Doc3 {
            version: 3,
            name: "zoo".to_owned(),
            items: Vec::new()
        })
    );
    assert_eq!(loaded.report.migrated_from, Some(1));
    // The pre-migration bytes are kept in `.bak`, and the primary is now current.
    assert_eq!(fs.get(&bak_path(&file())), Some(v1));
    let on_disk: Value = serde_json::from_slice(&fs.get(&file()).expect("primary")).expect("json");
    assert_eq!(version_of(&on_disk), Some(3));

    // A second load migrates nothing and writes nothing.
    fs.clear_log();
    let again = load::<Doc3>(&e, &file(), &V3).expect("load");
    assert_eq!(again.report.migrated_from, None);
    assert_eq!(again.value, loaded.value);
    assert!(fs.log().is_empty(), "{:?}", fs.log());
}

#[test]
fn loading_a_current_version_file_performs_no_write() {
    let (fs, _clock, e) = setup();
    fs.put(&file(), &bytes(&["a"]));
    fs.put(&bak_path(&file()), &bytes(&["z"]));
    let before = (fs.get(&file()), fs.get(&bak_path(&file())));
    let loaded = load_doc(&e);
    assert_eq!(loaded.value, Some(doc(&["a"])));
    assert!(fs.log().is_empty());
    assert_eq!(before, (fs.get(&file()), fs.get(&bak_path(&file()))));
}

#[test]
fn a_broken_ladder_makes_the_file_unusable() {
    static GAP: &[Migration] = &[Migration {
        from: 2,
        apply: v2_to_v3,
    }];
    let gap = Schema {
        current: 3,
        ladder: GAP,
    };
    let (fs, _clock, e) = setup();
    fs.put(&file(), br#"{"version":1,"title":"zoo"}"#);
    let loaded = load::<Doc3>(&e, &file(), &gap).expect("load");
    assert_eq!(loaded.report.source, Source::Empty);
    assert_eq!(loaded.report.quarantined.len(), 1);

    fn fail(_: Value) -> Result<Value, String> {
        Err("boom".to_owned())
    }
    static FAILING: &[Migration] = &[Migration { from: 1, apply: fail }];
    let failing = Schema {
        current: 2,
        ladder: FAILING,
    };
    fs.put(&file(), br#"{"version":1}"#);
    let loaded = load::<Value>(&e, &file(), &failing).expect("load");
    assert!(
        loaded
            .report
            .problems
            .iter()
            .any(|p| p.contains("migration 1 -> 2: boom")),
        "{:?}",
        loaded.report
    );
}

#[test]
fn migrated_backup_is_returned_but_not_written() {
    let (fs, _clock, e) = setup();
    fs.put(&bak_path(&file()), br#"{"version":1,"title":"zoo"}"#);
    let loaded = load::<Doc3>(&e, &file(), &V3).expect("load");
    assert_eq!(loaded.report.source, Source::Backup);
    assert_eq!(loaded.report.migrated_from, Some(1));
    assert!(fs.log().is_empty());
}

#[test]
fn version_envelope() {
    let v = |s: &str| version_of(&serde_json::from_str(s).expect("json"));
    assert_eq!(v(r#"{"version":1}"#), Some(1));
    assert_eq!(v(r#"{"version":0}"#), None);
    assert_eq!(v(r#"{"version":-1}"#), None);
    assert_eq!(v(r#"{"version":"1"}"#), None);
    assert_eq!(v(r#"{"version":4294967296}"#), None);
    assert_eq!(v(r#"{}"#), None);
    assert_eq!(v(r#"[1]"#), None);
    assert!(has_envelope(br#"{"version":2,"x":1}"#));
    assert!(!has_envelope(b"{\"version\":"));
    assert!(!has_envelope(br#"{"projects":[]}"#));
}

// ---- AC-PERSIST-16 ----

fn publications(fs: &MemFs) -> usize {
    fs.log()
        .iter()
        .filter(|l| l.as_str() == "rename workspace.json.tmp.77 workspace.json")
        .count()
}

#[test]
fn cosmetic_debounce_300_500ms() {
    let (fs, clock, e) = setup();
    fs.put(&file(), &bytes(&["old"]));
    let w = Writer::new(e, file());
    // Ten title changes within 100 ms: nothing is written synchronously.
    for i in 0..10 {
        w.schedule(bytes(&[&format!("title-{i}")]));
        assert!(fs.log().is_empty(), "a cosmetic change published synchronously");
        assert!(!w.poll());
        clock.advance_ms(10);
    }
    // First change was at t=0; now t=100. Find when the single publication happens.
    let mut published_at = None;
    for t in 100..=600u64 {
        if w.poll() {
            published_at = Some(t);
            break;
        }
        clock.advance_ms(1);
    }
    let t = published_at.expect("never published");
    assert!((300..=500).contains(&t), "published {t} ms after the first change");
    assert_eq!(publications(&fs), 1);
    assert_eq!(fs.get(&file()), Some(bytes(&["title-9"])));
    for _ in 0..1000 {
        clock.advance_ms(1);
        assert!(!w.poll());
    }
    assert_eq!(publications(&fs), 1);
    assert_eq!(w.wait_ms(), None);
}

#[test]
fn later_changes_do_not_extend_the_deadline() {
    let (fs, clock, e) = setup();
    let w = Writer::new(e, file());
    w.schedule(bytes(&["a"]));
    clock.advance_ms(DEBOUNCE_MS - 1);
    w.schedule(bytes(&["b"]));
    assert_eq!(w.wait_ms(), Some(1));
    assert!(!w.poll());
    clock.advance_ms(1);
    assert!(w.poll());
    assert_eq!(fs.get(&file()), Some(bytes(&["b"])));
}

#[test]
fn a_synchronous_commit_supersedes_pending_cosmetic_bytes() {
    let (fs, clock, e) = setup();
    let w = Writer::new(e, file());
    w.schedule(bytes(&["cosmetic"]));
    w.commit(&bytes(&["committed"])).expect("commit");
    assert_eq!(fs.get(&file()), Some(bytes(&["committed"])));
    assert_eq!(w.wait_ms(), None);
    clock.advance_ms(1000);
    assert!(!w.poll());
    assert_eq!(publications(&fs), 1);
    assert_eq!(fs.get(&file()), Some(bytes(&["committed"])));
}

#[test]
fn flush_publishes_pending_bytes_once() {
    let (fs, _clock, e) = setup();
    let w = Writer::new(e, file());
    w.flush().expect("nothing pending");
    assert!(fs.log().is_empty());
    w.schedule(bytes(&["x"]));
    w.shutdown().expect("flush");
    assert_eq!(fs.get(&file()), Some(bytes(&["x"])));
    w.flush().expect("nothing pending");
    assert_eq!(publications(&fs), 1);
}

#[test]
fn failed_background_publication_is_retried_after_another_window() {
    let (fs, clock, e) = setup();
    fs.put(&file(), &bytes(&["old"]));
    let w = Writer::new(e, file());
    w.schedule(bytes(&["new"]));
    fs.fault_at(FaultPoint::AfterTmp, FaultKind::Error);
    clock.advance_ms(DEBOUNCE_MS);
    assert!(!w.poll());
    assert_eq!(w.take_background_error().map(|e| e.stage), Some(Stage::Temp));
    assert!(w.take_background_error().is_none());
    assert_eq!(fs.get(&file()), Some(bytes(&["old"])));
    assert_eq!(w.wait_ms(), Some(DEBOUNCE_MS));
    fs.reboot();
    clock.advance_ms(DEBOUNCE_MS);
    assert!(w.poll());
    assert_eq!(fs.get(&file()), Some(bytes(&["new"])));
}

#[test]
fn failed_flush_keeps_the_bytes_for_a_retry() {
    let (fs, _clock, e) = setup();
    let w = Writer::new(e, file());
    w.schedule(bytes(&["x"]));
    fs.fault_at(FaultPoint::AfterTmp, FaultKind::Error);
    assert!(w.flush().is_err());
    fs.reboot();
    w.flush().expect("retry");
    assert_eq!(fs.get(&file()), Some(bytes(&["x"])));
}

// ---- AC-PERSIST-17 ----

#[test]
fn crash_staleness_le_500ms() {
    for second_change_at in [None, Some(450u64)] {
        let (fs, clock, e) = setup();
        fs.put(&file(), &bytes(&["old"]));
        let w = Writer::new(e.clone(), file());
        w.schedule(bytes(&["first"]));
        let mut latest = "first";
        // Virtual time advances 1 ms per step; the daemon is killed at t=1000.
        for t in 1..=1000u64 {
            clock.advance_ms(1);
            if Some(t) == second_change_at {
                w.schedule(bytes(&["second"]));
                latest = "second";
            }
            w.poll();
        }
        // kill -9: no flush, the writer is simply gone.
        fs.reboot();
        let loaded = load_doc(&e);
        assert_eq!(
            loaded.value,
            Some(doc(&[latest])),
            "second change at {second_change_at:?}"
        );
    }
    // And a change younger than the window is exactly what a kill may lose.
    let (fs, clock, e) = setup();
    fs.put(&file(), &bytes(&["old"]));
    let w = Writer::new(e.clone(), file());
    w.schedule(bytes(&["young"]));
    clock.advance_ms(DEBOUNCE_MS - 1);
    assert!(!w.poll());
    fs.reboot();
    assert_eq!(load_doc(&e).value, Some(doc(&["old"])));
}

// ---- AC-PERSIST-25 ----

#[test]
fn post_commit_failure_old_or_new_complete() {
    // before_dirsync fault, and an I/O error on the directory fsync itself: new content published.
    let total = clean_publish_ops(true, true);
    for arm in [0, 1] {
        let (fs, _clock, e) = setup();
        fs.put(&file(), &bytes(&["old"]));
        if arm == 0 {
            fs.fault_at(FaultPoint::BeforeDirSync, FaultKind::Error);
        } else {
            fs.err_at_op(total - 1);
        }
        let err = publish(&e, &file(), &bytes(&["new"])).expect_err("post-commit fault");
        assert!(err.committed());
        assert!(!tmp_leftovers(&fs));
        let loaded = load_doc(&e);
        assert_eq!(loaded.value, Some(doc(&["new"])));
        assert_eq!(loaded.report.source, Source::Primary);
    }

    // Windows-style partial replacement is covered by `partial_windows_replacement_loads_old_or_new_complete`;
    // here the same for a crash before the directory fsync: the rename already happened.
    let (fs, _clock, e) = setup();
    fs.put(&file(), &bytes(&["old"]));
    fs.fault_at(FaultPoint::BeforeDirSync, FaultKind::Crash);
    assert!(publish(&e, &file(), &bytes(&["new"])).is_err());
    fs.reboot();
    assert!(assert_old_or_new(&e, "crash before dirsync"));
}

// ---- mutation-driven additions ----

#[test]
fn debouncer_reports_whether_a_change_is_pending() {
    let mut d = Debouncer::new();
    assert!(!d.is_pending());
    d.mark(5);
    assert!(d.is_pending());
    d.clear();
    assert!(!d.is_pending());
}

#[test]
fn fault_points_have_their_documented_spelling() {
    let names: Vec<&str> = FaultPoint::ALL.iter().map(|p| p.name()).collect();
    assert_eq!(
        names,
        [
            "store.after_tmp",
            "store.after_bak",
            "store.mid_replace",
            "store.before_dirsync"
        ]
    );
}

#[test]
fn quarantine_never_overwrites_an_existing_corrupt_file() {
    let (fs, _clock, e) = setup();
    let taken = Path::new("/s/workspace.json.corrupt-1000");
    fs.put(taken, b"older evidence");
    fs.put(&file(), b"garbage");
    let to = quarantine(&e, &file()).expect("quarantine");
    assert_eq!(to, Path::new("/s/workspace.json.corrupt-1000-1"));
    assert_eq!(fs.get(taken), Some(b"older evidence".to_vec()));
    assert_eq!(fs.get(&to), Some(b"garbage".to_vec()));
    assert!(!fs.exists(&file()));
}

#[test]
fn quarantine_reports_a_real_io_error_instead_of_searching_on() {
    let (_fs, _clock, e) = setup();
    let err = quarantine(&e, &file()).expect_err("nothing to move");
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
}

#[test]
fn an_unrelated_create_error_is_reported_not_retried_as_a_stale_leftover() {
    let (fs, _clock, e) = setup();
    fs.err_at_op(0);
    let err = publish(&e, &file(), &bytes(&["new"])).expect_err("io error");
    assert_eq!(err.stage, Stage::Temp);
    assert_eq!(err.source.to_string(), "injected io error");
}

#[test]
fn publish_error_displays_stage_and_cause_and_exposes_the_source() {
    let (fs, _clock, e) = setup();
    fs.fault_at(FaultPoint::AfterTmp, FaultKind::Error);
    let err = publish(&e, &file(), &bytes(&["new"])).expect_err("fault");
    assert_eq!(err.to_string(), "state write failed at Temp: injected store.after_tmp");
    let source = std::error::Error::source(&err).expect("source");
    assert_eq!(source.to_string(), "injected store.after_tmp");
}

#[test]
fn load_errors_display_the_file_and_the_cause() {
    // Io: the filesystem cannot be read.
    let (fs, _clock, e) = setup();
    fs.fault_at(FaultPoint::AfterTmp, FaultKind::Crash);
    assert!(publish(&e, &file(), &bytes(&["x"])).is_err());
    let err = load::<Doc>(&e, &file(), &V1).expect_err("dead fs");
    assert_eq!(err.to_string(), "cannot read /s/workspace.json: process is dead");

    // TooNew.
    let (fs, _clock, e) = setup();
    fs.put(&file(), br#"{"version":2,"projects":[]}"#);
    let err = load::<Doc>(&e, &file(), &V1).expect_err("too new");
    assert_eq!(
        err.to_string(),
        "/s/workspace.json has version 2, this build supports up to 1"
    );

    // MigrationWrite.
    let (fs, _clock, e) = setup();
    fs.put(&file(), br#"{"version":1,"title":"zoo"}"#);
    fs.fault_at(FaultPoint::AfterTmp, FaultKind::Error);
    let err = load::<Doc3>(&e, &file(), &V3).expect_err("cannot publish");
    assert_eq!(
        err.to_string(),
        "cannot publish the migrated state: state write failed at Temp: injected store.after_tmp"
    );
}

#[test]
fn a_missing_primary_is_named_in_the_recovery_problems() {
    let (fs, _clock, e) = setup();
    fs.put(&bak_path(&file()), &bytes(&["a"]));
    let loaded = load_doc(&e);
    assert_eq!(
        loaded.report.problems,
        ["/s/workspace.json is missing", "recovered from /s/workspace.json.bak"]
    );

    let (fs, _clock, e) = setup();
    fs.put(&file(), &bytes(&["a"]));
    assert!(load_doc(&e).report.problems.is_empty());
    drop(fs);

    let (fs, _clock, e) = setup();
    fs.put(&bak_path(&file()), b"garbage");
    let loaded = load_doc(&e);
    assert_eq!(loaded.report.problems.len(), 2, "{:?}", loaded.report.problems);
    assert_eq!(loaded.report.problems[0], "/s/workspace.json is missing");
}

#[test]
fn the_flusher_thread_publishes_debounced_writes_without_a_flush() {
    use std::time::{Duration, Instant};
    let (fs, clock, e) = setup();
    let w = Writer::new(e, file());
    let flusher = w.run_flusher().expect("spawn");
    w.schedule(bytes(&["cosmetic"]));
    assert!(!fs.exists(&file()), "published before the debounce window");
    clock.advance_ms(DEBOUNCE_MS);
    let start = Instant::now();
    // Each iteration re-notifies the flusher (a no-op for the data) and waits a bounded step.
    while !fs.exists(&file()) && start.elapsed() < Duration::from_secs(5) {
        w.schedule(bytes(&["cosmetic"]));
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(fs.get(&file()), Some(bytes(&["cosmetic"])));
    w.shutdown().expect("shutdown");
    flusher.join().expect("flusher exits");
}
