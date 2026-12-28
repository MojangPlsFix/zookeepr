//! The user's keys in the composers of the agents, as the real programs answered them (`fixtures/composers`, each with
//! the version it was recorded from): a message goes in where nothing of his is left, and waits where something is.

use serde_json::json;
use zookeepr_testkit::composer::Recording;
use zookeepr_testkit::{Instance, TestApp};

use crate::rig::*;

/// A core with `agent` running `script` on the screen of `recorded`, and the user's app.
fn agent(agent: &str, script: &str, recorded: &Recording) -> (Instance, String, TestApp, u32) {
    let inst = Instance::builder()
        .virtual_clock()
        .bootstrap_env("ZOOKEEPR_LOG", "info,zookeepr::ipc::term_waits=debug")
        .fake_harnesses(&[agent])
        .build();
    inst.fake().plan("[default]\nscript = \"composer.zkfake\"\n");
    inst.fake()
        .script("composer.json", &serde_json::to_string(recorded).unwrap());
    inst.fake().script("composer.zkfake", script);
    inst.start_daemon_direct();
    let cwd = inst.project().display().to_string();
    let spawned = ok(&inst, &["agent", "spawn", agent, "--cwd", &cwd]);
    let t = spawned["terminal"]["id"].as_str().unwrap().to_owned();
    let (mut app, stream) = user(&inst, &t);
    app.resize(stream, 1, recorded.cols, recorded.rows);
    (inst, t, app, stream)
}

/// Plays the recording of `name`, whose turns are reported as `app_name`, and sends a message at the end of each case.
fn plays(name: &str, app_name: &str, recording: &str) {
    let recorded = Recording::parse(recording).unwrap();
    let script = format!("composer composer.json {app_name}\nwait ctl\n");
    let (inst, t, mut app, stream) = agent(name, &script, &recorded);
    let t = t.as_str();
    for (n, case) in recorded.cases.iter().enumerate() {
        let what = format!("{}, {}", recorded.version, case.name);
        eprintln!("{what}");
        shows(&inst, t, &Recording::marker(n, 0));
        for (step, (keys, _)) in case.steps.iter().enumerate() {
            app.input(stream, keys.as_bytes());
            shows(&inst, t, &Recording::marker(n, step + 1));
        }
        leave_alone(&inst);
        let message = format!("MSG-{n}");
        let send = ["agent", "send", t, &message];
        let sent = if case.text {
            let call = waiting(&inst, &send, HELD);
            assert!(!screen(&inst, t).contains(&message), "{what}: {}", screen(&inst, t));
            // He says there is nothing of his.
            app.ok("terminal.line_empty", json!({"id": t}));
            call.join().unwrap()["result"].clone()
        } else {
            ok(&inst, &send)
        };
        assert!(sent["sent"].is_u64(), "{what}: {sent}");
        if !case.text {
            assert_eq!(sent["taken"], true, "{what}: {sent}");
        }
    }
}

/// An agent that shows the message and does nothing with Enter did not take it: whoever sent it must hear that.
#[cfg(target_os = "linux")]
#[test]
fn a_message_that_stays_in_the_composer_was_not_taken() {
    let recorded = Recording::parse(include_str!("../fixtures/composers/claude.json")).unwrap();
    let empty = String::from_utf8(recorded.empty()).unwrap().replace('\x1b', "\\e");
    // Its terminal shows what is typed, and nobody reads it.
    let script = format!("emit raw \"{empty}\"\nwait ctl\n");
    let (inst, t, _app, _) = agent("claude", &script, &recorded);
    shows(&inst, &t, "❯");
    let out = answer(&inst, &["agent", "send", &t, "hello"]);
    assert_eq!(out["error"]["code"], "not_taken", "{out}: {}", screen(&inst, &t));
    assert!(screen(&inst, &t).contains("hello"));
}

#[test]
fn a_message_waits_for_text_in_claudes_composer() {
    plays(
        "claude",
        "claude-code",
        include_str!("../fixtures/composers/claude.json"),
    );
}

#[test]
fn a_message_waits_for_text_in_codexs_composer() {
    plays("codex", "codex", include_str!("../fixtures/composers/codex.json"));
}

#[test]
fn a_message_waits_for_text_in_omps_composer() {
    plays("omp", "omp", include_str!("../fixtures/composers/omp.json"));
}

#[test]
fn a_message_waits_for_text_in_pis_composer() {
    plays("pi", "pi", include_str!("../fixtures/composers/pi.json"));
}

#[test]
fn a_message_waits_for_text_in_opencodes_composer() {
    plays(
        "opencode",
        "opencode",
        include_str!("../fixtures/composers/opencode.json"),
    );
}
