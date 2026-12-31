//! Auto-resume of an agent typed by hand into a shell tab, against real daemons (D41, User decisions 2026-12-19,
//! AC-RESUME-27): the user's Install puts the session hook into the fake harness's config dir
//! (`<h>/providers/<harness>`), the fake runs it the way the harness does (`session hook`), and after a loss (the core
//! and its PTY holder killed) the resumed shell runs the harness's table resume argv from its launch file; a `/clear`
//! moves the record to the new session, and once the agent has exited, the shell comes back alone. An agent that quit
//! or was lost, or a record an older core left, leaves a plain shell without its status (AC-AGENT-48,
//! AC-RESUME-30). Helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use serde_json::{Value, json};
use zookeepr_testkit::{DaemonHandle, Instance, PATIENCE, TestApp, wait_for};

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

/// The options kept for the agent typed into `t`, which `workspace.json` does not hold.
fn kept_options(inst: &Instance, t: &str) -> Value {
    let tabs = inst.tabs_json().unwrap_or_default();
    let kept = tabs["options"]
        .as_array()
        .and_then(|all| all.iter().find(|held| held["id"] == t));
    kept.map(|held| held["options"].clone()).unwrap_or_default()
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

/// One harness typed by hand into a shell tab, reporting as `app`, whose resume runs `resumed` (argv after the
/// program; `{file}` stands for its session file).
fn hand_typed_agent_resumes_inside_its_shell(harness: &str, app: &str, resumed: &[&str]) {
    // AC-RESUME-27
    let inst = Instance::builder().fake_harnesses(&[harness]).build();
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
    TestApp::connect(&inst).set_up_agents();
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
    let file = if harness == "claude" {
        zookeepr_testkit::fake_harness::claude_transcript(&inst.path("providers/claude"), &dir, U)
    } else {
        inst.path(&format!("fake/sessions/{U}"))
    }
    .to_string_lossy()
    .into_owned();
    // OpenCode keeps its sessions in a database, and Copilot's hook names no file.
    let path = if matches!(harness, "opencode" | "copilot") {
        Value::Null
    } else {
        json!(file)
    };
    wait_for("the session on the record", PATIENCE, || {
        let typed = record(&inst, &t)["typed_agent"].clone();
        (typed["harness"] == harness && typed["session_id"] == U && typed["path"] == path).then_some(())
    });

    // AC-CLI-27: `agent list` names it too.
    let named = |session: &str| {
        wait_for("the session in agent list", PATIENCE, || {
            let agents = ok(&inst, &["agent", "list"]);
            let row = agents.as_array()?.iter().find(|row| row["terminal"] == t)?.clone();
            (row["session_id"] == session).then_some(())
        });
    };
    named(U);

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
    named(V);

    // Quitting the agent returns to the shell (with its integration: the prompt mark ends the record).
    inst.fake().ctl(pid).send("exit 0");
    wait_for("the agent forgotten", PATIENCE, || {
        record(&inst, &t).get("typed_agent").is_none().then_some(())
    });
    wait_for("the agent indicator cleared", PATIENCE, || {
        (agent_of(&inst, &t) == (Value::Null, Value::Null, Value::Null)).then_some(())
    });
    assert!(
        !ok(&inst, &["agent", "list"])
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["terminal"] == t),
        "the shell must not appear as an agent"
    );
    assert!(running(&inst, &t));
    lose(&inst);
    wait_for("the shell back", PATIENCE, || running(&inst, &t).then_some(()));
    assert_eq!(listed(&inst, &t)["harness"], Value::Null);
    assert_eq!(launches(&inst, &t).len(), 2, "an exited agent is not resumed");
}

