//! `agent restart` against real daemons and fake harnesses (AC-RESUME-47): an agent ends and comes back in its tab with its
//! conversation and its options, one that works only when forced, one typed by hand inside its shell. Helpers come from
//! `just e2e-build`.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

use serde_json::{Value, json};
use zookeepr_testkit::{Instance, PATIENCE, wait_for};

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

fn record(inst: &Instance, t: &str) -> Value {
    let workspace = inst.workspace_json().unwrap();
    let mut terminals = workspace["terminals"].as_array().unwrap().iter();
    terminals.find(|rec| rec["id"] == t).cloned().unwrap()
}

/// The argvs terminal `t` started its agent with, in order.
fn launches(inst: &Instance, t: &str) -> Vec<(Vec<String>, u64)> {
    let all = inst.fake().launches().into_iter();
    let here = all.filter(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help");
    here.map(|launch| {
        let mut argv = vec![launch["name"].as_str().unwrap().to_owned()];
        argv.extend(zookeepr_testkit::fake_harness::launch_argv(&launch));
        (argv, launch["pid"].as_u64().unwrap())
    })
    .collect()
}

#[track_caller]
fn nth(inst: &Instance, t: &str, n: usize) -> (Vec<String>, u64) {
    wait_for("the launch", PATIENCE, || launches(inst, t).get(n).cloned())
}

fn state(inst: &Instance, t: &str) -> Value {
    let agents = ok(inst, &["agent", "list"]);
    let mut agents = agents.as_array().unwrap().iter();
    // One typed by hand is listed once it reported.
    agents
        .find(|agent| agent["terminal"] == t)
        .map_or(Value::Null, |agent| agent["state"].clone())
}

#[track_caller]
fn wait_state(inst: &Instance, t: &str, want: &str) {
    wait_for(want, PATIENCE, || (state(inst, t) == want).then_some(()));
}

fn serve() -> (Instance, String) {
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"agent.zkfake\"\n");
    inst.fake().script(
        "agent.zkfake",
        "emit 7501 state=idle app=claude-code\nprint ready\nwait ctl\n",
    );
    inst.start_daemon_direct();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let cwd = dir.to_string_lossy().into_owned();
    (inst, cwd)
}

#[test]
fn an_agent_comes_back_in_its_tab_with_its_conversation_and_options() {
    let (inst, cwd) = serve();
    let spawned = ok(
        &inst,
        &[
            "agent", "spawn", "claude", "--cwd", &cwd, "--prompt", "hello", "--", "--model", "opus", "--effort", "high",
        ],
    );
    let t = spawned["terminal"]["id"].as_str().unwrap().to_owned();
    let session = spawned["session_id"].as_str().unwrap().to_owned();
    ok(&inst, &["terminal", "new", "--cwd", &cwd]);
    ok(&inst, &["terminal", "rename", &t, "Mine"]);
    let (_, first) = nth(&inst, &t, 0);
    wait_state(&inst, &t, "idle");

    let back = ok(&inst, &["agent", "restart", &t]);
    assert_eq!(
        (&back["id"], &back["running"], &back["title"]),
        (&json!(t), &json!(true), &json!("Mine"))
    );
    let resumed = ["claude", "--resume", &session, "--model", "opus", "--effort", "high"];
    let (argv, second) = nth(&inst, &t, 1);
    assert_eq!(argv, resumed);
    assert_ne!(first, second);
    let order = ok(&inst, &["terminal", "list"]);
    assert_eq!(order[0]["id"], t.as_str(), "its place");
    // Once more: what it was resumed with holds its options too.
    wait_state(&inst, &t, "idle");
    ok(&inst, &["agent", "restart", &t]);
    assert_eq!(nth(&inst, &t, 2).0, resumed);
    assert_eq!(launches(&inst, &t).len(), 3);
}

#[test]
fn a_working_agent_is_restarted_only_when_forced() {
    let (inst, cwd) = serve();
    let spawned = ok(&inst, &["agent", "spawn", "claude", "--cwd", &cwd, "--prompt", "hello"]);
    let t = spawned["terminal"]["id"].as_str().unwrap().to_owned();
    let (_, pid) = nth(&inst, &t, 0);
    inst.fake().ctl(pid).send("emit 7501 state=blocked app=claude-code");
    wait_state(&inst, &t, "blocked");
    inst.cli().args(["agent", "restart", &t]).run().assert_err("busy");
    assert_eq!(
        (record(&inst, &t)["state"]["type"].clone(), launches(&inst, &t).len()),
        (json!("running"), 1)
    );
    ok(&inst, &["agent", "restart", &t, "--force"]);
    let session = spawned["session_id"].as_str().unwrap();
    assert_eq!(nth(&inst, &t, 1).0, ["claude", "--resume", session]);

    let shell = ok(&inst, &["terminal", "new", "--cwd", &cwd]);
    let shell = shell["id"].as_str().unwrap();
    inst.cli()
        .args(["agent", "restart", shell])
        .run()
        .assert_err("not_an_agent");
    assert_eq!(record(&inst, shell)["state"]["type"], "running");
}

