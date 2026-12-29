//! The app's state files across builds (PLAN §State files): each has a fixture as this build writes it, under
//! `tests/fixtures/state/`, that loads and is written back with nothing lost; older versions climb their ladder;
//! what a newer build wrote is left as it is.

use zookeepr_proto::errors::{APP_FILE, ErrorsFile};
use zookeepr_proto::statefile::{Migration, Schema, StateFile};

use super::tests::{Fs, NOW, PID, dir};
use super::*;
use crate::vm::env_snapshot::EnvSnapshot;

fn fixture(file: StateFile, version: u32) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "tests/fixtures/state/{}.v{version}.json",
        format!("{file:?}").to_lowercase()
    ));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("state file fixture {}: {e}", path.display()));
    // A checkout may give the fixture CRLF line ends.
    text.replace("\r\n", "\n").into_bytes()
}

fn ui(fs: &Fs) -> UiStore {
    UiStore::new(Box::new(fs.clone()), &dir(), PID)
}

/// What the app writes next after loading `old` as `relative`.
fn next_write<D: Document>(relative: &str, old: &[u8]) -> Vec<u8> {
    let fs = Fs::default();
    fs.put(relative, old);
    let mut store = ui(&fs).sibling::<D>(Path::new(relative));
    let loaded = store.load(NOW);
    assert_eq!(loaded.source, Source::Primary, "{:?}", loaded.problems);
    store.save(&loaded.state, NOW).expect("save");
    fs.get(relative).expect(relative)
}

/// What an older build's file is lifted to says so when it is written.
#[test]
fn kept_errors_are_written_as_this_version() {
    let fs = Fs::default();
    let store = ui(&fs).sibling::<ErrorsFile>(Path::new(APP_FILE));
    let mut file = ErrorsFile::default();
    *file.version_mut() = 0;
    assert_eq!(file.version, 0);
    store.save(&file, NOW).expect("save");
    let written: serde_json::Value = serde_json::from_slice(&fs.get(APP_FILE).expect(APP_FILE)).expect("JSON");
    assert_eq!(written["version"], 1);
}

/// AC-PERSIST-31: the files of alpha 5, with the release it had notified about and without one, and of alpha 6 and 7 become
/// this build's with everything else in them.
#[test]
fn the_view_states_of_older_builds_are_taken_over() {
    let mut now: serde_json::Value = serde_json::from_slice(&fixture(StateFile::Ui, 10)).expect("JSON");
    now["version"] = 11.into();
    let written = next_write::<UiState>(FILE_NAME, &fixture(StateFile::Ui, 10));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&written).expect("JSON"),
        now,
        "before the tab of a file was kept"
    );
    for with_ticks in [9, 8] {
        let mut now: serde_json::Value = serde_json::from_slice(&fixture(StateFile::Ui, with_ticks)).expect("JSON");
        now["version"] = 11.into();
        let files = now["files"].as_object_mut().expect("files");
        files.remove("ticks").expect("files he had ticked as seen");
        let written = next_write::<UiState>(FILE_NAME, &fixture(StateFile::Ui, with_ticks));
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&written).expect("JSON"),
            now,
            "version {with_ticks}: everything but the ticks"
        );
    }
    let mut now: serde_json::Value = serde_json::from_slice(&fixture(StateFile::Ui, 7)).expect("JSON");
    now["version"] = 11.into();
    let written = next_write::<UiState>(FILE_NAME, &fixture(StateFile::Ui, 7));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&written).expect("JSON"),
        now,
        "before the files opened last were kept"
    );
    let mut now: serde_json::Value = serde_json::from_slice(&fixture(StateFile::Ui, 6)).expect("JSON");
    now["version"] = 11.into();
    let written = next_write::<UiState>(FILE_NAME, &fixture(StateFile::Ui, 6));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&written).expect("JSON"),
        now,
        "before there were diagrams"
    );
    let mut now: serde_json::Value = serde_json::from_slice(&fixture(StateFile::Ui, 5)).expect("JSON");
    now["version"] = 11.into();
    let written = next_write::<UiState>(FILE_NAME, &fixture(StateFile::Ui, 5));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&written).expect("JSON"),
        now,
        "nothing is decided about the distros without their snapshots"
    );
    now["files"]["code"] = serde_json::json!(["svg"]);
    let written = next_write::<UiState>(FILE_NAME, &fixture(StateFile::Ui, 4));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&written).expect("JSON"),
        now,
        "before there were tables"
    );
    now["files"]["code"] = serde_json::json!([]);
    let written = next_write::<UiState>(FILE_NAME, &fixture(StateFile::Ui, 3));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&written).expect("JSON"),
        now,
        "alpha 7"
    );
    now["files"] = serde_json::to_value(FilesState::default()).expect("JSON");
    let alpha_5 = fixture(StateFile::Ui, 1);
    let mut never_notified: serde_json::Value = serde_json::from_slice(&alpha_5).expect("JSON");
    never_notified["updates"]
        .as_object_mut()
        .expect("updates")
        .remove("notified")
        .expect("notified");
    let alpha_6 = fixture(StateFile::Ui, 2);
    for old in [alpha_5, serde_json::to_vec(&never_notified).expect("JSON"), alpha_6] {
        let written = next_write::<UiState>(FILE_NAME, &old);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&written).expect("JSON"),
            now
        );
    }
    // The first start of all wrote no `updates`.
    let fs = Fs::default();
    fs.put(FILE_NAME, br#"{"version":1,"zoom":2}"#);
    let loaded = ui(&fs).load(NOW);
    assert_eq!((loaded.source, loaded.state.zoom), (Source::Primary, 2));
}