/// The tab of a command is a shell once it came back: an agent typed into it is one like any other.
#[test]
fn an_agent_typed_into_a_tab_that_came_back_from_a_command_resumes() {
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"typed.zkfake\"\n");
    inst.fake().script(
        "typed.zkfake",
        &format!("session hook {U}\nemit 7501 state=working app=claude-code\nwait ctl\n"),
    );
    inst.start_daemon_direct();
    TestApp::connect(&inst).set_up_agents();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let new = ["terminal", "new", "--cwd", dir.to_str().unwrap(), "--", "cat"];
    let t = ok(&inst, &new)["id"].as_str().unwrap().to_owned();
    lose(&inst);
    wait_for("the shell in its place", PATIENCE, || running(&inst, &t).then_some(()));
    let program = inst.path("fakebin/claude");
    ok(&inst, &["terminal", "send", &t, program.to_str().unwrap()]);
    let told = |inst: &Instance| {
        wait_for("the session in agent list", PATIENCE, || {
            let agents = ok(inst, &["agent", "list"]);
            let row = agents.as_array()?.iter().find(|row| row["terminal"] == t)?.clone();
            (row["session_id"] == U).then_some(())
        });
    };
    told(&inst);

    lose(&inst);
    let launch = wait_for("the resume inside the shell", PATIENCE, || {
        launches(&inst, &t).get(1).cloned()
    });
    assert_eq!(argv(&launch), ["claude", "--resume", U]);
    told(&inst);

    // Once it was quit nothing of it is left.
    inst.fake().ctl(launch["pid"].as_u64().unwrap()).send("exit 0");
    wait_for("the agent forgotten", PATIENCE, || {
        record(&inst, &t).get("typed_agent").is_none().then_some(())
    });
}

/// What was typed beside the program comes back with the session: the options that are safe to repeat, read from the
/// process; no prompt, one-time flag, secret or unknown option. The resumed agent's own report keeps them.
#[test]
fn a_hand_typed_agent_comes_back_with_its_options() {
    // AC-RESUME-44
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"typed.zkfake\"\n");
    inst.fake().script(
        "typed.zkfake",
        &format!("session hook {U}\nemit 7501 state=working app=claude-code\nwait ctl\n"),
    );
    inst.start_daemon_direct();
    TestApp::connect(&inst).set_up_agents();
    let dir = inst.path("src/w");
    let lib = inst.path("src/w/lib");
    std::fs::create_dir_all(&lib).unwrap();
    inst.add_folder(&dir);
    let t = ok(&inst, &["terminal", "new", "--cwd", dir.to_str().unwrap()])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let program = inst.path("fakebin/claude");
    let line = format!(
        "'{}' --model opus --effort=high --add-dir lib --api-key sk-test-123 --frobnicate \
         --permission-mode plan 'fix the bug'",
        program.display()
    );
    ok(&inst, &["terminal", "send", &t, &line]);
    let options = json!([
        "--model",
        "opus",
        "--effort=high",
        "--add-dir",
        "lib",
        "--permission-mode",
        "plan"
    ]);
    let first = wait_for("the options on the record", PATIENCE, || {
        let typed = record(&inst, &t)["typed_agent"].clone();
        // `tabs.json` is written first: the record may still be on its way.
        (typed["session_id"] == U && kept_options(&inst, &t) == options).then_some(typed)
    });
    // The released build reads `workspace.json`: it must not hold what that one does not know.
    assert_eq!(record(&inst, &t)["typed_agent"].get("options"), None);

    lose(&inst);
    let launch = wait_for("the resume inside the shell", PATIENCE, || {
        launches(&inst, &t).get(1).cloned()
    });
    let mut want: Vec<String> = ["claude", "--resume", U].map(str::to_owned).to_vec();
    want.extend(serde_json::from_value::<Vec<String>>(options.clone()).unwrap());
    assert_eq!(argv(&launch), want);
    // The fake reports as it starts, which can be before the core lists the terminal it has just resumed; an agent
    // takes longer to be there. So it reports once more when the terminal is listed.
    wait_for("the resumed shell listed", PATIENCE, || {
        running(&inst, &t).then_some(())
    });
    let pid = launch["pid"].as_u64().unwrap();
    inst.fake().ctl(pid).send(&format!("session hook {U}"));
    wait_for("its report again, with the same options", PATIENCE, || {
        let typed = record(&inst, &t)["typed_agent"].clone();
        (typed["seq"].as_u64() > first["seq"].as_u64() && kept_options(&inst, &t) == options).then_some(())
    });
}

