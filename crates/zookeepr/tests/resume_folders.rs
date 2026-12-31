//! The user's own variables that move a harness's folder (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, …) and the agents that keep
//! their conversations there (AC-RESUME-50): each comes back with the folder it was started with, whatever the variables
//! say by then. Helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use zookeepr::agent::harness;
use zookeepr_testkit::fake_harness::{claude_transcript, launch_argv};
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The `n`th launch in terminal `t`.
#[track_caller]
fn launch(inst: &Instance, t: &str, n: usize) -> Value {
    wait_for(&format!("launch {n}"), PATIENCE, || {
        let of = |l: &Value| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help";
        inst.fake().launches().into_iter().filter(of).nth(n - 1)
    })
}

/// The core and its PTY holder killed (as in a reboot), then a fresh core.
fn lose(inst: &Instance) {
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    inst.start_daemon_direct();
}

/// `Quit zookeepr`, which brings back as much; three losses in a row are a crash loop.
fn quit(inst: &Instance) {
    ok(inst, &["core", "stop"]);
    inst.start_daemon_direct();
}

fn serve(harnesses: &[&str]) -> (Instance, PathBuf) {
    let inst = Instance::builder().fake_harnesses(harnesses).build();
    inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
    inst.fake().script("hold.zkfake", "print ready\nwait ctl\n");
    inst.start_daemon_direct();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    (inst, dir)
}

/// The project at `dir` has `variables` from now on, as the app sets them.
fn set(inst: &Instance, dir: &Path, variables: &Value) {
    let projects = json!({ text(dir): variables });
    TestApp::connect(inst).ok("core.settings", json!({"variables": {"projects": projects}}));
}

fn spawn(inst: &Instance, dir: &Path, harness: &str) -> (String, String) {
    let args = ["agent", "spawn", harness, "--cwd", &text(dir), "--prompt", "hello"];
    let spawned = ok(inst, &args);
    let of = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    (of(&spawned["terminal"]["id"]), of(&spawned["session_id"]))
}

/// Every harness of the table, with every variable that moves a folder of it.
#[test]
fn every_agent_comes_back_with_the_folders_it_was_started_with() {
    let supported: Vec<_> = harness::supported().collect();
    let keys: Vec<&str> = supported.iter().map(|harness| harness.key()).collect();
    let (inst, dir) = serve(&keys);
    let to = |name: &str| {
        let names = supported.iter().flat_map(|harness| harness.spec().folder_vars.iter());
        let named = names.map(|var| ((*var).to_owned(), json!(text(&inst.path(name).join(var)))));
        Value::Object(named.collect())
    };
    let (first, second) = (to("first"), to("second"));
    set(&inst, &dir, &first);
    let mut tabs: Vec<_> = supported
        .iter()
        .map(|harness| (harness, spawn(&inst, &dir, harness.key())))
        .collect();
    let had = |t: &str, n: usize, folders: &Value, harness: &harness::Harness| {
        let started = launch(&inst, t, n);
        assert!(!harness.spec().folder_vars.is_empty(), "{}", harness.key());
        for var in harness.spec().folder_vars {
            assert_eq!(started["env"][var], folders[var], "{}, start {n}: {var}", harness.key());
        }
        launch_argv(&started)
    };
    for (harness, (t, session)) in &mut tabs {
        had(t, 1, &first, harness);
        // One that picks its session itself tells it by its hook; ours is not in this folder.
        if session.is_empty() {
            *session = "ses_0150dfa9cfda469c".to_owned();
            if harness.spec().uuid_sessions {
                *session = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f".to_owned();
            }
            let told = inst
                .command(inst.zookeepr())
                .args(["agent", "report-session", harness.key(), "--id", session.as_str()])
                .env("ZOOKEEPR_TERMINAL_ID", t.as_str())
                .env("ZOOKEEPR_SOCKET", inst.socket())
                .status();
            assert!(told.expect("zookeepr runs").success());
        }
    }
    // Changed while they run: what they talk about is still in the first.
    set(&inst, &dir, &second);
    for n in 2..4 {
        lose(&inst);
        for (harness, (t, session)) in &tabs {
            let argv = had(t, n, &first, harness);
            assert!(argv.iter().any(|arg| arg.contains(session)), "{argv:?} of {session}");
        }
    }
    let (t, _) = spawn(&inst, &dir, keys[0]);
    had(&t, 1, &second, &supported[0]);
}

fn claude(dir: &Path) -> Value {
    json!({"CLAUDE_CONFIG_DIR": text(dir)})
}

