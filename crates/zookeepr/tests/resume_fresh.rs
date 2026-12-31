//! A spawned Claude Code agent whose session was never written comes back as a fresh session (User decisions
//! 2026-12-21, AC-RESUME-35): Claude Code writes its transcript (`<config>/projects/<cwd>/<id>.jsonl`) only at the
//! first message, and `claude --resume <id>` of an id quit before one fails with "No conversation found"; with the
//! transcript in place the agent resumes as before (AC-RESUME-01). The fake claude keeps its transcripts where
//! Claude Code does (the isolated instance's `<h>/providers/claude`) and fails a resume without one, as the real one
//! does. On Linux and Windows alike. Helpers come from `just e2e-build`.
#![cfg(feature = "test-hooks")]

use serde_json::{Value, json};
use zookeepr_testkit::fake_harness::claude_transcript;
use zookeepr_testkit::{Instance, PATIENCE, wait_for};

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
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

/// The core and its PTY holder killed (as in a reboot), then a fresh core.
fn lose(inst: &Instance) {
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    inst.start_daemon_direct();
}

/// A claude agent in `<h>/src/w`, once launched: (terminal, session, its transcript).
fn spawn_claude(inst: &Instance) -> (String, String, std::path::PathBuf) {
    spawn_claude_in(inst, &inst.path("src/w"))
}

fn spawn_claude_in(inst: &Instance, dir: &std::path::Path) -> (String, String, std::path::PathBuf) {
    inst.add_folder(dir);
    let cwd = dir.to_string_lossy().into_owned();
    let r = ok(inst, &["agent", "spawn", "claude", "--cwd", &cwd]);
    let t = r["terminal"]["id"].as_str().unwrap().to_owned();
    let u = r["session_id"].as_str().unwrap().to_owned();
    wait_for("the first launch", PATIENCE, || {
        (launches(inst, &t).len() == 1).then_some(())
    });
    // The fake logs its launch before it creates the session.
    let transcript = claude_transcript(&inst.path("providers/claude"), dir, &u);
    wait_for("the transcript", PATIENCE, || transcript.is_file().then_some(()));
    (t, u, transcript)
}

fn instance() -> Instance {
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
    inst.fake().script("hold.zkfake", "print ready\nwait ctl\n");
    inst.start_daemon_direct();
    inst
}

#[test]
fn a_claude_agent_quit_before_its_first_message_starts_fresh() {
    // AC-RESUME-35
    let inst = instance();
    let (t, u, transcript) = spawn_claude(&inst);
    std::fs::remove_file(&transcript).unwrap();
    lose(&inst);
    let fresh = wait_for("the fresh launch", PATIENCE, || launches(&inst, &t).get(1).cloned());
    let args = argv(&fresh);
    assert_eq!(args.len(), 3, "{args:?}");
    assert_eq!(args[..2], ["claude", "--session-id"], "never `--resume {u}`");
    let v = &args[2];
    assert_ne!(v, &u, "a fresh session gets a new id");
    wait_for("the agent running", PATIENCE, || {
        (record(&inst, &t)["state"] == json!({"type": "running"})).then_some(())
    });
    assert_eq!(
        record(&inst, &t)["kind"],
        json!({"type": "agent", "harness": "claude", "session_id": v})
    );
    assert_eq!(launches(&inst, &t).len(), 2, "no failed resume, no retry");
}

/// Its session is gone, and it had a prompt: what it may do is as it was, and the prompt is not sent again.
#[test]
fn a_fresh_start_keeps_what_restricted_the_agent() {
    // AC-RESUME-35
    let inst = instance();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let args = [
        "agent",
        "spawn",
        "claude",
        "--cwd",
        dir.to_str().unwrap(),
        "--prompt",
        "hello",
        "--",
    ];
    let spawned = inst
        .cli()
        .args(args)
        .args(["--tools", "Read"])
        .run()
        .assert_ok()
        .clone();
    let t = spawned["terminal"]["id"].as_str().unwrap();
    let transcript = claude_transcript(
        &inst.path("providers/claude"),
        &dir,
        spawned["session_id"].as_str().unwrap(),
    );
    wait_for("the transcript", PATIENCE, || transcript.is_file().then_some(()));
    std::fs::remove_file(&transcript).unwrap();
    lose(&inst);
    let fresh = wait_for("the fresh launch", PATIENCE, || launches(&inst, t).get(1).cloned());
    let args = argv(&fresh);
    assert_eq!(
        (&args[1], &args[3..]),
        (&"--session-id".to_owned(), &["--tools", "Read"].map(str::to_owned)[..])
    );
}

#[test]
fn a_claude_agent_without_a_known_id_starts_fresh() {
    let inst = instance();
    let (t, u, _) = spawn_claude(&inst);
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    let path = inst.state().join("workspace.json");
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let rec = doc["terminals"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|r| r["id"] == t)
        .unwrap();
    rec["kind"]["session_id"] = json!("");
    std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
    inst.start_daemon_direct();
    let fresh = wait_for("the fresh launch", PATIENCE, || launches(&inst, &t).get(1).cloned());
    let args = argv(&fresh);
    assert_eq!(&args[..2], ["claude", "--session-id"]);
    assert_ne!(args[2], u);
    assert_eq!(launches(&inst, &t).len(), 2);
}

#[test]
fn a_claude_agent_with_its_transcript_resumes() {
    // AC-RESUME-35, AC-RESUME-01
    let inst = instance();
    let (t, u, _) = spawn_claude(&inst);
    lose(&inst);
    let resumed = wait_for("the resume launch", PATIENCE, || launches(&inst, &t).get(1).cloned());
    assert_eq!(argv(&resumed), ["claude", "--resume", u.as_str()]);
    assert_eq!(record(&inst, &t)["kind"]["session_id"], u.as_str());
}

#[test]
fn a_claude_agent_with_an_unknown_store_lets_claude_resolve_it() {
    // AC-RESUME-35: past 200 characters Claude can hash the project directory; the core cannot derive its store.
    let inst = instance();
    let parent = inst.path("src");
    let prefix = parent.to_string_lossy().encode_utf16().count() + 1;
    let dir = parent.join("x".repeat(215_usize.saturating_sub(prefix).max(1)));
    let (t, u, _) = spawn_claude_in(&inst, &dir);
    lose(&inst);
    let resumed = wait_for("the resume launch", PATIENCE, || launches(&inst, &t).get(1).cloned());
    assert_eq!(argv(&resumed), ["claude", "--resume", u.as_str()]);
    assert_eq!(record(&inst, &t)["kind"]["session_id"], u.as_str());
}
