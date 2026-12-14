//! Hermetic store tests on the real filesystem (M1.D3): fault injection at each publication step through a
//! wrapper around `RealFs`, recovery, quarantine, migration and the flusher thread. Part of the mutation suite.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use zookeepr::store::{
    Env, FaultPoint, Fs, LoadError, Migration, RealFs, Schema, Source, Stage, Writer, bak_path, load, publish, to_bytes,
};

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

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "zk-store-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("workspace.json")
    }

    fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(&self.0)
            .expect("read_dir")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `RealFs` with an armed fault point. `crash` kills the "process": the fault and every later operation fail, so
/// nothing is cleaned up.
struct Faulty {
    inner: RealFs,
    point: FaultPoint,
    crash: bool,
    dead: AtomicBool,
}

impl Faulty {
    fn env(point: FaultPoint, crash: bool) -> Env {
        let base = Env::system();
        Env {
            fs: Arc::new(Faulty {
                inner: RealFs,
                point,
                crash,
                dead: AtomicBool::new(false),
            }),
            clock: base.clock,
            pid: base.pid,
        }
    }

    fn alive(&self) -> io::Result<()> {
        if self.dead.load(Ordering::SeqCst) {
            Err(io::Error::other("crashed"))
        } else {
            Ok(())
        }
    }
}

impl Fs for Faulty {
    fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        self.alive()?;
        self.inner.read(path)
    }
    fn create_new_synced(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.alive()?;
        self.inner.create_new_synced(path, bytes)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.alive()?;
        self.inner.rename(from, to)
    }
    fn rename_noreplace(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.alive()?;
        self.inner.rename_noreplace(from, to)
    }
    fn replace(&self, tmp: &Path, file: &Path) -> io::Result<()> {
        self.alive()?;
        self.inner.replace(tmp, file)
    }
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        self.alive()?;
        self.inner.sync_dir(dir)
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        self.alive()?;
        self.inner.remove(path)
    }
    fn checkpoint(&self, point: FaultPoint) -> io::Result<()> {
        self.alive()?;
        if point != self.point {
            return Ok(());
        }
        if self.crash {
            self.dead.store(true, Ordering::SeqCst);
        }
        Err(io::Error::other(format!("injected {}", point.name())))
    }
}

#[test]
fn publish_keeps_the_previous_content_in_bak() {
    let dir = TempDir::new();
    let env = Env::system();
    publish(&env, &dir.file(), &bytes(&["one"])).expect("first");
    assert_eq!(dir.names(), ["workspace.json"]);
    publish(&env, &dir.file(), &bytes(&["two"])).expect("second");
    publish(&env, &dir.file(), &bytes(&["three"])).expect("third");
    assert_eq!(dir.names(), ["workspace.json", "workspace.json.bak"]);
    assert_eq!(fs::read(dir.file()).expect("read"), bytes(&["three"]));
    assert_eq!(fs::read(bak_path(&dir.file())).expect("read"), bytes(&["two"]));
    let loaded = load::<Doc>(&env, &dir.file(), &V1).expect("load");
    assert_eq!(
        (loaded.report.source, loaded.value),
        (Source::Primary, Some(doc(&["three"])))
    );
}

#[test]
fn error_at_each_step_leaves_old_or_new_and_no_temp() {
    for (point, committed) in [
        (FaultPoint::AfterTmp, false),
        (FaultPoint::AfterBak, false),
        (FaultPoint::MidReplace, false),
        (FaultPoint::BeforeDirSync, true),
    ] {
        let dir = TempDir::new();
        publish(&Env::system(), &dir.file(), &bytes(&["old"])).expect("seed");
        let err = publish(&Faulty::env(point, false), &dir.file(), &bytes(&["new"])).expect_err(point.name());
        assert_eq!(err.committed(), committed, "{}", point.name());
        assert!(
            dir.names().iter().all(|n| !n.contains(".tmp.")),
            "{}: {:?}",
            point.name(),
            dir.names()
        );
        let expected = if committed { bytes(&["new"]) } else { bytes(&["old"]) };
        assert_eq!(fs::read(dir.file()).expect("primary"), expected, "{}", point.name());
        let loaded = load::<Doc>(&Env::system(), &dir.file(), &V1).expect("load");
        assert_eq!(loaded.report.source, Source::Primary);
    }
}

