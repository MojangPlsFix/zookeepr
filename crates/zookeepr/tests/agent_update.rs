//! Agent versions and updates end to end (User decisions 2026-12-22): a real core with the fake harness as every
//! program and a fake release server (the fixture transport's `published` answers). The test-only fifth harness goes
//! the whole way, so a harness needs only its table entry. Helpers come from `just e2e-build`.
#![cfg(feature = "test-hooks")]

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::script::base64;
use zookeepr_testkit::usage::{http_requests, http_script};
use zookeepr_testkit::{Instance, InstanceBuilder, PATIENCE, TestApp, procs, wait_for};

const KEY: &str = "zk-test-harness";
const NAME: &str = "Test Harness";
const LATEST: &str = "https://zk-test-harness.invalid/latest";
const CLAUDE: &str = "https://downloads.claude.ai/claude-code-releases/latest";
const PI: &str = "https://pi.dev/api/latest-version";

/// A core with `names` installed, whose `update` runs `updater`; every other launch waits for its control pipe.
fn instance(
    names: &[&str],
    updater: &str,
    published: Value,
    set: impl Fn(InstanceBuilder) -> InstanceBuilder,
) -> Instance {
    let inst = set(Instance::builder().fake_harnesses(names)).build();
    let updates: String = names
        .iter()
        .map(|name| format!("[[launch]]\nharness = \"{name}\"\nargv = [\"update\"]\nscript = \"up.zkfake\"\n"))
        .collect();
    inst.fake().plan(&format!(
        "{updates}[default]\nscript = \"agent.zkfake\"\n[{KEY}]\nversion = \"1.1.0\"\n"
    ));
    inst.fake().script("up.zkfake", updater);
    inst.fake().script(
        "agent.zkfake",
        "emit 7501 state=idle app={KEY}\nprint ready\nwait ctl\n"
            .replace("{KEY}", KEY)
            .as_str(),
    );
    http_script(&inst, &json!({"published": published}));
    inst.start_daemon_direct();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    inst
}

fn plain(updater: &str) -> Instance {
    instance(&[KEY], updater, json!({LATEST: [{"body": "1.2.0\n"}]}), |builder| {
        builder
    })
}

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

fn versions(inst: &Instance) -> Value {
    ok(inst, &["agent", "update"])
}

#[track_caller]
fn version_row(inst: &Instance, key: &str) -> Value {
    let all = versions(inst);
    let rows = all["harnesses"].as_array().unwrap();
    rows.iter().find(|row| row["harness"] == key).expect(key).clone()
}

fn spawn(inst: &Instance) -> zookeepr_testkit::CliOutput {
    let cwd = inst.path("src/w").to_string_lossy().into_owned();
    inst.cli().args(["agent", "spawn", KEY, "--cwd", &cwd]).run()
}

/// The updater launches so far.
fn updaters(inst: &Instance) -> Vec<Value> {
    let launches = inst.fake().launches();
    launches
        .into_iter()
        .filter(|launch| launch["argv"] == json!(["update"]))
        .collect()
}

/// Asks for the update of [`KEY`] and waits until its updater runs; its op id.
fn begin(app: &mut TestApp, inst: &Instance) -> String {
    let Reply::Op(op) = app.call("agent.update", json!({"harnesses": [KEY]})) else {
        panic!("a long operation");
    };
    wait_for("the updater", PATIENCE, || updaters(inst).first().cloned());
    op.as_str().to_owned()
}

/// Lets the updater that waits go on, and returns the update's result.
fn finish(app: &mut TestApp, inst: &Instance, op: &str) -> Value {
    inst.fake().ctl(updaters(inst)[0]["pid"].as_u64().unwrap()).next();
    wait_for("the update's end", PATIENCE, || {
        let poll = app.ok("op.result", json!({"op": op}));
        (poll["state"] == "done").then(|| poll["result"]["ok"].clone())
    })
}

/// Whether the first updater still runs.
fn updater_alive(inst: &Instance) -> bool {
    let updater = &updaters(inst)[0];
    let pid = u32::try_from(updater["pid"].as_u64().unwrap()).unwrap();
    procs::alive(pid, updater["start_time"].as_u64().unwrap())
}

