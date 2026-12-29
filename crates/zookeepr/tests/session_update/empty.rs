//! An agent nobody has written to yet has no session to come back to (AC-AGENT-54): it ends with the others and a new, empty
//! one takes its place, unless it got its first message by then. The fake Claude Code keeps a transcript from its start
//! on, which a test removes: the real one writes it with the first message.

use std::path::PathBuf;

use zookeepr_testkit::fake_harness::{claude_transcript, launch_argv};
use zookeepr_testkit::wire::RawConn;

use super::*;

const CLAUDE: &str = "claude";

/// A core whose Claude Code (2.1.356, and 2.1.360 is published) has an updater that runs `updater`.
fn claude(updater: &str, set: impl Fn(InstanceBuilder) -> InstanceBuilder) -> Instance {
    let inst = set(Instance::builder().fake_harnesses(&[CLAUDE])).build();
    inst.fake().plan(
        "[[launch]]\nharness = \"claude\"\nargv = [\"update\"]\nscript = \"up.zkfake\"\n\
         [default]\nscript = \"agent.zkfake\"\n[claude]\nversion = \"2.1.356\"\n",
    );
    inst.fake().script("up.zkfake", updater);
    // As the real one in a new folder: it asks whether to trust it, then it rests.
    let agent =
        "emit 7501 state=blocked app=claude-code kind=permission\nemit 7501 state=idle app=claude-code\nwait ctl\n";
    inst.fake().script("agent.zkfake", agent);
    let latest = "https://downloads.claude.ai/claude-code-releases/latest";
    http_script(&inst, &json!({ "published": { latest: [{"body": "2.1.360\n"}] } }));
    inst.start_daemon_direct();
    inst.add_folder(&inst.path("src/w"));
    ok(&inst, &["agent", "update"]);
    inst
}

/// An idle Claude Code in a tab of its own, started with flags of the user's.
struct Tab {
    terminal: String,
    session: String,
    transcript: PathBuf,
}

/// Starts one that nobody writes to.
fn unwritten(inst: &Instance) -> Tab {
    let dir = inst.path("src/w");
    let cwd = dir.to_string_lossy().into_owned();
    let spawned = ok(
        inst,
        &["agent", "spawn", CLAUDE, "--cwd", &cwd, "--", "--model", "opus"],
    );
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    let (terminal, session) = (text(&spawned["terminal"]["id"]), text(&spawned["session_id"]));
    let transcript = claude_transcript(&inst.path("providers/claude"), &dir, &session);
    wait_for("the transcript", PATIENCE, || transcript.is_file().then_some(()));
    idle(inst, &[(terminal.clone(), session.clone())]);
    std::fs::remove_file(&transcript).unwrap();
    Tab {
        terminal,
        session,
        transcript,
    }
}

/// The launches in `terminal`, in order.
fn launches(inst: &Instance, terminal: &str) -> Vec<Value> {
    let all = inst.fake().launches().into_iter();
    all.filter(|launch| launch["env"]["ZOOKEEPR_TERMINAL_ID"] == terminal)
        .collect()
}

/// The agent in `terminal` says `line`.
fn says(inst: &Instance, terminal: &str, line: &str) {
    let pid = launches(inst, terminal).pop().unwrap()["pid"].as_u64().unwrap();
    inst.fake().ctl(pid).send(line);
}

fn state(inst: &Instance, terminal: &str, state: &str) {
    says(inst, terminal, &format!("emit 7501 state={state} app=claude-code"));
    wait_for(state, PATIENCE, || {
        let list = ok(inst, &["agent", "list"]);
        let mut rows = list.as_array().unwrap().iter();
        rows.any(|row| row["terminal"] == terminal && row["word"] == state)
            .then_some(())
    });
}

/// What the page is told of the agent in `terminal`.
fn told_of(inst: &Instance, terminal: &str) -> Value {
    let rows = ok(inst, &["agent", "update"]);
    let mut running = rows["harnesses"][0]["running"].as_array().unwrap().iter();
    running.find(|at| at["terminal"] == terminal).expect("it runs").clone()
}

