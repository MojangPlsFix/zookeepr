//! The user's keys in the composers of the agents, as the real programs answered them (`fixtures/composers`, each with
//! the version it was recorded from): a message goes in where nothing of his is left, and waits where something is.

use serde_json::json;
#[cfg(target_os = "linux")]
use zookeepr_testkit::composer::Case;
use zookeepr_testkit::composer::Recording;
use zookeepr_testkit::{Instance, TestApp};
#[cfg(target_os = "linux")]
use zookeepr_testkit::{PATIENCE, wait_for};

use crate::random::{Random, walk};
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

/// Plays the recording of `name`, whose turns are reported as `app_name`, and sends a message at the end of each case, or
/// behind any step of it that `early` picks.
fn plays(name: &str, app_name: &str, recorded: &Recording, what: &str, mut early: impl FnMut() -> bool) {
    let script = format!("composer composer.json {app_name}\nwait ctl\n");
    let (inst, t, mut app, stream) = agent(name, &script, recorded);
    let t = t.as_str();
    for (n, case) in recorded.cases.iter().enumerate() {
        let what = format!("{what}, {}", case.name);
        eprintln!("{what}");
        shows(&inst, t, &Recording::marker(n, 0));
        let message = format!("MSG-{n}");
        let send = ["agent", "send", t, &message];
        let mut call = None;
        for (step, (keys, _)) in case.steps.iter().enumerate() {
            app.input(stream, keys.as_bytes());
            shows(&inst, t, &Recording::marker(n, step + 1));
            if call.is_none() && !recorded.is_empty(n, step + 1) && early() {
                call = Some(waiting(&inst, &send, HELD));
            }
        }
        leave_alone(&inst);
        let sent = if case.text {
            let call = call.unwrap_or_else(|| waiting(&inst, &send, HELD));
            assert!(
                !call.is_finished() && !screen(&inst, t).contains(&message),
                "{what}: {}",
                screen(&inst, t)
            );
            // He says there is nothing of his.
            app.ok("terminal.line_empty", json!({"id": t}));
            call.join().unwrap()
        } else {
            let send_now = || inst.cli().args(send).run().envelope.unwrap();
            call.map_or_else(send_now, |call| call.join().unwrap())
        };
        let shown = screen(&inst, t);
        assert!(sent["result"]["sent"].is_u64(), "{what}: {sent}: {shown}");
        if !case.text {
            assert_eq!(sent["result"]["taken"], true, "{what}: {sent}: {shown}");
        }
    }
}

fn play(name: &str, app_name: &str, recording: &str) {
    let recorded = Recording::parse(recording).unwrap();
    plays(name, app_name, &recorded, &recorded.version, || false);
}

/// [`random::walk`]s through the recording.
fn play_randomly(name: &str, app_name: &str, recording: &str) {
    const WALKS: usize = 24;
    let recorded = Recording::parse(recording).unwrap();
    let (mut random, what) = Random::of(&format!("random drafts in {}", recorded.version));
    let cases = (0..WALKS).map(|_| walk(&recorded, &mut random)).collect();
    plays(name, app_name, &Recording { cases, ..recorded }, &what, || {
        random.below(3) == 0
    });
}