#[test]
fn hand_typed_claude_resumes_inside_its_shell() {
    hand_typed_agent_resumes_inside_its_shell("claude", "claude-code", &["--resume", U]);
}

/// A reported transcript takes priority; without one Claude resumes only when the derived transcript is known.
#[test]
fn hand_typed_claude_checks_explicit_and_derived_transcripts() {
    for case in [
        "available",
        "missing",
        "unknown",
        "explicit_available",
        "explicit_missing",
    ] {
        let inst = Instance::builder().fake_harnesses(&["claude"]).build();
        inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
        inst.fake()
            .script("hold.zkfake", &format!("session hook {U}\nwait ctl\n"));
        inst.start_daemon_direct();
        TestApp::connect(&inst).set_up_agents();
        let dir = if case == "unknown" {
            // Longer than the 200 characters Claude Code keeps whole, and still one name for the disk (255), wherever
            // the tests run.
            let src = inst.path("src");
            src.join("a".repeat(220 - src.as_os_str().len() - 1))
        } else {
            inst.path("src/w")
        };
        inst.add_folder(&dir);
        let t = ok(&inst, &["terminal", "new", "--cwd", dir.to_str().unwrap()])["id"]
            .as_str()
            .unwrap()
            .to_owned();
        ok(
            &inst,
            &["terminal", "send", &t, inst.path("fakebin/claude").to_str().unwrap()],
        );
        wait_for("the session reported", PATIENCE, || {
            (record(&inst, &t)["typed_agent"]["session_id"] == U).then_some(())
        });
        let transcript = zookeepr_testkit::fake_harness::claude_transcript(&inst.path("providers/claude"), &dir, U);
        assert!(transcript.is_file());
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
        if case.starts_with("explicit_") {
            rec["typed_agent"]["path"] = json!(transcript);
        } else {
            rec["typed_agent"].as_object_mut().unwrap().remove("path");
        }
        std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
        if case.ends_with("missing") {
            std::fs::remove_file(transcript).unwrap();
        }
        inst.start_daemon_direct();
        if case.ends_with("available") {
            let launch = wait_for("the resumed agent", PATIENCE, || launches(&inst, &t).get(1).cloned());
            assert_eq!(argv(&launch), ["claude", "--resume", U]);
        } else {
            wait_for("the plain shell", PATIENCE, || {
                (running(&inst, &t) && record(&inst, &t).get("typed_agent").is_none()).then_some(())
            });
            assert_eq!(launches(&inst, &t).len(), 1, "{case} must not resume");
            assert_eq!(listed(&inst, &t)["harness"], Value::Null);
        }
    }
}

#[test]
fn hand_typed_codex_resumes_inside_its_shell() {
    hand_typed_agent_resumes_inside_its_shell("codex", "codex", &["resume", U]);
}

#[test]
fn hand_typed_omp_resumes_inside_its_shell() {
    hand_typed_agent_resumes_inside_its_shell("omp", "omp", &["--resume={file}"]);
}

/// AC-RESUME-41
#[test]
fn hand_typed_opencode_resumes_inside_its_shell() {
    hand_typed_agent_resumes_inside_its_shell("opencode", "opencode", &["--session", U]);
}

/// AC-RESUME-48
#[test]
fn hand_typed_copilot_resumes_inside_its_shell() {
    hand_typed_agent_resumes_inside_its_shell("copilot", "copilot", &[&format!("--resume={U}")]);
}

#[test]
fn hand_typed_pi_resumes_inside_its_shell() {
    hand_typed_agent_resumes_inside_its_shell("pi", "pi", &["--session", "{file}"]);
}

/// What terminal `t`'s listing names as its agent: its harness and its status's `app` and word.
fn agent_of(inst: &Instance, t: &str) -> (Value, Value, Value) {
    let tab = listed(inst, t);
    (
        tab["harness"].clone(),
        tab["status"]["app"].clone(),
        tab["status"]["word"].clone(),
    )
}

