//! Codex session identity from OSC 7577 against a real daemon with the fake `codex` (INT-10; M3.A7, D40, RA-F13):
//! an authenticated registration from the pane's own Codex stores the validated UUID durably before the next
//! request is answered (AC-AGENT-40); forged, stale, foreign and replayed registrations change nothing
//! (AC-AGENT-41); a chat switch replaces the id (AC-AGENT-43); concurrent panes never share an id and rollout files
//! bind nothing (AC-AGENT-44). The fake signs the recorded registration form with the pane's `OSC7577_TOKEN`.
//! Helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::fs;
use std::thread;

use serde_json::Value;
use zookeepr_testkit::script::{base64, registration};
use zookeepr_testkit::{Instance, PATIENCE, wait_for};

const U1: &str = "0b4c5c1e-1111-4222-8333-444455556666";
const U2: &str = "019b2f6a-7c3d-7e21-9a4b-5c6d7e8f9a0b";
const U3: &str = "7d1e2f3a-4b5c-4d6e-8f70-8192a3b4c5d6";
/// The native executable Codex reports (an npm install's vendored binary).
const EXE: &str = "/usr/lib/node_modules/@openai/codex/vendor/x86_64-unknown-linux-musl/codex/codex";

/// Codex's registration with its volatile fields as placeholders (`{mac}` is signed with the pane's token).
fn fixture(pid: &str, time: &str, mac: &str) -> String {
    format!(
        "pid={pid}:time={time}:argv={},{},{{uuid64}}:cwd={}:mac={mac}",
        base64(EXE.as_bytes()),
        base64(b"resume"),
        base64(b"/home/user/src/app"),
    )
}

fn recorded() -> String {
    fixture("{pid}", "{time}", "{mac}")
}

fn instance() -> Instance {
    let inst = Instance::builder().fake_harnesses(&["codex", "claude"]).build();
    inst.start_daemon_direct();
    inst
}

fn src(inst: &Instance) -> String {
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    dir.to_string_lossy().into_owned()
}

/// A plan that gives the next codex launches `scripts` in order, one each (written once per test: the fake
/// counts the uses of each entry by its position).
fn plan(inst: &Instance, scripts: &[(&str, &str)]) {
    let mut toml = String::new();
    for (name, text) in scripts {
        inst.fake().script(name, text);
        toml.push_str(&format!(
            "[[launch]]\nharness = \"codex\"\nscript = \"{name}\"\ntimes = 1\n"
        ));
    }
    inst.fake().plan(&toml);
}

#[track_caller]
fn spawn(inst: &Instance, harness: &str, cwd: &str) -> String {
    let r = inst
        .cli()
        .args(["agent", "spawn", harness, "--cwd", cwd])
        .run()
        .assert_ok()
        .clone();
    r["terminal"]["id"].as_str().unwrap().to_owned()
}

/// The fake's launch record of terminal `t`.
fn launch_of(inst: &Instance, t: &str) -> Value {
    wait_for(&format!("the fake launch of {t}"), PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help")
    })
}

/// Waits until terminal `t` shows `marker`: every byte before it has been parsed.
fn shown(inst: &Instance, t: &str, marker: &str) {
    wait_for(&format!("{marker} in {t}"), PATIENCE, || {
        let read = inst.cli().args(["terminal", "read", t]).run().assert_ok().clone();
        read["text"].as_str().unwrap().contains(marker).then_some(())
    });
}

