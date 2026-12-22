//! E2E-17 · Isolation of a full product run (M2.X4, M4.X1): the app, a project, a shell tab, an agent of each fake
//! harness, a usage reload (the fixture transport, Claude credentials under `<h>/providers/`) and a statusline
//! reporter post, `core restart` and app quit touch nothing outside `<h>` and write no harness configuration but the session hooks; every
//! process agrees on the layout; two homes with one basename run side by side; a home with spaces and non-ASCII
//! works end to end; the login registration lands under `<h>/autostart/` only.
//!
//! On Linux every `zookeepr` process (CLI calls, the app's bridges and the daemons they start) runs under the strace
//! fs audit (`FsAudit`); the app itself, whose stdout is its control channel, is covered by the read-only,
//! fingerprinted sentinels. Windows has the sentinels and the registration checks.

use std::path::Path;

use serde_json::json;
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::usage::{CLAUDE_URL, claude_200, claude_credentials, http_calls, http_script};
use zookeepr_testkit::{Instance, Must, PATIENCE, TestApp, eventually, wait_for, zk_journey};

use super::app_steps::{connected, new_shell_tab};

/// `project add --folder <h>/src/<name>` through the CLI.
fn add_folder(inst: &Instance, name: &str) {
    let folder = inst.path(&format!("src/{name}"));
    std::fs::create_dir_all(&folder).expect("project dir");
    inst.cli()
        .args(["project", "add", "--folder", folder.to_str().expect("UTF-8")])
        .run()
        .assert_ok();
}

/// The fake harnesses step 1 spawns.
const HARNESSES: [&str; 4] = ["claude", "codex", "pi", "omp"];
/// Above the fixture's 42 %, so the statusline reading is the one the app shows.
const STATUSLINE: &str = r#"{"rate_limits":{"five_hour":{"used_percentage":63.0,"resets_at":4102444800}}}"#;

/// The product run of step 1 on `inst`: app, the agents' setup, project, shell tab, an agent of each fake harness, a usage reload and
/// a reporter post, `core restart`, the app's reconnect, Quit.
fn product_run(inst: &Instance) -> std::path::PathBuf {
    let mut app = AppDriver::launch(inst);
    connected(&mut app);
    TestApp::connect(inst).set_up_agents();
    let proj = app.add_folder_project("proj");
    new_shell_tab(&mut app);
    app.type_text("echo zk-isolated\n");
    app.wait(json!({"path": "$.screen", "contains": "zk-isolated"}));
    let mut claude_terminal = String::new();
    let mut claude_transcript = None;
    for harness in HARNESSES {
        let made = inst
            .cli()
            .args(["agent", "spawn", harness, "--cwd", proj.to_str().must("UTF-8")])
            .run();
        let t = made.assert_ok()["terminal"]["id"]
            .as_str()
            .must("terminal id")
            .to_owned();
        let launch = wait_for(&format!("the fake {harness} runs"), PATIENCE, || {
            inst.fake()
                .launches()
                .into_iter()
                .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t.as_str() && l["mode"] != "help")
        });
        if harness == "claude" {
            claude_terminal = t;
            let id = launch["session"].as_str().must("Claude session id");
            let path = zookeepr_testkit::fake_harness::claude_transcript(&inst.path("providers/claude"), &proj, id);
            wait_for("the fake Claude transcript", PATIENCE, || {
                (std::fs::read(&path).ok().as_deref() == Some(b"{}\n")).then_some(())
            });
            claude_transcript = Some(path);
        }
    }
    app.action("usage.refresh");
    app.wait(json!({"path": "$.usage.answers", "eq": 1}));
    // The poll of the watched window may have fetched first; either way Claude went through the fixture transport.
    assert!(
        http_calls(inst, CLAUDE_URL) >= 1,
        "the reload fetched Claude through the fixture transport"
    );
    let mut reporter = inst.command(inst.zookeepr());
    reporter
        .args(["usage", "report-claude"])
        .env("ZOOKEEPR_TERMINAL_ID", &claude_terminal)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = reporter.spawn().must("run the reporter");
    std::io::Write::write_all(&mut child.stdin.take().must("stdin"), STATUSLINE.as_bytes()).must("post");
    let out = child.wait_with_output().must("the reporter ends");
    assert!(
        out.status.success() && out.stdout.is_empty() && out.stderr.is_empty(),
        "{out:?}"
    );
    super::git_steps::until(&mut app, "the posted statusline reading reaches the app", |s| {
        let readings = s["usage"]["readings"].as_array()?;
        readings
            .iter()
            .any(|r| r["source"] == "claude_statusline")
            .then_some(())
    });
    let before = inst.daemon();
    inst.cli().args(["core", "restart"]).run().assert_ok();
    eventually("a new core serves", PATIENCE, || {
        inst.try_daemon().is_some_and(|d| !d.same_process(&before))
    });
    let state = app.wait(json!({"path": "$.phase", "eq": "connected"}));
    let after = inst.daemon();
    eventually("the app reconnected to the new core", PATIENCE, || {
        app.query()["core_pid"] == after.pid
    });
    assert_eq!(state["projects"].as_array().map(Vec::len), Some(1), "{state:#}");
    app.tray("quit");
    let status = app.wait_exit(PATIENCE).expect("Quit exits the app");
    assert!(status.success(), "{status}");
    inst.cli().args(["core", "stop"]).run().assert_ok();
    claude_transcript.must("Claude transcript")
}