/// An agent that shows the message and does nothing with Enter did not take it: whoever sent it must hear that. Where
/// something else took the composer's place, nobody can say.
#[cfg(target_os = "linux")]
#[test]
fn a_message_that_stays_in_the_composer_was_not_taken() {
    let recorded = Recording::parse(include_str!("../fixtures/composers/claude.json")).unwrap();
    let empty = String::from_utf8(recorded.empty()).unwrap().replace('\x1b', "\\e");
    for (after, error) in [
        (format!("{empty}hello\\e7\\e[1;1Hdrawn\\e8"), Some("not_taken")),
        ("\\e[2JUpdating…\\r\\ndrawn".to_owned(), None),
    ] {
        // Its terminal shows what is typed, and nobody reads it.
        let turn = "emit 7501 state=working app=claude-code\nemit 7501 state=done app=claude-code\n";
        let script = format!("{turn}emit raw \"{empty}\"\nwait ctl\nemit raw \"{after}\"\nwait ctl\n");
        let (inst, t, _app, _) = agent("claude", &script, &recorded);
        shows(&inst, &t, "❯");
        let cli = inst.cli().args(["agent", "send", &t, "hello"]);
        let call = std::thread::spawn(move || cli.run().envelope.unwrap());
        shows(&inst, &t, "hello");
        // The Enter comes a moment behind the text, and its echo leaves the row: only then is all of the message there. Behind
        // what the program draws next it would move the cursor out of the composer, and nobody could say what stands in it.
        wait_for("the echo of the Enter", PATIENCE, || {
            let read = ok(&inst, &["terminal", "read", &t]);
            let rows = read["text"].as_str()?.lines();
            let text = rows.enumerate().find(|(_, row)| row.contains("hello"))?.0;
            (read["cursor"][1].as_u64()? > text as u64).then_some(())
        });
        inst.fake()
            .ctl(inst.fake().launches()[0]["pid"].as_u64().unwrap())
            .next();
        shows(&inst, &t, "drawn");
        advance(&inst, 3_000);
        let out = call.join().unwrap();
        assert_eq!(out["error"]["code"].as_str(), error, "{out}: {}", screen(&inst, &t));
        assert_eq!(out["result"]["taken"], json!(null), "{out}");
    }
}

/// An agent that zookeepr took for started shows the message in its input and has not taken it: the next one goes in all the same,
/// also when the first came by keys. Nobody else typed there.
#[cfg(target_os = "linux")]
#[test]
fn a_message_that_came_too_early_holds_no_other() {
    let recorded = Recording::parse(include_str!("../fixtures/composers/claude.json")).unwrap();
    let empty = String::from_utf8(recorded.empty()).unwrap().replace('\x1b', "\\e");
    for by_keys in [false, true] {
        let script = format!(
            "emit raw \"\\e[?2004h\"\nprint starting\nwait ctl\nemit raw \"{empty}early\\e7\\e[1;1Hdrawn\\e8\"\nwait ctl\n"
        );
        let (inst, t, _app, _) = agent("claude", &script, &recorded);
        shows(&inst, &t, "starting");
        let first = if by_keys {
            ["terminal", "send", &t, "early", "--no-enter"].to_vec()
        } else {
            ["agent", "send", &t, "early"].to_vec()
        };
        let first = waiting(&inst, &first, HELD);
        // It has been still for so long that it asks nothing.
        advance(&inst, 5_000);
        assert!(first.join().unwrap()["result"]["sent"].is_u64());
        if by_keys {
            ok(&inst, &["terminal", "send-key", &t, "enter"]);
        }
        inst.fake()
            .ctl(inst.fake().launches()[0]["pid"].as_u64().unwrap())
            .next();
        shows(&inst, &t, "drawn");
        let sent = ok(&inst, &["agent", "send", &t, "next"]);
        assert!(sent["sent"].is_u64(), "by keys {by_keys}: {sent}");
        shows(&inst, &t, "next");
    }
}

