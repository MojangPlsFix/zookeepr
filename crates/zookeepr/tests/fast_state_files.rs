//! The core's state files (PLAN §State files): each has a fixture as this build writes it, under
//! `fixtures/state/`, that loads through the current ladder and is written back with nothing lost; and what a newer
//! build wrote is left as it is.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;
use zookeepr::agent::hooks::owners;
use zookeepr::agent::setup;
use zookeepr::agent::update::store::{self as answers, VersionsFile};
use zookeepr::clone::journal;
use zookeepr::core::startup::{CORE_VERSION, CoreRecord};
use zookeepr::errors::Files;
use zookeepr::ipc::holder;
use zookeepr::model::marks_file::{self, Marks};
use zookeepr::model::tabs_file::{self, Tabs};
use zookeepr::model::{OpenError, Service, random_ids};
use zookeepr::notes;
use zookeepr::resume::program;
use zookeepr::store::{Env, LoadError, Parsed, Schema, bak_path, load, parse_unversioned, to_bytes};
use zookeepr::usage::open_file;
use zookeepr::usage::store::UsageFile;
use zookeepr_proto::errors::CORE_FILE;
use zookeepr_proto::model::EnvId;
use zookeepr_proto::statefile::StateFile;

/// A fresh state dir, removed when dropped.
struct Dir(PathBuf);