/// The first agent launch, once it is there.
fn agent_launch(inst: &Instance) -> Value {
    wait_for("the agent", PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|launch| launch["mode"] == "open")
    })
}

#[test]
fn versions_compare_the_installed_with_the_published_and_ask_once_a_day() {
    let published = json!({
        LATEST: [{"body": "1.2.0\n"}, {"status": 500}, {"body": "1.3.0"}],
        CLAUDE: [{"body": "2.1.295"}],
        PI: [{"status": 503}],
    });
    let inst = instance(
        &[KEY, "claude", "pi", "omp"],
        "exit 0\n",
        published,
        InstanceBuilder::virtual_clock,
    );
    inst.fake().plan(&format!(
        "[{KEY}]\nversion = \"1.2.0-beta.1\"\n[claude]\nversion = \"2.1.295\"\n[omp]\nversion = \"soon\"\n"
    ));

    let all = versions(&inst);
    assert_eq!(all["check"], true);
    let row = |key: &str| {
        let rows = all["harnesses"].as_array().unwrap();
        let row = rows.iter().find(|row| row["harness"] == key).expect(key);
        [&row["installed"], &row["latest"], &row["state"]].map(|value| value.as_str().unwrap_or("-").to_owned())
    };
    assert_eq!(
        all["harnesses"].as_array().unwrap().len(),
        4,
        "codex is not installed: {all}"
    );
    assert_eq!(row("claude"), ["2.1.295", "2.1.295", "current"]);
    // A pre-release is older than its release.
    assert_eq!(row(KEY), ["1.2.0-beta.1", "1.2.0", "newer"]);
    // The publisher failed; and a `--version` without a version, whose publisher this server does not know.
    assert_eq!(row("pi"), ["1.1.0", "-", "unknown"]);
    assert_eq!(row("omp"), ["-", "-", "unknown"]);

    let asked = |url: &str| http_requests(&inst).iter().filter(|r| r["url"] == url).count();
    assert_eq!((asked(LATEST), asked(CLAUDE), asked(PI)), (1, 1, 1));
    let sent = http_requests(&inst);
    let headers = sent[0]["headers"].as_object().unwrap();
    assert_eq!(
        headers.keys().collect::<Vec<_>>(),
        ["User-Agent"],
        "nothing about the user is sent"
    );

    // The day's answer is reused, also by the next core; a publisher that failed is asked again after an hour.
    versions(&inst);
    ok(&inst, &["core", "restart"]);
    wait_for("the next core", PATIENCE, || inst.try_daemon().map(|_| ()));
    assert_eq!(version_row(&inst, KEY)["latest"], "1.2.0");
    assert_eq!((asked(LATEST), asked(CLAUDE), asked(PI)), (1, 1, 1));
    inst.clock().advance(Duration::from_secs(60 * 60));
    versions(&inst);
    assert_eq!((asked(LATEST), asked(CLAUDE), asked(PI)), (1, 1, 2));
    // A day later it is asked again; it fails, and the last answer stays.
    inst.clock().advance(Duration::from_secs(23 * 60 * 60));
    let row = version_row(&inst, KEY);
    assert_eq!(
        (asked(LATEST), &row["latest"], &row["state"]),
        (2, &json!("1.2.0"), &json!("newer"))
    );
}

#[test]
fn check_updates_off_asks_nothing() {
    let inst = plain("version 1.2.0\n");
    let mut app = TestApp::connect(&inst);
    app.ok("core.settings", json!({"agents": {"check_updates": false}}));
    let all = versions(&inst);
    assert_eq!(
        (&all["check"], &all["harnesses"][0]["latest"]),
        (&json!(false), &Value::Null)
    );
    // An update asked for by the user still runs the harness's own updater.
    let done = ok(&inst, &["agent", "update", "--all"]);
    assert_eq!(done["results"][0]["outcome"], "updated", "{done}");
    assert!(http_requests(&inst).is_empty());
}