#[test]
fn crash_at_each_step_loads_old_or_new() {
    for point in FaultPoint::ALL {
        let dir = TempDir::new();
        publish(&Env::system(), &dir.file(), &bytes(&["old"])).expect("seed");
        publish(&Env::system(), &dir.file(), &bytes(&["old"])).expect("seed again so a .bak exists");
        assert!(publish(&Faulty::env(point, true), &dir.file(), &bytes(&["new"])).is_err());
        let loaded = load::<Doc>(&Env::system(), &dir.file(), &V1).expect("load");
        let value = loaded.value.unwrap_or_else(|| panic!("{}: loaded empty", point.name()));
        assert!(
            value == doc(&["old"]) || value == doc(&["new"]),
            "{}: {value:?}",
            point.name()
        );
        // The crash left temp files behind; they never shadow real content.
        let expect_new = point == FaultPoint::BeforeDirSync;
        assert_eq!(value == doc(&["new"]), expect_new, "{}", point.name());
    }
}

#[test]
fn stage_of_a_failure_is_reported() {
    let dir = TempDir::new();
    let err = publish(&Faulty::env(FaultPoint::AfterBak, false), &dir.file(), &bytes(&["x"])).expect_err("fault");
    assert_eq!(err.stage, Stage::Backup);
    assert!(!dir.file().exists());
    assert!(dir.names().is_empty());
}

#[test]
fn missing_primary_with_valid_bak_recovers_and_republishes() {
    let dir = TempDir::new();
    let env = Env::system();
    publish(&env, &dir.file(), &bytes(&["a"])).expect("1");
    publish(&env, &dir.file(), &bytes(&["a", "b"])).expect("2");
    fs::remove_file(dir.file()).expect("delete primary");
    let loaded = load::<Doc>(&env, &dir.file(), &V1).expect("load");
    assert_eq!(loaded.report.source, Source::Backup);
    assert_eq!(loaded.value, Some(doc(&["a"])));
    assert!(!dir.file().exists(), "recovery must not write the primary");
    publish(&env, &dir.file(), &bytes(&["a", "c"])).expect("republish");
    assert_eq!(
        load::<Doc>(&env, &dir.file(), &V1).expect("load").value,
        Some(doc(&["a", "c"]))
    );
}

#[test]
fn corrupt_primary_is_quarantined_never_overwritten() {
    let dir = TempDir::new();
    let env = Env::system();
    fs::write(bak_path(&dir.file()), bytes(&["good"])).expect("bak");
    let mut quarantined = Vec::new();
    for i in 0..3 {
        let garbage = format!("garbage {i}").into_bytes();
        fs::write(dir.file(), &garbage).expect("corrupt");
        let loaded = load::<Doc>(&env, &dir.file(), &V1).expect("load");
        assert_eq!(
            (loaded.report.source, loaded.value),
            (Source::Backup, Some(doc(&["good"])))
        );
        assert_eq!(loaded.report.quarantined.len(), 1);
        quarantined.push((loaded.report.quarantined[0].clone(), garbage));
    }
    let mut paths: Vec<&PathBuf> = quarantined.iter().map(|(p, _)| p).collect();
    paths.sort();
    paths.dedup();
    assert_eq!(paths.len(), 3, "quarantine names collided: {quarantined:?}");
    for (path, garbage) in &quarantined {
        assert!(
            path.file_name()
                .expect("name")
                .to_string_lossy()
                .starts_with("workspace.json.corrupt-")
        );
        assert_eq!(&fs::read(path).expect("quarantined"), garbage);
    }
    assert!(!dir.file().exists());
}

#[test]
fn both_bad_start_empty_and_keep_both_files() {
    let dir = TempDir::new();
    fs::write(dir.file(), b"bad primary").expect("write");
    fs::write(bak_path(&dir.file()), b"bad bak").expect("write");
    let loaded = load::<Doc>(&Env::system(), &dir.file(), &V1).expect("load");
    assert_eq!((loaded.report.source, loaded.value), (Source::Empty, None));
    assert_eq!(loaded.report.quarantined.len(), 2);
    let mut contents: Vec<Vec<u8>> = loaded
        .report
        .quarantined
        .iter()
        .map(|p| fs::read(p).expect("kept"))
        .collect();
    contents.sort();
    assert_eq!(contents, [b"bad bak".to_vec(), b"bad primary".to_vec()]);
    let problems = loaded.report.problems.join("\n");
    assert!(
        problems.contains("workspace.json is unusable") && problems.contains("workspace.json.bak is unusable"),
        "{problems}"
    );
}