/// The first question of an agent, as whether it may trust the folder, is the user's: Enter behind a message would pick its
/// answer. Copilot says that it is idle there. Nor does a message go in before the agent has drawn anything.
#[cfg(target_os = "linux")]
#[test]
fn a_message_answers_no_question_of_a_starting_agent() {
    let recorded = Recording::parse(include_str!("../fixtures/composers/copilot.json")).unwrap();
    let raw = |text: &str| text.replace('\x1b', "\\e").replace('"', "\\x22");
    let empty = raw(&String::from_utf8(recorded.empty()).unwrap());
    let questions: serde_json::Value = serde_json::from_str(include_str!("../fixtures/questions.json")).unwrap();
    let question = raw(questions["GitHub Copilot CLI 1.0.129, 64 columns"]["screen"]
        .as_str()
        .unwrap());
    let script = format!(
        "emit 7501 state=idle app=copilot\nprint Loading\nwait ctl\nemit raw \"\\e[2J{question}\"\nwait ctl\nemit raw \
         \"\\e[2J{empty}\"\nwait ctl\n"
    );
    let (inst, t, _app, _) = agent("copilot", &script, &recorded);
    shows(&inst, &t, "Loading");
    let next = || {
        // The core may have asked it for its version before.
        let pid = inst.fake().launches().last().unwrap()["pid"].as_u64().unwrap();
        inst.fake().ctl(pid).next();
    };
    let early = waiting(&inst, &["agent", "send", &t, "MSG"], HELD);
    next();
    shows(&inst, &t, "Do you trust");
    let early = early.join().unwrap();
    for refused in [
        early,
        inst.cli().args(["agent", "send", &t, "MSG"]).run().envelope.unwrap(),
    ] {
        assert_eq!(refused["error"]["code"], "busy", "{refused}");
        assert!(
            refused["error"]["message"].as_str().unwrap().contains("asks the user"),
            "{refused}"
        );
    }
    next();
    shows(&inst, &t, "Interactive");
    assert!(!screen(&inst, &t).contains("MSG"));
    answer(&inst, &["agent", "send", &t, "MSG"]);
    shows(&inst, &t, "MSG");
}

/// Codex shows its composer and asks 50 ms later, on a loaded machine seconds later: no part of a message goes in then, and
/// its sender hears how far it came. With `--force` too.
#[cfg(target_os = "linux")]
#[test]
fn a_question_behind_the_first_composer_gets_no_key() {
    let recorded = Recording::parse(include_str!("../fixtures/composers/codex.json")).unwrap();
    let raw = |text: &str| text.replace('\x1b', "\\e").replace('"', "\\x22");
    let empty = raw(&String::from_utf8(recorded.empty()).unwrap());
    let questions: serde_json::Value = serde_json::from_str(include_str!("../fixtures/questions.json")).unwrap();
    let question = raw(questions["Codex 0.180.0, 64 columns"]["screen"].as_str().unwrap());
    let asks = format!("emit raw \"\\e[2J{question}\"\nwait input \\r\nprint ENTERED\nwait ctl\n");
    for force in [false, true] {
        let args = |t: &str| {
            let args = ["agent", "send", t, "MSG", "--force"].map(str::to_owned);
            args[..if force { 5 } else { 4 }].to_vec()
        };
        let sends = |inst: &Instance, t: &str| {
            let args = args(t);
            waiting(inst, &args.iter().map(String::as_str).collect::<Vec<_>>(), HELD)
        };
        for after_ms in [50, 800] {
            let script = format!("emit raw \"{empty}\"\nwait ctl\n{asks}");
            let (inst, t, _app, _) = agent("codex", &script, &recorded);
            shows(&inst, &t, "›");
            let call = sends(&inst, &t);
            advance(&inst, after_ms);
            // The core may have asked it for its options before.
            let pid = inst.fake().launches().last().unwrap()["pid"].as_u64().unwrap();
            inst.fake().ctl(pid).next();
            let out = call.join().unwrap();
            assert_eq!(out["error"]["code"], "busy", "{after_ms} ms, force {force}: {out}");
            assert!(!screen(&inst, &t).contains("ENTERED"));
        }
        // It comes between the text and its Enter.
        let script = format!("emit raw \"{empty}\"\nwait input MSG\n{asks}");
        let (inst, t, _app, _) = agent("codex", &script, &recorded);
        shows(&inst, &t, "›");
        let call = sends(&inst, &t);
        stood(&inst);
        let out = call.join().unwrap();
        assert_eq!(out["error"]["code"], "not_taken", "force {force}: {out}");
        assert!(
            out["error"]["message"].as_str().unwrap().contains("not sent off"),
            "{out}"
        );
        assert!(!screen(&inst, &t).contains("ENTERED"));
        // It comes behind the Enter: Codex has the text back in its composer after it.
        let script = format!("emit raw \"{empty}\"\nwait input MSG\nwait input \\r\nprint GONE\nwait ctl\n{asks}");
        let (inst, t, _app, _) = agent("codex", &script, &recorded);
        shows(&inst, &t, "›");
        let call = sends(&inst, &t);
        stood(&inst);
        shows(&inst, &t, "GONE");
        advance(&inst, 4_000);
        let pid = inst.fake().launches().last().unwrap()["pid"].as_u64().unwrap();
        inst.fake().ctl(pid).next();
        let out = call.join().unwrap();
        assert_eq!(out["error"]["code"], "not_taken", "force {force}: {out}");
        let why = out["error"]["message"].as_str().unwrap();
        assert!(why.contains("may not have taken"), "{out}");
    }
}