/// AC-RESUME-50: a new, empty session in place of a conversation is what a lookup in another folder looks like. It is found
/// after a loss, a restart of the agent and in a closed tab, with the variable set, changed and taken away.
#[test]
fn a_conversation_in_a_folder_of_the_users_is_found() {
    let (inst, dir) = serve(&["claude"]);
    let (work, other) = (inst.path("work"), inst.path("other"));
    set(&inst, &dir, &claude(&work));
    let (t, session) = spawn(&inst, &dir, "claude");
    let transcript = claude_transcript(&work, &dir, &session);
    wait_for("the transcript", PATIENCE, || transcript.is_file().then_some(()));
    let resumed = |t: &str, n: usize| {
        let started = launch(&inst, t, n);
        assert_eq!(launch_argv(&started), ["--resume", &session], "start {n}");
        assert_eq!(started["env"]["CLAUDE_CONFIG_DIR"], text(&work), "start {n}");
    };
    lose(&inst);
    resumed(&t, 2);
    set(&inst, &dir, &claude(&other));
    ok(&inst, &["agent", "restart", &t, "--force"]);
    resumed(&t, 3);
    set(&inst, &dir, &json!({}));
    quit(&inst);
    resumed(&t, 4);
    ok(&inst, &["terminal", "close", &t, "--force"]);
    let opened = ok(&inst, &["terminal", "reopen", &t]);
    let t = opened["id"].as_str().unwrap();
    resumed(t, 1);

    // Its folder is away: Claude says what it does not find, and no empty session takes the tab.
    std::fs::rename(&work, inst.path("away")).unwrap();
    quit(&inst);
    resumed(t, 2);
}

/// One that was started without the variable has its conversation in the usual folder.
#[test]
fn a_variable_set_later_takes_no_conversation_away() {
    let (inst, dir) = serve(&["claude"]);
    let (t, session) = spawn(&inst, &dir, "claude");
    let transcript = claude_transcript(&inst.path("providers/claude"), &dir, &session);
    wait_for("the transcript", PATIENCE, || transcript.is_file().then_some(()));
    set(&inst, &dir, &claude(&inst.path("work")));
    lose(&inst);
    let started = launch(&inst, &t, 2);
    assert_eq!(launch_argv(&started), ["--resume", &session]);
    assert_eq!(started["env"].get("CLAUDE_CONFIG_DIR"), None);
    // The next one is empty in either folder, and gets the one of now.
    std::fs::remove_file(&transcript).unwrap();
    lose(&inst);
    let fresh = launch(&inst, &t, 3);
    assert_eq!(launch_argv(&fresh)[0], "--session-id");
    assert_eq!(fresh["env"]["CLAUDE_CONFIG_DIR"], text(&inst.path("work")));
}

/// Typed by hand: its shell comes back with the folder its agent had. The setup writes into the usual folder alone, so there
/// is no hook in this one; the report is what the user's own hook there would say.
#[test]
fn a_typed_agent_comes_back_with_the_folder_of_its_shell() {
    let (inst, dir) = serve(&["claude"]);
    let work = inst.path("work");
    set(&inst, &dir, &claude(&work));
    let t = ok(&inst, &["terminal", "new", "--cwd", &text(&dir)]);
    let t = t["id"].as_str().unwrap();
    let session = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f";
    let program = inst.path(&format!("fakebin/claude{}", std::env::consts::EXE_SUFFIX));
    let line = match cfg!(windows) {
        true => format!("& '{}' --session-id {session}", program.display()),
        false => format!("'{}' --session-id {session}", program.display()),
    };
    ok(&inst, &["terminal", "send", t, &line]);
    launch(&inst, t, 1);
    let transcript = claude_transcript(&work, &dir, session);
    wait_for("the transcript", PATIENCE, || transcript.is_file().then_some(()));
    let report =
        json!({"hook_event_name": "SessionStart", "session_id": session, "transcript_path": text(&transcript)});
    let mut command = inst.command(inst.zookeepr());
    command
        .args(["agent", "report-session", "claude"])
        .env("ZOOKEEPR_TERMINAL_ID", t)
        .env("ZOOKEEPR_SOCKET", inst.socket())
        .stdin(std::process::Stdio::piped());
    let mut hook = command.spawn().expect("zookeepr runs");
    let stdin = hook.stdin.take().expect("its stdin");
    std::io::Write::write_all(&mut &stdin, report.to_string().as_bytes()).expect("written");
    drop(stdin);
    assert!(hook.wait().expect("ended").success());
    wait_for("the session on the record", PATIENCE, || {
        let workspace = inst.workspace_json()?;
        (workspace["terminals"][0]["typed_agent"]["session_id"] == session).then_some(())
    });
    set(&inst, &dir, &claude(&inst.path("other")));
    lose(&inst);
    let started = launch(&inst, t, 2);
    assert_eq!(launch_argv(&started), ["--resume", session]);
    assert_eq!(started["env"]["CLAUDE_CONFIG_DIR"], text(&work));
}

/// The user's own status line is that of the folder the agent has, not of the usual one.
#[test]
fn the_status_line_is_that_of_the_agents_folder() {
    let (inst, dir) = serve(&["claude"]);
    let work = inst.path("work");
    std::fs::create_dir_all(&work).unwrap();
    let mine = json!({"statusLine": {"type": "command", "command": "mine"}});
    std::fs::write(work.join("settings.json"), mine.to_string()).unwrap();
    let chained = |t: &str, n: usize| launch(&inst, t, n)["argv"].to_string().contains("--chain");
    let (usual, _) = spawn(&inst, &dir, "claude");
    set(&inst, &dir, &claude(&work));
    let (t, _) = spawn(&inst, &dir, "claude");
    assert_eq!((chained(&usual, 1), chained(&t, 1)), (false, true));
    set(&inst, &dir, &json!({}));
    ok(&inst, &["agent", "restart", &t, "--force"]);
    assert!(chained(&t, 2));
}