#[test]
fn loading_a_current_file_does_not_touch_it() {
    let dir = TempDir::new();
    fs::write(dir.file(), bytes(&["a"])).expect("write");
    let before = fs::metadata(dir.file()).expect("meta");
    let loaded = load::<Doc>(&Env::system(), &dir.file(), &V1).expect("load");
    assert_eq!(loaded.value, Some(doc(&["a"])));
    let after = fs::metadata(dir.file()).expect("meta");
    assert_eq!(before.modified().expect("mtime"), after.modified().expect("mtime"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(before.ino(), after.ino());
    }
    assert_eq!(dir.names(), ["workspace.json"]);
}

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

static LADDER: &[Migration] = &[
    Migration {
        from: 1,
        apply: v1_to_v2,
    },
    Migration {
        from: 2,
        apply: v2_to_v3,
    },
];

#[test]
fn migration_runs_once_and_keeps_the_old_bytes() {
    let dir = TempDir::new();
    let env = Env::system();
    let schema = Schema {
        current: 3,
        ladder: LADDER,
    };
    let v1 = br#"{"version":1,"title":"zoo"}"#;
    fs::write(dir.file(), v1).expect("write");
    let loaded = load::<Doc3>(&env, &dir.file(), &schema).expect("load");
    assert_eq!(loaded.report.migrated_from, Some(1));
    assert_eq!(
        loaded.value,
        Some(Doc3 {
            version: 3,
            name: "zoo".to_owned(),
            items: Vec::new()
        })
    );
    assert_eq!(fs::read(bak_path(&dir.file())).expect("bak"), v1);
    let migrated = fs::metadata(dir.file()).expect("meta").modified().expect("mtime");
    let again = load::<Doc3>(&env, &dir.file(), &schema).expect("load");
    assert_eq!((again.report.migrated_from, again.value), (None, loaded.value));
    assert_eq!(
        fs::metadata(dir.file()).expect("meta").modified().expect("mtime"),
        migrated
    );
}

#[test]
fn a_file_from_a_newer_build_is_refused() {
    let dir = TempDir::new();
    let newer = br#"{"version":9}"#;
    fs::write(dir.file(), newer).expect("write");
    assert!(matches!(
        load::<Doc>(&Env::system(), &dir.file(), &V1),
        Err(LoadError::TooNew {
            found: 9,
            supported: 1,
            ..
        })
    ));
    assert_eq!(fs::read(dir.file()).expect("read"), newer);
    assert_eq!(dir.names(), ["workspace.json"]);
}

#[test]
fn rename_noreplace_refuses_an_existing_destination() {
    let dir = TempDir::new();
    let (a, b) = (dir.0.join("a"), dir.0.join("b"));
    fs::write(&a, b"a").expect("write");
    fs::write(&b, b"b").expect("write");
    let err = RealFs.rename_noreplace(&a, &b).expect_err("must not replace");
    assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(
        (fs::read(&a).expect("a"), fs::read(&b).expect("b")),
        (b"a".to_vec(), b"b".to_vec())
    );
    fs::remove_file(&b).expect("rm");
    RealFs.rename_noreplace(&a, &b).expect("rename");
    assert!(!a.exists());
    assert_eq!(fs::read(&b).expect("b"), b"a");
}

#[test]
fn stale_temp_with_our_pid_does_not_block_publishing() {
    let dir = TempDir::new();
    let env = Env::system();
    publish(&env, &dir.file(), &bytes(&["old"])).expect("seed");
    fs::write(dir.0.join(format!("workspace.json.tmp.{}", env.pid)), b"stale").expect("stale tmp");
    publish(&env, &dir.file(), &bytes(&["new"])).expect("publish");
    assert_eq!(dir.names(), ["workspace.json", "workspace.json.bak"]);
    assert_eq!(fs::read(dir.file()).expect("read"), bytes(&["new"]));
}

#[test]
fn flusher_thread_publishes_pending_bytes_on_shutdown() {
    let dir = TempDir::new();
    let writer = Writer::new(Env::system(), dir.file());
    let flusher = writer.run_flusher().expect("spawn");
    writer.schedule(bytes(&["cosmetic"]));
    writer.shutdown().expect("flush");
    flusher.join().expect("flusher exits after shutdown");
    assert_eq!(fs::read(dir.file()).expect("read"), bytes(&["cosmetic"]));
    assert_eq!(dir.names(), ["workspace.json"]);
}

#[test]
fn synchronous_commit_is_on_disk_when_it_returns() {
    let dir = TempDir::new();
    let writer = Writer::new(Env::system(), dir.file());
    writer.commit(&bytes(&["durable"])).expect("commit");
    assert_eq!(fs::read(dir.file()).expect("read"), bytes(&["durable"]));
}