/// An agent that no spawn and no report names, typed into a shell or a terminal's own command, is known by its program: its
/// first question gets no message by `terminal send` either. Keys do, which are what answers it.
#[cfg(target_os = "linux")]
#[test]
fn an_agent_that_only_its_program_names_is_guarded_too() {
    let recorded = Recording::parse(include_str!("../fixtures/composers/codex.json")).unwrap();
    let raw = |text: &str| text.replace('\x1b', "\\e").replace('"', "\\x22");
    let empty = raw(&String::from_utf8(recorded.empty()).unwrap());
    let questions: serde_json::Value = serde_json::from_str(include_str!("../fixtures/questions.json")).unwrap();
    let question = raw(questions["Codex 0.180.0, 64 columns"]["screen"].as_str().unwrap());
    let script = format!(
        "emit raw \"\\e[2J{question}\"\nwait input \\r\nemit raw \"\\e[2J{empty}\"\nwait input MSG\nwait input \\r\nemit 7501 state=working app=codex\nprint GOT\nwait ctl\n"
    );
    let inst = Instance::builder()
        .virtual_clock()
        .bootstrap_env("ZOOKEEPR_LOG", "info,zookeepr::ipc::term_waits=debug")
        .fake_harnesses(&["codex"])
        .build();
    inst.fake().plan("[default]\nscript = \"asks.zkfake\"\n");
    inst.fake().script("asks.zkfake", &script);
    inst.start_daemon_direct();
    inst.project();
    let typed = new_terminal(&inst);
    at_prompt(&inst, &typed);
    ok(&inst, &["terminal", "send", &typed, "codex"]);
    // Its process may not be there yet.
    let early = inst.cli().args(["terminal", "send", &typed, "MSG"]).run();
    early.assert_err("busy");
    let own = ok(&inst, &["terminal", "new", "--", "codex"]);
    let own = own["id"].as_str().unwrap().to_owned();
    for t in [typed, own] {
        shows(&inst, &t, "Trust this folder");
        for args in [
            vec!["terminal", "send", &t, "MSG"],
            vec!["terminal", "send", &t, "MSG", "--force"],
        ] {
            let refused = inst.cli().args(args).run().envelope.unwrap();
            assert_eq!(refused["error"]["code"], "busy", "{refused}");
        }
        let shell = inst.cli().args(["terminal", "send", &t, "!touch x"]).run();
        shell.assert_err("prompt_unencodable");
        assert!(screen(&inst, &t).contains("Trust this folder"), "it still asks");
        ok(&inst, &["terminal", "send-key", &t, "enter"]);
        wait_for("its composer", PATIENCE, || {
            (!screen(&inst, &t).contains("Trust this folder")).then_some(())
        });
        let sent = answer(&inst, &["terminal", "send", &t, "MSG"]);
        assert_eq!(sent["ok"], true, "{sent}: {}", screen(&inst, &t));
        shows(&inst, &t, "GOT");
    }
}