/// What runs beside it in the shell would end too, so that asks first; then both the shell and the agent are back.
#[cfg(target_os = "linux")]
#[test]
fn an_agent_typed_by_hand_comes_back_inside_its_shell() {
    const U: &str = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f";
    let (inst, cwd) = serve();
    inst.fake().script(
        "agent.zkfake",
        &format!("session hook {U}\nemit 7501 state=idle app=claude-code\nwait ctl\n"),
    );
    zookeepr_testkit::TestApp::connect(&inst).set_up_agents();
    let t = ok(&inst, &["terminal", "new", "--cwd", &cwd]);
    let t = t["id"].as_str().unwrap();
    let program = inst.path("fakebin/claude");
    let line = format!("sleep 1000 & '{}' --model opus", program.display());
    ok(&inst, &["terminal", "send", t, &line]);
    nth(&inst, t, 0);
    wait_for("the session on the record", PATIENCE, || {
        (record(&inst, t)["typed_agent"]["session_id"] == U).then_some(())
    });
    wait_state(&inst, t, "idle");
    inst.cli().args(["agent", "restart", t]).run().assert_err("busy");
    ok(&inst, &["agent", "restart", t, "--force"]);
    assert_eq!(nth(&inst, t, 1).0, ["claude", "--resume", U, "--model", "opus"]);
    assert_eq!(record(&inst, t)["kind"]["type"], "shell");
}

/// Without its hook nothing told which conversation it is in, however much was said there: that is the reason, and the way out.
#[cfg(target_os = "linux")]
#[test]
fn one_typed_by_hand_without_a_hook_says_that_its_session_is_unknown() {
    let (inst, cwd) = serve();
    let t = ok(&inst, &["terminal", "new", "--cwd", &cwd]);
    let t = t["id"].as_str().unwrap();
    let program = inst.path("fakebin/claude").display().to_string();
    ok(&inst, &["terminal", "send", t, &program]);
    wait_state(&inst, t, "idle");
    let refused = inst.cli().args(["agent", "restart", t]).run().envelope.unwrap();
    let told = refused["error"].to_string();
    assert!(
        told.contains("does not know which conversation") && told.contains("Agents page"),
        "{refused}"
    );
    assert_eq!(state(&inst, t), "idle", "it runs on");
}

#[cfg(target_os = "linux")]
const U: &str = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f";

/// Starts a core whose fake Codex reports over OSC 7577 how it resumes session [`U`]; the folder of its project.
#[cfg(target_os = "linux")]
fn reports_codex(inst: &Instance) -> String {
    use zookeepr_testkit::script::base64;
    inst.fake()
        .plan("[default]\nscript = \"idle.zkfake\"\n[[launch]]\nharness = \"codex\"\nscript = \"codex.zkfake\"\n");
    inst.fake().script("idle.zkfake", "print ready\nwait ctl\n");
    let script = format!("emit 7577 {U}\nemit 7501 state=idle app=codex\nwait ctl\n");
    inst.fake().script("codex.zkfake", &script);
    let dir = inst.path("src/w");
    let cwd = dir.to_string_lossy().into_owned();
    let codex = inst.path("fakebin/codex");
    let [codex, resume, cwd64] = [codex.to_str().unwrap(), "resume", &cwd].map(|word| base64(word.as_bytes()));
    inst.fake().script(
        "7577.fixture",
        &format!("pid={{pid}}:time={{time}}:argv={codex},{resume},{{uuid64}}:cwd={cwd64}:mac={{mac}}"),
    );
    inst.start_daemon_direct();
    zookeepr_testkit::TestApp::connect(inst).set_up_agents();
    inst.add_folder(&dir);
    cwd
}

