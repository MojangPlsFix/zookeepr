//! The agent CLI against a real daemon with real git repos and the fake harnesses: `worktree create --agent
//! --prompt` on a new worktree and on a branch already checked out elsewhere (AC-AGENT-45, M3.A12; D34, D44). The
//! daemon's `git` is the testkit's `git-shim` (`just e2e-build`).
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

mod git_fixture;

use std::thread;
use std::time::{Duration, Instant};

use git_fixture::{Repo, s};
use serde_json::{Value, json};
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::fake::Ctl;
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{CliOutput, Instance, PATIENCE, wait_for};

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// The fake's launch of terminal `t`: its full argv (personality first) and cwd.
fn launch_of(inst: &Instance, t: &str) -> (Vec<String>, String) {
    let launch = wait_for(&format!("the fake launch of {t}"), PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help")
    });
    let mut argv = vec![launch["name"].as_str().unwrap().to_owned()];
    argv.extend(serde_json::from_value::<Vec<String>>(launch["argv"].clone()).unwrap());
    (argv, launch["cwd"].as_str().unwrap().to_owned())
}

/// The session id of terminal `t`'s record.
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

#[test]
fn worktree_create_with_agent_new_and_reused() {
    let inst = git_fixture::serve(Instance::builder().git_shim().fake_harnesses(&["claude"]));
    let repo = Repo::new(&inst.path("t"));
    ok(&inst, &["project", "add", &s(&repo.root)]);

    let new = ok(
        &inst,
        &[
            "worktree",
            "create",
            "login-fix",
            "--project",
            "app",
            "--agent",
            "claude",
            "--prompt",
            "P",
        ],
    );
    assert_eq!(new["created"], true, "{new}");
    let t = new["agent_terminal"].as_str().unwrap().to_owned();
    assert!(t.starts_with("t_"), "{new}");
    let path = new["worktree"]["path"].as_str().unwrap().to_owned();
    let id = session(&inst, &t);
    assert_eq!(
        launch_of(&inst, &t),
        (
            vec!["claude".into(), "--session-id".into(), id, "--".into(), "P".into()],
            path.clone()
        )
    );

    // `--existing login-fix` names the branch checked out in that worktree: it is reused, with a new agent tab.
    let reused = ok(
        &inst,
        &[
            "worktree",
            "create",
            "other",
            "--project",
            "app",
            "--existing",
            "login-fix",
            "--agent",
            "claude",
            "--prompt",
            "P2",
        ],
    );
    assert_eq!(reused["created"], false, "{reused}");
    assert_eq!(reused["worktree"]["path"], path.as_str());
    let second = reused["agent_terminal"].as_str().unwrap().to_owned();
    assert_ne!(second, t);
    let id = session(&inst, &second);
    assert_eq!(
        launch_of(&inst, &second),
        (
            vec!["claude".into(), "--session-id".into(), id, "--".into(), "P2".into()],
            path
        )
    );
}

#[test]
fn spawn_result_shape() {
    // AC-CLI-26.
    let inst = Instance::builder().fake_harnesses(&["claude", "codex"]).build();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let dir = s(&dir);
    for (harness, session) in [("claude", true), ("codex", false)] {
        let r = ok(&inst, &["agent", "spawn", harness, "--cwd", &dir]);
        let mut keys: Vec<&str> = r.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        let mut want = vec!["focused", "harness", "persistence", "prompt", "terminal"];
        if session {
            want.push("session_id");
        }
        want.sort_unstable();
        assert_eq!(keys, want, "{r}");
        assert_eq!(
            (
                &r["harness"],
                &r["terminal"]["harness"],
                &r["terminal"]["running"],
                &r["prompt"]
            ),
            (
                &Value::from(harness),
                &Value::from(harness),
                &Value::Bool(true),
                &Value::from("none")
            ),
            "{r}"
        );
        assert!(r["persistence"].is_string(), "{r}");
    }
}

// ---- agent list / send / output / wait against fake agents driven over their control channel ----

/// The daemon's debug line once an `agent wait` watches its agents (`ipc::agent_verbs`).
const WATCHING: &str = "agent wait watching";

/// An instance whose fake agents wait for control lines, on the virtual clock.
fn driven() -> Instance {
    driven_holding(None)
}

