//! Lists and events keep their order: an event published while `terminal.list` or `project.list` is being built is
//! never overwritten by the older row. The daemon holds the built reply (`ZOOKEEPR_TEST_HOLD=<method>`) until the
//! change is published. AC-PROTO-47.

use std::thread;

use serde_json::{Value, json};
use zookeepr_proto::msg::{EventBody, RecordKind, Reply};
use zookeepr_testkit::wire::{RawConn, TestApp};
use zookeepr_testkit::{Instance, PATIENCE, wait_for};

/// A daemon that holds the first `method` reply, and a subscribed app.
fn held(method: &str) -> (Instance, TestApp) {
    let inst = Instance::builder().bootstrap_env("ZOOKEEPR_TEST_HOLD", method).build();
    inst.start_daemon_direct();
    let mut app = TestApp::connect(inst.home());
    app.subscribe();
    (inst, app)
}

#[track_caller]
fn call(conn: &mut RawConn, method: &str, params: Value) -> Value {
    match conn.call(method, params).unwrap() {
        Reply::Ok(value) => value,
        other => panic!("{method}: {other:?}"),
    }
}

/// `app` asks for the list `method` and `change` happens while the daemon holds the built reply. Returns row `id`
/// as the app holds it once all that arrived is applied in order: the reply's row, replaced by each later `upsert`.
#[track_caller]
fn row_after(
    inst: &Instance,
    app: &mut TestApp,
    method: &str,
    kind: RecordKind,
    id: &str,
    change: (&str, Value),
) -> Value {
    let (rows, before) = thread::scope(|s| {
        let listing = s.spawn(|| {
            let rows = app.ok(method, json!({}));
            (rows, app.events.len())
        });
        wait_for("the held list", PATIENCE, || {
            inst.core_log()
                .contains(&format!("test hold: {method} waits for its release"))
                .then_some(())
        });
        let mut other = RawConn::connect(inst.socket()).unwrap();
        call(&mut other, change.0, change.1);
        let released = call(&mut other, "test.release", json!({"point": method}));
        assert_eq!(released["released"], true);
        listing.join().unwrap()
    });
    // Whatever was queued right behind the list is here once a later request is answered.
    app.ok("core.status", json!({}));
    let mut row = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .unwrap_or_else(|| panic!("{id} in {rows}"))
        .clone();
    for event in &app.events[before..] {
        if let EventBody::Upsert { kind: k, value } = &event.body
            && *k == kind
            && value["id"] == id
        {
            row = value.clone();
        }
    }
    row
}

#[test]
fn a_terminal_change_during_a_list_is_not_lost() {
    let (inst, mut app) = held("terminal.list");
    let id = app.terminal(&[], None);
    let change = ("terminal.update", json!({"id": id, "title": "after"}));
    let row = row_after(&inst, &mut app, "terminal.list", RecordKind::Terminal, &id, change);
    assert_eq!(row["title"], "after", "{row}");
}

#[test]
fn a_project_change_during_a_list_is_not_lost() {
    let (inst, mut app) = held("project.list");
    let dir = inst.path("src/before");
    std::fs::create_dir_all(&dir).unwrap();
    let added = app.ok("project.add", json!({"path": dir, "folder": true}));
    let id = added["id"].as_str().unwrap().to_owned();
    let change = ("project.rename", json!({"id": id, "name": "after"}));
    let row = row_after(&inst, &mut app, "project.list", RecordKind::Project, &id, change);
    assert_eq!(row["alias"], "after", "{row}");
}