/// A program that only has the name of an agent, and never shows a composer or a question of one, gets what is sent to it.
#[cfg(target_os = "linux")]
#[test]
fn a_program_with_an_agents_name_gets_its_text() {
    let inst = Instance::builder()
        .virtual_clock()
        .bootstrap_env("ZOOKEEPR_LOG", "info,zookeepr::ipc::term_waits=debug")
        .fake_harnesses(&["codex"])
        .build();
    inst.fake().plan("[default]\nscript = \"asks.zkfake\"\n");
    let script = "print HOWMANY\nwait input 5\nprint FIVE\nwait input !x\nprint TOLD\nwait ctl\n";
    inst.fake().script("asks.zkfake", script);
    inst.start_daemon_direct();
    inst.project();
    let t = ok(&inst, &["terminal", "new", "--", "codex"]);
    let t = t["id"].as_str().unwrap();
    shows(&inst, t, "HOWMANY");
    // It could be the agent, about to ask something.
    let first = waiting(&inst, &["terminal", "send", t, "5"], HELD);
    advance(&inst, 5_000);
    let first = first.join().unwrap();
    assert_eq!(first["ok"], true, "{first}");
    shows(&inst, t, "FIVE");
    ok(&inst, &["terminal", "send", t, "!x"]);
    shows(&inst, t, "TOLD");
}

/// A core in safe mode does not know that an agent takes pastes: each line of a message would be a turn of its own.
#[cfg(target_os = "linux")]
#[test]
fn several_lines_are_one_message_or_none() {
    let recorded = Recording::parse(include_str!("../fixtures/composers/claude.json")).unwrap();
    let turn = "emit 7501 state=working app=claude-code\nemit 7501 state=done app=claude-code\n";
    let (inst, t, _app, _) = agent("claude", &format!("{turn}print READY\nwait ctl\n"), &recorded);
    shows(&inst, &t, "READY");
    let refused = inst.cli().args(["agent", "send", &t, "one\ntwo"]).run();
    refused.assert_err("prompt_unencodable");
    assert!(!screen(&inst, &t).contains("one"));
    ok(&inst, &["agent", "send", &t, "three"]);
    shows(&inst, &t, "three");
}

/// A text that begins with `-` is taken for an option: the answer says how to send it.
#[test]
fn a_text_that_begins_with_a_dash_is_explained() {
    let inst = Instance::builder().build();
    let behind = "-- \"- a\"";
    for (args, hint) in [
        (vec!["agent", "send", "t_00000001", "- a"], behind),
        (vec!["agent", "send", "t_00000001", "--force me"], behind),
        (vec!["agent", "send", "t_00000001", "--help me"], behind),
        (vec!["agent", "send", "t_00000001", "--force", "- a"], behind),
        (vec!["agent", "spawn", "claude", "--prompt", "- a"], "--prompt=\"- a\""),
        (vec!["terminal", "new", "--title", "- a"], "--title=\"- a\""),
        (vec!["terminal", "new", "--title", "-5"], "--title=\"- a\""),
        (vec!["agent", "spawn", "claude", "--prompt", "-v"], "--prompt=\"- a\""),
    ] {
        let refused = inst.cli().args(args.clone()).run().envelope.unwrap();
        assert_eq!(refused["error"]["code"], "bad_request", "{args:?}: {refused}");
        let told = refused["error"]["hint"].as_str().unwrap_or_default();
        assert!(told.contains(hint), "{args:?}: {refused}");
    }
    let mistyped = inst
        .cli()
        .args(["worktree", "new", "--branch", "- x"])
        .run()
        .envelope
        .unwrap();
    assert!(
        mistyped["error"]["message"].as_str().unwrap().contains("'new'"),
        "{mistyped}"
    );
    assert_eq!(mistyped["error"]["hint"], serde_json::Value::Null, "{mistyped}");
    for wrong in [&["--base", "-x"][..], &["--base=-x"], &["--base", "- x"]] {
        let refused = inst
            .cli()
            .args(["worktree", "create", "a"])
            .args(wrong.iter().copied())
            .run();
        let refused = refused.envelope.unwrap();
        assert!(
            refused["error"]["message"].as_str().unwrap().contains("'--base'"),
            "{refused}"
        );
        assert_eq!(refused["error"]["hint"], serde_json::Value::Null, "{refused}");
    }
    // What is told works: no core runs that could take it.
    let taken = inst
        .cli()
        .args(["agent", "wait", "t_00000001", "--timeout=- a"])
        .run()
        .envelope
        .unwrap();
    assert_eq!(
        taken["error"]["hint"],
        serde_json::Value::Null,
        "another mistake: {taken}"
    );
}

