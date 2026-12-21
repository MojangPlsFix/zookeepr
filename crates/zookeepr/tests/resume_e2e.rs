//! Auto-resume and safe mode against real daemons (M3.A8, M3.A9; D41, PLAN §Persistence and auto-resume): a lost
//! agent comes back through its harness's resume argv (AC-RESUME-01, 05), exited and stopped terminals never do
//! (AC-RESUME-06, 07), planned shutdowns resume (AC-RESUME-08), shells follow the cwd chain (AC-RESUME-09),
//! commands come back as shells and never run again (AC-RESUME-10), a missing worktree stops (AC-RESUME-12),
//! `[resume] enabled = false` stops everything (AC-RESUME-14), an early failed resume backs off and comes back
//! (AC-RESUME-16), a user stop ends retries (AC-RESUME-18), the retry count survives a crash (AC-RESUME-19), a
//! crash loop enters safe mode (AC-RESUME-20), `agent resume --all` leaves it (AC-RESUME-22) and `agent resume`
//! brings back a terminal of this run (AC-RESUME-23) but never a second guessed Codex session (AC-RESUME-04).
//! Exited and stopped records are never planned, so they are in their final state as soon as the daemon serves.
//! Helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::fs;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::msg::{EventBody, Reply};
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

const HOLD: &str = "[default]\nscript = \"hold.zkfake\"\n";

/// An instance with the fake harnesses holding until told otherwise, and a started daemon.
fn instance() -> Instance {
    let inst = Instance::builder()
        .fake_harnesses(&["claude", "codex", "pi", "omp"])
        .build();
    inst.fake().plan(HOLD);
    inst.fake().script("hold.zkfake", "print ready\nwait ctl\n");
    inst.start_daemon_direct();
    inst
}

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

fn s(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn dir(inst: &Instance, rel: &str) -> String {
    let dir = inst.path(rel);
    fs::create_dir_all(&dir).unwrap();
    s(&dir)
}

/// `<h>/src/w`, added as a folder project: terminals and agents belong to one (2026-12-14).
fn project_dir(inst: &Instance) -> String {
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    s(&dir)
}

fn record(inst: &Instance, t: &str) -> Value {
    inst.workspace_json().unwrap()["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == t)
        .cloned()
        .unwrap_or_else(|| panic!("no record {t}"))
}

fn state(inst: &Instance, t: &str) -> Value {
    record(inst, t)["state"].clone()
}

/// Waits until terminal `t`'s record is in `want`.
#[track_caller]
fn wait_state(inst: &Instance, t: &str, want: Value) {
    wait_for(&format!("{t} in {want}"), PATIENCE, || {
        (state(inst, t) == want).then_some(())
    });
}

fn listed(inst: &Instance, t: &str) -> Value {
    ok(inst, &["terminal", "list"])
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == t)
        .cloned()
        .unwrap()
}

/// Terminal `t`'s `agent list` row.
fn agent_row(inst: &Instance, t: &str) -> Value {
    ok(inst, &["agent", "list"])
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["terminal"] == t)
        .cloned()
        .unwrap()
}

fn running(inst: &Instance, t: &str) -> bool {
    listed(inst, t)["running"] == true
}

/// An instance on the virtual clock whose fake claude's first `n` resume launches exit 1 at once (later launches
/// hold), with a started daemon.
fn failing_resumes(n: u32) -> Instance {
    let inst = Instance::builder().fake_harnesses(&["claude"]).virtual_clock().build();
    inst.fake().plan(&format!(
        "{HOLD}\n[[launch]]\nharness = \"claude\"\nargv = [\"--resume\", \"*\"]\nscript = \"fail.zkfake\"\ntimes = {n}\n"
    ));
    inst.fake().script("hold.zkfake", "print ready\nwait ctl\n");
    inst.fake().script("fail.zkfake", "exit 1\n");
    inst.start_daemon_direct();
    inst
}

/// A claude agent in `<h>/src/w`, once launched: (terminal, session).
fn spawn_claude(inst: &Instance) -> (String, String) {
    let cwd = project_dir(inst);
    let r = ok(inst, &["agent", "spawn", "claude", "--cwd", &cwd]);
    let t = r["terminal"]["id"].as_str().unwrap().to_owned();
    let u = r["session_id"].as_str().unwrap().to_owned();
    wait_for("the first launch", PATIENCE, || {
        (launches(inst, &t).len() == 1).then_some(())
    });
    (t, u)
}

fn call(inst: &Instance, method: &str, params: Value) -> Reply {
    RawConn::connect(inst.socket()).unwrap().call(method, params).unwrap()
}