/// The second launch in the tab of `tab`: a new session, in its folder and with its flags.
#[track_caller]
fn starts_empty(inst: &Instance, tab: &Tab) {
    let new = wait_for("the new agent", PATIENCE, || {
        launches(inst, &tab.terminal).get(1).cloned()
    });
    assert_ne!(new["session"], tab.session.as_str());
    let session = new["session"].as_str().unwrap();
    assert_eq!(launch_argv(&new), ["--session-id", session, "--model", "opus"]);
    assert_eq!(new["cwd"], launches(inst, &tab.terminal)[0]["cwd"]);
    wait_for("the terminals", PATIENCE, || {
        states(inst).iter().all(|state| state == "running").then_some(())
    });
    assert_eq!(launches(inst, &tab.terminal).len(), 2, "started twice");
}

#[test]
fn a_tab_nobody_wrote_to_starts_empty_after_the_update() {
    let inst = claude("version 2.1.360\n", |builder| builder);
    let mut app = app(&inst, Some("ask"));
    let (used, new) = (unwritten(&inst), unwritten(&inst));
    std::fs::write(&used.transcript, "{}\n").unwrap();
    let (first, second) = (told_of(&inst, &used.terminal), told_of(&inst, &new.terminal));
    assert_eq!((&first["returns"], &first["empty"]), (&json!(true), &Value::Null));
    assert_eq!((&second["returns"], &second["empty"]), (&Value::Null, &json!(true)));

    say(&mut app, CLAUDE, "start", &json!(0));
    starts_empty(&inst, &new);
    let back = wait_for("the session back", PATIENCE, || {
        launches(&inst, &used.terminal).get(1).cloned()
    });
    assert_eq!(
        (&back["mode"], &back["session"]),
        (&json!("resume"), &json!(used.session))
    );
    assert_eq!(updaters(&inst).len(), 1);
    assert!(told(&mut app).is_empty());

    // Nobody has written to the new one either.
    let session = launches(&inst, &new.terminal)[1]["session"]
        .as_str()
        .unwrap()
        .to_owned();
    idle(&inst, &[(new.terminal.clone(), String::new())]);
    let transcript = claude_transcript(&inst.path("providers/claude"), &inst.path("src/w"), &session);
    std::fs::remove_file(transcript).unwrap();
    assert_eq!(told_of(&inst, &new.terminal)["empty"], true);
}

/// Its first message comes between the click and its end, and its session is written a moment after it began to work: it is
/// waited for and comes back with that session.
#[test]
fn a_first_message_after_the_click_is_not_lost() {
    let inst = claude("version 2.1.360\n", |builder| {
        builder
            .virtual_clock()
            .bootstrap_env("ZOOKEEPR_TEST_HOLD", "agent.session_ready")
    });
    let tab = unwritten(&inst);
    inst.clock().advance(Duration::from_secs(60));
    let mut app = app(&inst, Some("ask"));
    say(&mut app, CLAUDE, "start", &json!(0));
    wait_for("the first end", PATIENCE, || {
        inst.core_log().contains("agent.session_ready waits").then_some(())
    });
    state(&inst, &tab.terminal, "working");
    let mut conn = RawConn::connect(inst.socket()).unwrap();
    conn.call("test.release", json!({"point": "agent.session_ready"}))
        .unwrap();
    let waits = waits_for_someone(&mut app);
    assert_eq!(waits["waiting_for"][0]["terminal"], tab.terminal.as_str());
    assert_eq!((states(&inst), updaters(&inst).len()), (vec![json!("running")], 0));

    std::fs::write(&tab.transcript, "{}\n").unwrap();
    state(&inst, &tab.terminal, "done");
    let back = wait_for("the session back", PATIENCE, || {
        inst.clock().advance(Duration::from_secs(1));
        launches(&inst, &tab.terminal).get(1).cloned()
    });
    assert_eq!(
        (&back["mode"], &back["session"]),
        (&json!("resume"), &json!(tab.session))
    );
    assert_eq!((updaters(&inst).len(), launches(&inst, &tab.terminal).len()), (1, 2));
}