/// What an agent would run in a shell without a question is no message of another's; `--force` has it run.
#[cfg(target_os = "linux")]
#[test]
fn a_message_that_a_shell_would_run_is_refused() {
    let recorded = Recording::parse(include_str!("../fixtures/composers/claude.json")).unwrap();
    let (inst, t, _app, _) = agent(
        "claude",
        "emit 7501 state=working app=claude-code\nwait ctl\n",
        &recorded,
    );
    wait_for("its turn", PATIENCE, || {
        let agents = ok(&inst, &["agent", "list"]);
        (agents[0]["state"] == "working").then_some(())
    });
    for verb in ["agent", "terminal"] {
        let refused = inst.cli().args([verb, "send", &t, "!touch x"]).run();
        refused.assert_err("prompt_unencodable");
        assert!(!screen(&inst, &t).contains("touch"));
    }
    ok(&inst, &["agent", "send", &t, "look !here"]);
    ok(&inst, &["agent", "send", &t, "!touch x", "--force"]);
    shows(&inst, &t, "!touch x");
}

/// A core that crashed says nothing of the user's lines: a draft in a composer is his, and an agent nobody typed in gets
/// its message at once.
#[cfg(target_os = "linux")]
#[test]
fn a_draft_outlives_a_crash_of_the_core() {
    let recorded = Recording::parse(include_str!("../fixtures/composers/claude.json")).unwrap();
    let draft = recorded.cases.iter().find(|case| case.name == "a new line").unwrap();
    for steps in [&draft.steps[..], &[]] {
        let case = Case {
            steps: steps.to_vec(),
            ..draft.clone()
        };
        let recorded = Recording {
            cases: vec![case],
            ..recorded.clone()
        };
        let (inst, t, mut app, stream) = agent("claude", "composer composer.json claude-code\nwait ctl\n", &recorded);
        shows(&inst, &t, &Recording::marker(0, 0));
        for (step, (keys, _)) in steps.iter().enumerate() {
            app.input(stream, keys.as_bytes());
            shows(&inst, &t, &Recording::marker(0, step + 1));
        }
        inst.daemon().kill9();
        drop(app);
        inst.start_daemon_direct();
        if steps.is_empty() {
            let sent = ok(&inst, &["agent", "send", &t, "MSG"]);
            assert_eq!(sent["taken"], true, "{sent}: {}", screen(&inst, &t));
        } else {
            leave_alone(&inst);
            is_held(&inst, &t);
        }
    }
}