/// Waits until the command that the program in `t` reported is on its record.
#[cfg(target_os = "linux")]
fn reported(inst: &Instance, t: &str) {
    let programs = inst.state().join(format!("resume/programs/{t}.json"));
    let said = || {
        std::fs::read_to_string(&programs)
            .unwrap_or_default()
            .contains("resume")
    };
    wait_for("the reported command", PATIENCE, || said().then_some(()));
}

/// An agent comes back with the options it was started with in whichever way its harness names the session: by an OSC 7577
/// command of its own, by the file of the session it shows since `/resume`, or in the place of one nobody wrote to; and
/// once more after that.
#[cfg(target_os = "linux")]
#[test]
fn every_harness_keeps_its_options_and_restrictions() {
    let inst = Instance::builder()
        .fake_harnesses(&["claude", "codex", "omp", "pi", "opencode", "copilot"])
        .build();
    let cwd = reports_codex(&inst);
    let sessions = inst.path("fake/sessions");
    let file = sessions.join(U).to_string_lossy().into_owned();
    let omp = format!("--resume={file}");
    for (harness, app, options, resumed) in [
        // First: the fake writes a transcript with a session that is new.
        ("claude", "claude-code", &["--tools", "Read"][..], &["--resume", U][..]),
        (
            "codex",
            "codex",
            &["--sandbox", "read-only", "--model", "gpt-6"],
            &["resume", U],
        ),
        ("pi", "pi", &["--model", "sonnet", "--no-tools"], &["--session", &file]),
        ("omp", "omp", &["--model", "opus", "--approval-mode", "write"], &[&omp]),
        ("opencode", "opencode", &["--agent", "plan"], &["--session", U]),
        (
            "copilot",
            "copilot",
            &["--model", "gpt-5", "--deny-tool", "shell(git push)"],
            &["--session-id", U],
        ),
    ] {
        let spawn = ["agent", "spawn", harness, "--cwd", &cwd, "--prompt", "hello", "--"];
        let spawned = ok(&inst, &[&spawn[..], options].concat());
        let t = spawned["terminal"]["id"].as_str().unwrap().to_owned();
        let (_, pid) = nth(&inst, &t, 0);
        if harness != "codex" {
            inst.fake().ctl(pid).send(&format!("session hook {U} resume"));
        }
        let known = |rec: &Value| rec["typed_agent"]["session_id"] == U || rec["kind"]["session_id"] == U;
        wait_for("the session on the record", PATIENCE, || {
            known(&record(&inst, &t)).then_some(())
        });
        let want = [&[harness], resumed, options].concat();
        for n in 1..3 {
            let (_, pid) = nth(&inst, &t, n - 1);
            inst.fake().ctl(pid).send(&format!("emit 7501 state=idle app={app}"));
            wait_state(&inst, &t, "idle");
            if harness == "codex" {
                reported(&inst, &t);
            }
            ok(&inst, &["agent", "restart", &t]);
            assert_eq!(nth(&inst, &t, n).0, want, "{harness}, restart {n}");
        }
        ok(&inst, &["terminal", "close", &t]);
    }
}

/// What cannot be repeated whole, or read, ends nothing: the agent goes on as it is.
#[cfg(target_os = "linux")]
#[test]
fn an_agent_that_would_get_more_access_is_not_restarted() {
    let (inst, cwd) = serve();
    zookeepr_testkit::TestApp::connect(&inst).set_up_agents();
    let key_like = "WebFetch(domain:abcdefghij0123456789xyz.example)";
    let refused = |t: &str, why: &str| {
        for args in [&["agent", "restart", t][..], &["agent", "restart", t, "--force"]] {
            let error = inst
                .cli()
                .args(args.iter().copied())
                .run()
                .assert_err("conflict")
                .clone();
            assert!(error["message"].as_str().unwrap().contains(why), "{error}");
        }
        assert_eq!(
            (record(&inst, t)["state"]["type"].clone(), launches(&inst, t).len()),
            (json!("running"), 1)
        );
    };
    let spawn = ["agent", "spawn", "claude", "--cwd", &cwd, "--prompt", "hello", "--"];
    let spawned = ok(&inst, &[&spawn[..], &["--disallowedTools", "Bash", key_like]].concat());
    let tab = spawned["terminal"]["id"].as_str().unwrap();
    nth(&inst, tab, 0);
    wait_state(&inst, tab, "idle");
    refused(tab, "a restriction that a restart cannot repeat");

    // Typed by hand: the same, and through a wrapper whose options nobody sees.
    inst.fake().script(
        "agent.zkfake",
        &format!("session hook {U}\nemit 7501 state=idle app=claude-code\nwait ctl\n"),
    );
    let claude = inst.path("fakebin/claude");
    let wrapper = inst.path("wrapped");
    std::fs::write(&wrapper, format!("#!/bin/sh\n'{}' --tools Read\n:\n", claude.display())).unwrap();
    for (line, why) in [
        (
            format!("'{}' --tools '{key_like}'", claude.display()),
            "a restriction that a restart cannot repeat",
        ),
        (format!("sh '{}'", wrapper.display()), "cannot be read"),
    ] {
        let t = ok(&inst, &["terminal", "new", "--cwd", &cwd]);
        let t = t["id"].as_str().unwrap();
        ok(&inst, &["terminal", "send", t, &line]);
        nth(&inst, t, 0);
        wait_for("the session on the record", PATIENCE, || {
            (record(&inst, t)["typed_agent"]["session_id"] == U).then_some(())
        });
        wait_state(&inst, t, "idle");
        refused(t, why);
        ok(&inst, &["terminal", "close", t, "--force"]);
    }
}