/// `kill -9` of the daemon and its PTY holder (the terminals are lost, as in a reboot), once it is gone.
fn kill9(inst: &Instance) {
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
}

/// [`kill9`], then a fresh daemon.
fn crash(inst: &Instance) {
    kill9(inst);
    inst.start_daemon_direct();
}

/// The fake's launches of terminal `t`, in order (`--help` runs aside).
fn launches(inst: &Instance, t: &str) -> Vec<Value> {
    inst.fake()
        .launches()
        .into_iter()
        .filter(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help")
        .collect()
}

fn argv(launch: &Value) -> Vec<String> {
    let mut argv = vec![launch["name"].as_str().unwrap().to_owned()];
    argv.extend(zookeepr_testkit::fake_harness::launch_argv(launch));
    argv
}

fn new_terminal(inst: &Instance, cwd: &str, argv: &[&str]) -> String {
    let mut args = vec!["terminal", "new", "--cwd", cwd];
    if !argv.is_empty() {
        args.push("--");
        args.extend(argv);
    }
    ok(inst, &args)["id"].as_str().unwrap().to_owned()
}

fn screen(inst: &Instance, t: &str) -> String {
    ok(inst, &["terminal", "read", t])["text"].as_str().unwrap().to_owned()
}

fn edit_workspace(inst: &Instance, edit: impl FnOnce(&mut Value)) {
    let path = inst.state().join("workspace.json");
    let mut doc: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    edit(&mut doc);
    fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
}

fn edit_record(doc: &mut Value, t: &str, edit: impl FnOnce(&mut Value)) {
    let rec = doc["terminals"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|r| r["id"] == t)
        .unwrap();
    edit(rec);
}

#[test]
fn crash_resumes_claude_with_stored_id() {
    // AC-RESUME-01
    let inst = instance();
    let cwd = project_dir(&inst);
    let r = ok(&inst, &["agent", "spawn", "claude", "--cwd", &cwd, "--prompt", "P"]);
    let t = r["terminal"]["id"].as_str().unwrap().to_owned();
    let u = r["session_id"].as_str().unwrap().to_owned();
    wait_for("the first launch", PATIENCE, || {
        (launches(&inst, &t).len() == 1).then_some(())
    });
    crash(&inst);
    let resumed = wait_for("the resume launch", PATIENCE, || launches(&inst, &t).get(1).cloned());
    assert_eq!(argv(&resumed), ["claude", "--resume", &u]);
    assert_eq!(resumed["cwd"], cwd);
    assert_eq!(resumed["prompt"], Value::Null);
    assert_eq!(launches(&inst, &t).len(), 2);
    wait_state(&inst, &t, json!({"type":"running"}));
    wait_for("the terminal running", PATIENCE, || running(&inst, &t).then_some(()));
}

#[test]
fn codex_ambiguous_resume_last_labelled() {
    // AC-RESUME-03
    let inst = instance();
    let cwd = project_dir(&inst);
    let r = ok(&inst, &["agent", "spawn", "codex", "--cwd", &cwd]);
    let t = r["terminal"]["id"].as_str().unwrap().to_owned();
    wait_for("the first launch", PATIENCE, || {
        (launches(&inst, &t).len() == 1).then_some(())
    });
    assert_eq!(record(&inst, &t)["kind"]["session_id"], "");
    assert!(record(&inst, &t).get("session_ambiguous").is_none());
    let row = agent_row(&inst, &t);
    assert!(
        row.get("session_id").is_none() && row.get("session_ambiguous").is_none(),
        "{row}"
    );
    crash(&inst);
    let resumed = wait_for("the resume launch", PATIENCE, || launches(&inst, &t).get(1).cloned());
    assert_eq!(argv(&resumed), ["codex", "resume", "--last"]);
    assert_eq!(resumed["cwd"], cwd);
    assert_eq!(record(&inst, &t)["session_ambiguous"], true);
    let row = agent_row(&inst, &t);
    assert_eq!(row["session_ambiguous"], true, "{row}");
    assert!(row.get("session_id").is_none(), "{row}");
}

#[test]
fn resume_argv_only_from_table() {
    // AC-RESUME-05
    let inst = instance();
    let cwd = project_dir(&inst);
    let spawn = |inst: &Instance| {
        let r = ok(inst, &["agent", "spawn", "claude", "--cwd", &cwd]);
        (
            r["terminal"]["id"].as_str().unwrap().to_owned(),
            r["session_id"].as_str().unwrap().to_owned(),
        )
    };
    let (good, u) = spawn(&inst);
    let (bad, _) = spawn(&inst);
    wait_for("both launches", PATIENCE, || {
        (launches(&inst, &good).len() == 1 && launches(&inst, &bad).len() == 1).then_some(())
    });
    kill9(&inst);
    let pwned = inst.path("pwned");
    let evil = vec!["sh".to_owned(), "-c".to_owned(), format!("touch {}", s(&pwned))];
    edit_workspace(&inst, |doc| {
        edit_record(doc, &good, |rec| rec["argv"] = json!(evil));
        edit_record(doc, &bad, |rec| {
            rec["argv"] = json!(evil);
            rec["kind"]["session_id"] = json!("x; touch pwned");
        });
    });
    inst.start_daemon_direct();
    let resumed = wait_for("the resume launch", PATIENCE, || launches(&inst, &good).get(1).cloned());
    assert_eq!(argv(&resumed), ["claude", "--resume", &u]);
    wait_state(&inst, &bad, json!({"type":"stopped","reason":"session_invalid"}));
    assert_eq!(launches(&inst, &bad).len(), 1);
    assert!(!pwned.exists() && !inst.path("src/w/pwned").exists());
    for launch in inst.fake().launches() {
        assert!(!argv(&launch).iter().any(|a| a.contains("touch")), "{launch}");
    }
}

#[test]
fn exited_terminals_never_resumed() {
    // AC-RESUME-06
    let inst = instance();
    let cwd = project_dir(&inst);
    let zero = new_terminal(&inst, &cwd, &["sh", "-c", "exit 0"]);
    let three = new_terminal(&inst, &cwd, &["sh", "-c", "exit 3"]);
    wait_state(&inst, &zero, json!({"type":"exited","code":0}));
    // Killed right after the exit: the exit was committed synchronously.
    wait_for("the second exit", PATIENCE, || (!running(&inst, &three)).then_some(()));
    kill9(&inst);
    assert_eq!(state(&inst, &three), json!({"type":"exited","code":3}));
    inst.start_daemon_direct();
    for (t, code) in [(&zero, 0), (&three, 3)] {
        assert_eq!(state(&inst, t), json!({"type":"exited","code":code}));
        let me = listed(&inst, t);
        assert_eq!(
            (me["running"].clone(), me["exit_code"].clone()),
            (json!(false), json!(code))
        );
    }
}

#[test]
fn stopped_and_killed_not_resumed() {
    // AC-RESUME-07
    let inst = instance();
    let cwd = project_dir(&inst);
    let shell = new_terminal(&inst, &cwd, &[]);
    let r = ok(&inst, &["agent", "spawn", "claude", "--cwd", &cwd]);
    let agent = r["terminal"]["id"].as_str().unwrap().to_owned();
    wait_for("the agent", PATIENCE, || {
        (launches(&inst, &agent).len() == 1).then_some(())
    });
    ok(&inst, &["core", "stop"]);
    wait_for("the daemon to stop", PATIENCE, || {
        (!inst.daemon_lock_held()).then_some(())
    });
    for t in [&shell, &agent] {
        assert_eq!(state(&inst, t), json!({"type":"stopped","reason":"user"}));
    }
    inst.start_daemon_direct();
    for t in [&shell, &agent] {
        assert_eq!(state(&inst, t), json!({"type":"stopped","reason":"user"}));
    }
    assert!(!running(&inst, &shell) && !running(&inst, &agent));
    assert_eq!(launches(&inst, &agent).len(), 1);

    // A user kill of a running agent is never resumed after a crash.
    let r = ok(&inst, &["agent", "spawn", "claude", "--cwd", &cwd]);
    let killed = r["terminal"]["id"].as_str().unwrap().to_owned();
    wait_for("the agent", PATIENCE, || {
        (launches(&inst, &killed).len() == 1).then_some(())
    });
    let reply = RawConn::connect(inst.socket())
        .unwrap()
        .call("terminal.kill", json!({"id": killed}))
        .unwrap();
    assert!(matches!(reply, Reply::Ok(_)), "{reply:?}");
    wait_for("the kill", PATIENCE, || (!running(&inst, &killed)).then_some(()));
    crash(&inst);
    assert_eq!(state(&inst, &killed), json!({"type":"stopped","reason":"user"}));
    assert!(!running(&inst, &killed));
    assert_eq!(launches(&inst, &killed).len(), 1);
}

#[test]
fn restart_and_sigterm_resume() {
    // AC-RESUME-08: planned shutdowns hand every terminal over to its PTY holder: nothing is lost or relaunched,
    // the next daemon adopts the same programs.
    let inst = instance();
    let cwd = project_dir(&inst);
    let shell = new_terminal(&inst, &cwd, &[]);
    let r = ok(&inst, &["agent", "spawn", "pi", "--cwd", &cwd]);
    let agent = r["terminal"]["id"].as_str().unwrap().to_owned();
    wait_for("the agent", PATIENCE, || {
        (launches(&inst, &agent).len() == 1).then_some(())
    });

    let pid = launches(&inst, &agent)[0]["pid"].clone();
    inst.daemon().sigterm();
    wait_for("the daemon to stop", PATIENCE, || {
        (!inst.daemon_lock_held()).then_some(())
    });
    assert_eq!(state(&inst, &shell), json!({"type":"running"}));
    assert_eq!(state(&inst, &agent), json!({"type":"running"}));
    inst.start_daemon_direct();
    assert!(running(&inst, &shell) && running(&inst, &agent));

    ok(&inst, &["core", "restart"]);
    wait_for("both adopted again", PATIENCE, || {
        (running(&inst, &shell) && running(&inst, &agent)).then_some(())
    });
    let all = launches(&inst, &agent);
    assert_eq!(all.len(), 1, "never relaunched: {all:?}");
    assert_eq!(all[0]["pid"], pid);
    assert_eq!(argv(&all[0])[0], "pi");
    // The agent still answers: its program is the same one. A nonzero exit retains the agent record.
    inst.fake().ctl(pid.as_u64().unwrap()).send("exit 3");
    wait_for("the agent's exit", PATIENCE, || (!running(&inst, &agent)).then_some(()));
    assert_eq!(state(&inst, &agent), json!({"type":"exited","code":3}));
}

#[test]
fn shell_resume_cwd_fallback_chain() {
    // AC-RESUME-09
    let inst = instance();
    let w = dir(&inst, "src/w");
    ok(&inst, &["project", "add", &w, "--folder"]);
    let starts = [dir(&inst, "src/w/a0"), dir(&inst, "src/w/b0"), dir(&inst, "src/w/c0")];
    let lasts = [dir(&inst, "src/w/a1"), dir(&inst, "src/w/b1"), dir(&inst, "src/w/c1")];
    let shells: Vec<String> = starts.iter().map(|cwd| new_terminal(&inst, cwd, &[])).collect();
    kill9(&inst);
    edit_workspace(&inst, |doc| {
        for (t, last) in shells.iter().zip(&lasts) {
            edit_record(doc, t, |rec| rec["last_cwd"] = json!(last));
        }
    });
    // a: both exist; b: its last cwd is gone; c: both are gone.
    fs::remove_dir(&lasts[1]).unwrap();
    fs::remove_dir(&lasts[2]).unwrap();
    fs::remove_dir(&starts[2]).unwrap();
    inst.start_daemon_direct();
    let home = s(&inst.path("home"));
    for (t, want) in shells.iter().zip([&lasts[0], &starts[1], &home]) {
        wait_for(&format!("{t} running"), PATIENCE, || running(&inst, t).then_some(()));
        assert_eq!(listed(&inst, t)["cwd"], json!(want), "{t}");
    }
}

#[test]
fn commands_return_as_shell_never_rerun() {
    // AC-RESUME-10
    let inst = instance();
    let cwd = project_dir(&inst);
    let marker = inst.path("marker");
    let script = format!("echo run >> {}; exec sleep 600", s(&marker));
    let t = new_terminal(&inst, &cwd, &["sh", "-c", &script]);
    let lines = || fs::read_to_string(&marker).unwrap_or_default().lines().count();
    wait_for("the command ran", PATIENCE, || (lines() == 1).then_some(()));
    crash(&inst);
    wait_for("the fresh shell", PATIENCE, || running(&inst, &t).then_some(()));
    wait_for("the note", PATIENCE, || {
        let text = screen(&inst, &t).to_lowercase();
        (text.contains("previous command") && text.contains("not re-run")).then_some(())
    });
    assert_eq!(lines(), 1);
    assert_eq!(ok(&inst, &["agent", "resume", "--all"]), json!({"resumed": []}));
    crash(&inst);
    wait_for("the fresh shell again", PATIENCE, || running(&inst, &t).then_some(()));
    wait_for("the note again", PATIENCE, || {
        screen(&inst, &t).contains("not re-run").then_some(())
    });
    assert!(!record(&inst, &t)["argv"].to_string().contains("marker"));
    assert_eq!(lines(), 1);
}

#[test]
fn missing_worktree_stops() {
    // AC-RESUME-12
    let inst = instance();
    let w = dir(&inst, "src/gone");
    ok(&inst, &["project", "add", &w, "--folder"]);
    let shell = new_terminal(&inst, &w, &[]);
    let r = ok(&inst, &["agent", "spawn", "claude", "--cwd", &w]);
    let agent = r["terminal"]["id"].as_str().unwrap().to_owned();
    wait_for("the agent", PATIENCE, || {
        (launches(&inst, &agent).len() == 1).then_some(())
    });
    kill9(&inst);
    fs::remove_dir_all(&w).unwrap();
    inst.start_daemon_direct();
    for t in [&shell, &agent] {
        wait_state(&inst, t, json!({"type":"stopped","reason":"worktree_missing"}));
    }
    assert_eq!(launches(&inst, &agent).len(), 1);
    assert!(!running(&inst, &shell));
}

#[test]
fn resume_disabled_stops_all() {
    // AC-RESUME-14 (`core.settings` persists in `core.json`; written here while no daemon runs).
    let inst = instance();
    let cwd = project_dir(&inst);
    let shell = new_terminal(&inst, &cwd, &[]);
    let r = ok(&inst, &["agent", "spawn", "claude", "--cwd", &cwd]);
    let agent = r["terminal"]["id"].as_str().unwrap().to_owned();
    let u = r["session_id"].as_str().unwrap().to_owned();
    wait_for("the agent", PATIENCE, || {
        (launches(&inst, &agent).len() == 1).then_some(())
    });
    kill9(&inst);
    let core = inst.state().join("core.json");
    let mut doc: Value = serde_json::from_slice(&fs::read(&core).unwrap()).unwrap();
    doc["settings"] = json!({"resume": {"enabled": false}});
    fs::write(&core, serde_json::to_vec(&doc).unwrap()).unwrap();
    inst.start_daemon_direct();
    for t in [&shell, &agent] {
        wait_state(&inst, t, json!({"type":"stopped","reason":"resume_disabled"}));
    }
    assert_eq!(launches(&inst, &agent).len(), 1);
    // On demand it still works.
    let resumed = ok(&inst, &["agent", "resume", &agent]);
    assert_eq!(resumed["running"], true);
    let launch = wait_for("the resume", PATIENCE, || launches(&inst, &agent).get(1).cloned());
    assert_eq!(argv(&launch), ["claude", "--resume", &u]);
}

#[test]
fn backoff_count_survives_crash() {
    // AC-RESUME-19
    let inst = instance();
    let cwd = project_dir(&inst);
    let r = ok(&inst, &["agent", "spawn", "claude", "--cwd", &cwd]);
    let t = r["terminal"]["id"].as_str().unwrap().to_owned();
    wait_for("the agent", PATIENCE, || (launches(&inst, &t).len() == 1).then_some(()));
    kill9(&inst);
    // The harness is gone: every resume launch fails.
    fs::remove_file(inst.fake().exe("claude")).unwrap();
    inst.start_daemon_direct();
    let failures = || record(&inst, &t)["retry"]["failures"].as_u64();
    wait_for("two failures", PATIENCE, || (failures() == Some(2)).then_some(()));
    assert_eq!(state(&inst, &t), json!({"type":"backoff"}));
    kill9(&inst);
    assert_eq!(failures(), Some(2));
    inst.start_daemon_direct();
    wait_for("the third failure", PATIENCE, || (failures() == Some(3)).then_some(()));
}

/// A shell and a claude agent, then three crashes right after their starts: the third start is in safe mode.
/// Returns (shell, agent, session).
fn crash_loop(inst: &Instance) -> (String, String, String) {
    let cwd = project_dir(inst);
    let shell = new_terminal(inst, &cwd, &[]);
    let r = ok(inst, &["agent", "spawn", "claude", "--cwd", &cwd]);
    let agent = r["terminal"]["id"].as_str().unwrap().to_owned();
    let u = r["session_id"].as_str().unwrap().to_owned();
    wait_for("the agent", PATIENCE, || {
        (launches(inst, &agent).len() == 1).then_some(())
    });
    for _ in 0..3 {
        crash(inst);
    }
    for t in [&shell, &agent] {
        wait_state(inst, t, json!({"type":"stopped","reason":"safe_mode"}));
    }
    (shell, agent, u)
}

#[test]
fn three_crashes_in_5min_enter_safe_mode() {
    // AC-RESUME-20
    let inst = instance();
    let (shell, agent, _) = crash_loop(&inst);
    let launched = launches(&inst, &agent).len();
    let status = ok(&inst, &["status"]);
    assert_eq!(status["core"]["safe_mode"], true, "{status}");
    let mut app = TestApp::connect(inst.home());
    assert_eq!(app.welcome["safe_mode"], true, "{}", app.welcome);
    let snapshot = app.subscribe();
    assert_eq!(snapshot["core"]["safe_mode"], true, "{snapshot}");
    // Stopped before the first request was served: nothing was queued, so nothing launches.
    assert_eq!(snapshot["core"]["resuming"], json!([]), "{snapshot}");
    for t in [&shell, &agent] {
        assert!(!running(&inst, t));
    }
    assert_eq!(launches(&inst, &agent).len(), launched, "nothing launches in safe mode");
}

#[test]
fn resume_all_leaves_safe_mode() {
    // AC-RESUME-22
    let inst = instance();
    let (shell, agent, u) = crash_loop(&inst);
    let before = launches(&inst, &agent).len();
    let mut app = TestApp::connect(inst.home());
    app.subscribe();
    let all = ok(&inst, &["agent", "resume", "--all"]);
    let mut resumed: Vec<String> = serde_json::from_value(all["resumed"].clone()).unwrap();
    resumed.sort();
    let mut want = vec![shell.clone(), agent.clone()];
    want.sort();
    assert_eq!(resumed, want);
    assert_eq!(ok(&inst, &["status"])["core"]["safe_mode"], false);
    // The banner goes: a `core` event says safe mode is over.
    app.until("a core event without safe mode", |app| {
        app.events
            .iter()
            .any(|e| matches!(&e.body, EventBody::Core(core) if !core.safe_mode))
    });
    wait_for("both running", PATIENCE, || {
        (running(&inst, &shell) && running(&inst, &agent)).then_some(())
    });
    let launch = wait_for("the resume", PATIENCE, || launches(&inst, &agent).get(before).cloned());
    assert_eq!(argv(&launch), ["claude", "--resume", &u]);
}

#[test]
fn early_exit_retried_after_backoff() {
    // AC-RESUME-16 against a real daemon: the resume exits 1 at once (its exit may beat the launch's return).
    let inst = failing_resumes(1);
    let (t, u) = spawn_claude(&inst);
    crash(&inst);
    wait_state(&inst, &t, json!({"type":"backoff"}));
    assert_eq!(record(&inst, &t)["retry"]["failures"], 1);
    assert_eq!(launches(&inst, &t).len(), 2);
    // The failed attempt is not the agent's end: `agent wait` keeps waiting (here, to its timeout).
    wait_for("the failed exit", PATIENCE, || (!running(&inst, &t)).then_some(()));
    let waited = ok(&inst, &["agent", "wait", &t, "--until", "turn-end", "--timeout", "0"]);
    assert_eq!(
        (&waited["timed_out"], waited.get("reason")),
        (&json!(true), None),
        "{waited}"
    );
    // Waiting to come back is pending work, and every banner lists it.
    let reply = call(&inst, "core.restart", json!({"if_idle": true}));
    assert!(
        matches!(&reply, Reply::Err(err) if err.code == ErrorCode::Busy),
        "{reply:?}"
    );
    let mut app = TestApp::connect(inst.home());
    assert_eq!(app.subscribe()["core"]["resuming"], json!([t]));
    drop(app);
    // A crash mid-backoff keeps the recorded delay.
    crash(&inst);
    wait_state(&inst, &t, json!({"type":"backoff"}));
    assert_eq!(launches(&inst, &t).len(), 2);
    inst.clock().advance(Duration::from_millis(1_500));
    let retried = wait_for("the retry", PATIENCE, || launches(&inst, &t).get(2).cloned());
    assert_eq!(argv(&retried), ["claude", "--resume", &u]);
    wait_state(&inst, &t, json!({"type":"running"}));
    wait_for("the terminal running", PATIENCE, || running(&inst, &t).then_some(()));
    assert_eq!(record(&inst, &t)["retry"]["failures"], 1);
    // Past the early window it has recovered: its failures no longer count.
    inst.clock().advance(Duration::from_millis(10_000));
    wait_for("the recovery", PATIENCE, || {
        record(&inst, &t)["retry"].is_null().then_some(())
    });
    assert_eq!(launches(&inst, &t).len(), 3);
}

#[test]
fn exhausted_retries_resume_on_demand_as_a_fresh_attempt() {
    // AC-RESUME-15 against a real daemon, then AC-RESUME-23 on the `stopped{resume_failed}` terminal.
    let inst = failing_resumes(5);
    let (t, u) = spawn_claude(&inst);
    crash(&inst);
    let mut app = TestApp::connect(inst.home());
    app.subscribe();
    let failures = || record(&inst, &t)["retry"]["failures"].as_u64();
    wait_for("the first failure", PATIENCE, || (failures() == Some(1)).then_some(()));
    for (n, delay) in [(2, 1_500), (3, 3_000), (4, 6_000), (5, 12_000)] {
        inst.clock().advance(Duration::from_millis(delay));
        wait_for(&format!("failure {n}"), PATIENCE, || {
            (failures() == Some(n)).then_some(())
        });
    }
    wait_state(&inst, &t, json!({"type":"stopped","reason":"resume_failed"}));
    wait_for("the last exit", PATIENCE, || (!running(&inst, &t)).then_some(()));
    assert_eq!(launches(&inst, &t).len(), 6, "every retry launched");
    // AC-STATE-15: the ended tab says why, on its exit's upsert and on a relist.
    let failed = json!({"type":"stopped","reason":"resume_failed"});
    app.until("the exit upsert", |a| {
        a.events.iter().any(|e| {
            matches!(&e.body, EventBody::Upsert { value, .. } if value["id"] == t.as_str() && value["state"] == failed)
        })
    });
    assert_eq!(listed(&inst, &t)["state"], failed);
    drop(app);
    let resumed = ok(&inst, &["agent", "resume", &t]);
    assert_eq!(resumed["running"], true);
    let launch = wait_for("the resume", PATIENCE, || launches(&inst, &t).get(6).cloned());
    assert_eq!(argv(&launch), ["claude", "--resume", &u]);
    assert!(record(&inst, &t)["retry"].is_null());
    // So a later crash resumes it instead of keeping it failed.
    crash(&inst);
    let again = wait_for("the resume after the crash", PATIENCE, || {
        launches(&inst, &t).get(7).cloned()
    });
    assert_eq!(argv(&again), ["claude", "--resume", &u]);
    wait_state(&inst, &t, json!({"type":"running"}));
}

#[test]
fn user_stop_in_backoff_sticks() {
    // AC-RESUME-18 against a real daemon: the ended tab of the failed attempt still shows.
    let inst = failing_resumes(1);
    let (t, u) = spawn_claude(&inst);
    crash(&inst);
    wait_state(&inst, &t, json!({"type":"backoff"}));
    let reply = call(&inst, "terminal.kill", json!({"id": t}));
    assert!(matches!(reply, Reply::Ok(_)), "{reply:?}");
    let stopped = json!({"type":"exited","code":null});
    assert_eq!(state(&inst, &t), stopped);
    // Past the retry's delay (and short of the idle exit).
    inst.clock().advance(Duration::from_millis(2_000));
    crash(&inst);
    assert_eq!(state(&inst, &t), stopped);
    assert!(!running(&inst, &t));
    assert_eq!(launches(&inst, &t).len(), 2);
    // `agent resume` brings it back over its ended tab.
    let resumed = ok(&inst, &["agent", "resume", &t]);
    assert_eq!(resumed["running"], true);
    let launch = wait_for("the resume", PATIENCE, || launches(&inst, &t).get(2).cloned());
    assert_eq!(argv(&launch), ["claude", "--resume", &u]);
}

#[test]
fn agent_resume_of_a_terminal_ended_in_this_run() {
    // AC-RESUME-23: the killed agent's tab is still listed; resuming replaces it.
    let inst = instance();
    let (t, u) = spawn_claude(&inst);
    let reply = call(&inst, "terminal.kill", json!({"id": t}));
    assert!(matches!(reply, Reply::Ok(_)), "{reply:?}");
    wait_for("the kill", PATIENCE, || (!running(&inst, &t)).then_some(()));
    let resumed = ok(&inst, &["agent", "resume", &t]);
    assert_eq!(
        (resumed["id"].as_str(), resumed["running"].as_bool()),
        (Some(t.as_str()), Some(true))
    );
    let launch = wait_for("the resume", PATIENCE, || launches(&inst, &t).get(1).cloned());
    assert_eq!(argv(&launch), ["claude", "--resume", &u]);
    let listed: Vec<Value> = ok(&inst, &["terminal", "list"])
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["id"] == t)
        .cloned()
        .collect();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["running"], true);
}

