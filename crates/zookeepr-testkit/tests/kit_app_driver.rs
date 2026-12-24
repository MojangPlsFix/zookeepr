//! `AppDriver` (testing/E2E.md §2.6, M2.X3) against the real `zookeepr-app --e2e-control stdio` of
//! `target/e2e/bin/`: the headless window over the production `core connect`, a shell tab end to end, the
//! palette's text keys, and an app crash with a relaunch on the same home.
#![cfg(any(target_os = "linux", windows))]

use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::{AppDriver, pseudo_env};
use zookeepr_testkit::{Cli, Instance, PATIENCE, eventually, procs};

fn connected(app: &mut AppDriver) -> Value {
    app.wait(json!({"path": "$.phase", "eq": "connected"}))
}

/// Opens a shell tab with the `tab.new_shell` chord (`tab.new` opens the chooser once an agent program is installed,
/// M3.U7) and waits for its shell prompt; returns the terminal's id. The tab shows at
/// once under a `pending:` placeholder id until the core's `terminal.new` answer; the prompt is painted only on the
/// attached terminal, whose id the core keeps.
fn new_shell_tab(app: &mut AppDriver, tabs_before: usize) -> String {
    // A terminal belongs to a project: the tab opens in the selected worktree (2026-12-14).
    app.wait(json!({"path": "$.selected_worktree", "exists": true}));
    app.keys_for("tab.new_shell");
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
    inst.project();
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

    app.add_folder_project("proj");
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

/// A server of `ZOOKEEPR_TEST_ENVS` is an environment of the app beside the native one, over its own bridge to the core
/// of another instance.
#[test]
fn a_test_server_is_connected_beside_the_native_environment() {
    let (here, server) = (Instance::builder().build(), Instance::builder().build());
    let mut app = AppDriver::launch_env(&here, &[], &[pseudo_env(&[("ssh:build", &server)])]);
    app.wait(json!({"path": "$.facts.envs[1].phase", "eq": "connected"}));
    let state = connected(&mut app);
    let ids: Vec<&Value> = state["facts"]["envs"]
        .as_array()
        .expect("envs")
        .iter()
        .map(|e| &e["id"])
        .collect();
    assert_eq!(ids, ["native", "ssh:build"], "{state:#}");
    assert_ne!(here.daemon().pid, server.daemon().pid);
    assert_eq!(app.bridges().len(), 2, "{:?}", app.bridges());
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

/// A git repository with a bare origin (so `origin/main`, the default base, exists), added from the palette of
/// a launched app; returns the repository, the app and the main checkout's id.
fn repo_in_app(inst: &Instance) -> (std::path::PathBuf, AppDriver, String) {
    let repo = inst.path("test").join("zkrepo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    git(inst, &repo, &["init", "-q", "-b", "main"]);
    git(inst, &repo, &["commit", "-q", "--allow-empty", "-m", "first"]);
    let origin = inst.path("test").join("origin.git");
    let origin = origin.to_str().expect("utf-8 path");
    git(inst, &repo, &["init", "-q", "--bare", origin]);
    git(inst, &repo, &["remote", "add", "origin", origin]);
    git(inst, &repo, &["push", "-q", "-u", "origin", "main"]);
    let mut app = AppDriver::launch(inst);
    connected(&mut app);
    app.action("project.add");
    app.wait(json!({"path": "$.prompt_open", "eq": true}));
    app.type_text(repo.to_str().expect("utf-8 path"));
    app.keys("enter");
    let state = app.wait(json!({"path": "$.worktrees", "len": 1}));
    let main = state["worktrees"][0]["id"].as_str().expect("main id").to_owned();
    app.wait(json!({"path": "$.selected_worktree", "eq": main}));
    (repo, app, main)
}

/// `Ctrl+Shift+N`, `branch`, Enter: waits for the new worktree (the tree then lists `listed`) to be current with
/// one active shell tab whose prompt is painted; returns its id and folder.
fn new_worktree(app: &mut AppDriver, branch: &str, listed: usize) -> (String, std::path::PathBuf) {
    app.keys_for("worktree.create");
    app.wait(json!({"path": "$.palette.path", "eq": "New worktree ›"}));
    app.type_text(branch);
    app.wait(json!({"path": "$.palette.query", "eq": branch}));
    app.keys("enter");
    let state = app.wait(json!({"path": "$.worktrees", "len": listed}));
    let created = state["worktrees"]
        .as_array()
        .and_then(|ws| ws.iter().find(|w| w["branch"] == branch))
        .expect("the new worktree")
        .clone();
    let id = created["id"].as_str().expect("id").to_owned();
    app.wait(json!({"path": "$.selected_worktree", "eq": id}));
    let state = app.wait(json!({"path": "$.tabs", "len": 1}));
    assert_eq!(state["tabs"][0]["active"], true, "{state:#}");
    assert_eq!(state["palette"], Value::Null, "no further step (AC-WT-06): {state:#}");
    app.wait(json!({"path": "$.notice", "exists": false}));
    app.wait(json!({"path": "$.input_held", "eq": false}));
    app.wait(json!({"path": "$.screen[0]", "exists": true}));
    (id, std::path::PathBuf::from(created["path"].as_str().expect("path")))
}

fn has_branch(repo: &std::path::Path, branch: &str) -> bool {
    let out = std::process::Command::new("git")
        .args(["branch", "--list", branch])
        .current_dir(repo)
        .output()
        .expect("git branch");
    String::from_utf8_lossy(&out.stdout).contains(branch)
}

/// M2.U3 end to end (AC-WT-05, AC-MODAL-38, D35): `Ctrl+Shift+N` → `login-fix` → Enter creates the worktree, which
/// becomes current with one focused shell tab running in it; Remove worktree asks first, `Delete worktree` with
/// `Also delete branch` checked is refused by the core while dirty and offered as a discard, then the worktree,
/// its tab, its folder and its (merged) branch go.
#[test]
fn new_worktree_opens_a_shell_then_delete_asks_and_forces() {
    let inst = Instance::builder().git_shim().build();
    let (repo, mut app, _) = repo_in_app(&inst);
    let (_, path) = new_worktree(&mut app, "login-fix", 2);
    // The shell runs in the new worktree: its directory name on a line of its own. PowerShell clears the screen
    // first: how its line editor leaves the command row (ConPTY may mark it soft-wrapped, which the screen's text
    // joins with the next row) is then out of the picture.
    app.type_text(if cfg!(windows) {
        "Clear-Host; Split-Path -Leaf $PWD\n"
    } else {
        "basename \"$PWD\"\n"
    });
    app.wait(json!({"path": "$.screen", "contains": "login-fix"}));

    std::fs::write(path.join("scratch.txt"), "wip").expect("dirty the worktree");
    app.action("worktree.remove");
    let state = app.wait(json!({"path": "$.dialog.title", "eq": "Remove a worktree?"}));
    assert_eq!(state["dialog"]["alternate"], "Remove from list", "{state:#}");
    assert_eq!(state["dialog"]["action"], "Delete worktree", "{state:#}");
    assert_eq!(state["dialog"]["option"], "Also delete branch login-fix", "{state:#}");
    assert_eq!(state["worktrees"].as_array().map(Vec::len), Some(2), "nothing sent yet");
    app.click("dialog.option");
    app.click("dialog.btn:action");
    app.wait(json!({"path": "$.dialog.title", "eq": "Discard uncommitted changes?"}));
    assert!(path.is_dir(), "the refusal removed nothing");
    app.click("dialog.btn:action");
    app.wait(json!({"path": "$.worktrees", "len": 1}));
    app.wait(json!({"path": "$.tabs", "len": 0}));
    app.wait(json!({"path": "$.dialog", "exists": false}));
    eventually("the folder is deleted", PATIENCE, || !path.exists());
    eventually("the merged branch is deleted", PATIENCE, || {
        !has_branch(&repo, "login-fix")
    });
}

/// AC-WT-14, AC-WTREE-33, AC-MODAL-38. "Remove from list" (user 2026-12-15): the worktree leaves the tree and its tab closes (asking first while a
/// program runs in it), while its folder, git worktree and branch stay and `worktree list` shows it hidden; picked
/// as an existing checkout in the new-worktree step, it comes back and becomes current.
#[test]
fn remove_from_list_hides_until_picked_again() {
    let inst = Instance::builder().git_shim().build();
    let (repo, mut app, _) = repo_in_app(&inst);
    let (id, path) = new_worktree(&mut app, "login-fix", 2);
    if cfg!(unix) {
        app.type_text("sleep 600\n");
        // The confirmation reads the core's foreground program at that moment: under load the shell may not have
        // started `sleep` yet when the dialog is confirmed, so wait until the core reports it.
        eventually("the core sees sleep in front", PATIENCE, || {
            let listed = Cli::new(&inst).args(["terminal", "list"]).run();
            listed
                .assert_ok()
                .as_array()
                .is_some_and(|ts| ts.iter().any(|t| t["foreground"] == "sleep"))
        });
    }
    app.action("worktree.remove");
    app.wait(json!({"path": "$.dialog.title", "eq": "Remove a worktree?"}));
    app.click("dialog.btn:alternate");
    if cfg!(unix) {
        let state = app.wait(json!({"path": "$.dialog.title", "eq": "Close a running program?"}));
        assert_eq!(state["dialog"]["action"], "Remove from list", "{state:#}");
        assert_eq!(state["worktrees"].as_array().map(Vec::len), Some(2), "nothing sent yet");
        app.click("dialog.btn:action");
    }
    app.wait(json!({"path": "$.worktrees", "len": 1}));
    app.wait(json!({"path": "$.tabs", "len": 0}));
    app.wait(json!({"path": "$.dialog", "exists": false}));
    assert!(path.is_dir(), "the folder stays");
    assert!(has_branch(&repo, "login-fix"), "the branch stays");
    let listed = Cli::new(&inst).args(["worktree", "list"]).run();
    let listed = listed.assert_ok().clone();
    let hidden = listed
        .as_array()
        .and_then(|ws| ws.iter().find(|w| w["id"] == id.as_str()))
        .unwrap_or_else(|| panic!("worktree list shows it: {listed:#}"));
    assert_eq!(hidden["hidden"], true, "{listed:#}");

    // Picked as an existing checkout: listed again and current, nothing created.
    app.keys_for("worktree.create");
    app.wait(json!({"path": "$.palette.path", "eq": "New worktree ›"}));
    app.type_text("login-fix");
    app.wait(json!({"path": "$.palette.query", "eq": "login-fix"}));
    app.wait(json!({"path": "$.palette.selected", "eq": "branch:login-fix"}));
    app.keys("enter");
    app.wait(json!({"path": "$.worktrees", "len": 2}));
    app.wait(json!({"path": "$.selected_worktree", "eq": id}));
    let listed = Cli::new(&inst).args(["worktree", "list"]).run();
    let listed = listed.assert_ok().clone();
    assert!(
        listed
            .as_array()
            .is_some_and(|ws| ws.iter().all(|w| w.get("hidden").is_none())),
        "{listed:#}"
    );
}

/// A key typed twice in a row reaches the shell twice, not three times: each press is followed by its release,
/// which ConPTY's win32-input mode needs (Windows; on Linux the same keys in legacy mode).
#[test]
fn repeated_keys_reach_the_shell_once_each() {
    let inst = Instance::builder().build();
    inst.project();
    let mut app = AppDriver::launch(&inst);
    connected(&mut app);
    app.add_folder_project("proj");
    new_shell_tab(&mut app, 0);
    app.type_text("echo zk-odd--home-3000\n");
    app.wait(json!({"path": "$.screen", "contains": "zk-odd--home-3000"}));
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
    inst.project();
    let mut app = AppDriver::launch(&inst);
    connected(&mut app);
    app.add_folder_project("proj");
    let tab = new_shell_tab(&mut app, 0);
    app.type_text("echo before\n");
    app.wait(json!({"path": "$.screen", "contains": "before"}));
    let (_, bridge) = app.bridges().into_iter().next().expect("a bridge");
    let bridge_start = procs::start_time(bridge).expect("the bridge runs");
    let core = inst.daemon();
    // The selection is written to `ui.json` on the app's debounce (its virtual clock); a kill before it fires would
    // relaunch on the previous worktree, which has no tab.
    let selected = app.query()["selected_worktree"].clone();
    app.advance(Duration::from_millis(600));
    let ui = inst.state().join("ui.json");
    eventually("ui.json holds the tab's worktree", PATIENCE, || {
        std::fs::read_to_string(&ui)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .is_some_and(|doc| doc["selection"]["native"]["worktree"] == selected)
    });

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
    let mut bus = match FakeSessionBus::start() {
        Ok(bus) => bus,
        Err(why) => return zookeepr_testkit::skip_without("dbus", &why),
    };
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
            Some("Settings".to_owned()),
            None,
            Some("Quit (terminals keep running)".to_owned()),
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
