//! `agent.spawn` against a real daemon with the fake harnesses (INT-10; M3.A3–A6, D40): the launch argv and
//! session ids per harness (AC-AGENT-22…24), the cached Codex `--no-daemon` probe (AC-AGENT-25), argv-only
//! prompts (AC-AGENT-26, 27), the login-shell wrapper and its fallbacks (AC-AGENT-29, 30), a missing harness
//! (AC-AGENT-31), a non-ASCII cwd (AC-AGENT-32), concurrent durable spawns (AC-AGENT-33), the headless grid
//! (AC-AGENT-34), the result's persistence (AC-AGENT-35), the `harnesses` list and its lookup environment
//! (AC-AGENT-47), and no harness config written (AC-AGENT-16).
//! Helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde_json::{Value, json};
use zookeepr::agent::harness::Harness;
use zookeepr::agent::hooks;
use zookeepr::term::spawn::Os;
use zookeepr_proto::msg::{Event, EventBody, RecordKind, Reply};
use zookeepr_testkit::fake_harness::claude_transcript;
use zookeepr_testkit::{Instance, InstanceBuilder, PATIENCE, TestApp, wait_for};

const UUID_V4: fn(&str) -> bool = |s| {
    let b = s.as_bytes();
    s.len() == 36
        && [8, 13, 18, 23].iter().all(|&i| b[i] == b'-')
        && b[14] == b'4'
        && matches!(b[19], b'8' | b'9' | b'a' | b'b')
        && s.chars()
            .enumerate()
            .all(|(i, c)| [8, 13, 18, 23].contains(&i) || matches!(c, '0'..='9' | 'a'..='f'))
};

fn instance(builder: InstanceBuilder) -> Instance {
    let inst = builder
        .fake_harnesses(&["claude", "codex", "pi", "omp", "opencode"])
        .build();
    inst.start_daemon_direct();
    inst
}

#[track_caller]
fn spawn(inst: &Instance, args: &[&str]) -> Value {
    inst.cli()
        .args(["agent", "spawn"])
        .args(args.iter().copied())
        .run()
        .assert_ok()
        .clone()
}

/// The launch's full argv: the fake logs its personality (`name`) and the arguments after it.
fn argv(launch: &Value) -> Vec<String> {
    let mut argv = vec![launch["name"].as_str().unwrap().to_owned()];
    argv.extend(zookeepr_testkit::fake_harness::launch_argv(launch));
    argv
}

/// The fake's launch record of terminal `t` (its `ZOOKEEPR_TERMINAL_ID`).
fn launch_of(inst: &Instance, t: &str) -> Value {
    wait_for(&format!("the fake launch of {t}"), PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help")
    })
}

fn terminal_id(result: &Value) -> String {
    result["terminal"]["id"].as_str().unwrap().to_owned()
}

fn record(inst: &Instance, t: &str) -> Option<Value> {
    inst.workspace_json()?["terminals"]
        .as_array()?
        .iter()
        .find(|r| r["id"] == t)
        .cloned()
}

fn src(inst: &Instance) -> String {
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    dir.to_string_lossy().into_owned()
}

#[test]
fn claude_launch_argv_and_session_id() {
    let inst = instance(Instance::builder());
    let cwd = src(&inst);
    let r = spawn(&inst, &["claude", "--cwd", &cwd, "--prompt", "fix it"]);
    let t = terminal_id(&r);
    let session = r["session_id"].as_str().unwrap().to_owned();
    assert!(UUID_V4(&session), "{session}");
    let rec = record(&inst, &t).expect("the record is durable when the CLI returns");
    assert_eq!(
        rec["kind"],
        json!({"type":"agent","harness":"claude","session_id":session})
    );
    assert_eq!(
        argv(&launch_of(&inst, &t)),
        ["claude", "--session-id", &session, "--", "fix it"]
    );
    assert_eq!(r["prompt"], "argv");
    assert_eq!(r["terminal"]["title"], "claude");
}