/// Switched off, an earlier answer counts neither for a row nor for what `--all` leaves alone.
#[test]
fn check_updates_off_forgets_what_was_published() {
    let inst = instance(
        &[KEY],
        "version 1.2.0\n",
        json!({LATEST: [{"body": "1.1.0"}]}),
        |builder| builder,
    );
    assert_eq!(version_row(&inst, KEY)["state"], "current");
    let mut app = TestApp::connect(&inst);
    app.ok("core.settings", json!({"agents": {"check_updates": false}}));
    let row = version_row(&inst, KEY);
    assert_eq!(
        (&row["installed"], &row["state"], &row["latest"], &row["checked_ms"]),
        (&json!("1.1.0"), &json!("unknown"), &Value::Null, &Value::Null)
    );
    let done = ok(&inst, &["agent", "update", "--all"]);
    assert_eq!(done["results"][0]["outcome"], "updated", "{done}");
}

/// Without the fixture's answers this is an instance as any isolated one: it has no way out to ask on.
#[test]
fn an_isolated_instance_asks_nothing() {
    let inst = Instance::builder().fake_harnesses(&[KEY]).build();
    inst.start_daemon_direct();
    let all = versions(&inst);
    let row = &all["harnesses"][0];
    assert_eq!(
        (&all["check"], &row["installed"], &row["latest"], &row["checked_ms"]),
        (&json!(false), &json!("0.0.0"), &Value::Null, &Value::Null)
    );
}

/// An app that shows the environment has the answer fetched before anybody opens a page; one in the background does not.
#[test]
fn an_app_showing_the_environment_asks_in_the_background() {
    let inst = plain("exit 0\n");
    let mut app = TestApp::connect(&inst);
    app.ok("app.view", json!({"visible": false, "focused": false}));
    app.ok("app.view", json!({"visible": true, "focused": true}));
    wait_for("the check", PATIENCE, || {
        (!http_requests(&inst).is_empty()).then_some(())
    });
    versions(&inst);
    app.ok("app.view", json!({"visible": true, "focused": true}));
    assert_eq!(http_requests(&inst).len(), 1);
}

#[test]
fn an_update_runs_the_harness_updater_and_reads_the_version_again() {
    let inst = plain("print \\r 55%\nversion 1.2.0\nprint done\n");
    let done = ok(&inst, &["agent", "update", KEY]);
    assert_eq!(
        done,
        json!({"results": [{"harness": KEY, "name": NAME, "outcome": "updated", "from": "1.1.0", "to": "1.2.0"}]})
    );
    let run = &updaters(&inst)[0];
    assert_eq!(run["env"]["ZOOKEEPR_TERMINAL_ID"], Value::Null, "it is no tab: {run}");
    assert_eq!(run["env"]["ZOOKEEPR_SOCKET"], Value::Null, "{run}");
    let row = version_row(&inst, KEY);
    assert_eq!((&row["state"], &row["installed"]), (&json!("current"), &json!("1.2.0")));
    // All that is known to be current is left alone.
    let again = ok(&inst, &["agent", "update", "--all"]);
    assert_eq!(again["results"][0]["outcome"], "current");
    assert_eq!(updaters(&inst).len(), 1);
}

/// A failure of the updater, whatever way it fails: exit 1, the old version, its last lines without secrets.
#[test]
fn an_updater_that_does_not_update_is_an_error_with_its_last_lines() {
    let huge = "x".repeat(20_000);
    for (script, code, says, line) in [
        (
            "print NPM_TOKEN=abc123\nexit 7\n",
            "update_failed",
            "exit code 7",
            "NPM_TOKEN=***",
        ),
        // It ends well and changes nothing, although a newer version is published.
        (
            "print nothing to do\n",
            "update_failed",
            "still 1.1.0, and 1.2.0 is published",
            "nothing to do",
        ),
        // It asks: there is nobody to answer, and it does not wait for one.
        (
            "print Continue?\nwait input y\nversion 1.2.0\n",
            "update_failed",
            "still 1.1.0",
            "Continue?",
        ),
        (
            &format!("print {huge}\nprint end\nexit 1\n"),
            "update_failed",
            "exit code 1",
            "end",
        ),
    ] {
        let inst = plain(script);
        let out = inst.cli().args(["agent", "update", KEY]).run();
        let error = out.assert_err(code);
        let message = error["message"].as_str().unwrap();
        assert!(message.contains(says), "{message}");
        let envelope: Value = serde_json::from_str(out.stdout.trim()).unwrap();
        let row = &envelope["result"]["results"][0];
        assert_eq!(
            (&row["outcome"], &row["to"]),
            (&json!("failed"), &json!("1.1.0")),
            "{row}"
        );
        let log = row["log"].as_array().unwrap();
        assert!(log.iter().any(|shown| shown == line), "{line}: {log:?}");
        assert!(log.len() <= 8 && log.iter().all(|shown| shown.as_str().unwrap().chars().count() <= 200));
    }
}

