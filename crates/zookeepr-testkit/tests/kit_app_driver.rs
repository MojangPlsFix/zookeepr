//! `AppDriver` (testing/E2E.md §2.6, M2.X3) against the real `zookeepr-app --e2e-control stdio` of
//! `target/e2e/bin/`: the headless window over the production `core connect`, a shell tab end to end, the
//! palette's text keys, and an app crash with a relaunch on the same home.
#![cfg(any(target_os = "linux", windows))]

use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::{Instance, PATIENCE, eventually, procs};

fn connected(app: &mut AppDriver) -> Value {
    app.wait(json!({"path": "$.phase", "eq": "connected"}))
}

/// Opens a tab with the `tab.new` chord and waits for its shell prompt; returns the terminal's id. The tab shows at
/// once under a `pending:` placeholder id until the core's `terminal.new` answer; the prompt is painted only on the
/// attached terminal, whose id the core keeps.
fn new_shell_tab(app: &mut AppDriver, tabs_before: usize) -> String {
    app.keys_for("tab.new");
    app.wait(json!({"path": "$.tabs", "len": tabs_before + 1}));
    app.wait(json!({"path": "$.input_held", "eq": false}));
    // The shell is ready once its prompt is painted.
    let state = app.wait(json!({"path": "$.screen[0]", "exists": true}));
    let id = state["active_tab"].as_str().expect("the new tab is active").to_owned();
    assert!(
        !id.starts_with("pending:"),
        "an attached tab has its terminal id: {state:#}"
    );
    id
}

/// A shell tab end to end: open it, type `echo hi`, read `hi` on its own line of the mirror, close it; then the
/// tray's Quit exits the app and leaves the core running.
#[test]
fn tab_echo_hi_in_the_mirror_then_close() {
    let inst = Instance::builder().build();
    let mut app = AppDriver::launch(&inst);
    let state = connected(&mut app);
    assert_eq!(state["window_open"], true, "{state:#}");
    assert_eq!(state["tray_menu"][0], "Open zookeepr", "{state:#}");
    assert!(
        state["ids"]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|i| i["id"] == "window.root"))
    );
    let bridges = app.bridges();
    assert!(
        matches!(bridges.as_slice(), [(env, pid)] if env == "native" && *pid != app.pid()),
        "{bridges:?}"
    );

    new_shell_tab(&mut app, 0);
    app.type_text("echo hi\n");
    app.wait(json!({"path": "$.screen", "contains": "hi"}));

    app.keys_for("tab.close");
    app.wait(json!({"path": "$.tabs", "len": 0}));

    let core = inst.daemon();
    app.tray("quit");
    let status = app.wait_exit(PATIENCE).expect("Quit exits the app");
    assert!(status.success(), "{status}");
    assert_eq!(
        app.exit_event.as_ref().map(|e| e["reason"].clone()),
        Some(json!("quit"))
    );
    assert_eq!(inst.daemon().pid, core.pid, "Quit leaves the core running");
}