#[test]
fn pi_omp_launch_argv() {
    let inst = instance(Instance::builder());
    let cwd = src(&inst);
    let mut seen = Vec::new();
    for h in ["pi", "omp"] {
        let r = spawn(&inst, &[h, "--cwd", &cwd, "--prompt", "P"]);
        let session = r["session_id"].as_str().unwrap().to_owned();
        assert!(UUID_V4(&session), "{session}");
        assert_eq!(
            argv(&launch_of(&inst, &terminal_id(&r))),
            [h, "--session-id", &session, "--", "P"]
        );
        seen.push(session);
    }
    assert_ne!(seen[0], seen[1]);
}

#[test]
fn codex_launch_argv() {
    let inst = instance(Instance::builder());
    inst.fake().plan("[codex]\nhelp_lists_no_daemon = true\n");
    let cwd = src(&inst);
    let r = spawn(&inst, &["codex", "--cwd", &cwd, "--prompt", "P"]);
    assert!(r.get("session_id").is_none(), "{r}");
    assert_eq!(
        argv(&launch_of(&inst, &terminal_id(&r))),
        ["codex", "--no-daemon", "--", "P"]
    );

    let without = instance(Instance::builder());
    let cwd = src(&without);
    let r = spawn(&without, &["codex", "--cwd", &cwd, "--prompt", "P"]);
    assert_eq!(argv(&launch_of(&without, &terminal_id(&r))), ["codex", "--", "P"]);
}

/// AC-AGENT-56: OpenCode gets its prompt as an option, since its operand is a folder, and picks its session itself.
#[test]
fn opencode_launch_argv() {
    let inst = instance(Instance::builder());
    let cwd = src(&inst);
    let r = spawn(
        &inst,
        &["opencode", "--cwd", &cwd, "--prompt", "P q", "--", "--model", "m"],
    );
    assert!(r.get("session_id").is_none(), "{r}");
    assert_eq!(
        (&r["prompt"], &r["terminal"]["title"]),
        (&json!("argv"), &json!("opencode"))
    );
    assert_eq!(
        argv(&launch_of(&inst, &terminal_id(&r))),
        ["opencode", "--model", "m", "--prompt=P q"]
    );
}

/// Prompts that look like options or subcommands reach the harness as its prompt, after `--` or in one word with its option; what a harness
/// would still not read as a prompt (a Claude subcommand name, a Pi `@file`) fails closed and creates nothing;
/// a one-word prompt that names no subcommand is a prompt.
#[test]
fn option_and_subcommand_like_prompts_stay_prompts() {
    let inst = instance(Instance::builder());
    let cwd = src(&inst);
    for (h, prompt) in [
        ("codex", "resume"),
        ("codex", "--help"),
        ("claude", "--dangerously-skip-permissions"),
        ("omp", "update"),
        ("pi", "--help"),
        ("opencode", "--help"),
        ("opencode", "upgrade"),
        ("claude", "hi"),
    ] {
        // `--prompt=…`: the CLI's own parser takes a dash-led value only so.
        let r = spawn(&inst, &[h, "--cwd", &cwd, &format!("--prompt={prompt}")]);
        let launch = launch_of(&inst, &terminal_id(&r));
        assert_eq!(
            (launch["mode"].as_str(), launch["prompt"].as_str()),
            (Some(if h == "omp" || h == "pi" { "open" } else { "new" }), Some(prompt)),
            "{h} {prompt}: {launch}"
        );
    }
    let ids = |inst: &Instance| -> Vec<Value> {
        let list = inst.cli().args(["terminal", "list"]).run().assert_ok().clone();
        list.as_array().unwrap().iter().map(|t| t["id"].clone()).collect()
    };
    let before = ids(&inst);
    let launches = inst.fake().launches().len();
    for (h, prompt) in [("claude", "update"), ("claude", "doctor"), ("pi", "@/etc/passwd")] {
        inst.cli()
            .args(["agent", "spawn", h, "--cwd", &cwd, "--prompt", prompt])
            .run()
            .assert_err("prompt_unencodable");
    }
    assert_eq!(ids(&inst), before);
    assert_eq!(inst.fake().launches().len(), launches);
}