#[test]
fn stop_during_a_resume_launch_wins() {
    // AC-RESUME-18: a user stop while the launch is under way (held after its plan) starts nothing.
    let inst = Instance::builder()
        .fake_harnesses(&["claude"])
        .bootstrap_env("ZOOKEEPR_TEST_HOLD", "resume.spawn")
        .build();
    inst.fake().plan(HOLD);
    inst.fake().script("hold.zkfake", "print ready\nwait ctl\n");
    inst.start_daemon_direct();
    let (t, _) = spawn_claude(&inst);
    crash(&inst);
    wait_state(&inst, &t, json!({"type":"pending"}));
    let reply = call(&inst, "terminal.kill", json!({"id": t}));
    assert!(matches!(reply, Reply::Ok(_)), "{reply:?}");
    assert_eq!(state(&inst, &t), json!({"type":"exited","code":null}));
    let released = call(&inst, "test.release", json!({"point": "resume.spawn"}));
    assert!(
        matches!(&released, Reply::Ok(v) if v["released"] == true),
        "{released:?}"
    );
    // `agent resume` runs after the held launch is done: only its own launch starts the terminal.
    let resumed = ok(&inst, &["agent", "resume", &t]);
    assert_eq!(resumed["running"], true);
    wait_for("the resume", PATIENCE, || {
        (launches(&inst, &t).len() == 2).then_some(())
    });
    assert_eq!(launches(&inst, &t).len(), 2);
}