/// `git` in `dir` with the instance's environment and a fixed identity.
fn git(inst: &Instance, dir: &std::path::Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .args(["-c", "user.name=N. Okafor", "-c", "user.email=n.okafor@fastmail.com"])
        .args(args)
        .current_dir(dir)
        .envs(
            inst.env()
                .iter()
                .filter(|(k, _)| k != "PATH")
                .map(|(k, v)| (k.as_str(), v.as_str())),
        )
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// M2.U3 end to end (AC-WT-05, AC-MODAL-38, D35): a repository added from the palette, `Ctrl+Shift+N` →
/// `login-fix` → Enter creates the worktree, which becomes current with one focused shell tab running in it; the
/// palette's Remove worktree asks first, the core refuses it while dirty and the dialog offers to discard, and the
/// worktree, its tab and its folder go (the branch stays).
#[test]
fn new_worktree_opens_a_shell_then_remove_asks_and_forces() {
    let inst = Instance::builder().git_shim().build();
    let repo = inst.path("test").join("zkrepo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    git(&inst, &repo, &["init", "-q", "-b", "main"]);
    git(&inst, &repo, &["commit", "-q", "--allow-empty", "-m", "first"]);
    // A bare origin, so `origin/main` (the default base) exists.
    let origin = inst.path("test").join("origin.git");
    git(
        &inst,
        &repo,
        &["init", "-q", "--bare", origin.to_str().expect("utf-8 path")],
    );
    git(
        &inst,
        &repo,
        &["remote", "add", "origin", origin.to_str().expect("utf-8 path")],
    );
    git(&inst, &repo, &["push", "-q", "-u", "origin", "main"]);
    let mut app = AppDriver::launch(&inst);
    connected(&mut app);

    // Add project from the palette.
    app.action("project.add");
    app.wait(json!({"path": "$.prompt_open", "eq": true}));
    app.type_text(repo.to_str().expect("utf-8 path"));
    app.keys("enter");
    let state = app.wait(json!({"path": "$.worktrees", "len": 1}));
    let main = state["worktrees"][0]["id"].as_str().expect("main id").to_owned();
    app.wait(json!({"path": "$.selected_worktree", "eq": main}));

    // New worktree: one Enter creates it and opens one focused shell tab in it.
    app.keys_for("worktree.create");
    app.wait(json!({"path": "$.palette.path", "eq": "New worktree ›"}));
    app.type_text("login-fix");
    app.wait(json!({"path": "$.palette.query", "eq": "login-fix"}));
    app.keys("enter");
    let state = app.wait(json!({"path": "$.worktrees", "len": 2}));
    let created = state["worktrees"]
        .as_array()
        .and_then(|ws| ws.iter().find(|w| w["branch"] == "login-fix"))
        .expect("the login-fix worktree")
        .clone();
    let id = created["id"].as_str().expect("id").to_owned();
    let path = std::path::PathBuf::from(created["path"].as_str().expect("path"));
    app.wait(json!({"path": "$.selected_worktree", "eq": id}));
    let state = app.wait(json!({"path": "$.tabs", "len": 1}));
    assert_eq!(state["tabs"][0]["active"], true, "{state:#}");
    assert_eq!(state["palette"], Value::Null, "no further step (AC-WT-06): {state:#}");
    app.wait(json!({"path": "$.notice", "exists": false}));
    app.wait(json!({"path": "$.input_held", "eq": false}));
    app.wait(json!({"path": "$.screen[0]", "exists": true}));
    // The shell runs in the new worktree: its directory name on a line of its own.
    app.type_text(if cfg!(windows) {
        "Split-Path -Leaf $PWD\n"
    } else {
        "basename \"$PWD\"\n"
    });
    app.wait(json!({"path": "$.screen", "contains": "login-fix"}));

    // Remove: asks first; dirty is refused by the core and offered as a discard; then everything goes.
    std::fs::write(path.join("scratch.txt"), "wip").expect("dirty the worktree");
    app.action("worktree.remove");
    let state = app.wait(json!({"path": "$.dialog.title", "eq": "Remove a worktree?"}));
    assert_eq!(state["dialog"]["alternate"], "Remove and delete branch", "{state:#}");
    assert_eq!(state["worktrees"].as_array().map(Vec::len), Some(2), "nothing sent yet");
    app.click("dialog.btn:action");
    app.wait(json!({"path": "$.dialog.title", "eq": "Discard uncommitted changes?"}));
    assert!(path.is_dir(), "the refusal removed nothing");
    app.click("dialog.btn:action");
    app.wait(json!({"path": "$.worktrees", "len": 1}));
    app.wait(json!({"path": "$.tabs", "len": 0}));
    app.wait(json!({"path": "$.dialog", "exists": false}));
    eventually("the folder is deleted", PATIENCE, || !path.exists());
    let branches = std::process::Command::new("git")
        .args(["branch", "--list", "login-fix"])
        .current_dir(&repo)
        .output()
        .expect("git branch");
    assert!(
        String::from_utf8_lossy(&branches.stdout).contains("login-fix"),
        "the branch is kept"
    );
}

/// The palette's query field edits with the text input's keys in the real app: `abc`, Backspace → `ab`.
#[test]
fn palette_query_backspace() {
    let inst = Instance::builder().build();
    let mut app = AppDriver::launch(&inst);
    connected(&mut app);
    app.keys_for("palette.open");
    app.wait(json!({"path": "$.palette.query", "eq": ""}));
    app.type_text("abc");
    app.wait(json!({"path": "$.palette.query", "eq": "abc"}));
    app.keys("backspace");
    app.wait(json!({"path": "$.palette.query", "eq": "ab"}));
    app.keys("escape");
    app.wait(json!({"path": "$.palette", "exists": false}));
}

/// `AppDriver::kill` is an app crash: its bridge ends with it and the core keeps the terminal; the relaunched app
/// on the same home reconnects and shows the same tab with its output.
#[test]
fn kill_and_relaunch_keeps_the_terminal() {
    let inst = Instance::builder().build();
    let mut app = AppDriver::launch(&inst);
    connected(&mut app);
    let tab = new_shell_tab(&mut app, 0);
    app.type_text("echo before\n");
    app.wait(json!({"path": "$.screen", "contains": "before"}));
    let (_, bridge) = app.bridges().into_iter().next().expect("a bridge");
    let bridge_start = procs::start_time(bridge).expect("the bridge runs");
    let core = inst.daemon();

    app.kill();
    eventually("the bridge ends with the app", PATIENCE, || {
        !procs::alive(bridge, bridge_start)
    });

    app.relaunch();
    connected(&mut app);
    assert_eq!(inst.daemon().pid, core.pid, "the same core");
    let state = app.wait(json!({"path": "$.tabs[0].id", "eq": tab}));
    assert_eq!(state["tabs"].as_array().map(Vec::len), Some(1), "{state:#}");
    app.click(&format!("tabs.tab:{tab}"));
    app.wait_within(
        json!({"path": "$.screen", "contains": "before"}),
        Duration::from_secs(20),
    );
}

/// The tray suites' setup (INT-15, E2E-16; AC-TRAY-02, AC-TRAY-03, AC-TRAY-04): on a `FakeSessionBus` the app shows
/// its real StatusNotifierItem; its menu's Open brings the closed window back; once the host goes, closing the
/// window quits and the item leaves the bus.
#[cfg(target_os = "linux")]
#[test]
fn real_tray_on_the_fake_session_bus() {
    use zookeepr_testkit::bus::FakeSessionBus;
    use zookeepr_testkit::wait_for;

    // The bus is dropped before the instance, whose leak check would see its `dbus-daemon`.
    let inst = Instance::builder().build();
    let Some(mut bus) = FakeSessionBus::start() else { return };
    let mut app = AppDriver::launch_env(&inst, &[], &[bus.env()]);
    let state = connected(&mut app);
    assert_eq!(state["tray"]["kind"], "sni", "{state:#}");
    let name = wait_for("the item to register", PATIENCE, || {
        bus.registrations().first().cloned()
    });
    let labels: Vec<Option<String>> = bus.menu(&name).into_iter().map(|(_, label)| label).collect();
    assert_eq!(
        labels,
        [
            Some("Open zookeepr".to_owned()),
            None,
            Some("Quit".to_owned()),
            Some("Quit and stop all terminals".to_owned())
        ]
    );

    app.window_close();
    app.wait(json!({"path": "$.window_open", "eq": false}));
    bus.click(&name, "Open zookeepr");
    app.wait(json!({"path": "$.window_open", "eq": true}));

    bus.remove_host();
    app.wait(json!({"path": "$.tray.host", "eq": false}));
    app.window_close();
    let status = app.wait_exit(PATIENCE).expect("closing without a tray host quits");
    assert!(status.success(), "{status}");
    eventually("the item to leave the bus", PATIENCE, || !bus.has_owner(&name));
}
