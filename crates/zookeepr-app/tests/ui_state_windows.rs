//! D53 on native Windows for the app's store (M1.U3, `ui.json`; the same `Store` writes `envs/*.json`): while it
//! saves `ui.json` 1000 times, a reader looping over the name never finds it locked or partial, and absent only in
//! a filesystem filter's stall of a rename, with `.bak` complete meanwhile (`zookeepr_testkit::replace_race`).
#![cfg(windows)]

use std::fs;

use serde_json::Value;
use zookeepr_app::ui::window::StdUiFs;
use zookeepr_app::vm::ui_state::{UiState, UiStore, bak_path};
use zookeepr_testkit::replace_race;

const WRITES: u64 = 1000;

fn index(bytes: &[u8]) -> Option<u64> {
    serde_json::from_slice::<Value>(bytes).ok()?["collapsed_projects"][0]
        .as_str()?
        .parse()
        .ok()
}

#[test]
fn a_reader_never_sees_ui_json_locked_or_partial_while_it_is_saved() {
    let dir = std::env::temp_dir().join(format!("zk-ui-state-windows-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let mut store = UiStore::new(Box::new(StdUiFs), &dir, std::process::id());
    store.load(0);
    let state = |i: u64| UiState {
        collapsed_projects: vec![i.to_string(), "x".repeat(4096)],
        ..UiState::default()
    };
    for i in 0..2 {
        store.save(&state(i), 0).expect("save ui.json and its .bak");
    }
    let file = store.file().to_path_buf();
    let race = replace_race::race(&file, &bak_path(&file), index, || {
        for i in 2..WRITES + 2 {
            store.save(&state(i), 0).expect("save");
        }
    });
    let _ = fs::remove_dir_all(&dir);
    assert!(race.failures.is_empty(), "{race:?}");
    assert!(
        race.missing_runs <= 2,
        "absent in {} saves of {WRITES}: {race:?}",
        race.missing_runs
    );
    assert!(
        race.reads >= WRITES as usize,
        "the reader overlapped the writes: {race:?}"
    );
}