#[test]
fn restart_if_idle_never_slips_into_a_resume_launch() {
    // D11: a resume launch is pending work until its program counts as live. `restart_if_idle` while the launch is
    // handed over (planned and left the queue, its program not started yet: held there) is `busy`, and the agent
    // comes back once the launch goes on.
    let inst = Instance::builder()
        .fake_harnesses(&["claude"])
        .bootstrap_env("ZOOKEEPR_TEST_HOLD", "resume.spawn")
        .build();
    inst.fake().plan(HOLD);
    inst.fake().script("hold.zkfake", "print ready\nwait ctl\n");
    inst.start_daemon_direct();
    let (t, _) = spawn_claude(&inst);
    crash(&inst);
    wait_for("the resume launch at its hold", PATIENCE, || {
        inst.core_log()
            .contains("test hold: resume.spawn waits for its release")
            .then_some(())
    });
    match call(&inst, "core.restart", json!({"if_idle": true})) {
        Reply::Err(err) => {
            assert_eq!(err.code, ErrorCode::Busy, "{err:?}");
            let busy = err.busy.expect("the busy counts");
            assert_eq!((busy.live_terminals, busy.pending), (0, 1));
        }
        other => panic!("restart accepted during a resume launch: {other:?}"),
    }
    let released = call(&inst, "test.release", json!({"point": "resume.spawn"}));
    assert!(
        matches!(&released, Reply::Ok(v) if v["released"] == true),
        "{released:?}"
    );
    // The fake records its launch before the core records the terminal running again.
    wait_for("the resume", PATIENCE, || {
        (launches(&inst, &t).len() == 2 && running(&inst, &t)).then_some(())
    });
}