/// [`driven`] whose daemon logs when a waiter watches and holds the test hold points `hold`.
fn driven_holding(hold: Option<&str>) -> Instance {
    let mut builder = Instance::builder()
        .fake_harnesses(&["claude", "codex"])
        .virtual_clock()
        .bootstrap_env("ZOOKEEPR_LOG", "info,zookeepr::ipc::agent_verbs=debug");
    if let Some(points) = hold {
        builder = builder.bootstrap_env("ZOOKEEPR_TEST_HOLD", points);
    }
    let inst = builder.build();
    inst.fake().plan("[default]\nscript = \"ctl.zkfake\"\n");
    inst.fake().script("ctl.zkfake", "wait ctl\n");
    inst.start_daemon_direct();
    inst
}

/// A running fake `harness` agent in `<h>/src/<name>` (a folder project, added once): its terminal id and control
/// channel.
fn agent_in(inst: &Instance, harness: &str, name: &str) -> (String, Ctl) {
    let dir = inst.path(&format!("src/{name}"));
    std::fs::create_dir_all(&dir).unwrap();
    let dir = s(&dir);
    ok(inst, &["project", "add", &dir, "--folder"]);
    let spawned = ok(inst, &["agent", "spawn", harness, "--cwd", &dir]);
    let t = spawned["terminal"]["id"].as_str().unwrap().to_owned();
    let launch = wait_for("the fake launch", PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t.as_str())
    });
    (t, inst.fake().ctl(launch["pid"].as_u64().unwrap()))
}

/// Terminal `t`'s `agent list` row.
fn row(inst: &Instance, t: &str) -> Value {
    ok(inst, &["agent", "list"])
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["terminal"] == t)
        .cloned()
        .unwrap_or_else(|| panic!("no agent {t}"))
}

/// Sends `lines` and waits until the agent shows `state`.
fn report(inst: &Instance, t: &str, ctl: &Ctl, lines: &[&str], state: &str) {
    for line in lines {
        ctl.send(line);
    }
    wait_for(&format!("{t} showing {state}"), PATIENCE, || {
        (row(inst, t)["state"] == state).then_some(())
    });
}

/// How many waiters have watched so far.
fn watching(inst: &Instance) -> usize {
    inst.core_log().matches(WATCHING).count()
}

/// Runs `args` as a CLI call on a thread and calls `step` once the daemon watches its agents; returns the result.
fn driving(inst: &Instance, args: &[&str], step: impl FnOnce()) -> Value {
    let before = watching(inst);
    let cli = inst.cli().args(args.iter().copied());
    let call = thread::spawn(move || cli.run());
    wait_for("the waiter watching", PATIENCE, || {
        (watching(inst) > before).then_some(())
    });
    step();
    call.join().unwrap().assert_ok().clone()
}

/// Waits until terminal `t`'s row shows `msg` (the daemon has taken the report).
fn shows_msg(inst: &Instance, t: &str, msg: &str) {
    wait_for(&format!("{t} showing {msg}"), PATIENCE, || {
        (row(inst, t)["msg"] == msg).then_some(())
    });
}

#[test]
fn agent_list_shape_and_filters() {
    // AC-CLI-27, AC-CLI-39.
    let inst = driven();
    let (a, ctl_a) = agent_in(&inst, "claude", "a");
    let (b, _ctl_b) = agent_in(&inst, "codex", "b");
    inst.project();
    let shell = ok(&inst, &["terminal", "new"])["id"].as_str().unwrap().to_owned();
    let before = row(&inst, &a);
    assert_eq!(before["state"], Value::Null, "{before}");
    report(
        &inst,
        &a,
        &ctl_a,
        &["emit 7501 state=blocked app=claude-code kind=permission msg=approve"],
        "blocked",
    );
    let r = row(&inst, &a);
    assert_eq!(
        (&r["harness"], &r["state"], &r["app"], &r["kind"], &r["msg"], &r["seen"]),
        (
            &json!("claude"),
            &json!("blocked"),
            &json!("claude-code"),
            &json!("permission"),
            &json!("approve"),
            // Nothing unseen: a blocked agent has no result yet.
            &json!(true)
        ),
        "{r}"
    );
    assert!(r["since_ms"].as_u64().unwrap() > 0, "{r}");
    assert!(r["project"].as_str().unwrap().starts_with("p_"), "{r}");
    let wid = r["worktree"].as_str().unwrap().to_owned();
    assert!(wid.starts_with("w_"), "{r}");
    assert!(r["session_id"].as_str().unwrap().len() >= 32, "{r}");
    assert!(row(&inst, &b).get("session_id").is_none(), "a Codex pane has no id yet");

    let all = ok(&inst, &["agent", "list"]);
    let ids: Vec<&str> = all
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["terminal"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [a.as_str(), b.as_str()], "shells are no agents (shell {shell})");
    let blocked = ok(&inst, &["agent", "list", "--state", "blocked"]);
    assert_eq!(blocked.as_array().unwrap().len(), 1);
    assert_eq!(blocked[0]["terminal"], a.as_str());
    assert_eq!(ok(&inst, &["agent", "list", "--state", "done"]), json!([]));
    let within = ok(&inst, &["agent", "list", "--worktree", &wid]);
    assert_eq!(within.as_array().unwrap().len(), 1);
    assert_eq!(within[0]["terminal"], a.as_str());
}