/// A `claude` in `<h>/home/bin` (the real home's, to an isolated instance), first on the login `PATH` as a user's
/// profile puts it; it logs each run to `<h>/sentinel.log`, which this returns.
fn home_sentinel(inst: &Instance) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let bin = inst.path("home/bin");
    fs::create_dir_all(&bin).unwrap();
    let log = inst.path("sentinel.log");
    let sentinel = bin.join("claude");
    fs::write(&sentinel, format!("#!/bin/sh\necho \"$@\" >> '{}'\n", log.display())).unwrap();
    fs::set_permissions(&sentinel, fs::Permissions::from_mode(0o755)).unwrap();
    let profile = inst.path("home/.bash_profile");
    let text = fs::read_to_string(&profile).unwrap_or_default();
    fs::write(&profile, format!("{text}\nexport PATH=\"$HOME/bin:$PATH\"\n")).unwrap();
    log
}

/// D52, AC-ENV-12: an isolated instance finds no harness in the real home. Lists leave it out, `agent spawn`
/// reports it missing, and it is never run (probe or launch).
#[test]
fn isolated_instance_ignores_real_home_harnesses() {
    let inst = Instance::builder().fake_harnesses(&["omp"]).build();
    let log = home_sentinel(&inst);
    inst.start_daemon_direct();
    let cwd = src(&inst);
    wait_for("the login PATH", PATIENCE, || {
        let status = inst.cli().args(["core", "status"]).run().assert_ok().clone();
        (status["harnesses"] == json!(["omp"])).then_some(())
    });
    inst.cli()
        .args(["agent", "spawn", "claude", "--cwd", &cwd])
        .run()
        .assert_err("harness_not_found");
    // The spawn waited for the login PATH: the list is now drawn from it too.
    let status = inst.cli().args(["core", "status"]).run().assert_ok().clone();
    assert_eq!(status["harnesses"], json!(["omp"]));
    assert!(!log.exists(), "the real home's claude ran");
}

/// The harness found is the one launched: an earlier `claude` the lookup skips (the real home's, or one without
/// an execute bit) never runs in its place by a second lookup of the name.
#[test]
fn the_found_harness_is_the_one_launched() {
    use std::os::unix::fs::PermissionsExt;

    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    let log = home_sentinel(&inst);
    let noexec = inst.path("noexec");
    fs::create_dir_all(&noexec).unwrap();
    fs::write(noexec.join("claude"), "#!/bin/sh\nexit 9\n").unwrap();
    fs::set_permissions(noexec.join("claude"), fs::Permissions::from_mode(0o644)).unwrap();
    let profile = inst.path("home/.bash_profile");
    let text = fs::read_to_string(&profile).unwrap();
    fs::write(
        &profile,
        format!("{text}\nexport PATH=\"{}:$PATH\"\n", noexec.display()),
    )
    .unwrap();
    inst.start_daemon_direct();
    let cwd = src(&inst);
    let r = spawn(&inst, &["claude", "--cwd", &cwd, "--prompt", "fix it"]);
    let launch = launch_of(&inst, &terminal_id(&r));
    assert_eq!(launch["prompt"], "fix it");
    assert!(!log.exists(), "the real home's claude ran");
}

fn help_calls(inst: &Instance) -> usize {
    inst.fake().launches().iter().filter(|l| l["mode"] == "help").count()
}

#[test]
fn codex_no_daemon_probe_cached() {
    let auto = instance(Instance::builder());
    auto.fake().plan("[codex]\nhelp_lists_no_daemon = true\n");
    let cwd = src(&auto);
    for _ in 0..2 {
        let r = spawn(&auto, &["codex", "--cwd", &cwd]);
        assert_eq!(argv(&launch_of(&auto, &terminal_id(&r))), ["codex", "--no-daemon"]);
    }
    assert_eq!(help_calls(&auto), 1);

    for (setting, want) in [(true, vec!["codex", "--no-daemon"]), (false, vec!["codex"])] {
        let fixed = instance(Instance::builder());
        fixed.fake().plan("[codex]\nhelp_lists_no_daemon = true\n");
        let mut app = TestApp::connect(&fixed);
        app.ok("core.settings", json!({"agents":{"codex_no_daemon":setting}}));
        let cwd = src(&fixed);
        let r = spawn(&fixed, &["codex", "--cwd", &cwd]);
        assert_eq!(argv(&launch_of(&fixed, &terminal_id(&r))), want);
        assert_eq!(help_calls(&fixed), 0);
    }
}