/// AC-PERSIST-29: one fixture per version of every state file of the app; a new file or version without one fails.
#[test]
fn every_app_state_file_is_written_back_whole() {
    for &file in StateFile::ALL {
        let written: fn(&[u8]) -> Vec<u8> = match file {
            StateFile::Ui => |old| next_write::<UiState>(FILE_NAME, old),
            StateFile::EnvSnapshot => |old| next_write::<EnvSnapshot>("native.json", old),
            StateFile::Errors => |old| next_write::<ErrorsFile>(APP_FILE, old),
            // The core's (`zookeepr/tests/fast_state_files.rs`).
            StateFile::Workspace
            | StateFile::Core
            | StateFile::Usage
            | StateFile::AgentVersions
            | StateFile::Clones
            | StateFile::Programs
            | StateFile::Hooks
            | StateFile::Setup
            | StateFile::Holder
            | StateFile::Notes
            | StateFile::Tabs
            | StateFile::Marks => continue,
        };
        let old = fixture(file, file.version());
        assert_eq!(
            String::from_utf8_lossy(&written(&old)),
            String::from_utf8_lossy(&old),
            "{file:?}"
        );
    }
    let json = |bytes: &[u8]| serde_json::from_slice::<serde_json::Value>(bytes).expect("JSON");
    let alpha_7 = fixture(StateFile::EnvSnapshot, 1);
    let mut now = json(&alpha_7);
    now["version"] = 2.into();
    assert_eq!(
        json(&next_write::<EnvSnapshot>("native.json", &alpha_7)),
        now,
        "before worktrees and tabs had icons"
    );
}

/// A document at version 2, whose ladder renames version 1's `name`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Doc {
    version: u32,
    names: Vec<String>,
}

impl Document for Doc {
    const SCHEMA: Schema = Schema {
        current: 2,
        ladder: &[Migration {
            from: 1,
            apply: |mut doc| {
                let name = doc.as_object_mut().and_then(|o| o.remove("name")).ok_or("no `name`")?;
                doc["names"] = serde_json::Value::Array(vec![name]);
                Ok(doc)
            },
        }],
    };

    fn version_mut(&mut self) -> &mut u32 {
        &mut self.version
    }
}

fn doc(fs: &Fs) -> Store<Doc> {
    ui(fs).sibling(Path::new("doc.json"))
}