/// Terminal `t`'s stored session id in `workspace.json` (`""` while none is captured).
fn session(inst: &Instance, t: &str) -> String {
    let ws = inst.workspace_json().unwrap();
    let rec = ws["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == t)
        .unwrap()
        .clone();
    rec["kind"]["session_id"].as_str().unwrap().to_owned()
}

fn next(inst: &Instance, t: &str) {
    let pid = launch_of(inst, t)["pid"].as_u64().unwrap();
    inst.fake().ctl(pid).next();
}

#[test]
fn authenticated_7577_captures_uuid() {
    // AC-AGENT-40.
    let inst = instance();
    inst.fake().script("7577.fixture", &recorded());
    plan(
        &inst,
        &[("reg.zkfake", &format!("emit 7577 {U1}\nprint registered\nwait ctl\n"))],
    );
    let t = spawn(&inst, "codex", &src(&inst));
    let launch = launch_of(&inst, &t);
    let token = launch["env"]["OSC7577_TOKEN"].as_str().unwrap();
    assert!(
        token.len() >= 22 && token.bytes().all(|b| b.is_ascii_hexdigit()),
        "{token}"
    );
    shown(&inst, &t, "registered");
    // Stored durably by the time the registration was parsed, so before this request is answered.
    assert_eq!(session(&inst, &t), U1);
    let listed = inst.cli().args(["agent", "list"]).run().assert_ok().clone();
    let row = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["terminal"] == t.as_str())
        .unwrap();
    assert_eq!(row["session_id"], U1, "{row}");
    // Every terminal gets a token of its own (DECISIONS 2026-12-20, OSC 7577 for every program).
    let c = spawn(&inst, "claude", &src(&inst));
    let other = launch_of(&inst, &c)["env"]["OSC7577_TOKEN"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(other.len() >= 22 && other != token, "{other}");
}

#[test]
fn forged_or_foreign_7577_ignored() {
    // AC-AGENT-41.
    let inst = instance();
    let cwd = src(&inst);
    inst.fake().script("7577.fixture", &recorded());
    let reg = |u: &str| format!("emit 7577 {u}\nprint registered\nwait ctl\n");
    let names = ["replay", "bad-mac", "stale", "foreign-pid"];
    let mut scripts = vec![("a.zkfake".to_owned(), reg(U1))];
    scripts.extend(names.iter().map(|n| (format!("{n}.zkfake"), reg(U3))));
    let refs: Vec<(&str, &str)> = scripts.iter().map(|(n, t)| (n.as_str(), t.as_str())).collect();
    plan(&inst, &refs);
    let a = spawn(&inst, "codex", &cwd);
    shown(&inst, &a, "registered");
    assert_eq!(session(&inst, &a), U1);
    let a_launch = launch_of(&inst, &a);
    let a_token = a_launch["env"]["OSC7577_TOKEN"].as_str().unwrap().to_owned();
    let a_pid = u32::try_from(a_launch["pid"].as_u64().unwrap()).unwrap();

    // Pane A's own registration of U2, played back in pane B (and also aimed at A by its pid).
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let replay = registration(&recorded(), U2, a_pid, now, Some(&a_token)).unwrap();
    // Each forgery runs in a pane of its own, and the existing id of pane A stays.
    inst.fake().script(
        "replay.zkfake",
        &format!("emit raw \\e]7577;{replay}\\e\\\\\nprint registered\nwait ctl\n"),
    );
    let fixtures = [
        recorded(),
        fixture("{pid}", "{time}", &"0".repeat(64)),
        fixture("{pid}", "1", "{mac}"),
        fixture("1", "{time}", "{mac}"),
    ];
    for (name, fixture) in names.iter().zip(fixtures) {
        inst.fake().script("7577.fixture", &fixture);
        let b = spawn(&inst, "codex", &cwd);
        shown(&inst, &b, "registered");
        assert_eq!(session(&inst, &b), "", "{name}");
        assert_eq!(session(&inst, &a), U1, "{name}");
    }

    // The same bytes printed by a command tab, whose token is its own: nothing changes.
    let printf = format!("printf '\\033]7577;{replay}\\033\\\\'; echo printed; sleep 30");
    let shell = inst
        .cli()
        .args(["terminal", "new", "--cwd", &cwd, "--", "sh", "-c", &printf])
        .run()
        .assert_ok()
        .clone();
    shown(&inst, shell["id"].as_str().unwrap(), "printed");
    assert_eq!(session(&inst, &a), U1);
    let ws = inst.workspace_json().unwrap();
    let rec = ws["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == shell["id"])
        .unwrap()
        .clone();
    assert_eq!(rec["kind"]["type"], "command");

    // Control: the replayed bytes are genuine, so pane A itself takes them.
    let ctl = inst.fake().ctl(u64::from(a_pid));
    ctl.send(&format!("emit raw \\e]7577;{replay}\\e\\\\"));
    ctl.send("print replayed");
    shown(&inst, &a, "replayed");
    assert_eq!(session(&inst, &a), U2);
}

#[test]
fn chat_switch_updates_id() {
    // AC-AGENT-43.
    let inst = instance();
    inst.fake().script("7577.fixture", &recorded());
    let script = format!("emit 7577 {U1}\nprint first\nwait ctl\nemit 7577 {U2}\nprint second\nwait ctl\n");
    plan(&inst, &[("switch.zkfake", &script)]);
    let t = spawn(&inst, "codex", &src(&inst));
    shown(&inst, &t, "first");
    assert_eq!(session(&inst, &t), U1);
    next(&inst, &t);
    shown(&inst, &t, "second");
    assert_eq!(session(&inst, &t), U2);
}

#[test]
fn concurrent_panes_never_share_id() {
    // AC-AGENT-44.
    let inst = instance();
    let cwd = src(&inst);
    inst.fake().script("7577.fixture", &recorded());
    let reg = |u: &str| format!("emit 7577 {u}\nprint registered\nwait ctl\n");
    plan(
        &inst,
        &[
            ("one.zkfake", &reg(U1)),
            ("two.zkfake", &reg(U2)),
            ("quiet.zkfake", "print registered\nwait ctl\n"),
            ("dup.zkfake", &reg(U1)),
        ],
    );
    let ids: Vec<String> = thread::scope(|s| {
        let spawns: Vec<_> = (0..3).map(|_| s.spawn(|| spawn(&inst, "codex", &cwd))).collect();
        spawns.into_iter().map(|h| h.join().unwrap()).collect()
    });
    // A rollout file written while they run is never scanned (the fixture's Codex home: the test HOME's `.codex` is
    // a read-only sentinel).
    let rollouts = inst.path("codex-home/sessions/2026/12/16");
    fs::create_dir_all(&rollouts).unwrap();
    fs::write(rollouts.join(format!("rollout-2026-12-16T10-00-00-{U3}.jsonl")), "{}\n").unwrap();
    for t in &ids {
        shown(&inst, t, "registered");
    }
    let mut sessions: Vec<String> = ids.iter().map(|t| session(&inst, t)).collect();
    sessions.sort();
    assert_eq!(sessions, ["", U2, U1]);

    // A pane registering a chat another pane holds binds nothing; the holder keeps it.
    let dup = spawn(&inst, "codex", &cwd);
    shown(&inst, &dup, "registered");
    assert_eq!(session(&inst, &dup), "");
    let holders = ids.iter().filter(|t| session(&inst, t) == U1).count();
    assert_eq!(holders, 1);
}