const NASTY: &str = "a b; $(touch pwned) 'q' \"z\" 日本\n2nd line";

#[test]
fn prompt_is_single_argv_never_typed() {
    let inst = instance(Instance::builder());
    let cwd = src(&inst);
    let r = spawn(&inst, &["pi", "--cwd", &cwd, "--prompt", NASTY]);
    assert_eq!(r["prompt"], "argv");
    let launch = launch_of(&inst, &terminal_id(&r));
    assert_eq!(argv(&launch).last().map(String::as_str), Some(NASTY));
    assert_eq!(launch["stdin_bytes_first_50ms"], 0);
    assert!(!Path::new(&cwd).join("pwned").exists() && !inst.path("pwned").exists());

    let r = spawn(&inst, &["pi", "--cwd", &cwd]);
    assert_eq!(r["prompt"], "none");
    let session = r["session_id"].as_str().unwrap();
    assert_eq!(
        argv(&launch_of(&inst, &terminal_id(&r))),
        ["pi", "--session-id", session]
    );
}

#[test]
fn prompt_file_and_exclusive_flags() {
    let inst = instance(Instance::builder());
    let cwd = src(&inst);
    let file = inst.path("test/prompt.txt");
    fs::write(&file, NASTY).unwrap();
    let file = file.to_string_lossy().into_owned();
    let r = spawn(&inst, &["omp", "--cwd", &cwd, "--prompt-file", &file]);
    assert_eq!(r["prompt"], "argv");
    let launch = launch_of(&inst, &terminal_id(&r));
    assert_eq!(argv(&launch).last().map(String::as_str), Some(NASTY));
    assert_eq!(launch["stdin_bytes_first_50ms"], 0);

    let ids = |inst: &Instance| -> Vec<Value> {
        let list = inst.cli().args(["terminal", "list"]).run().assert_ok().clone();
        list.as_array().unwrap().iter().map(|t| t["id"].clone()).collect()
    };
    let before = ids(&inst);
    let both = inst
        .cli()
        .args([
            "agent",
            "spawn",
            "omp",
            "--cwd",
            &cwd,
            "--prompt",
            "x",
            "--prompt-file",
            &file,
        ])
        .run();
    assert_eq!(both.exit, 2, "{both:?}");
    assert_eq!(ids(&inst), before);

    // A FIFO would hold the daemon's worker forever, and an oversized file is not read whole: both fail at once.
    let fifo = inst.path("test/prompt.fifo");
    let made = std::process::Command::new("mkfifo").arg(&fifo).status().unwrap();
    assert!(made.success());
    let spawn_file = |file: &Path, code: &str| {
        inst.cli()
            .args([
                "agent",
                "spawn",
                "omp",
                "--cwd",
                &cwd,
                "--prompt-file",
                file.to_str().unwrap(),
            ])
            .run()
            .assert_err(code)
            .clone()
    };
    let err = spawn_file(&fifo, "bad_request");
    assert!(
        err["message"].as_str().is_some_and(|m| m.contains("regular file")),
        "{err}"
    );
    let big = inst.path("test/big.txt");
    fs::write(&big, "x ".repeat(1 << 20)).unwrap();
    spawn_file(&big, "prompt_too_long");
    assert_eq!(ids(&inst), before);
}

