//! Auto-resume on Windows (M3.A8; D10, D41): the killed daemon's kill-on-close job ends the old terminal tree, so
//! the next daemon's resume never runs beside a survivor (AC-RESUME-24), and a claude typed into PowerShell comes back
//! inside it (AC-RESUME-27). The fakes are `zk-fake-harness` copies; helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", windows))]

use serde_json::Value;
use zookeepr_testkit::{Instance, PATIENCE, TestApp, procs, wait_for};

fn launches(inst: &Instance, t: &str) -> Vec<Value> {
    inst.fake()
        .launches()
        .into_iter()
        .filter(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help")
        .collect()
}

fn pid(launch: &Value) -> u32 {
    u32::try_from(launch["pid"].as_u64().unwrap()).unwrap()
}

#[test]
fn no_duplicate_after_daemon_kill() {
    // AC-RESUME-24
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
    inst.fake().script("hold.zkfake", "print ready\nwait ctl\n");
    inst.start_daemon_direct();
    let cwd = inst.path("src/w");
    inst.add_folder(&cwd);
    let cwd = cwd.to_string_lossy().into_owned();
    let r = inst
        .cli()
        .args(["agent", "spawn", "claude", "--cwd", &cwd])
        .run()
        .assert_ok()
        .clone();
    let t = r["terminal"]["id"].as_str().unwrap().to_owned();
    let u = r["session_id"].as_str().unwrap().to_owned();
    let first = wait_for("the first launch", PATIENCE, || launches(&inst, &t).first().cloned());
    let old = pid(&first);
    let old_start = procs::start_time(old).expect("the first claude.exe runs");

    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    inst.start_daemon_direct();
    let resumed = wait_for("the resume launch", PATIENCE, || launches(&inst, &t).get(1).cloned());
    let args: Vec<String> = zookeepr_testkit::fake_harness::launch_argv(&resumed);
    assert_eq!(
        (resumed["name"].as_str(), args),
        (Some("claude"), vec!["--resume".to_owned(), u])
    );
    // The resumed process logged its start after the old one was gone: the job ended it with the daemon.
    assert!(
        !procs::alive(old, old_start),
        "the old claude.exe {old} survived the daemon"
    );
    let new = pid(&resumed);
    let new_start = procs::start_time(new).expect("the resumed claude.exe runs");
    assert!(procs::alive(new, new_start));
    assert_eq!(launches(&inst, &t).len(), 2, "exactly one resume");
}

/// Terminal `t`'s record in `workspace.json`.
fn record(inst: &Instance, t: &str) -> Value {
    inst.workspace_json().unwrap()["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == t)
        .cloned()
        .unwrap()
}

fn running(inst: &Instance, t: &str) -> bool {
    let list = inst.cli().args(["terminal", "list"]).run().assert_ok().clone();
    list.as_array()
        .unwrap()
        .iter()
        .any(|x| x["id"] == t && x["running"] == true)
}

#[test]
fn hand_typed_claude_resumes_inside_pwsh() {
    claude_resumes_in_the_tab_of(&[]);
}

/// The tab of a program is a shell once it came back.
#[test]
fn hand_typed_claude_resumes_in_a_tab_that_came_back_from_a_program() {
    claude_resumes_in_the_tab_of(&["--", "cmd"]);
}

fn lose(inst: &Instance) {
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    inst.start_daemon_direct();
}

fn claude_resumes_in_the_tab_of(program: &[&str]) {
    // AC-RESUME-27 on Windows: the session hook runs through PowerShell (`"shell": "powershell"`), and the resumed
    // PowerShell runs the helper that starts `claude --resume U` from its launch file, then stays.
    const U: &str = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f";
    const V: &str = "7c9e6679-7425-40de-944b-e07fc1f90ae7";
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan(
        "[default]\nscript = \"hold.zkfake\"\n[[launch]]\nharness = \"claude\"\nargv = []\nscript = \"typed.zkfake\"\n",
    );
    inst.fake()
        .script("hold.zkfake", "session hook\nprint ready\nwait ctl\n");
    inst.fake().script(
        "typed.zkfake",
        &format!("session hook {U}\nemit 7501 state=working app=claude-code\nwait ctl\n"),
    );
    inst.start_daemon_direct();
    TestApp::connect(&inst).set_up_agents();
    let cwd = inst.path("src/w");
    inst.add_folder(&cwd);
    let cwd = cwd.to_string_lossy().into_owned();
    let new = inst
        .cli()
        .args([&["terminal", "new", "--cwd", &cwd], program].concat())
        .run()
        .assert_ok()
        .clone();
    let t = new["id"].as_str().unwrap().to_owned();
    if !program.is_empty() {
        lose(&inst);
        wait_for("the shell in its place", PATIENCE, || running(&inst, &t).then_some(()));
    }
    let claude = inst.path("fakebin/claude.exe");
    let typed_line = format!("& '{}'", claude.display());
    inst.cli().args(["terminal", "send", &t, &typed_line]).run().assert_ok();
    wait_for("the typed claude", PATIENCE, || launches(&inst, &t).first().cloned());
    wait_for("the session on the record", PATIENCE, || {
        let typed = record(&inst, &t)["typed_agent"].clone();
        (typed["harness"] == "claude" && typed["session_id"] == U).then_some(())
    });

    // A loss the terminals do not survive (a `core restart` keeps them running in their PTY holder).
    lose(&inst);
    let resumed = wait_for("the resume inside pwsh", PATIENCE, || {
        launches(&inst, &t).get(1).cloned()
    });
    let args: Vec<String> = zookeepr_testkit::fake_harness::launch_argv(&resumed);
    assert_eq!(
        (resumed["name"].as_str(), args),
        (Some("claude"), vec!["--resume".to_owned(), U.to_owned()])
    );
    let kind = if program.is_empty() { "shell" } else { "command" };
    assert_eq!(record(&inst, &t)["kind"]["type"], kind);
    // The record keeps the worktree with Windows separators; `inst.path` joined `src/w`.
    assert_eq!(
        std::path::Path::new(resumed["cwd"].as_str().unwrap()),
        std::path::Path::new(&cwd)
    );

    // `/clear` moves the record to the new session.
    let pid = resumed["pid"].as_u64().unwrap();
    inst.fake().ctl(pid).send(&format!("session hook {V} clear"));
    wait_for("the cleared session on the record", PATIENCE, || {
        (record(&inst, &t)["typed_agent"]["session_id"] == V).then_some(())
    });

    // Quitting the agent returns to PowerShell, which forgets it.
    inst.fake().ctl(pid).send("exit 0");
    wait_for("the agent forgotten", PATIENCE, || {
        record(&inst, &t).get("typed_agent").is_none().then_some(())
    });
    assert!(running(&inst, &t));
}

#[test]
fn a_reported_program_that_is_gone_resumes_through_its_harness() {
    // AC-RESUME-33: a spawned Codex agent's OSC 7577 record names an executable that is gone by the loss. Its launch
    // fails before any process runs; the record is dropped and the agent comes back through its harness's resume
    // of the session the record named, instead of retrying the gone executable for ever.
    const U: &str = "0b4c5c1e-1111-4222-8333-444455556666";
    // An elevated daemon (GitHub's Windows runners) hands out no token: the elevation hook stands in for a normal
    // account's token, so this runs there too.
    let inst = Instance::builder()
        .fake_harnesses(&["codex"])
        .bootstrap_env("ZOOKEEPR_TEST_ELEVATED", "0")
        .build();
    inst.fake().plan(
        "[default]\nscript = \"hold.zkfake\"\n\
         [[launch]]\nharness = \"codex\"\nscript = \"agent.zkfake\"\ntimes = 1\n",
    );
    inst.fake().script("hold.zkfake", "print resumed\nwait ctl\n");
    inst.fake()
        .script("agent.zkfake", &format!("emit 7577 {U}\nprint reported\nwait ctl\n"));
    let cwd = inst.path("src/w");
    let gone = inst.path("gone/codex.exe");
    let b64 = |text: &str| zookeepr_testkit::script::base64(text.as_bytes());
    inst.fake().script(
        "7577.fixture",
        &format!(
            "pid={{pid}}:time={{time}}:argv={},{},{{uuid64}}:cwd={}:mac={{mac}}",
            b64(&gone.to_string_lossy()),
            b64("resume"),
            b64(&cwd.to_string_lossy())
        ),
    );
    inst.start_daemon_direct();
    inst.add_folder(&cwd);
    let cwd = cwd.to_string_lossy().into_owned();
    let spawned = inst
        .cli()
        .args(["agent", "spawn", "codex", "--cwd", &cwd])
        .run()
        .assert_ok()
        .clone();
    let t = spawned["terminal"]["id"].as_str().unwrap().to_owned();
    let first = wait_for("the first launch", PATIENCE, || launches(&inst, &t).first().cloned());
    assert!(
        first["env"]["OSC7577_TOKEN"].as_str().is_some_and(|t| !t.is_empty()),
        "the daemon handed out no OSC 7577 token: {first}"
    );
    let file = inst.state().join(format!("resume/programs/{t}.json"));
    wait_for("the record saved", PATIENCE, || {
        std::fs::read_to_string(&file).ok().filter(|text| text.contains("gone"))
    });

    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    inst.start_daemon_direct();
    let resumed = wait_for("the harness resume", PATIENCE, || launches(&inst, &t).get(1).cloned());
    let args = zookeepr_testkit::fake_harness::launch_argv(&resumed);
    assert_eq!(resumed["name"], "codex");
    assert!(
        args.iter().any(|arg| arg == "resume") && args.iter().any(|arg| arg == U),
        "{args:?}"
    );
    wait_for("the agent running", PATIENCE, || running(&inst, &t).then_some(()));
}