#[test]
fn agent_send_and_output_only_for_agents() {
    // AC-CLI-23, AC-CLI-24: `not_an_agent` for a shell, `target_blocked` for a blocked agent.
    let inst = driven();
    let (a, ctl) = agent_in(&inst, "claude", "a");
    inst.project();
    let shell = ok(&inst, &["terminal", "new"])["id"].as_str().unwrap().to_owned();
    for args in [
        ["agent", "send", &shell, "hi"],
        ["agent", "output", &shell, "--lines=3"],
    ] {
        inst.cli().args(args).run().assert_err("not_an_agent");
    }
    inst.cli()
        .args(["agent", "send", "t_00000000", "hi"])
        .run()
        .assert_err("terminal_not_found");
    let out = ok(&inst, &["agent", "output", &a, "--lines", "5"]);
    assert_eq!(out["terminal"], a.as_str());
    assert!(out["cols"].is_u64() && out["text"].is_string(), "{out}");
    let sent = ok(&inst, &["agent", "send", &a, "hello"]);
    assert!(sent["sent"].as_u64().unwrap() >= 6, "{sent}");
    report(&inst, &a, &ctl, &["emit 7501 state=blocked kind=permission"], "blocked");
    inst.cli()
        .args(["agent", "send", &a, "yes"])
        .run()
        .assert_err("target_blocked");
    ok(&inst, &["agent", "send", &a, "yes", "--force"]);
}

#[test]
fn wait_turn_end_reasons() {
    // AC-CLI-28: each transition ends the wait with its reason within 1 s; only a result moves `completion_gen`.
    let inst = driven();
    let cases: [(&[&str], &str, bool); 5] = [
        (&["emit 7501 state=working", "emit 7501 state=done"], "done", true),
        (&["emit 7501 state=working", "emit 7501 state=error"], "error", true),
        (
            &["emit 7501 state=working", "emit 7501 state=idle"],
            "interrupted",
            false,
        ),
        (
            &["emit 7501 state=working", "emit 7501 state=blocked"],
            "blocked",
            false,
        ),
        (&["emit 7501 state=working", "emit 7501 state=clear"], "cleared", false),
    ];
    for (n, (lines, reason, result)) in cases.into_iter().enumerate() {
        let (t, ctl) = agent_in(&inst, "claude", &format!("w{n}"));
        let mut sent = None;
        let waited = driving(&inst, &["agent", "wait", &t, "--until", "turn-end"], || {
            for line in lines {
                ctl.send(line);
            }
            sent = Some(Instant::now());
        });
        let took = sent.unwrap().elapsed();
        assert!(took < Duration::from_secs(1), "{reason} answered after {took:?}");
        assert_eq!(
            (&waited["terminal"], &waited["reason"], &waited["timed_out"]),
            (&json!(t), &json!(reason), &json!(false)),
            "{waited}"
        );
        let gen_ = waited["completion_gen"].as_u64().unwrap();
        assert_eq!(gen_ > 0, result, "{reason}: {waited}");
    }
    // Process exit while working.
    let (t, ctl) = agent_in(&inst, "claude", "gone");
    report(&inst, &t, &ctl, &["emit 7501 state=working"], "working");
    let waited = driving(&inst, &["agent", "wait", &t, "--until", "turn-end"], || {
        ctl.send("exit 0");
    });
    assert_eq!(waited["reason"], "exited", "{waited}");
    assert_eq!(waited["timed_out"], false);
    // An agent that already exited answers at once.
    let waited = ok(&inst, &["agent", "wait", &t, "--until", "turn-end"]);
    assert_eq!(
        (&waited["reason"], &waited["timed_out"]),
        (&json!("exited"), &json!(false))
    );
}