#[test]
fn login_shell_wrapper_execs_harness() {
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    let profile = inst.path("home/.bash_profile");
    let text = fs::read_to_string(&profile).unwrap();
    fs::write(&profile, format!("export FOO=bar\n{text}")).unwrap();
    inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
    inst.fake().script("hold.zkfake", "wait ctl\n");
    inst.start_daemon_direct();
    let cwd = src(&inst);
    let r = spawn(&inst, &["claude", "--cwd", &cwd]);
    let t = terminal_id(&r);
    let launch = launch_of(&inst, &t);
    assert_eq!(launch["env"]["FOO"], "bar");
    let bin_dir = inst.layout().state.join("terminal-bin").to_string_lossy().into_owned();
    let path = launch["env"]["PATH"].as_str().unwrap();
    assert!(path.starts_with(&format!("{bin_dir}:")), "{path}");
    // The wrapper `exec`s: the harness is the PTY's direct child, its parent the daemon's PTY holder.
    let holders: Vec<u64> = inst
        .home()
        .holder_processes()
        .iter()
        .map(|p| u64::from(p.pid))
        .collect();
    assert!(
        launch["ppid"].as_u64().is_some_and(|ppid| holders.contains(&ppid)),
        "{launch} {holders:?}"
    );

    inst.fake().ctl(launch["pid"].as_u64().unwrap()).send("exit 7");
    wait_for("the agent's exit", PATIENCE, || {
        let list = inst.cli().args(["terminal", "list"]).run().assert_ok().clone();
        let me = list.as_array()?.iter().find(|x| x["id"] == t.as_str())?.clone();
        (me["running"] == false && me["exit_code"] == 7).then_some(())
    });
}

fn fish() -> Option<&'static str> {
    ["/usr/bin/fish", "/bin/fish", "/usr/sbin/fish"]
        .into_iter()
        .find(|p| Path::new(p).is_file())
}

/// Spawns `claude --prompt "fix it"` on `inst` (built with a `$SHELL`) and checks AC-AGENT-22's exact argv.
fn launches_exactly(inst: &Instance, shell: &str) {
    inst.start_daemon_direct();
    // The passwd shell is the default: the shell is named, so that it is the one that runs.
    TestApp::connect(inst).ok("core.settings", json!({"shell": shell}));
    let cwd = src(inst);
    let r = spawn(inst, &["claude", "--cwd", &cwd, "--prompt", "fix it"]);
    let session = r["session_id"].as_str().unwrap().to_owned();
    assert_eq!(
        argv(&launch_of(inst, &terminal_id(&r))),
        ["claude", "--session-id", &session, "--", "fix it"]
    );
}

#[test]
fn wrapper_fish_and_unknown_shell_fallback() {
    use std::os::unix::fs::PermissionsExt;

    if let Some(fish) = fish() {
        let inst = Instance::builder().fake_harnesses(&["claude"]).build();
        launches_exactly(&inst, fish);
    }

    // An unknown shell that logs every run (the daemon's start-time env probe runs it too); `<h>` is unknown before
    // the build, so it lives in a scratch dir of its own.
    let dir = std::env::temp_dir().join(format!("zk-unknownsh-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let unknown = dir.join("unknownsh");
    let runs = dir.join("runs");
    let body = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexec /bin/sh \"$@\"\n",
        runs.display()
    );
    fs::write(&unknown, body).unwrap();
    fs::set_permissions(&unknown, fs::Permissions::from_mode(0o755)).unwrap();
    let shell = unknown.to_string_lossy().into_owned();
    let inst = Instance::builder()
        .fake_harnesses(&["claude"])
        .bootstrap_env("SHELL", &shell)
        .build();
    launches_exactly(&inst, &shell);
    drop(inst);
    let runs = fs::read_to_string(&runs).expect("the unknown shell ran (the daemon's env probe at least)");
    fs::remove_dir_all(&dir).unwrap();
    assert!(!runs.is_empty(), "the unknown shell logged no run");
    assert!(
        !runs.contains("claude"),
        "the unknown shell ran the agent instead of /bin/sh: {runs}"
    );
}

#[test]
fn missing_harness_leaves_no_tab() {
    let inst = instance(Instance::builder());
    fs::remove_file(inst.path("fakebin/claude")).unwrap();
    let cwd = src(&inst);
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    app.drain_for(std::time::Duration::from_millis(50));
    let seen = app.events.len();
    let before = inst.cli().args(["terminal", "list"]).run().assert_ok().clone();
    let records = inst.workspace_json().map(|w| w["terminals"].clone());
    inst.cli()
        .args(["agent", "spawn", "claude", "--cwd", &cwd])
        .run()
        .assert_err("harness_not_found");
    assert_eq!(inst.cli().args(["terminal", "list"]).run().assert_ok(), &before);
    assert_eq!(inst.workspace_json().map(|w| w["terminals"].clone()), records);
    app.drain_for(std::time::Duration::from_millis(100));
    let terminal_upsert = |e: &Event| {
        matches!(
            &e.body,
            EventBody::Upsert {
                kind: RecordKind::Terminal,
                ..
            }
        )
    };
    assert!(
        !app.events[seen..].iter().any(terminal_upsert),
        "{:?}",
        &app.events[seen..]
    );
}

#[test]
fn non_ascii_cwd() {
    let inst = instance(Instance::builder());
    let dir = inst.path("src/zöö keepr 日本");
    inst.add_folder(&dir);
    let cwd = dir.to_string_lossy().into_owned();
    let r = spawn(&inst, &["omp", "--cwd", &cwd]);
    let t = terminal_id(&r);
    assert_eq!(launch_of(&inst, &t)["cwd"], cwd.as_str());
    let list = inst.cli().args(["terminal", "list"]).run().assert_ok().clone();
    let me = list
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == t.as_str())
        .unwrap()
        .clone();
    assert_eq!(me["cwd"], cwd.as_str());
}

