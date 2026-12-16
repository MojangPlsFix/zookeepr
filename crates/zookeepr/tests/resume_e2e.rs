//! Auto-resume and safe mode against real daemons (M3.A8, M3.A9; D41, PLAN §Persistence and auto-resume): a lost
//! agent comes back through its harness's resume argv (AC-RESUME-01, 05), exited and stopped terminals never do
//! (AC-RESUME-06, 07), planned shutdowns resume (AC-RESUME-08), shells follow the cwd chain (AC-RESUME-09),
//! commands come back as shells and never run again (AC-RESUME-10), a missing worktree stops (AC-RESUME-12),
//! `[resume] enabled = false` stops everything (AC-RESUME-14), the retry count survives a crash (AC-RESUME-19),
//! a crash loop enters safe mode (AC-RESUME-20) and `agent resume --all` leaves it (AC-RESUME-22).
//! Helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::fs;
use std::path::Path;

use serde_json::{Value, json};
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

fn running(inst: &Instance, t: &str) -> bool {
    listed(inst, t)["running"] == true
}

/// `kill -9` of the daemon, once it is gone.
fn kill9(inst: &Instance) {
    let mut daemon = inst.daemon();
    daemon.kill9();
    daemon.wait_exit(PATIENCE);
}

/// `kill -9` of the daemon, then a fresh one.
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
    argv.extend(serde_json::from_value::<Vec<String>>(launch["argv"].clone()).unwrap());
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
    let cwd = dir(&inst, "src/w");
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
    assert!(running(&inst, &t));
}

#[test]
fn codex_ambiguous_resume_last_labelled() {
    // AC-RESUME-03
    let inst = instance();
    let cwd = dir(&inst, "src/w");
    let r = ok(&inst, &["agent", "spawn", "codex", "--cwd", &cwd]);
    let t = r["terminal"]["id"].as_str().unwrap().to_owned();
    wait_for("the first launch", PATIENCE, || {
        (launches(&inst, &t).len() == 1).then_some(())
    });
    assert_eq!(record(&inst, &t)["kind"]["session_id"], "");
    assert!(record(&inst, &t).get("session_ambiguous").is_none());
    crash(&inst);
    let resumed = wait_for("the resume launch", PATIENCE, || launches(&inst, &t).get(1).cloned());
    assert_eq!(argv(&resumed), ["codex", "resume", "--last"]);
    assert_eq!(resumed["cwd"], cwd);
    assert_eq!(record(&inst, &t)["session_ambiguous"], true);
}

#[test]
fn resume_argv_only_from_table() {
    // AC-RESUME-05
    let inst = instance();
    let cwd = dir(&inst, "src/w");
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
    let cwd = dir(&inst, "src/w");
    let zero = new_terminal(&inst, &cwd, &["sh", "-c", "exit 0"]);
    let three = new_terminal(&inst, &cwd, &["sh", "-c", "exit 3"]);
    wait_state(&inst, &zero, json!({"type":"exited","code":0}));
    // Killed right after the exit: the exit was committed synchronously.
    wait_for("the second exit", PATIENCE, || (!running(&inst, &three)).then_some(()));
    kill9(&inst);
    assert_eq!(state(&inst, &three), json!({"type":"exited","code":3}));
    inst.start_daemon_direct();
    std::thread::sleep(std::time::Duration::from_millis(300));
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
    let cwd = dir(&inst, "src/w");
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
    std::thread::sleep(std::time::Duration::from_millis(300));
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
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!running(&inst, &killed));
    assert_eq!(launches(&inst, &killed).len(), 1);
}

#[test]
fn restart_and_sigterm_resume() {
    // AC-RESUME-08
    let inst = instance();
    let cwd = dir(&inst, "src/w");
    let shell = new_terminal(&inst, &cwd, &[]);
    let r = ok(&inst, &["agent", "spawn", "pi", "--cwd", &cwd]);
    let agent = r["terminal"]["id"].as_str().unwrap().to_owned();
    let u = r["session_id"].as_str().unwrap().to_owned();
    wait_for("the agent", PATIENCE, || {
        (launches(&inst, &agent).len() == 1).then_some(())
    });

    inst.daemon().sigterm();
    wait_for("the daemon to stop", PATIENCE, || {
        (!inst.daemon_lock_held()).then_some(())
    });
    assert_eq!(state(&inst, &shell), json!({"type":"lost"}));
    assert_eq!(state(&inst, &agent), json!({"type":"lost"}));
    inst.start_daemon_direct();
    let resumed = wait_for("the agent's resume", PATIENCE, || {
        launches(&inst, &agent).get(1).cloned()
    });
    assert_eq!(argv(&resumed), ["pi", "--session-id", &u]);
    wait_for("both running", PATIENCE, || {
        (running(&inst, &shell) && running(&inst, &agent)).then_some(())
    });

    ok(&inst, &["core", "restart"]);
    let again = wait_for("the resume after restart", PATIENCE, || {
        launches(&inst, &agent).get(2).cloned()
    });
    assert_eq!(argv(&again), ["pi", "--session-id", &u]);
    wait_for("both running again", PATIENCE, || {
        (running(&inst, &shell) && running(&inst, &agent)).then_some(())
    });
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
    let cwd = dir(&inst, "src/w");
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
    std::thread::sleep(std::time::Duration::from_millis(300));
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
    let cwd = dir(&inst, "src/w");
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
    let cwd = dir(&inst, "src/w");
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
    let cwd = dir(inst, "src/w");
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
    let status = ok(&inst, &["status"]);
    assert_eq!(status["core"]["safe_mode"], true, "{status}");
    let mut app = TestApp::connect(inst.home());
    assert_eq!(app.welcome["safe_mode"], true, "{}", app.welcome);
    let snapshot = app.subscribe();
    assert_eq!(snapshot["core"]["safe_mode"], true, "{snapshot}");
    for t in [&shell, &agent] {
        assert!(!running(&inst, t));
    }
    let launched = launches(&inst, &agent).len();
    std::thread::sleep(std::time::Duration::from_millis(300));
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
    app.drain_for(std::time::Duration::from_millis(200));
    assert!(
        app.events
            .iter()
            .any(|e| matches!(&e.body, EventBody::Core(core) if !core.safe_mode)),
        "{:?}",
        app.events
    );
    wait_for("both running", PATIENCE, || {
        (running(&inst, &shell) && running(&inst, &agent)).then_some(())
    });
    let launch = wait_for("the resume", PATIENCE, || launches(&inst, &agent).get(before).cloned());
    assert_eq!(argv(&launch), ["claude", "--resume", &u]);
}