#[test]
fn wait_turn_end_ignores_non_results() {
    // AC-CLI-29: a repeated `working`, a child-id report, a `msg`-only change and `blocked → working` leave the
    // waiter pending until its timeout (test clock), which passes only once the daemon took them.
    let inst = driven();
    let clock = inst.clock();
    let (a, ctl_a) = agent_in(&inst, "claude", "a");
    let (b, ctl_b) = agent_in(&inst, "claude", "b");
    report(&inst, &a, &ctl_a, &["emit 7501 state=working"], "working");
    report(&inst, &b, &ctl_b, &["emit 7501 state=blocked kind=question"], "blocked");
    for (t, ctl, lines, last) in [
        (
            &a,
            &ctl_a,
            &[
                "emit 7501 state=working",
                "emit 7501 state=done id=sub1",
                "emit 7501 state=working msg=thinking",
            ][..],
            "thinking",
        ),
        (
            &b,
            &ctl_b,
            &["emit 7501 state=working", "emit 7501 state=working msg=again"][..],
            "again",
        ),
    ] {
        let waited = driving(
            &inst,
            &["agent", "wait", t, "--until", "turn-end", "--timeout", "10"],
            || {
                for line in lines {
                    ctl.send(line);
                }
                shows_msg(&inst, t, last);
                clock.advance(Duration::from_secs(11));
            },
        );
        assert_eq!(waited["timed_out"], true, "{waited}");
        assert!(waited.get("reason").is_none(), "{waited}");
        assert_eq!(waited["completion_gen"], 0, "{waited}");
    }
}

#[test]
fn wait_ignores_an_earlier_interrupt_or_clear() {
    // AC-CLI-29: the record still names the interrupt (or clear) of an earlier turn; a later `msg`-only report is
    // no new one, and the waiter stays pending until its timeout.
    let inst = driven();
    let clock = inst.clock();
    let (a, ctl_a) = agent_in(&inst, "claude", "a");
    let (b, ctl_b) = agent_in(&inst, "claude", "b");
    report(&inst, &a, &ctl_a, &["emit 7501 state=working"], "working");
    report(&inst, &a, &ctl_a, &["emit 7501 state=idle"], "idle");
    report(&inst, &b, &ctl_b, &["emit 7501 state=working"], "working");
    ctl_b.send("emit 7501 state=clear msg=first");
    shows_msg(&inst, &b, "first");
    for (t, ctl, line, msg) in [
        (&a, &ctl_a, "emit 7501 state=idle msg=later", "later"),
        (&b, &ctl_b, "emit 7501 state=clear msg=again", "again"),
    ] {
        let waited = driving(
            &inst,
            &["agent", "wait", t, "--until", "turn-end", "--timeout", "10"],
            || {
                ctl.send(line);
                shows_msg(&inst, t, msg);
                clock.advance(Duration::from_secs(11));
            },
        );
        assert_eq!(
            (&waited["timed_out"], waited.get("reason")),
            (&json!(true), None),
            "{waited}"
        );
    }
}

/// Starts `agent wait <t>` on a thread, held (`agent.wait`) once it watches; returns the call.
fn held_wait(inst: &Instance, t: &str) -> thread::JoinHandle<CliOutput> {
    let cli = inst.cli().args(["agent", "wait", t, "--until", "turn-end"]);
    let call = thread::spawn(move || cli.run());
    wait_for("the waiter at its hold", PATIENCE, || {
        inst.core_log()
            .contains("test hold: agent.wait waits for its release")
            .then_some(())
    });
    call
}

/// Releases the held waiter, then passes its timeout: a waiter that missed what happened while held times out.
fn release(inst: &Instance, call: thread::JoinHandle<CliOutput>) -> Value {
    let mut conn = RawConn::connect(inst.socket()).unwrap();
    let released = conn.call("test.release", json!({"point": "agent.wait"})).unwrap();
    assert!(
        matches!(&released, Reply::Ok(v) if v["released"] == true),
        "{released:?}"
    );
    inst.clock().advance(Duration::from_secs(111));
    call.join().unwrap().assert_ok().clone()
}