#[test]
fn agent_resume_never_doubles_a_codex_guess() {
    // AC-RESUME-04 for `agent resume`: the terminal auto-resume stopped `session_ambiguous` stays stopped while
    // its worktree's guess runs.
    let inst = instance();
    let cwd = project_dir(&inst);
    let spawn = || {
        let r = ok(&inst, &["agent", "spawn", "codex", "--cwd", &cwd]);
        r["terminal"]["id"].as_str().unwrap().to_owned()
    };
    let (a, b) = (spawn(), spawn());
    wait_for("both launches", PATIENCE, || {
        (launches(&inst, &a).len() == 1 && launches(&inst, &b).len() == 1).then_some(())
    });
    crash(&inst);
    let ambiguous = json!({"type":"stopped","reason":"session_ambiguous"});
    let (guessed, stopped) = wait_for("the ambiguous stop", PATIENCE, || {
        let (sa, sb) = (state(&inst, &a), state(&inst, &b));
        (sa == ambiguous)
            .then(|| (b.clone(), a.clone()))
            .or_else(|| (sb == ambiguous).then(|| (a.clone(), b.clone())))
    });
    let resumed = wait_for("the guess", PATIENCE, || launches(&inst, &guessed).get(1).cloned());
    assert_eq!(argv(&resumed), ["codex", "resume", "--last"]);
    inst.cli()
        .args(["agent", "resume", &stopped])
        .run()
        .assert_err("conflict");
    assert_eq!(launches(&inst, &stopped).len(), 1);
    assert_eq!(state(&inst, &stopped), ambiguous);
}