/// The files the session hooks of the agents' setup add to the isolated provider homes (User decisions 2026-12-19,
/// AC-RESUME-28), under `<h>/providers`.
const HOOK_FILES: [&str; 5] = [
    "claude/settings.json",
    "codex/hooks.json",
    "codex/config.toml",
    "omp/agent/extensions/zookeepr-session.ts",
    "pi/agent/extensions/zookeepr-session.ts",
];

/// Every path under `dir` in name order, parents before their children.
fn tree(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut entries: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    let mut out = Vec::new();
    for entry in entries {
        let path = entry.path();
        out.push(path.clone());
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            out.extend(tree(&path));
        }
    }
    out
}

/// Every path under `dir` with its file's bytes (`None` for a dir). Not a [`zookeepr_testkit::instance::fingerprint`]:
/// that counts a dir's size, which NTFS grows for a file added and never shrinks once it is gone.
fn contents(dir: &Path) -> Vec<(std::path::PathBuf, Option<Vec<u8>>)> {
    tree(dir)
        .into_iter()
        .map(|path| {
            let bytes = path
                .is_file()
                .then(|| std::fs::read(&path).must("read a provider file"));
            (path, bytes)
        })
        .collect()
}

/// Removes what appeared under `providers` since `before` (its [`tree`] then), after checking that it is only the
/// session hooks' files, the fake Claude transcript, and the dirs holding them.
fn remove_hooks(providers: &Path, before: &[std::path::PathBuf], transcript: &Path) {
    assert_eq!(
        std::fs::read(transcript).must("read the fake Claude transcript"),
        b"{}\n"
    );
    let mut hooks: Vec<std::path::PathBuf> = HOOK_FILES.iter().map(|f| providers.join(f)).collect();
    hooks.push(transcript.to_path_buf());
    let mut added: Vec<std::path::PathBuf> = tree(providers).into_iter().filter(|p| !before.contains(p)).collect();
    for path in &added {
        assert!(
            hooks.iter().any(|hook| hook.starts_with(path)),
            "{} is neither a session hook nor the fake Claude transcript",
            path.display()
        );
    }
    added.reverse();
    for path in added {
        if path.is_dir() {
            std::fs::remove_dir(&path).must("remove a hook dir");
        } else {
            std::fs::remove_file(&path).must("remove a hook file");
        }
    }
}