#[test]
fn concurrent_spawns_distinct_ids_durable() {
    let inst = instance(Instance::builder());
    let cwd = src(&inst);
    let results: Vec<Value> = std::thread::scope(|scope| {
        let calls: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| spawn(&inst, &["claude", "--cwd", &cwd])))
            .collect();
        calls.into_iter().map(|c| c.join().unwrap()).collect()
    });
    inst.daemon().kill9();
    let ids: std::collections::BTreeSet<String> = results.iter().map(terminal_id).collect();
    let sessions: std::collections::BTreeSet<&str> =
        results.iter().map(|r| r["session_id"].as_str().unwrap()).collect();
    assert_eq!((ids.len(), sessions.len()), (4, 4));
    for t in &ids {
        assert!(record(&inst, t).is_some(), "{t} not in workspace.json");
    }
}

#[test]
fn spawn_headless_reports_persistence() {
    let inst = instance(Instance::builder());
    // Without a plan the stand-in ends at once, and the answer may say so.
    inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
    inst.fake().script("hold.zkfake", "wait ctl\n");
    let cwd = src(&inst);
    let r = spawn(&inst, &["pi", "--cwd", &cwd]);
    assert_eq!(r["terminal"]["running"], true);
    assert_eq!(r["terminal"]["harness"], "pi");
    assert_ne!(r["focused"], true);
    let status = inst.cli().args(["status"]).run().assert_ok().clone();
    // A native Linux daemon in no kill-on-close job is durable, and both results say so (two missing keys are equal).
    assert_eq!(r["persistence"], "durable", "{r}");
    assert_eq!(status["core"]["persistence"], "durable", "{status}");
}

/// AC-AGENT-34: with no app attached, an agent starts at the grid of the app's last `display.set` (kept in
/// `core.json`); in an instance that never received one, at 120×32.
#[test]
fn headless_spawn_grid() {
    let inst = instance(Instance::builder());
    let cwd = src(&inst);
    let size = |r: &Value| {
        let read = inst
            .cli()
            .args(["terminal", "read", &terminal_id(r)])
            .run()
            .assert_ok()
            .clone();
        (read["cols"].as_u64(), read["rows"].as_u64())
    };
    let fresh = spawn(&inst, &["claude", "--cwd", &cwd]);
    assert_eq!(size(&fresh), (Some(120), Some(32)));

    let mut app = TestApp::connect(&inst);
    let display = json!({"fg":"#d0d0d0","bg":"#000000","cursor":"#d0d0d0","palette":["#1d1f21","#cc6666"],
                         "cell":[8,15],"grid":[130,48]});
    assert!(matches!(app.call("display.set", display), Reply::Ok(_)));
    drop(app);
    wait_for("the app detached", PATIENCE, || {
        let status = inst.cli().args(["core", "status"]).run().assert_ok().clone();
        (status["app_attached"] == false).then_some(())
    });
    let headless = spawn(&inst, &["pi", "--cwd", &cwd]);
    assert_eq!(size(&headless), (Some(130), Some(48)));
}