/// Runs the fake `claude` (reporting a turn, then idle, without a session hook) in shell tab `t`; waits until the
/// listing names it.
fn run_claude(inst: &Instance, t: &str) -> u64 {
    let runs = launches(inst, t).len();
    let program = inst.path("fakebin/claude");
    ok(inst, &["terminal", "send", t, program.to_str().unwrap()]);
    let launch = wait_for("the typed agent", PATIENCE, || launches(inst, t).get(runs).cloned());
    wait_for("the agent listed", PATIENCE, || {
        let named = (json!("claude"), json!("claude-code"), json!("idle"));
        (agent_of(inst, t) == named).then_some(())
    });
    launch["pid"].as_u64().unwrap()
}

/// AC-AGENT-21, AC-CLI-18: an agent without the session hook is one for the CLI after a core restart too, until its shell's
/// prompt returns; a stop, which it does not come back from, names it.
#[test]
fn a_hand_typed_agent_stays_one_across_a_core_restart() {
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"typed.zkfake\"\n");
    inst.fake().script(
        "typed.zkfake",
        "emit 7501 state=working app=claude-code\nemit 7501 state=idle app=claude-code\nwait ctl\n",
    );
    inst.start_daemon_direct();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let t = ok(&inst, &["terminal", "new", "--cwd", dir.to_str().unwrap()])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let pid = run_claude(&inst, &t);
    let mut daemon = inst.daemon();
    daemon.sigterm();
    daemon.wait_exit(PATIENCE);
    inst.start_daemon_direct();
    wait_for("the shell adopted", PATIENCE, || running(&inst, &t).then_some(()));
    let agents = || ok(&inst, &["agent", "list"]).as_array().unwrap().len();
    assert_eq!((agent_of(&inst, &t).0, agents()), (json!("claude"), 1));
    ok(&inst, &["agent", "output", &t]);

    inst.fake().ctl(pid).send("exit 0");
    wait_for("the agent dropped", PATIENCE, || (agents() == 0).then_some(()));

    run_claude(&inst, &t);
    assert_eq!(ok(&inst, &["core", "stop"])["ended"], json!(["claude"]));
}

#[test]
fn an_agent_that_quit_or_was_lost_leaves_a_plain_shell() {
    // AC-AGENT-48, AC-RESUME-30 (Agent decisions 2026-12-20)
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan(
        "[default]\nscript = \"hold.zkfake\"\n[[launch]]\nharness = \"claude\"\nargv = []\nscript = \"typed.zkfake\"\n",
    );
    inst.fake().script("hold.zkfake", "print ready\nwait ctl\n");
    inst.fake().script(
        "typed.zkfake",
        "emit 7501 state=working app=claude-code\nemit 7501 state=idle app=claude-code\nwait ctl\n",
    );
    inst.start_daemon_direct();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let t = ok(&inst, &["terminal", "new", "--cwd", dir.to_str().unwrap()])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let plain = (Value::Null, Value::Null, Value::Null);

    // Quitting the agent returns to the prompt: the tab is a shell again.
    let pid = run_claude(&inst, &t);
    inst.fake().ctl(pid).send("exit 0");
    wait_for("the agent dropped", PATIENCE, || {
        (agent_of(&inst, &t) == plain).then_some(())
    });
    stored_plain(&inst, &t);

    // A loss brings the shell back as a fresh one, without what the lost agent reported.
    run_claude(&inst, &t);
    lose(&inst);
    wait_for("the shell back", PATIENCE, || running(&inst, &t).then_some(()));
    assert_eq!(agent_of(&inst, &t), plain);
    stored_plain(&inst, &t);

    // A record left by an older core (its agent gone, its status kept) clears when the next core adopts the shell.
    // Its shell has no prompt marks, so no prompt it repaints after the restart clears it instead.
    TestApp::connect(&inst).ok("core.settings", json!({"shell_integration": false}));
    let bare = ok(&inst, &["terminal", "new", "--cwd", dir.to_str().unwrap()])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    wait_for("the shell recorded", PATIENCE, || {
        record(&inst, &bare)["state"].is_object().then_some(())
    });
    let mut daemon = inst.daemon();
    daemon.sigterm();
    daemon.wait_exit(PATIENCE);
    let path = inst.state().join("workspace.json");
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let rec = doc["terminals"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|r| r["id"] == bare.as_str())
        .unwrap();
    rec["status"] = json!({"word": "idle", "app": "claude-code", "seq": 40, "since_ms": 1});
    std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
    inst.start_daemon_direct();
    wait_for("the shell adopted", PATIENCE, || running(&inst, &bare).then_some(()));
    assert_eq!(agent_of(&inst, &bare), plain);
    stored_plain(&inst, &bare);
}