#[test]
fn an_updater_that_hangs_is_stopped() {
    let inst = instance(&[KEY], "wait ctl\n", json!({}), |builder| {
        builder.bootstrap_env("ZOOKEEPR_TEST_UPDATE_TIMEOUT_MS", "1500")
    });
    inst.cli().args(["agent", "update", KEY]).run().assert_err("timeout");
    assert!(!updater_alive(&inst), "the updater still runs");
    assert!(!version_row(&inst, KEY).as_object().unwrap().contains_key("updating"));
}

#[test]
fn a_running_agent_keeps_its_harness_from_being_updated() {
    let inst = plain("version 1.2.0\n");
    let spawned = spawn(&inst).assert_ok().clone();
    let agent = spawned["terminal"]["id"].as_str().unwrap().to_owned();
    // One the user typed into a shell counts too.
    let cwd = inst.path("src/w").to_string_lossy().into_owned();
    let shell = ok(&inst, &["terminal", "new", "--cwd", &cwd]);
    let shell = shell["id"].as_str().unwrap().to_owned();
    // By its path: the rig's programs are on the login shell's PATH, and Windows has no login shell.
    let program = inst.fake().exe(KEY);
    ok(&inst, &["terminal", "send", &shell, program.to_str().unwrap()]);
    let row = wait_for("both agents", PATIENCE, || {
        let row = version_row(&inst, KEY);
        (row["running"].as_array().is_some_and(|running| running.len() == 2)).then_some(row)
    });
    let named = |row: &Value| -> Vec<String> {
        let running = row["running"].as_array().unwrap();
        running
            .iter()
            .map(|at| at["terminal"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(named(&row), [agent.clone(), shell.clone()]);

    let out = inst.cli().args(["agent", "update", KEY]).run();
    let error = out.assert_err("busy");
    let message = error["message"].as_str().unwrap();
    assert!(message.contains(&agent) && message.contains(&shell), "{message}");
    let envelope: Value = serde_json::from_str(out.stdout.trim()).unwrap();
    assert_eq!(named(&envelope["result"]["results"][0]), [agent.clone(), shell.clone()]);
    assert!(updaters(&inst).is_empty(), "the updater ran beside them");

    ok(&inst, &["terminal", "close", &agent, "--force"]);
    ok(&inst, &["terminal", "close", &shell, "--force"]);
    let done = ok(&inst, &["agent", "update", KEY]);
    assert_eq!(done["results"][0]["outcome"], "updated", "{done}");
}

/// While the updater runs, a second update and every start of an agent are refused; afterwards both work.
#[test]
fn nothing_starts_an_agent_during_its_update() {
    let inst = plain("wait ctl\nversion 1.2.0\n");
    let spawned = spawn(&inst).assert_ok().clone();
    let agent = spawned["terminal"]["id"].as_str().unwrap().to_owned();
    inst.fake()
        .ctl(agent_launch(&inst)["pid"].as_u64().unwrap())
        .send("exit 3");
    wait_for("its end", PATIENCE, || {
        version_row(&inst, KEY)["running"].is_null().then_some(())
    });

    let mut app = TestApp::connect(&inst);
    let op = begin(&mut app, &inst);
    // Its version is told as it was: reading it would run the files that are being replaced.
    let reads = || {
        let launches = inst.fake().launches();
        launches.iter().filter(|launch| launch["mode"] == "version").count()
    };
    let before = reads();
    let row = version_row(&inst, KEY);
    assert_eq!((&row["updating"], &row["installed"]), (&json!(true), &json!("1.1.0")));
    assert_eq!(reads(), before);
    let second = inst.cli().args(["agent", "update", KEY]).run();
    assert!(
        second.assert_err("busy")["message"]
            .as_str()
            .unwrap()
            .contains("already")
    );
    assert_eq!(
        spawn(&inst).assert_err("busy")["message"],
        format!("{NAME} is being updated")
    );
    inst.cli().args(["agent", "resume", &agent]).run().assert_err("busy");
    // The core has work: an idle restart does not cut it off.
    inst.cli()
        .args(["core", "restart", "--if-idle"])
        .run()
        .assert_err("busy");

    let done = finish(&mut app, &inst, &op);
    assert_eq!(done["results"][0]["to"], "1.2.0", "{done}");
    assert_eq!(updaters(&inst).len(), 1);
    ok(&inst, &["agent", "resume", &agent]);
    spawn(&inst).assert_ok();
}

/// A lost agent whose next attempt is due while its harness is updated waits for the end; that is no failed attempt.
#[test]
fn a_resume_due_during_an_update_waits_for_its_end() {
    let inst = instance(&[KEY], "wait ctl\nversion 1.2.0\n", json!({}), |builder| {
        builder.virtual_clock().bootstrap_env("ZOOKEEPR_LOG", "debug")
    });
    spawn(&inst).assert_ok();
    agent_launch(&inst);
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    // Its first attempt to come back fails, so the next one is due 1.5 s later.
    let plan = std::fs::read_to_string(inst.path("fake/plan.toml")).unwrap();
    inst.fake().script("fail.zkfake", "exit 1\n");
    inst.fake().plan(&format!(
        "[[launch]]\nharness = \"{KEY}\"\nargv = [\"--session-id\", \"*\"]\nscript = \"fail.zkfake\"\ntimes = 1\n{plan}"
    ));
    inst.start_daemon_direct();
    let retry = |inst: &Instance| inst.workspace_json().unwrap()["terminals"][0]["retry"]["failures"].clone();
    wait_for("the failed attempt", PATIENCE, || (retry(&inst) == 1).then_some(()));
    let agents = || {
        inst.fake()
            .launches()
            .iter()
            .filter(|launch| launch["mode"] == "open")
            .count()
    };
    assert_eq!(agents(), 2);

    let mut app = TestApp::connect(&inst);
    let op = begin(&mut app, &inst);
    inst.clock().advance(Duration::from_secs(2));
    wait_for("the wait for the update", PATIENCE, || {
        inst.core_log().contains("waits for its harness's update").then_some(())
    });
    assert_eq!((agents(), retry(&inst)), (2, json!(1)));

    assert_eq!(finish(&mut app, &inst, &op)["results"][0]["to"], "1.2.0");
    wait_for("the agent back", PATIENCE, || {
        inst.clock().advance(Duration::from_secs(1));
        (agents() == 3).then_some(())
    });
}

/// An agent whose reported program cannot start comes back through its harness instead. That start waits for the harness's
/// update like any other, whoever asked for it.
#[test]
fn a_resume_without_its_reported_program_waits_for_the_update_too() {
    if zookeepr::pty::sys_resume_user().is_none() {
        return zookeepr_testkit::skip_without("unelevated", "an elevated core accepts no OSC 7577 report");
    }
    let inst = instance(&[KEY], "wait ctl\nversion 1.2.0\n", json!({}), |builder| {
        builder.virtual_clock().bootstrap_env("ZOOKEEPR_LOG", "debug")
    });
    // On Unix a login shell runs the program, which starts whatever becomes of it: there it is the folder that refuses.
    let shut = inst.path("shut");
    std::fs::create_dir_all(&shut).unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(&shut, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let encoded = |path: std::path::PathBuf| base64(path.to_string_lossy().as_bytes());
    let (program, cwd) = (encoded(inst.path("gone/launcher")), encoded(shut));
    inst.fake().script(
        "7577.fixture",
        &format!("pid={{pid}}:time={{time}}:argv={program}:cwd={cwd}:mac={{mac}}"),
    );
    let session = "0b4c5c1e-1111-4222-8333-444455556666";
    inst.fake().script(
        "agent.zkfake",
        &format!("emit 7577 {session}\nemit 7501 state=idle app={KEY}\nprint ready\nwait ctl\n"),
    );
    let agents: Vec<String> = (0..2)
        .map(|_| {
            let spawned = spawn(&inst).assert_ok().clone();
            spawned["terminal"]["id"].as_str().unwrap().to_owned()
        })
        .collect();
    for agent in &agents {
        wait_for("its report", PATIENCE, || {
            let saved = std::fs::read_to_string(inst.state().join(format!("resume/programs/{agent}.json"))).ok()?;
            saved.contains("launcher").then_some(())
        });
    }
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    // The third crash in a row: the next core brings nothing back until it is asked to.
    let record = inst.state().join("core.json");
    let mut core: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
    core["unclean_starts_ms"] = json!([now, now]);
    std::fs::write(&record, core.to_string()).unwrap();
    inst.start_daemon_direct();
    let running = || {
        let launches = inst.fake().launches();
        launches.iter().filter(|launch| launch["mode"] == "open").count() - agents.len()
    };
    let states = || -> Vec<Value> {
        let workspace = inst.workspace_json().unwrap();
        let terminals = workspace["terminals"].as_array().unwrap();
        terminals
            .iter()
            .map(|terminal| terminal["state"]["type"].clone())
            .collect()
    };
    assert_eq!(states(), ["stopped", "stopped"]);

    let mut app = TestApp::connect(&inst);
    let op = begin(&mut app, &inst);
    let refused = inst.cli().args(["agent", "resume", &agents[0]]).run();
    assert_eq!(
        refused.assert_err("busy")["message"],
        format!("{NAME} is being updated")
    );
    assert_eq!((states(), running()), (vec![json!("stopped"); 2], 0));
    ok(&inst, &["agent", "resume", "--all"]);
    let log = |what: &str| inst.core_log().matches(what).count();
    wait_for("both wait for the update", PATIENCE, || {
        inst.clock().advance(Duration::from_secs(1));
        (log("the reported program cannot start") == 2 && log("waits for its harness's update") >= 2).then_some(())
    });
    assert_eq!((states(), running()), (vec![json!("pending"); 2], 0));

    finish(&mut app, &inst, &op);
    wait_for("both agents back", PATIENCE, || {
        inst.clock().advance(Duration::from_secs(1));
        (running() == 2).then_some(())
    });
}

/// A stop of the core ends the updater with all it started.
#[test]
fn the_cores_stop_ends_a_running_updater() {
    let inst = plain("wait ctl\n");
    let mut app = TestApp::connect(&inst);
    begin(&mut app, &inst);
    assert!(updater_alive(&inst));
    ok(&inst, &["core", "stop"]);
    wait_for("the updater's end", PATIENCE, || (!updater_alive(&inst)).then_some(()));
}

/// An install of a package manager is not touched: the answer is the command to run, and no failure.
#[cfg(unix)]
#[test]
fn a_managed_install_gets_the_command_to_run() {
    use std::os::unix::fs::PermissionsExt;

    let inst = instance(&[], "exit 0\n", json!({}), |builder| builder);
    let cellar = inst.path("brew/Cellar/codex/0.170.0/bin/codex");
    std::fs::create_dir_all(cellar.parent().unwrap()).unwrap();
    let ran = inst.path("updated");
    let script = format!(
        "#!/bin/sh\n[ \"$1\" = update ] && touch '{}'\necho codex-cli 0.170.0\n",
        ran.display()
    );
    std::fs::write(&cellar, script).unwrap();
    std::fs::set_permissions(&cellar, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink(&cellar, inst.path("fakebin/codex")).unwrap();

    let row = version_row(&inst, "codex");
    assert_eq!(
        (&row["installed"], &row["updatable"]),
        (&json!("0.170.0"), &json!(false))
    );
    let done = ok(&inst, &["agent", "update", "codex"]);
    let row = &done["results"][0];
    assert_eq!(
        (&row["outcome"], &row["manual"]["command"]),
        (&json!("manual"), &json!("brew upgrade codex"))
    );
    assert!(!ran.exists(), "its updater ran");
}

#[test]
fn a_harness_that_is_not_there_is_named() {
    let inst = plain("exit 0\n");
    inst.cli()
        .args(["agent", "update", "pi"])
        .run()
        .assert_err("harness_not_found");
    let mut app = TestApp::connect(&inst);
    for params in [
        json!({}),
        json!({"harnesses": [KEY], "all": true}),
        json!({"harnesses": ["bash"]}),
    ] {
        let (_, reply) = app.call_op("agent.update", params.clone());
        let Reply::Err(err) = reply else {
            panic!("{params}: {reply:?}");
        };
        assert_eq!(serde_json::to_value(err.code).unwrap(), "bad_request", "{params}");
    }
}