/// A core killed once the tab was told to end, and one killed while the updater runs: the next one starts it, empty, once.
#[test]
fn a_core_killed_after_it_ended_an_unwritten_tab_starts_it_once() {
    for hold in [true, false] {
        let inst = claude(WAITS, |builder| {
            if hold {
                builder.bootstrap_env("ZOOKEEPR_TEST_HOLD", "agent.session_update")
            } else {
                builder
            }
        });
        let mut asks = app(&inst, Some("ask"));
        let tab = unwritten(&inst);
        say(&mut asks, CLAUDE, "start", &json!(0));
        if hold {
            wait_for("the ended tab", PATIENCE, || {
                inst.core_log().contains("agent.session_update waits").then_some(())
            });
        } else {
            updater(&inst, 0);
        }
        assert_eq!(states(&inst), ["pending"]);
        drop(asks);
        crash(&inst);
        let mut app = app(&inst, Some("ask"));
        if !hold && cfg!(unix) {
            phase(&mut app, "updating");
            assert_eq!(launches(&inst, &tab.terminal).len(), 1, "started beside the updater");
            go_on(&inst, &updaters(&inst)[0]);
        } else {
            let asked = phase(&mut app, "asking");
            say(&mut app, CLAUDE, "resume", &asked["round"]);
        }
        starts_empty(&inst, &tab);
    }
}

/// Where zookeepr cannot be sure, nothing ends: the agent has worked although its transcript is not there, was started with a
/// prompt, or shows another session than the one it was started with, which has no transcript.
#[test]
fn a_tab_that_may_have_been_used_is_never_ended() {
    let inst = claude("version 2.1.360\n", |builder| builder);
    TestApp::connect(&inst).set_up_agents();
    let mut app = app(&inst, Some("ask"));
    let unsure = |app: &mut TestApp, terminal: &str| {
        let at = told_of(&inst, terminal);
        assert_eq!((&at["returns"], &at["empty"]), (&Value::Null, &Value::Null), "{at}");
        say(app, CLAUDE, "start", &json!(0));
        let failed = phase(app, "failed");
        let message = failed["error"]["message"].as_str().unwrap();
        assert!(message.ends_with("has no session to come back to"), "{message}");
        say(app, CLAUDE, "read", &failed["round"]);
        assert!(updaters(&inst).is_empty() && states(&inst).iter().all(|state| state == "running"));
        ok(&inst, &["terminal", "close", terminal, "--force"]);
    };
    let worked = unwritten(&inst);
    assert_eq!(told_of(&inst, &worked.terminal)["empty"], true);
    for word in ["working", "idle"] {
        state(&inst, &worked.terminal, word);
    }
    unsure(&mut app, &worked.terminal);

    let elsewhere = unwritten(&inst);
    let other = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f";
    says(&inst, &elsewhere.terminal, &format!("session hook {other} clear"));
    wait_for("the other session", PATIENCE, || {
        (told_of(&inst, &elsewhere.terminal)["returns"] == true).then_some(())
    });
    let shown = claude_transcript(&inst.path("providers/claude"), &inst.path("src/w"), other);
    std::fs::remove_file(shown).unwrap();
    unsure(&mut app, &elsewhere.terminal);

    let dir = inst.path("src/w");
    let cwd = dir.to_string_lossy().into_owned();
    let prompted = ok(&inst, &["agent", "spawn", CLAUDE, "--cwd", &cwd, "--prompt", "fix it"]);
    let session = prompted["session_id"].as_str().unwrap();
    let transcript = claude_transcript(&inst.path("providers/claude"), &dir, session);
    let prompted = prompted["terminal"]["id"].as_str().unwrap();
    idle(&inst, &[(prompted.to_owned(), String::new())]);
    std::fs::remove_file(transcript).unwrap();
    unsure(&mut app, prompted);
}

/// A tab that shows another session than the one it was started with gets that one back (AC-RESUME-40), with its options
/// (AC-RESUME-47).
#[test]
fn a_tab_that_was_cleared_comes_back_with_what_it_shows() {
    let inst = claude("version 2.1.360\n", |builder| builder);
    TestApp::connect(&inst).set_up_agents();
    let mut app = app(&inst, Some("ask"));
    let tab = unwritten(&inst);
    let shown = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f";
    says(&inst, &tab.terminal, &format!("session hook {shown} clear"));
    wait_for("the other session", PATIENCE, || {
        (told_of(&inst, &tab.terminal)["returns"] == true).then_some(())
    });
    say(&mut app, CLAUDE, "start", &json!(0));
    let back = wait_for("the session back", PATIENCE, || {
        launches(&inst, &tab.terminal).get(1).cloned()
    });
    assert_eq!(launch_argv(&back), ["--resume", shown, "--model", "opus"]);
    assert_eq!(updaters(&inst).len(), 1);
}