#[test]
fn wait_catches_a_spell_over_before_it_looks() {
    // AC-CLI-28: `working → blocked → working` while the waiter is not looking still ends its wait `blocked`.
    let inst = driven_holding(Some("agent.wait"));
    let (t, ctl) = agent_in(&inst, "claude", "a");
    report(&inst, &t, &ctl, &["emit 7501 state=working"], "working");
    let call = held_wait(&inst, &t);
    report(&inst, &t, &ctl, &["emit 7501 state=blocked kind=permission"], "blocked");
    report(&inst, &t, &ctl, &["emit 7501 state=working"], "working");
    let waited = release(&inst, call);
    assert_eq!(
        (
            &waited["terminal"],
            &waited["reason"],
            &waited["state"],
            &waited["timed_out"]
        ),
        (&json!(t), &json!("blocked"), &json!("blocked"), &json!(false)),
        "{waited}"
    );
}

#[test]
fn wait_catches_an_exit_resumed_before_it_looks() {
    // AC-CLI-28: the program ended (a user stop) and was resumed under the same id while the waiter was not
    // looking: its wait ends `exited`.
    let inst = driven_holding(Some("agent.wait"));
    let (t, _ctl) = agent_in(&inst, "claude", "a");
    let call = held_wait(&inst, &t);
    let mut conn = RawConn::connect(inst.socket()).unwrap();
    let stopped = conn.call("terminal.kill", json!({"id": t})).unwrap();
    assert!(matches!(stopped, Reply::Ok(_)), "{stopped:?}");
    wait_for("the stop", PATIENCE, || {
        (row(&inst, &t)["running"] == false).then_some(())
    });
    ok(&inst, &["agent", "resume", &t]);
    wait_for("the resume", PATIENCE, || {
        (row(&inst, &t)["running"] == true).then_some(())
    });
    let waited = release(&inst, call);
    assert_eq!(
        (&waited["terminal"], &waited["reason"], &waited["timed_out"]),
        (&json!(t), &json!("exited"), &json!(false)),
        "{waited}"
    );
}

#[test]
fn wait_dropped_when_its_client_leaves() {
    // A caller that went away (Ctrl-C, a killed Bash tool call) takes its waiter with it at once, not at its timeout.
    let inst = driven();
    let (t, ctl) = agent_in(&inst, "claude", "a");
    report(&inst, &t, &ctl, &["emit 7501 state=working"], "working");
    let before = watching(&inst);
    let mut conn = RawConn::connect_as(inst.socket(), "cli").unwrap();
    let params = json!({"ids": [t], "until": "turn-end", "timeout_s": 600});
    conn.send("agent.wait", params).unwrap();
    wait_for("the waiter watching", PATIENCE, || {
        (watching(&inst) > before).then_some(())
    });
    drop(conn);
    wait_for("the waiter dropped", PATIENCE, || {
        inst.core_log()
            .contains("agent wait dropped: its client left")
            .then_some(())
    });
}

#[test]
fn wait_timeout_and_first_match() {
    // AC-CLI-31.
    let inst = driven();
    let clock = inst.clock();
    let (a, ctl_a) = agent_in(&inst, "claude", "a");
    let (b, ctl_b) = agent_in(&inst, "claude", "b");
    report(&inst, &a, &ctl_a, &["emit 7501 state=working"], "working");
    report(&inst, &b, &ctl_b, &["emit 7501 state=working"], "working");
    // The default timeout is 110 s: not one second earlier.
    let waited = driving(&inst, &["agent", "wait", &a, &b, "--until", "turn-end"], || {
        clock.advance(Duration::from_secs(109));
        ctl_a.send("emit 7501 state=working msg=still");
        shows_msg(&inst, &a, "still");
        clock.advance(Duration::from_secs(1));
    });
    assert_eq!(
        (
            &waited["terminal"],
            &waited["state"],
            &waited["msg"],
            &waited["timed_out"]
        ),
        (&json!(a), &json!("working"), &json!("still"), &json!(true)),
        "{waited}"
    );
    // The first of several to match names itself.
    let waited = driving(&inst, &["agent", "wait", &a, &b, "--until", "turn-end"], || {
        ctl_b.send("emit 7501 state=done");
        ctl_b.send("emit 7501 state=working");
    });
    assert_eq!(
        (&waited["terminal"], &waited["reason"], &waited["timed_out"]),
        (&json!(b), &json!("done"), &json!(false)),
        "{waited}"
    );
    inst.cli()
        .args(["agent", "wait", &a, "t_00000000", "--until", "turn-end"])
        .run()
        .assert_err("terminal_not_found");
    inst.project();
    let shell = ok(&inst, &["terminal", "new"])["id"].as_str().unwrap().to_owned();
    inst.cli()
        .args(["agent", "wait", &shell, "--until", "turn-end"])
        .run()
        .assert_err("not_an_agent");
}
