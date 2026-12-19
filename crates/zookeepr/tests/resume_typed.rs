//! Auto-resume of an agent typed by hand into a shell tab, against real daemons (D41, User decisions 2026-12-19,
//! AC-RESUME-27): the isolated daemon installs its session hook into the fake harness's config dir
//! (`<h>/providers/<harness>`), the fake runs it the way the harness does (`session hook`), and after a loss (the core
//! and its PTY holder killed) the resumed shell runs the harness's table resume argv from its launch file; a `/clear`
//! moves the record to the new session, and once the agent has exited, the shell comes back alone. Helpers come from
//! `just e2e-build`.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use serde_json::Value;
use zookeepr_testkit::{Instance, PATIENCE, wait_for};

const U: &str = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f";
const V: &str = "7c9e6679-7425-40de-944b-e07fc1f90ae7";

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

/// The fake's launches from terminal `t`, in order (`--help` runs aside).
fn launches(inst: &Instance, t: &str) -> Vec<Value> {
    inst.fake()
        .launches()
        .into_iter()
        .filter(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help")
        .collect()
}

/// A loss the terminals do not survive (the core and its PTY holder killed, as in a reboot), then a fresh core.
fn lose(inst: &Instance) {
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    inst.start_daemon_direct();
}

fn argv(launch: &Value) -> Vec<String> {
    let mut argv = vec![launch["name"].as_str().unwrap().to_owned()];
    argv.extend(zookeepr_testkit::fake_harness::launch_argv(launch));
    argv
}

/// The file the daemon's session hook for `harness` lives in, under the isolated instance's provider roots.
fn hook_file(inst: &Instance, harness: &str) -> std::path::PathBuf {
    match harness {
        "claude" => inst.path("providers/claude/settings.json"),
        "codex" => inst.path("providers/codex/hooks.json"),
        _ => inst.path(&format!("providers/{harness}/agent/extensions/zookeepr-session.ts")),
    }
}

/// One harness typed by hand into a shell tab, reporting as `app`, whose resume runs `resumed` (argv after the
/// program; `{file}` stands for its session file).
fn hand_typed_agent_resumes_inside_its_shell(harness: &str, app: &str, resumed: &[&str]) {
    // AC-RESUME-27
    let inst = Instance::builder().fake_harnesses(&[harness]).build();
    let config = match harness {
        "claude" | "codex" => format!("providers/{harness}"),
        _ => format!("providers/{harness}/agent"),
    };
    std::fs::create_dir_all(inst.path(&config)).unwrap();
    inst.fake().plan(&format!(
        "[default]\nscript = \"hold.zkfake\"\n[[launch]]\nharness = \"{harness}\"\nargv = []\nscript = \"typed.zkfake\"\n"
    ));
    inst.fake()
        .script("hold.zkfake", "session hook\nprint ready\nwait ctl\n");
    inst.fake().script(
        "typed.zkfake",
        &format!("session hook {U}\nemit 7501 state=working app={app}\nwait ctl\n"),
    );
    inst.start_daemon_direct();
    let hook = hook_file(&inst, harness);
    wait_for("the session hook installed", PATIENCE, || {
        std::fs::read_to_string(&hook)
            .ok()
            .filter(|text| text.contains("report-session"))
    });
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let cwd = dir.to_string_lossy().into_owned();
    let t = ok(&inst, &["terminal", "new", "--cwd", &cwd])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let program = inst.path(&format!("fakebin/{harness}"));
    ok(&inst, &["terminal", "send", &t, program.to_str().unwrap()]);
    wait_for("the typed agent", PATIENCE, || launches(&inst, &t).first().cloned());
    let file = inst.path(&format!("fake/sessions/{U}")).to_string_lossy().into_owned();
    wait_for("the session on the record", PATIENCE, || {
        let typed = record(&inst, &t)["typed_agent"].clone();
        (typed["harness"] == harness && typed["session_id"] == U && typed["path"] == file.as_str()).then_some(())
    });

    lose(&inst);
    let launch = wait_for("the resume inside the shell", PATIENCE, || {
        launches(&inst, &t).get(1).cloned()
    });
    let mut want = vec![harness.to_owned()];
    want.extend(resumed.iter().map(|arg| arg.replace("{file}", &file)));
    assert_eq!(argv(&launch), want);
    assert_eq!(launch["cwd"], cwd);
    wait_for("the shell running", PATIENCE, || running(&inst, &t).then_some(()));
    assert_eq!(record(&inst, &t)["kind"]["type"], "shell");
    assert_eq!(listed(&inst, &t)["harness"], harness);
    let pid = launch["pid"].as_u64().unwrap();

    // `/clear` (or a fork) starts another session: the record follows it.
    inst.fake().ctl(pid).send(&format!("session hook {V} clear"));
    wait_for("the cleared session on the record", PATIENCE, || {
        (record(&inst, &t)["typed_agent"]["session_id"] == V).then_some(())
    });

    // Quitting the agent returns to the shell (with its integration: the prompt mark ends the record).
    inst.fake().ctl(pid).send("exit 0");
    wait_for("the agent forgotten", PATIENCE, || {
        record(&inst, &t).get("typed_agent").is_none().then_some(())
    });
    assert!(running(&inst, &t));
    lose(&inst);
    wait_for("the shell back", PATIENCE, || running(&inst, &t).then_some(()));
    assert_eq!(listed(&inst, &t)["harness"], Value::Null);
    assert_eq!(launches(&inst, &t).len(), 2, "an exited agent is not resumed");
}

#[test]
fn hand_typed_claude_resumes_inside_its_shell() {
    hand_typed_agent_resumes_inside_its_shell("claude", "claude-code", &["--resume", U]);
}

#[test]
fn hand_typed_codex_resumes_inside_its_shell() {
    hand_typed_agent_resumes_inside_its_shell("codex", "codex", &["resume", U]);
}

#[test]
fn hand_typed_omp_resumes_inside_its_shell() {
    hand_typed_agent_resumes_inside_its_shell("omp", "omp", &["--resume={file}"]);
}

#[test]
fn hand_typed_pi_resumes_inside_its_shell() {
    hand_typed_agent_resumes_inside_its_shell("pi", "pi", &["--session", "{file}"]);
}