/// The entries directly in `dir`.
fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|e| {
            e.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

zk_journey! {
    id = "E2E-17", milestone = "M2", platforms = "linux,windows", tier = "fast",
    fn e2e_17_isolation(j) {
        let inst = j.instance(|b| b.fake_harnesses(&HARNESSES));
        #[cfg(target_os = "linux")]
        let audit = zookeepr_testkit::FsAudit::install(&inst);

        j.step(
            "a full product run, usage and reporter included, touches nothing outside <h>; no harness configuration but \
             the session hooks is written; the isolated flags keep their defaults",
            &["AC-ENV-11", "AC-ENV-12", "AC-ENV-19", "AC-AGENT-16"],
            || {
                claude_credentials(&inst);
                http_script(&inst, &json!({"claude": [claude_200(42.0, 18.0)]}));
                let providers = contents(&inst.path("providers"));
                let before: Vec<std::path::PathBuf> = providers.iter().map(|(path, _)| path.clone()).collect();
                let transcript = product_run(&inst);
                remove_hooks(&inst.path("providers"), &before, &transcript);
                assert!(
                    contents(&inst.path("providers")) == providers,
                    "the harness homes under <h>/providers/ are unchanged but for the session hooks and fake transcript"
                );
                // An agent spawn resolves `$HOME` itself, never anything under it: the isolated harness lookup fences
                // the home off (`agent::sys::fence`).
                #[cfg(target_os = "linux")]
                audit.assert_clean(
                    &[inst.path("home")],
                    &zookeepr_testkit::fs_audit::Allow { roots: Vec::new(), exact: vec![inst.path("home")] },
                );
                inst.assert_sentinels_untouched();
                let layout = inst.layout();
                assert!(layout.is_isolated(), "{layout:?}");
                assert!(!layout.real_home && !layout.network, "{layout:?}");
                for root in [&layout.skills.claude, &layout.skills.agents, &layout.providers.claude] {
                    assert!(root.starts_with(inst.root()), "{} is outside <h>", root.display());
                }
            },
        );

        j.step("the daemon's core.status.paths is the layout the CLI and the app resolve", &["AC-ENV-03"], || {
            let mut app = AppDriver::launch(&inst);
            connected(&mut app);
            let status = inst.daemon().core_status();
            let layout = inst.layout();
            let expected = [
                ("home", layout.home.clone().expect("isolated home")),
                ("config", layout.config.clone()),
                ("state", layout.state.clone()),
                ("run", layout.run.clone()),
                ("socket", layout.socket.clone()),
                ("data", layout.data.clone()),
                ("core", layout.core.clone()),
                ("core_log", layout.core_log()),
                ("core_lock", layout.core_lock()),
                ("spawn_lock", layout.spawn_lock()),
            ];
            for (key, path) in expected {
                assert_eq!(status["paths"][key], json!(path), "paths.{key}: {status}");
            }
            // The app's bridge reached the same socket: the daemon counts it as the app.
            assert_eq!(status["app_attached"], true, "{status}");
            assert_eq!(app.query()["core_pid"], status["pid"]);
            app.tray("quit");
            assert!(app.wait_exit(PATIENCE).is_some_and(|s| s.success()));
        });

        j.step(
            "two homes with the same basename side by side: distinct pids, sockets, locks, units and lists",
            &["AC-ENV-13"],
            || {
                let a = Instance::builder().home_name("home").test_name(j_name()).build();
                let b = Instance::builder().home_name("home").test_name(j_name()).build();
                assert_eq!(a.root().file_name(), b.root().file_name());
                let mut apps = [AppDriver::launch(&a), AppDriver::launch(&b)];
                for app in &mut apps {
                    connected(app);
                }
                let (da, db) = (a.daemon(), b.daemon());
                assert_ne!(da.pid, db.pid);
                assert_ne!(a.socket(), b.socket());
                assert_ne!(a.layout().core_lock(), b.layout().core_lock());
                assert_ne!(a.layout().unit_prefix(), b.layout().unit_prefix());
                apps[0].add_folder_project("proj");
                let in_a = new_shell_tab(&mut apps[0]);
                let listed = TestApp::connect_as(&b, "cli").ok("terminal.list", json!({}));
                assert!(!listed.to_string().contains(&in_a), "{in_a} leaked into the other home: {listed}");
                add_folder(&a, "only-a");
                let projects = b.cli().args(["project", "list"]).run().assert_ok().clone();
                assert_eq!(projects, json!([]), "the other home lists only its own projects");
                for app in &mut apps {
                    app.tray("quit");
                    assert!(app.wait_exit(PATIENCE).is_some_and(|s| s.success()));
                }
                for inst in [&a, &b] {
                    inst.cli().args(["core", "stop"]).run().assert_ok();
                    inst.assert_sentinels_untouched();
                }
            },
        );

        j.step(
            "a home with spaces and non-ASCII works end to end: app, terminal verbs, core stop",
            &["AC-ENV-16", "AC-ENV-20"],
            || {
                let odd = Instance::builder().home_name("zk home/тест-🦒").test_name(j_name()).build();
                assert!(odd.root().to_string_lossy().ends_with("zk home/тест-🦒") || cfg!(windows));
                let mut app = AppDriver::launch(&odd);
                connected(&mut app);
                app.add_folder_project("proj");
                new_shell_tab(&mut app);
                app.type_text("echo zk-odd-home\n");
                app.wait(json!({"path": "$.screen", "contains": "zk-odd-home"}));
                // A program that prints, then stays until the close (`terminal send` arrives with M3.C1).
                #[cfg(unix)]
                let argv: Vec<String> = ["sh", "-c", "echo zk-verbs-ok; exec cat"].map(str::to_owned).to_vec();
                #[cfg(windows)]
                let argv: Vec<String> = vec![
                    zookeepr_testkit::instance::pwsh().to_str().expect("UTF-8").to_owned(),
                    "-NoProfile".to_owned(),
                    "-Command".to_owned(),
                    "'zk-verbs-ok'; Read-Host".to_owned(),
                ];
                // The CLI runs inside a folder project of its own (a terminal belongs to a project, 2026-12-14).
                odd.project();
                let created = odd.cli().args(["terminal", "new", "--"]).args(argv).run();
                let id = created.assert_ok()["id"].as_str().expect("id").to_owned();
                eventually("terminal read shows the output", PATIENCE, || {
                    let read = odd.cli().args(["terminal", "read", &id]).run();
                    read.assert_ok()["text"].as_str().is_some_and(|t| t.lines().any(|l| l.trim_end() == "zk-verbs-ok"))
                });
                odd.cli().args(["terminal", "close", &id, "--force"]).run().assert_ok();
                app.tray("quit");
                assert!(app.wait_exit(PATIENCE).is_some_and(|s| s.success()));
                let stopped = odd.cli().args(["core", "stop"]).run().assert_ok().clone();
                assert_eq!(stopped["stopped"], true, "{stopped}");
                odd.assert_sentinels_untouched();
            },
        );

        j.step(
            "the login registration is only under <h>/autostart/; no persistent unit or Run entry",
            &["AC-PKG-19", "AC-WSL-55"],
            || {
                let registered = entries(&inst.path("autostart"));
                assert!(!registered.is_empty(), "the app registered nothing under <h>/autostart/");
                let install = inst.path("install");
                let mentions_install = registered.iter().any(|name| {
                    std::fs::read_to_string(inst.path("autostart").join(name))
                        .is_ok_and(|text| text.contains(install.to_str().expect("UTF-8")))
                });
                assert!(mentions_install, "the entry starts this instance's app: {registered:?}");
                assert_no_persistent_registration(&inst);
            },
        );
    }
}

/// The test name for the side instances (their artefacts and leak checks).
fn j_name() -> &'static str {
    "e2e_17_isolation"
}

/// No systemd unit file of this instance in the real user's unit dir (only transient units are allowed).
#[cfg(target_os = "linux")]
fn assert_no_persistent_registration(inst: &Instance) {
    let prefix = inst.layout().unit_prefix();
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".config")));
    if let Some(config) = config {
        let units = entries(&config.join("systemd/user"));
        assert!(
            units.iter().all(|u| !u.starts_with(&prefix)),
            "a persistent unit of this instance: {units:?}"
        );
    }
}

/// No `HKCU\…\Run` value names this instance's app.
#[cfg(windows)]
fn assert_no_persistent_registration(inst: &Instance) {
    let out = std::process::Command::new("reg")
        .args(["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run"])
        .output()
        .expect("reg query");
    let text = String::from_utf8_lossy(&out.stdout);
    let install = inst.path("install");
    assert!(
        !text.contains(install.to_str().expect("UTF-8")),
        "a Run value of this instance: {text}"
    );
}