#[test]
fn harnesses_lists_what_is_on_path() {
    let inst = Instance::builder().fake_harnesses(&["claude", "omp"]).build();
    inst.start_daemon_direct();
    let status = wait_for("the login PATH", PATIENCE, || {
        let status = inst.cli().args(["core", "status"]).run().assert_ok().clone();
        (status["harnesses"] == json!(["claude", "omp"])).then_some(status)
    });
    assert_eq!(status["harnesses"], json!(["claude", "omp"]));
}

/// AC-AGENT-47: a harness whose folder only the user's interactive startup file puts on `PATH` (`.bashrc` behind
/// the usual "not interactive: return" guard, `.zshrc`, which a non-interactive login zsh never reads) is listed in
/// `core.status` `harnesses`, the list the new-tab chooser offers. The zsh half needs the `zsh` capability.
#[test]
fn harnesses_include_what_the_interactive_rc_adds() {
    for (shell, rc) in [("bash", ".bashrc"), ("zsh", ".zshrc")] {
        let Some(program) = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .map(|dir| dir.join(shell))
            .find(|path| path.is_file())
        else {
            assert_ne!(shell, "bash", "bash is required");
            zookeepr_testkit::skip_without("zsh", "zsh is not on PATH");
            continue;
        };
        let inst = Instance::builder()
            .bootstrap_env("SHELL", program.to_str().unwrap())
            .build();
        // Outside the fake home, which an isolated instance's lookup skips (D52).
        let rc_bin = inst.path("rc");
        zookeepr_testkit::FakeHarness::install_at(&rc_bin, &inst.helper("zk-fake-harness"), &["claude"]);
        let file = inst.path("home").join(rc);
        let before = fs::read_to_string(&file).unwrap_or_default();
        let add = format!(
            "case $- in *i*) ;; *) return;; esac\nexport PATH=\"{}:$PATH\"\n{before}",
            rc_bin.join("fakebin").display()
        );
        fs::write(&file, add).unwrap();
        inst.start_daemon_direct();
        let status = wait_for(&format!("claude from {rc}"), PATIENCE, || {
            let status = inst.cli().args(["core", "status"]).run().assert_ok().clone();
            (status["harnesses"] == json!(["claude"])).then_some(status)
        });
        assert_eq!(status["harnesses"], json!(["claude"]), "{shell}");
    }
}

/// Everything under `dir`: each path relative to it, with a file's bytes (`None` for a directory).
fn tree(dir: &Path) -> BTreeMap<String, Option<String>> {
    let mut found = BTreeMap::new();
    let mut open = vec![dir.to_path_buf()];
    while let Some(next) = open.pop() {
        for entry in fs::read_dir(next).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(dir).unwrap().to_str().unwrap().to_owned();
            if path.is_dir() {
                found.insert(name, None);
                open.push(path);
            } else {
                found.insert(name, Some(fs::read_to_string(&path).unwrap()));
            }
        }
    }
    found
}

