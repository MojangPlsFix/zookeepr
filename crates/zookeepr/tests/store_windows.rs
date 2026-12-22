//! D53 on native Windows (M1.D3, AC-PERSIST-05): while the store publishes `workspace.json` 1000 times (200 at PR
//! scale), a reader looping over the name never finds it locked or partial, and absent only in a filesystem filter's stall of a
//! rename, with `.bak` complete meanwhile (`zookeepr_testkit::replace_race`). `ReplaceFileW` failed this on every
//! write.
#![cfg(windows)]

use std::fs;

use serde_json::{Value, json};
use zookeepr::store::{Env, bak_path, publish, to_bytes};
use zookeepr_testkit::{Scale, replace_race, scale};

fn index(bytes: &[u8]) -> Option<u64> {
    serde_json::from_slice::<Value>(bytes).ok()?["i"].as_u64()
}

#[test]
fn a_reader_never_sees_the_file_locked_or_partial_while_it_is_replaced() {
    let dir = std::env::temp_dir().join(format!("zk-store-windows-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");
    let file = dir.join("workspace.json");
    let doc = |i: u64| to_bytes(&json!({ "version": 1, "i": i, "pad": "x".repeat(4096) })).expect("serialize");
    let env = Env::system();
    let writes: u64 = match scale() {
        Scale::Pr => 200,
        Scale::Nightly => 1000,
    };
    for i in 0..2 {
        publish(&env, &file, &doc(i)).expect("publish the file and its .bak");
    }
    let race = replace_race::race(&file, &bak_path(&file), index, || {
        for i in 2..writes + 2 {
            publish(&env, &file, &doc(i)).expect("publish");
        }
    });
    let _ = fs::remove_dir_all(&dir);
    assert!(race.failures.is_empty(), "{race:?}");
    assert!(
        race.missing_runs <= 2,
        "absent in {} replaces of {writes}: {race:?}",
        race.missing_runs
    );
    assert!(
        race.reads >= writes as usize,
        "the reader overlapped the writes: {race:?}"
    );
}