/// An agent whose program is not there any more, uninstalled or on its way to another place, is not ended: nothing could
/// start it again.
#[cfg(target_os = "linux")]
#[test]
fn an_agent_whose_program_is_gone_keeps_running() {
    let (inst, cwd) = serve();
    zookeepr_testkit::TestApp::connect(&inst).set_up_agents();
    let spawned = ok(&inst, &["agent", "spawn", "claude", "--cwd", &cwd, "--prompt", "hello"]);
    let tab = spawned["terminal"]["id"].as_str().unwrap().to_owned();
    nth(&inst, &tab, 0);
    wait_state(&inst, &tab, "idle");
    inst.fake().script(
        "agent.zkfake",
        &format!("session hook {U}\nemit 7501 state=idle app=claude-code\nwait ctl\n"),
    );
    let program = inst.path("fakebin/claude");
    let typed = ok(&inst, &["terminal", "new", "--cwd", &cwd]);
    let typed = typed["id"].as_str().unwrap().to_owned();
    ok(
        &inst,
        &["terminal", "send", &typed, &format!("'{}'", program.display())],
    );
    nth(&inst, &typed, 0);
    wait_for("the session on the record", PATIENCE, || {
        (record(&inst, &typed)["typed_agent"]["session_id"] == U).then_some(())
    });
    wait_state(&inst, &typed, "idle");

    let away = inst.path("claude-away");
    std::fs::rename(&program, &away).unwrap();
    for t in [&tab, &typed] {
        for args in [&["agent", "restart", t][..], &["agent", "restart", t, "--force"]] {
            inst.cli()
                .args(args.iter().copied())
                .run()
                .assert_err("harness_not_found");
        }
        assert_eq!(
            (record(&inst, t)["state"]["type"].clone(), launches(&inst, t).len()),
            (json!("running"), 1)
        );
        assert_eq!(state(&inst, t), "idle");
    }
    std::fs::rename(&away, &program).unwrap();
    for t in [&tab, &typed] {
        ok(&inst, &["agent", "restart", t]);
        nth(&inst, t, 1);
    }
}