/// AC-AGENT-16: a core start and a spawn change nothing in the harness config dirs of the environment (an isolated
/// instance: `<h>/providers/`), nor under the fake HOME; the user's Install adds the session hooks and nothing else.
#[test]
fn no_harness_config_written() {
    let claude = r#"{"model":"opus","hooks":{"Stop":[{"hooks":[{"type":"command","command":"true"}]}]}}"#;
    let codex = "model = \"o3\"\n";
    let inst = Instance::builder()
        .fake_harnesses(&["claude", "codex", "pi", "omp", "opencode"])
        .build();
    let opencode = "{\n  \"plugin\": [\"theirs\"]\n}\n";
    for (file, text) in [
        ("claude/settings.json", claude),
        ("claude/CLAUDE.md", "mine\n"),
        ("codex/config.toml", codex),
        ("codex/AGENTS.md", "mine\n"),
        ("omp/agent/settings.json", "{}\n"),
        ("pi/agent/settings.json", "{}\n"),
        ("opencode/tui.jsonc", opencode),
    ] {
        let path = inst.path("providers").join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let before = tree(&inst.path("providers"));
    let omp = "omp/agent/extensions/zookeepr-session.ts";
    let pi = "pi/agent/extensions/zookeepr-session.ts";
    inst.start_daemon_direct();
    let cwd = src(&inst);
    let mut transcript = None;
    for h in ["claude", "codex", "pi", "omp", "opencode"] {
        let r = spawn(&inst, &[h, "--cwd", &cwd]);
        launch_of(&inst, &terminal_id(&r));
        if h == "claude" {
            let id = r["session_id"].as_str().unwrap();
            let file = claude_transcript(&inst.path("providers/claude"), Path::new(&cwd), id);
            wait_for("the fake's transcript", PATIENCE, || file.is_file().then_some(()));
            transcript = Some(file);
        }
    }
    let changes = |after: &BTreeMap<String, Option<String>>| -> BTreeSet<String> {
        let paths = before.keys().chain(after.keys());
        paths
            .filter(|path| before.get(*path) != after.get(*path))
            .cloned()
            .collect()
    };
    let spawned = changes(&tree(&inst.path("providers")));
    // The fake Claude writes its session's transcript itself, as Claude Code does: exactly that file and its dirs.
    let providers = inst.path("providers");
    let transcript = transcript.expect("claude was spawned");
    let harness_own: BTreeSet<String> = transcript
        .ancestors()
        .take(3)
        .map(|path| path.strip_prefix(&providers).unwrap().to_str().unwrap().to_owned())
        .collect();
    assert_eq!(spawned, harness_own, "written before the user agreed");

    // The positive control: Install writes these dirs, so the comparison above looked where writes go.
    TestApp::connect(&inst).set_up_agents();
    let after = tree(&providers);
    let expected: BTreeSet<String> = [
        "claude/settings.json",
        "codex/config.toml",
        "codex/hooks.json",
        "omp/agent/extensions",
        omp,
        "pi/agent/extensions",
        pi,
        "opencode/plugins",
        "opencode/plugins/zookeepr-session",
        "opencode/plugins/zookeepr-session/tui.js",
        "opencode/tui.jsonc",
    ]
    .into_iter()
    .map(str::to_owned)
    .chain(harness_own)
    .collect();
    assert_eq!(changes(&after), expected, "beyond the session hooks");
    let text = |file: &str| after[file].clone().unwrap();
    let parsed = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    // Claude Code: the user's settings with our one `SessionStart` group added.
    let mut settings = parsed(&text("claude/settings.json"));
    let added = settings["hooks"].as_object_mut().unwrap().remove("SessionStart");
    assert_eq!(added, Some(json!([hooks::group(Harness::Claude, Os::Unix)])));
    assert_eq!(settings, parsed(claude));
    // Codex: our group, trusted in `config.toml` beside the user's own lines.
    assert_eq!(
        parsed(&text("codex/hooks.json")),
        json!({"hooks": {"SessionStart": [hooks::group(Harness::Codex, Os::Unix)]}})
    );
    let mut config: toml_edit::DocumentMut = text("codex/config.toml").parse().unwrap();
    assert_eq!(config["features"]["hooks"].as_bool(), Some(true));
    assert_eq!(config["features"].as_table_like().unwrap().len(), 1);
    let state = config["hooks"]["state"].as_table_like().unwrap();
    let keys: Vec<&str> = state.iter().map(|(key, _)| key).collect();
    assert_eq!(keys.len(), 1, "{keys:?}");
    assert!(
        keys[0].ends_with("/providers/codex/hooks.json:session_start:0:0"),
        "{keys:?}"
    );
    assert_eq!(config["hooks"].as_table_like().unwrap().len(), 1);
    config.remove("features");
    config.remove("hooks");
    assert_eq!(config.to_string(), codex);
    assert_eq!(after[omp].as_deref(), Some(hooks::ext::text(Harness::Omp).as_str()));
    assert_eq!(after[pi].as_deref(), Some(hooks::ext::text(Harness::Pi).as_str()));
    inst.assert_sentinels_untouched();
}