/// AC-PERSIST-31: an older file climbs the ladder and the next save writes it, keeping the old bytes as `.bak`.
#[test]
fn an_older_file_migrates_instead_of_being_set_aside() {
    let fs = Fs::default();
    let old = br#"{"version":1,"name":"zoo"}"#;
    fs.put("doc.json", old);
    let mut store = doc(&fs);
    let loaded = store.load(NOW);
    assert_eq!((loaded.source, loaded.quarantined.len()), (Source::Primary, 0));
    assert_eq!(
        loaded.state,
        Doc {
            version: 2,
            names: vec!["zoo".into()]
        }
    );
    store.save(&loaded.state, NOW).expect("save");
    assert_eq!(fs.get("doc.json.bak").as_deref(), Some(&old[..]));
    assert_eq!(doc(&fs).load(NOW).state, loaded.state);

    // A version the ladder cannot lift is unusable.
    let fs = Fs::default();
    fs.put("doc.json", br#"{"version":1}"#);
    assert_eq!(doc(&fs).load(NOW).quarantined.len(), 1);
}

/// AC-PERSIST-30: what a newer build wrote, by version or at this one, is refused: nothing is renamed, written or
/// emptied, as the primary or as the `.bak`.
#[test]
fn a_newer_file_is_left_as_it_is() {
    let current = String::from_utf8(fixture(StateFile::Ui, 11)).expect("utf-8");
    let by_value = "holds data of a newer build";
    for (from, to, said) in [
        ("\"version\": 11", "\"version\": 12", "version 12 is newer than 11"),
        ("\"code\": [", "\"code\": [\n      \"pdf\",", by_value),
        ("\"zoom\": 2", "\"zoom\": 2, \"theme\": \"light\"", by_value),
        ("\"width\": 300", "\"width\": 300, \"side\": \"right\"", by_value),
    ] {
        let newer = current.replacen(from, to, 1);
        assert_ne!(newer, current, "{from} is not in the fixture");
        for primary in [Some(newer.as_str()), Some("{ torn"), None] {
            let fs = Fs::default();
            if let Some(text) = primary {
                fs.put(FILE_NAME, text.as_bytes());
            }
            fs.put("ui.json.bak", newer.as_bytes());
            let before = fs.names();
            let mut store = ui(&fs);
            let got = store.load(NOW);
            assert_eq!(got.source, Source::Refused, "{to} {primary:?}");
            assert!(got.problems.iter().any(|p| p.contains(said)), "{:?}", got.problems);
            let err = store.save(&got.state, NOW).expect_err("blocked");
            assert_eq!(err.stage, Stage::Blocked);
            assert_eq!(fs.names(), before);
            assert_eq!(fs.get("ui.json.bak").as_deref(), Some(newer.as_bytes()));
        }
    }
}

/// AC-PERSIST-30: a snapshot holding an enum value of a newer build is left as it is.
#[test]
fn a_snapshot_with_an_unknown_value_is_left_as_it_is() {
    let current = String::from_utf8(fixture(StateFile::EnvSnapshot, 2)).expect("utf-8");
    for (from, to) in [
        ("\"persistence\": \"durable\"", "\"persistence\": \"remote\""),
        ("\"kind\": \"git\"", "\"kind\": \"jj\""),
    ] {
        let newer = current.replacen(from, to, 1);
        assert_ne!(newer, current, "{from} is not in the fixture");
        let fs = Fs::default();
        fs.put("native.json", newer.as_bytes());
        let mut store = ui(&fs).sibling::<EnvSnapshot>(Path::new("native.json"));
        let got = store.load(NOW);
        assert_eq!((got.source, got.quarantined.len()), (Source::Refused, 0), "{to}");
        assert_eq!(store.save(&got.state, NOW).expect_err("blocked").stage, Stage::Blocked);
        assert_eq!(fs.get("native.json").as_deref(), Some(newer.as_bytes()));
    }
}
