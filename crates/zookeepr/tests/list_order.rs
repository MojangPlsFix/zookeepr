//! Replies and events keep their order: an event published while a reply is being made is never overwritten by the
//! older row or record in it, for the lists and for the replies whose record the client upserts. The daemon holds
//! the made reply (`ZOOKEEPR_TEST_HOLD`, a method's name) until the change is published. AC-PROTO-47.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

mod git_fixture;

use std::thread;

use git_fixture::{Repo, s};
use serde_json::{Value, json};
use zookeepr_proto::msg::{EventBody, OpOutcome, RecordKind, Reply};
use zookeepr_testkit::wire::{RawConn, TestApp};
use zookeepr_testkit::{Instance, InstanceBuilder, PATIENCE, wait_for};

/// A daemon that holds the first reply at `hold`, and a subscribed app.
fn held(hold: &str, builder: InstanceBuilder) -> (Instance, TestApp) {
    let inst = git_fixture::serve(builder.bootstrap_env("ZOOKEEPR_TEST_HOLD", hold));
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

/// The only row of the list `method`, or the one `matches` picks.
#[track_caller]
fn listed_id(conn: &mut RawConn, method: &str, matches: impl Fn(&Value) -> bool) -> String {
    let rows = call(conn, method, json!({}));
    let row = rows.as_array().unwrap().iter().find(|row| matches(row));
    row.unwrap_or_else(|| panic!("{method}: {rows}"))["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// `app` sends `request` and `change` happens on another connection while the daemon holds the reply at `hold`;
/// `change` returns the id of the record it changed. Returns that record (of `kind`, at the JSON pointer `at` in
/// the result, or the row of a list there) as the app holds it once all that arrived is applied in order: the reply,
/// or a long operation's `op.done` when that came first, then each later `upsert` and `remove`.
#[track_caller]
fn record_after(
    inst: &Instance,
    app: &mut TestApp,
    hold: &str,
    (method, params): (&str, Value),
    at: &str,
    kind: RecordKind,
    change: impl FnOnce(&mut RawConn) -> String,
) -> Option<Value> {
    let (op, reply, mut from, id) = thread::scope(|scope| {
        let asking = scope.spawn(|| {
            let (op, reply) = app.call_op(method, params);
            (op, reply, app.events.len())
        });
        wait_for("the held reply", PATIENCE, || {
            inst.core_log()
                .contains(&format!("test hold: {hold} waits for its release"))
                .then_some(())
        });
        let mut other = RawConn::connect(inst.socket()).unwrap();
        let id = change(&mut other);
        let released = call(&mut other, "test.release", json!({"point": hold}));
        assert_eq!(released["released"], true);
        let (op, reply, from) = asking.join().unwrap();
        (op, reply, from, id)
    });
    // Whatever was queued right behind the reply is here once a later request is answered.
    app.ok("core.status", json!({}));
    let Reply::Ok(mut value) = reply else {
        panic!("{method}: {reply:?}");
    };
    let done = app.events[..from]
        .iter()
        .enumerate()
        .find_map(|(i, event)| match &event.body {
            EventBody::OpDone(done) if op.as_deref() == Some(done.op.as_str()) => Some((i, done.outcome.clone())),
            _ => None,
        });
    if let Some((i, OpOutcome::Ok(first))) = done {
        (value, from) = (first, i + 1);
    }
    let value = value.pointer(at).unwrap_or_else(|| panic!("{at} in {value}"));
    let mut record = match value.as_array() {
        Some(rows) => rows.iter().find(|row| row["id"] == id.as_str()),
        None => Some(value),
    }
    .cloned();
    assert!(
        record.as_ref().is_some_and(|r| r["id"] == id.as_str()),
        "{id} in {value}"
    );
    for event in &app.events[from..] {
        match &event.body {
            EventBody::Upsert { kind: k, value } if *k == kind && value["id"] == id.as_str() => {
                record = Some(value.clone());
            }
            EventBody::Remove { kind: k, id: gone } if *k == kind && *gone == id => record = None,
            _ => {}
        }
    }
    record
}

/// Renames terminal `list` finds to "after".
fn retitle(other: &mut RawConn) -> String {
    let id = listed_id(other, "terminal.list", |_| true);
    call(other, "terminal.update", json!({"id": id, "title": "after"}));
    id
}

#[test]
fn a_terminal_change_during_a_list_is_not_lost() {
    let (inst, mut app) = held("terminal.list", Instance::builder());
    let id = app.terminal(&[], None);
    let request = ("terminal.list", json!({}));
    let row = record_after(
        &inst,
        &mut app,
        "terminal.list",
        request,
        "",
        RecordKind::Terminal,
        |other| {
            call(other, "terminal.update", json!({"id": id, "title": "after"}));
            id.clone()
        },
    );
    assert_eq!(row.unwrap()["title"], "after");
}

/// What a client asks after a list happens after it: an attach relies on the terminals the list told of, and an older
/// list never undoes a later change.
#[test]
fn a_terminal_list_is_answered_before_the_next_request() {
    let (inst, mut app) = held("terminal.list", Instance::builder());
    let id = app.terminal(&[], None);
    let mut conn = RawConn::connect(inst.socket()).unwrap();
    let list = conn.send("terminal.list", json!({})).unwrap();
    wait_for("the held reply", PATIENCE, || {
        inst.core_log()
            .contains("test hold: terminal.list waits for its release")
            .then_some(())
    });
    let update = conn
        .send("terminal.update", json!({"id": id, "title": "after"}))
        .unwrap();
    let released = app.ok("test.release", json!({"point": "terminal.list"}));
    assert_eq!(released["released"], true);
    let Reply::Ok(rows) = conn.reply(list).unwrap() else {
        panic!("no list");
    };
    assert_ne!(
        rows[0]["title"], "after",
        "the list tells of a request that came after it"
    );
    assert!(matches!(conn.reply(update).unwrap(), Reply::Ok(_)));
}

#[test]
fn a_project_change_during_a_list_is_not_lost() {
    let (inst, mut app) = held("project.list", Instance::builder());
    let dir = inst.path("src/before");
    std::fs::create_dir_all(&dir).unwrap();
    let added = app.ok("project.add", json!({"path": dir, "folder": true}));
    let id = added["id"].as_str().unwrap().to_owned();
    let request = ("project.list", json!({}));
    let row = record_after(
        &inst,
        &mut app,
        "project.list",
        request,
        "",
        RecordKind::Project,
        |other| {
            call(other, "project.rename", json!({"id": id, "name": "after"}));
            id.clone()
        },
    );
    assert_eq!(row.unwrap()["alias"], "after");
}

#[test]
fn a_title_reported_before_the_terminal_new_reply_is_not_lost() {
    let (inst, mut app) = held("terminal.new", Instance::builder());
    let request = ("terminal.new", json!({"cwd": inst.project()}));
    let record = record_after(
        &inst,
        &mut app,
        "terminal.new",
        request,
        "",
        RecordKind::Terminal,
        retitle,
    );
    assert_eq!(record.unwrap()["title"], "after");
}

#[test]
fn a_terminal_closed_before_its_new_reply_does_not_come_back() {
    let (inst, mut app) = held("terminal.new", Instance::builder());
    let request = ("terminal.new", json!({"cwd": inst.project()}));
    let record = record_after(
        &inst,
        &mut app,
        "terminal.new",
        request,
        "",
        RecordKind::Terminal,
        |other| {
            let id = listed_id(other, "terminal.list", |_| true);
            call(other, "terminal.close", json!({"id": id}));
            id
        },
    );
    assert_eq!(record, None);
}

#[test]
fn a_title_reported_before_the_agent_spawn_reply_is_not_lost() {
    let (inst, mut app) = held("agent.spawn", Instance::builder().fake_harnesses(&["claude"]));
    inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
    inst.fake().script("hold.zkfake", "print ready\nwait ctl\n");
    let request = ("agent.spawn", json!({"harness": "claude", "cwd": inst.project()}));
    let kind = RecordKind::Terminal;
    let record = record_after(&inst, &mut app, "agent.spawn", request, "/terminal", kind, retitle);
    assert_eq!(record.unwrap()["title"], "after");
}

#[test]
fn a_rename_before_the_project_add_reply_is_not_lost() {
    let (inst, mut app) = held("project.add", Instance::builder());
    let dir = inst.path("src/before");
    std::fs::create_dir_all(&dir).unwrap();
    let request = ("project.add", json!({"path": dir, "folder": true}));
    let record = record_after(
        &inst,
        &mut app,
        "project.add",
        request,
        "",
        RecordKind::Project,
        |other| {
            let id = listed_id(other, "project.list", |_| true);
            call(other, "project.rename", json!({"id": id, "name": "after"}));
            id
        },
    );
    let record = record.unwrap();
    assert_eq!(record["alias"], "after");
    assert_eq!(record["focused"], false, "the reply's own field stays");
}

/// A held daemon with the git fixture added as project `app`; the repo lives as long as the returned value.
fn held_git(hold: &str) -> (Instance, TestApp, Repo, String) {
    let (inst, mut app) = held(hold, Instance::builder().git_shim());
    let repo = Repo::new(&inst.path("t"));
    let project = app.ok("project.add", json!({"path": s(&repo.root)}));
    let id = project["id"].as_str().unwrap().to_owned();
    (inst, app, repo, id)
}

/// Renames the worktree on branch `feat/x` to "after".
fn rename_feat_x(other: &mut RawConn) -> String {
    let id = listed_id(other, "worktree.list", |row| row["branch"] == "feat/x");
    call(other, "worktree.rename", json!({"id": id, "name": "after"}));
    id
}

#[test]
fn a_rename_before_the_worktree_create_reply_is_not_lost() {
    // The reply and `op.done` wait at the same point.
    let (inst, mut app, _repo, project) = held_git("op.done");
    let request = ("worktree.create", json!({"name": "feat/x", "project": project}));
    let kind = RecordKind::Worktree;
    let record = record_after(&inst, &mut app, "op.done", request, "/worktree", kind, rename_feat_x);
    assert_eq!(record.unwrap()["alias"], "after");
    // What a client that lost the reply reads back later is the same value.
    let status = app.ok("status", json!({}));
    let op = &status["ops"][0];
    assert_eq!(op["result"]["ok"]["worktree"]["alias"], "after", "{status}");
    let polled = app.ok("op.result", json!({"op": op["op"]}));
    assert_eq!(polled["result"]["ok"]["worktree"]["alias"], "after", "{polled}");
}

#[test]
fn a_rename_before_the_worktree_hide_reply_is_not_lost() {
    let (inst, mut app, _repo, project) = held_git("worktree.hide");
    let created = app.call_op("worktree.create", json!({"name": "feat/x", "project": project}));
    let Reply::Ok(created) = created.1 else {
        panic!("{created:?}");
    };
    let request = (
        "worktree.hide",
        json!({"id": created["worktree"]["id"], "hidden": true}),
    );
    let kind = RecordKind::Worktree;
    let record = record_after(&inst, &mut app, "worktree.hide", request, "", kind, rename_feat_x);
    let record = record.unwrap();
    assert_eq!((&record["alias"], &record["hidden"]), (&json!("after"), &json!(true)));
}