#[test]
fn a_hand_typed_agents_unseen_result_comes_back_with_it() {
    // AC-RESUME-30, AC-AGENT-55
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan(
        "[default]\nscript = \"hold.zkfake\"\n[[launch]]\nharness = \"claude\"\nargv = []\nscript = \"typed.zkfake\"\n",
    );
    inst.fake().script(
        "hold.zkfake",
        "session hook\nemit 7501 state=idle app=claude-code\nwait ctl\n",
    );
    let turn = "emit 7501 state=working app=claude-code\nemit 7501 state=done app=claude-code";
    inst.fake()
        .script("typed.zkfake", &format!("session hook {U}\n{turn}\nwait ctl\n"));
    inst.start_daemon_direct();
    TestApp::connect(&inst).set_up_agents();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let t = ok(&inst, &["terminal", "new", "--cwd", dir.to_str().unwrap()])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let program = inst.path("fakebin/claude");
    ok(&inst, &["terminal", "send", &t, program.to_str().unwrap()]);
    // Stored as reported: the word, and whether its result is unseen.
    let stored = |word: &str| {
        wait_for("the stored status", PATIENCE, || {
            let rec = record(&inst, &t);
            let status = &rec["status"];
            let unseen = status["completion_gen"] != status["seen_gen"];
            (rec["typed_agent"]["session_id"] == U && status["word"] == word).then_some(unseen)
        })
    };
    assert!(stored("done"));

    lose(&inst);
    wait_for("the resumed agent", PATIENCE, || launches(&inst, &t).get(1).cloned());
    assert!(stored("idle"), "its result is still unseen");
    let status = listed(&inst, &t)["status"].clone();
    assert_eq!(
        (&status["state"], &status["seen"]),
        (&json!("done"), &json!(false)),
        "{status}"
    );
}

/// Waits until terminal `t`'s stored record holds no agent status either.
fn stored_plain(inst: &Instance, t: &str) {
    wait_for("the stored status cleared", PATIENCE, || {
        let status = record(inst, t)["status"].clone();
        (status["app"].is_null() && status["word"].is_null()).then_some(())
    });
}

/// A restriction that cannot be repeated: the shell comes back alone and says why, never an agent with more access.
#[test]
fn an_agent_whose_restriction_would_shrink_is_not_resumed() {
    // AC-RESUME-45
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"typed.zkfake\"\n");
    inst.fake().script(
        "typed.zkfake",
        &format!("session hook {U}\nemit 7501 state=working app=claude-code\nwait ctl\n"),
    );
    inst.start_daemon_direct();
    TestApp::connect(&inst).set_up_agents();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let t = ok(&inst, &["terminal", "new", "--cwd", dir.to_str().unwrap()])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let line = format!(
        "'{}' --disallowedTools 'Bash(rm:*)' 'WebFetch(domain:abcdefghij0123456789xyz.example)'",
        inst.path("fakebin/claude").display()
    );
    ok(&inst, &["terminal", "send", &t, &line]);
    wait_for("the agent on the record", PATIENCE, || {
        (record(&inst, &t)["typed_agent"]["session_id"] == U && kept_options(&inst, &t).is_array()).then_some(())
    });

    lose(&inst);
    wait_for("the shell back, saying why", PATIENCE, || {
        let read = inst.cli().args(["terminal", "read", &t]).run();
        let text = read.envelope.as_ref()?["result"]["text"].as_str()?.to_owned();
        text.contains("was not resumed").then_some(())
    });
    assert_eq!(launches(&inst, &t).len(), 1, "no agent was started");
}