impl Dir {
    fn new(what: &str) -> Dir {
        // Tests run side by side: each dir is its own.
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("zk-state-files-{what}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn put(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    /// Every file in the dir with its bytes.
    fn files(&self) -> Vec<(String, Vec<u8>)> {
        let mut files: Vec<_> = fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap())
            .map(|entry| {
                (
                    entry.file_name().into_string().unwrap(),
                    fs::read(entry.path()).unwrap(),
                )
            })
            .collect();
        files.sort();
        files
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fixture_named(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/state")
        .join(name);
    let bytes = fs::read(&path).unwrap_or_else(|err| panic!("state file fixture {}: {err}", path.display()));
    // A checkout may give the fixture CRLF line ends.
    String::from_utf8(bytes).unwrap().replace("\r\n", "\n").into_bytes()
}

fn fixture(file: StateFile, version: u32) -> Vec<u8> {
    fixture_named(&format!("{}.v{version}.json", format!("{file:?}").to_lowercase()))
}

/// A fixture file ends in a newline; the compact records are written without one.
fn compact(bytes: &[u8]) -> &[u8] {
    bytes.strip_suffix(b"\n").unwrap_or(bytes)
}

fn open_workspace(path: PathBuf) -> Result<Service<impl FnMut() -> u32>, OpenError> {
    Service::open(Env::system(), path, EnvId::Native, false, random_ids()).map(|(service, _)| service)
}

/// What this build writes next after loading `old`, a `file` of any version up to the current one.
fn next_write(file: StateFile, old: &[u8]) -> Vec<u8> {
    let dir = Dir::new(&format!("write-{file:?}"));
    match file {
        StateFile::Workspace => {
            let service = open_workspace(dir.put("workspace.json", old)).expect("opens");
            to_bytes(service.workspace()).unwrap()
        }
        StateFile::Core => {
            let path = dir.put("core.json", old);
            let loaded = load::<CoreRecord>(&Env::system(), &path, &Schema::new(CORE_VERSION)).unwrap();
            to_bytes(&loaded.value.expect("a core record")).unwrap()
        }
        StateFile::Usage => {
            let path = dir.put("usage.json", old);
            let (saves, loaded) = open_file(&Env::system(), &path);
            let value = loaded.and_then(|loaded| loaded.value).expect("readings");
            let env = value.env.clone();
            // The fixture's readings were observed now; its windows and retry times are far off.
            let now = value.readings[0].observed_at_ms;
            saves
                .commit(&to_bytes(&UsageFile::of(&value.into_state(&env, now))).unwrap())
                .unwrap();
            fs::read(path).unwrap()
        }
        StateFile::Programs => {
            let Parsed::Ok { mut value, .. } = parse_unversioned::<program::Programs>(old, &program::SCHEMA) else {
                panic!("records not read");
            };
            value.fit(program::MAX_BYTES).unwrap()
        }
        StateFile::Hooks => {
            let record = owners::other(old, &[], &dir.0).expect("a record");
            assert!(!owners::newer(old), "not read as this build's");
            serde_json::to_vec(&record).unwrap()
        }
        StateFile::Setup => {
            let path = dir.put(setup::FILE, old);
            let loaded = load::<setup::Record>(&Env::system(), &path, &setup::SCHEMA).unwrap();
            to_bytes(&loaded.value.expect("what is set up")).unwrap()
        }
        StateFile::Holder => {
            let record: holder::Record = serde_json::from_slice(old).unwrap();
            serde_json::to_vec(&record).unwrap()
        }
        StateFile::Errors => {
            let files = Files::new(&dir.0);
            let path = dir.put(CORE_FILE, old);
            files.change(CORE_FILE, |_| {}).unwrap();
            fs::read(path).unwrap()
        }
        StateFile::AgentVersions => {
            let path = dir.put("agent-versions.json", old);
            let loaded = load::<VersionsFile>(&Env::system(), &path, &answers::SCHEMA).unwrap();
            to_bytes(&loaded.value.expect("answers")).unwrap()
        }
        StateFile::Notes => {
            let path = dir.put(notes::FILE, old);
            let shelf = notes::Shelf::default();
            shelf.open(&Env::system(), &path);
            shelf.change(|_| Ok(())).unwrap();
            fs::read(path).unwrap()
        }
        StateFile::Tabs => {
            // It is read beside the records it belongs to.
            let records = fixture(StateFile::Workspace, StateFile::Workspace.version());
            let path = dir.put("workspace.json", &records);
            dir.put(tabs_file::FILE, old);
            let service = open_workspace(path).expect("opens");
            to_bytes(&Tabs::of(service.workspace())).unwrap()
        }
        StateFile::Marks => {
            // Beside the records and the closed tabs it belongs to.
            let beside = [StateFile::Workspace, StateFile::Tabs].map(|file| fixture(file, file.version()));
            let path = dir.put("workspace.json", &beside[0]);
            dir.put(tabs_file::FILE, &beside[1]);
            dir.put(marks_file::FILE, old);
            let service = open_workspace(path).expect("opens");
            to_bytes(&Marks::of(service.workspace())).unwrap()
        }
        StateFile::Clones => {
            let path = dir.put(journal::FILE, old);
            let loaded = load::<journal::Book>(&Env::system(), &path, &journal::SCHEMA).unwrap();
            to_bytes(&loaded.value.expect("clones")).unwrap()
        }
        StateFile::Ui | StateFile::EnvSnapshot => unreachable!("the app's"),
    }
}

/// Every value of `old` is in `new`, arrays in order; the `version` is the new one's to say.
fn assert_kept(new: &Value, old: &Value, at: &str) {
    match old {
        Value::Object(old) => {
            for (key, value) in old.iter().filter(|(key, _)| !(at.is_empty() && *key == "version")) {
                let kept = new.get(key).unwrap_or_else(|| panic!("{at}/{key} is gone"));
                assert_kept(kept, value, &format!("{at}/{key}"));
            }
        }
        Value::Array(old) => {
            assert_eq!(new.as_array().map(Vec::len), Some(old.len()), "{at}");
            for (i, value) in old.iter().enumerate() {
                assert_kept(&new[i], value, &format!("{at}/{i}"));
            }
        }
        _ => assert_eq!(new, old, "{at}"),
    }
}

/// AC-PERSIST-29: one fixture per version of every state file of the core; a new file or version without one fails.
#[test]
fn every_core_state_file_is_written_back_whole() {
    for &file in StateFile::ALL {
        if matches!(file, StateFile::Ui | StateFile::EnvSnapshot) {
            continue;
        }
        for version in 1..=file.version() {
            let old = fixture(file, version);
            let written = next_write(file, &old);
            if version == file.version() {
                // Byte for byte: the fixture is exactly what this build writes.
                assert_eq!(
                    String::from_utf8_lossy(compact(&written)),
                    String::from_utf8_lossy(compact(&old)),
                    "{file:?} v{version}"
                );
            } else {
                let json = |bytes: &[u8]| serde_json::from_slice::<Value>(bytes).unwrap();
                assert_eq!(json(&written)["version"], file.version(), "{file:?}");
                assert_kept(&json(&written), &json(&old), "");
            }
        }
    }
}

/// The files builds wrote before they had a `version` load, and only gain it.
#[test]
fn records_from_before_they_had_a_version_load() {
    for file in [StateFile::Programs, StateFile::Hooks, StateFile::Holder] {
        let name = format!("{}.unversioned.json", format!("{file:?}").to_lowercase());
        let old = fixture_named(&name);
        let current = fixture(file, 1);
        assert_eq!(compact(&next_write(file, &old)), compact(&current), "{file:?}");
    }
}

/// What a newer build could leave in `workspace.json`.
fn newer_workspaces() -> Vec<(&'static str, Vec<u8>)> {
    let current = String::from_utf8(fixture(StateFile::Workspace, StateFile::Workspace.version())).unwrap();
    let edit = |from: &str, to: &str| {
        let edited = current.replacen(from, to, 1);
        assert_ne!(edited, current, "{from} is not in the fixture");
        edited.into_bytes()
    };
    vec![
        ("a higher version", edit("\"version\": 3", "\"version\": 4")),
        (
            "a new terminal state",
            edit("\"type\": \"pending\"", "\"type\": \"hibernating\""),
        ),
        (
            "a new terminal kind",
            edit("\"type\": \"shell\"", "\"type\": \"browser\""),
        ),
        (
            "a new status word",
            edit("\"word\": \"working\"", "\"word\": \"thinking\""),
        ),
        ("a new icon form", edit("\"nf\": \"U+F121\"", "\"emoji\": \"x\"")),
        (
            "a new field",
            edit(
                "\"env\": \"native\"",
                "\"env\": \"native\", \"pinned\": [\"p_1c2d3e4f\"]",
            ),
        ),
        (
            "a new nested field",
            edit("\"eligible\": true", "\"eligible\": true, \"after\": 3"),
        ),
    ]
}

/// AC-PERSIST-30: an older build refuses a newer `workspace.json`, as the primary or as the `.bak`, and leaves
/// every file as it was, so the newer build finds all of it again.
#[test]
fn a_newer_workspace_is_refused_and_left_as_it_is() {
    let good = fixture(StateFile::Workspace, StateFile::Workspace.version());
    for (what, newer) in newer_workspaces() {
        for primary in [Some(newer.as_slice()), Some(b"{ torn"), None] {
            let dir = Dir::new("newer");
            let file = dir.0.join("workspace.json");
            if let Some(bytes) = primary {
                fs::write(&file, bytes).unwrap();
            }
            // Beside a newer primary the `.bak` is the last file this build could read.
            let bak: &[u8] = if primary == Some(newer.as_slice()) {
                &good
            } else {
                &newer
            };
            fs::write(bak_path(&file), bak).unwrap();
            let before = dir.files();
            let refused = open_workspace(file).err();
            let Some(OpenError::Load(err @ LoadError::TooNew { .. })) = &refused else {
                panic!("{what}: {refused:?}");
            };
            // A higher version is told apart from values this build does not know at its own.
            let said = err.to_string();
            let by = if what == "a higher version" {
                "has version 4, this build supports up to 3"
            } else {
                "(version 3) holds data of a newer build"
            };
            assert!(said.contains(by), "{what}: {said}");
            assert_eq!(dir.files(), before, "{what}");
        }
    }
}

/// AC-PERSIST-30: a `usage.json` a newer build wrote is not replaced by the readings of this run.
#[test]
fn a_newer_usage_file_is_never_written_over() {
    let current = String::from_utf8(fixture(StateFile::Usage, 1)).unwrap();
    for (from, to) in [
        ("\"version\": 1", "\"version\": 2"),
        ("\"provider\": \"copilot\"", "\"provider\": \"gemini\""),
        ("\"plan\": \"max\"", "\"plan\": \"max\", \"seats\": 4"),
    ] {
        let dir = Dir::new("usage");
        let newer = current.replacen(from, to, 1);
        assert_ne!(newer, current, "{from} is not in the fixture");
        let path = dir.put("usage.json", newer.as_bytes());
        let (saves, loaded) = open_file(&Env::system(), &path);
        assert!(loaded.is_none(), "{to}");
        saves.commit(b"{\"version\":1,\"env\":\"native\"}\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), newer, "{to}");
    }
}

/// AC-PERSIST-31: an older version of a current file is migrated and published, its bytes kept as `.bak`; unknown keys another
/// feature owns in `core.json` pass through.
#[test]
fn older_and_extended_files_are_kept() {
    let dir = Dir::new("older");
    let old = fixture(StateFile::Workspace, 1);
    let path = dir.put("workspace.json", &old);
    open_workspace(path.clone()).expect("opens");
    assert_eq!(fs::read(bak_path(&path)).unwrap(), old);

    let core = String::from_utf8(fixture(StateFile::Core, 1)).unwrap();
    let extended = core.replacen("\"version\": 1,", "\"version\": 1,\n  \"later\": { \"on\": true },", 1);
    let written = next_write(StateFile::Core, extended.as_bytes());
    let written: Value = serde_json::from_slice(&written).unwrap();
    assert_eq!(written["later"]["on"], true);
}