/// Pi writes its name over its command line: the tools it was started without would be back after a restart. Our extension
/// tells its arguments, so it is restarted with them; one that told nothing (an extension of a release before) is not.
#[cfg(target_os = "linux")]
#[test]
fn an_agent_that_overwrites_its_command_line_is_restarted_by_its_own_word() {
    let inst = Instance::builder().fake_harnesses(&["pi"]).build();
    inst.fake().plan("[default]\nscript = \"agent.zkfake\"\n");
    inst.fake().script(
        "agent.zkfake",
        &format!("session hook {U}\nemit 7501 state=idle app=pi\nwait ctl\n"),
    );
    inst.start_daemon_direct();
    zookeepr_testkit::TestApp::connect(&inst).set_up_agents();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let file = inst.path("fake/sessions").join(U).to_string_lossy().into_owned();
    let report = |t: &str, argv: &str| {
        let mut command = inst.command(inst.zookeepr());
        command
            .args(["agent", "report-session", "pi", "--path", &file, "--id", U])
            .env("ZOOKEEPR_TERMINAL_ID", t)
            .env("ZOOKEEPR_SOCKET", inst.socket())
            .env("ZOOKEEPR_AGENT_ARGV", argv);
        assert!(command.status().expect("zookeepr runs").success());
    };
    for (argv, options) in [
        (r#"["--no-tools","--api-key","x","a prompt"]"#, &["--no-tools"][..]),
        ("[]", &[]),
    ] {
        let t = ok(&inst, &["terminal", "new", "--cwd", &dir.to_string_lossy()]);
        let t = t["id"].as_str().unwrap();
        // As Node leaves it: the name, and nothing in place of the rest.
        let line = format!("'{}' '' ''", inst.path("fakebin/pi").display());
        ok(&inst, &["terminal", "send", t, &line]);
        nth(&inst, t, 0);
        wait_for("the session on the record", PATIENCE, || {
            (record(&inst, t)["typed_agent"]["session_id"] == U).then_some(())
        });
        wait_state(&inst, t, "idle");
        let error = inst
            .cli()
            .args(["agent", "restart", t])
            .run()
            .assert_err("conflict")
            .clone();
        assert!(error["message"].as_str().unwrap().contains("cannot be read"), "{error}");
        assert_eq!(launches(&inst, t).len(), 1);

        report(t, argv);
        wait_for("its own word", PATIENCE, || {
            inst.tabs_json()?["options"].as_array()?.first().map(|_| ())
        });
        ok(&inst, &["agent", "restart", t]);
        assert_eq!(nth(&inst, t, 1).0, [&["pi", "--session", &file], options].concat());
        ok(&inst, &["terminal", "close", t, "--force"]);
    }
}

/// AC-RESUME-49: what an agent told of itself counts after a restart of the PC too, where its command line holds nothing any
/// more: it comes back with its restriction, or its shell comes back alone and says so.
#[cfg(target_os = "linux")]
#[test]
fn a_restriction_that_only_the_agent_tells_outlives_a_loss() {
    let inst = Instance::builder().fake_harnesses(&["pi"]).build();
    inst.fake().plan("[default]\nscript = \"agent.zkfake\"\n");
    inst.fake()
        .script("agent.zkfake", "emit 7501 state=idle app=pi\nwait ctl\n");
    inst.start_daemon_direct();
    zookeepr_testkit::TestApp::connect(&inst).set_up_agents();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let sessions = [
        "0a5a9b1e-1111-4222-8333-444455556661",
        "0a5a9b1e-1111-4222-8333-444455556662",
    ];
    let typed = |session: &str, argv: &str| {
        let t = ok(&inst, &["terminal", "new", "--cwd", &dir.to_string_lossy()]);
        let t = t["id"].as_str().unwrap().to_owned();
        // As Node leaves it: the name, and nothing in place of the rest.
        let line = format!("'{}' '' ''", inst.path("fakebin/pi").display());
        ok(&inst, &["terminal", "send", &t, &line]);
        nth(&inst, &t, 0);
        let file = inst.path("pi-sessions").join(session);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "{}\n").unwrap();
        let mut command = inst.command(inst.zookeepr());
        command
            .args(["agent", "report-session", "pi", "--path"])
            .arg(&file)
            .args(["--id", session])
            .env("ZOOKEEPR_TERMINAL_ID", &t)
            .env("ZOOKEEPR_SOCKET", inst.socket())
            .env("ZOOKEEPR_AGENT_ARGV", argv);
        assert!(command.status().expect("zookeepr runs").success());
        wait_for("its own word", PATIENCE, || {
            (record(&inst, &t)["typed_agent"]["session_id"] == session).then_some(())
        });
        (t, file.to_string_lossy().into_owned())
    };
    let (kept, file) = typed(sessions[0], r#"["-nt","--model","m","a prompt"]"#);
    let (lost, _) = typed(
        sessions[1],
        r#"["--exclude-tools","WebFetch(domain:abcdefghij0123456789xyz.example)"]"#,
    );
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    let _daemon = inst.start_daemon_direct();
    let want = ["pi", "--session", &file, "-nt", "--model", "m"];
    assert_eq!(nth(&inst, &kept, 1).0, want);
    wait_for("the line that says why", PATIENCE, || {
        let read = inst.cli().args(["terminal", "read", &lost]).run().assert_ok().clone();
        read.to_string()
            .contains("without a tool restriction you gave it")
            .then_some(())
    });
    assert_eq!(launches(&inst, &lost).len(), 1);
}

/// AC-RESUME-49: one typed by hand comes back by the command it reported, with the options its process was started with that
/// this one leaves out, a restriction among them; after a loss too, and without a hook.
#[cfg(target_os = "linux")]
#[test]
fn a_reported_command_gets_the_restriction_it_leaves_out() {
    let inst = Instance::builder().fake_harnesses(&["codex"]).build();
    let cwd = reports_codex(&inst);
    let codex = inst.path("fakebin/codex");
    let line = format!("'{}' --sandbox read-only", codex.display());
    let typed = || {
        let t = ok(&inst, &["terminal", "new", "--cwd", &cwd]);
        let t = t["id"].as_str().unwrap().to_owned();
        ok(&inst, &["terminal", "send", &t, &line]);
        nth(&inst, &t, 0);
        wait_state(&inst, &t, "idle");
        reported(&inst, &t);
        t
    };
    let want = ["codex", "resume", U, "--sandbox", "read-only"];
    let t = typed();
    ok(&inst, &["agent", "restart", &t]);
    assert_eq!(nth(&inst, &t, 1).0, want);
    ok(&inst, &["terminal", "close", &t, "--force"]);
    let t = typed();
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    let _daemon = inst.start_daemon_direct();
    assert_eq!(nth(&inst, &t, 1).0, want);
}

/// AC-RESUME-49: Copilot names every rule by itself and what was allowed for the session; the tab's command stays as it is,
/// however often it comes back.
#[cfg(target_os = "linux")]
#[test]
fn a_command_does_not_grow_or_get_more_access_with_each_comeback() {
    use zookeepr_testkit::script::base64;
    let inst = Instance::builder().fake_harnesses(&["copilot"]).build();
    let cwd = reports_codex(&inst);
    let copilot = inst.path("fakebin/copilot").to_string_lossy().into_owned();
    let resume = format!("--resume={U}");
    let rules = ["--deny-tool=shell(git push)", "--deny-tool=write(.env)"];
    let words = [&copilot, &resume, rules[0], rules[1], "--allow-all-tools"].map(|word| base64(word.as_bytes()));
    let argv = words.join(",");
    let cwd64 = base64(cwd.as_bytes());
    let report = format!("pid={{pid}}:time={{time}}:argv={argv}:cwd={cwd64}:mac={{mac}}");
    inst.fake().script("7577.fixture", &report);
    let script = format!("session create {U}\nemit 7577 {U}\nemit 7501 state=idle app=copilot\nwait ctl\n");
    inst.fake().script("idle.zkfake", &script);
    let rest = ["--", "--deny-tool", "shell(git push)", "write(.env)"];
    let spawn = [&["agent", "spawn", "copilot", "--cwd", &cwd][..], &rest].concat();
    let spawned = ok(&inst, &spawn);
    let t = spawned["terminal"]["id"].as_str().unwrap();
    for n in 1..5 {
        nth(&inst, t, n - 1);
        wait_state(&inst, t, "idle");
        reported(&inst, t);
        ok(&inst, &["agent", "restart", t]);
        assert_eq!(
            nth(&inst, t, n).0,
            ["copilot", &resume, rules[0], rules[1]],
            "restart {n}"
        );
    }
}

/// AC-RESUME-49: a tab whose restrictions cannot be repeated whole does not come back without them, after a loss neither, nor
/// when it was closed: it says why.
#[cfg(target_os = "linux")]
#[test]
fn an_agent_does_not_come_back_without_a_restriction() {
    let (inst, cwd) = serve();
    let rules: Vec<String> = (0..40).map(|n| format!("Bash(x{n})")).collect();
    let mut spawn = vec![
        "agent",
        "spawn",
        "claude",
        "--cwd",
        &cwd,
        "--prompt",
        "hello",
        "--",
        "--disallowedTools",
    ];
    spawn.extend(rules.iter().map(String::as_str));
    let spawned = ok(&inst, &spawn);
    let t = spawned["terminal"]["id"].as_str().unwrap();
    nth(&inst, t, 0);
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    let _daemon = inst.start_daemon_direct();
    let stopped = json!({"type": "stopped", "reason": "restriction_lost"});
    wait_for("the tab that says why", PATIENCE, || {
        (record(&inst, t)["state"] == stopped).then_some(())
    });
    let why = "a restriction that a restart cannot repeat";
    let refused = |args: &[&str]| {
        let run = inst.cli().args(args.iter().copied()).run();
        let error = run.assert_err("bad_request").clone();
        assert!(error["message"].as_str().unwrap().contains(why), "{error}");
    };
    refused(&["agent", "resume", t]);
    ok(&inst, &["terminal", "close", t]);
    refused(&["terminal", "reopen"]);
    assert_eq!(launches(&inst, t).len(), 1);
}