/// Its harness is no longer supported: the shell comes back alone and says why.
#[test]
fn an_agent_no_longer_supported_leaves_its_shell_with_a_word() {
    // AC-RESUME-46
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"typed.zkfake\"\n");
    let script = format!("session hook {U}\nemit 7501 state=working app=claude-code\nwait ctl\n");
    inst.fake().script("typed.zkfake", &script);
    inst.start_daemon_direct();
    TestApp::connect(&inst).set_up_agents();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let new = ok(&inst, &["terminal", "new", "--cwd", dir.to_str().unwrap()]);
    let t = new["id"].as_str().unwrap().to_owned();
    let program = inst.path("fakebin/claude");
    ok(&inst, &["terminal", "send", &t, program.to_str().unwrap()]);
    wait_for("the agent on the record", PATIENCE, || {
        (record(&inst, &t)["typed_agent"]["session_id"] == U).then_some(())
    });
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    DaemonHandle::start_direct_with(&inst, &[("ZOOKEEPR_TEST_RETIRED", "claude")]);
    wait_for("the shell back, saying why", PATIENCE, || {
        let read = inst.cli().args(["terminal", "read", &t]).run();
        let text = read.envelope.as_ref()?["result"]["text"].as_str()?.replace('\n', " ");
        text.contains("zookeepr no longer supports Claude Code: the agent was not resumed")
            .then_some(())
    });
    assert_eq!(launches(&inst, &t).len(), 1, "no agent was started");
}

/// Whether the terminal says that nobody knows the options of its agent.
fn says_unknown(inst: &Instance, t: &str) -> bool {
    // Its program may run before the core has its screen.
    let text = wait_for("its screen", PATIENCE, || {
        let read = inst.cli().args(["terminal", "read", t]).run();
        Some(read.envelope.as_ref()?["result"]["text"].as_str()?.replace('\n', " "))
    });
    text.contains("could not read which ones")
}

/// Options that nobody could read are not taken for none: the agent comes back with its usual ones and its terminal says so.
/// That is one behind a script, and every one when `tabs.json`, where they are written down, cannot be read.
#[test]
fn an_agent_whose_options_nobody_knows_comes_back_and_says_so() {
    // AC-RESUME-51
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"typed.zkfake\"\n");
    inst.fake().script(
        "typed.zkfake",
        &format!("session hook {U}\nemit 7501 state=idle app=claude-code\nwait ctl\n"),
    );
    inst.start_daemon_direct();
    TestApp::connect(&inst).set_up_agents();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let claude = inst.path("fakebin/claude");
    let wrapper = inst.path("wrapped");
    std::fs::write(
        &wrapper,
        format!("#!/bin/sh\n'{}' --disallowedTools Bash\n:\n", claude.display()),
    )
    .unwrap();
    let t = ok(&inst, &["terminal", "new", "--cwd", dir.to_str().unwrap()]);
    let t = t["id"].as_str().unwrap();
    ok(&inst, &["terminal", "send", t, &format!("sh '{}'", wrapper.display())]);
    let known = || record(&inst, t)["typed_agent"]["session_id"] == U;
    wait_for("the agent on the record", PATIENCE, || known().then_some(()));

    let back = |n: usize| {
        let launch = wait_for("the resume", PATIENCE, || launches(&inst, t).get(n).cloned());
        assert_eq!(argv(&launch), ["claude", "--resume", U]);
        // Its own hook, which reads its command line again.
        wait_for("its options read", PATIENCE, || {
            kept_options(&inst, t).is_null().then_some(())
        });
    };
    lose(&inst);
    back(1);
    assert!(says_unknown(&inst, t));
    // Now they are known: there are none.
    ok(&inst, &["core", "stop"]);
    inst.start_daemon_direct();
    back(2);
    assert!(!says_unknown(&inst, t));

    ok(&inst, &["core", "stop"]);
    for name in ["tabs.json", "tabs.json.bak"] {
        std::fs::write(inst.state().join(name), r#"{"version":99}"#).unwrap();
    }
    inst.start_daemon_direct();
    back(3);
    assert!(says_unknown(&inst, t));
}