/// omp and Pi mark the messages of their transcript as a shell marks its prompts, each time they draw them: that ends
/// neither them nor a wait for them.
#[cfg(target_os = "linux")]
#[test]
fn an_agents_own_marks_end_nothing() {
    for (name, end) in [("omp", "emit 133 D;0\n"), ("pi", "")] {
        let inst = Instance::builder()
            .bootstrap_env("ZOOKEEPR_LOG", "info,zookeepr::ipc::term_waits=debug")
            .fake_harnesses(&[name])
            .build();
        inst.fake().plan("[default]\nscript = \"marks.zkfake\"\n");
        inst.fake().script(
            "marks.zkfake",
            &format!(
                "emit 7501 state=idle app={name}\nwait ctl\nemit 133 A\nemit 133 B\nprint old\nemit 133 C\n{end}\
                 print redrawn\nwait ctl\nexit 3\n"
            ),
        );
        inst.start_daemon_direct();
        inst.project();
        let t = new_terminal(&inst);
        let program = inst.path("fakebin").join(name);
        ok(&inst, &["terminal", "send", &t, program.to_str().unwrap()]);
        let agents = || ok(&inst, &["agent", "list"]).as_array().unwrap().len();
        wait_for("the agent", PATIENCE, || (agents() == 1).then_some(()));
        let pid = inst.fake().launches()[0]["pid"].as_u64().unwrap();
        let call = waiting(&inst, &["terminal", "wait", &t, "--timeout", "60"], WATCHING);
        inst.fake().ctl(pid).next();
        shows(&inst, &t, "redrawn");
        assert_eq!(agents(), 1, "{name} is still there");
        inst.fake().ctl(pid).next();
        let out = call.join().unwrap();
        assert_eq!(out["result"]["exit_code"], 3, "{name}: {out}");
        wait_for("its end", PATIENCE, || (agents() == 0).then_some(()));
    }
}

/// Two tests per recording: its cases, and [`random::walk`]s through them.
macro_rules! composers {
    ($($cases:ident, $random:ident: $name:literal as $app:literal, $file:literal;)*) => {
        $(#[test]
        fn $cases() {
            play($name, $app, include_str!(concat!("../fixtures/composers/", $file)));
        }

        #[test]
        fn $random() {
            play_randomly($name, $app, include_str!(concat!("../fixtures/composers/", $file)));
        })*
    };
}

composers! {
    a_message_waits_for_text_in_claudes_composer, random_drafts_in_claude: "claude" as "claude-code", "claude.json";
    a_message_waits_for_text_in_codexs_composer, random_drafts_in_codex: "codex" as "codex", "codex.json";
    a_message_waits_for_text_in_omps_composer, random_drafts_in_omp: "omp" as "omp", "omp.json";
    a_message_waits_for_text_in_omps_other_composers, random_drafts_in_omps_other_shapes: "omp" as "omp", "omp_shapes.json";
    a_message_waits_for_text_in_pis_composer, random_drafts_in_pi: "pi" as "pi", "pi.json";
    a_message_waits_for_text_in_opencodes_composer, random_drafts_in_opencode: "opencode" as "opencode", "opencode.json";
    a_message_waits_for_text_in_copilots_composer, random_drafts_in_copilot: "copilot" as "copilot", "copilot.json";
    a_message_waits_for_text_in_copilots_plain_composer, random_drafts_in_copilots_plain_composer: "copilot" as "copilot", "copilot_plain.json";
}

/// What he types and sends while his agent still starts goes in with its Enter as a part of the text, as the real ones take it:
/// Enter is pressed for him once it stands there.
#[cfg(target_os = "linux")]
#[test]
fn a_line_sent_while_the_agent_starts_is_sent() {
    let recorded = Recording::parse(include_str!("../fixtures/composers/claude.json")).unwrap();
    let empty = String::from_utf8(recorded.empty()).unwrap().replace('\x1b', "\\e");
    let script = format!(
        "print LOADING\nwait input fix it\nwait input \\r\nprint HERE\nwait ctl\nemit raw \"{empty}fix it\"\nwait input \\r\nprint BEGUN\nwait ctl\n"
    );
    let (inst, t, mut app, stream) = agent("claude", &script, &recorded);
    shows(&inst, &t, "LOADING");
    app.input(stream, b"fix it");
    app.input(stream, b"\r");
    shows(&inst, &t, "HERE");
    // The core may have asked it for its options before.
    let pid = inst.fake().launches().last().unwrap()["pid"].as_u64().unwrap();
    inst.fake().ctl(pid).next();
    shows(&inst, &t, "❯");
    assert!(!screen(&inst, &t).contains("BEGUN"));
    advance(&inst, 2_000);
    shows(&inst, &t, "BEGUN");
}
