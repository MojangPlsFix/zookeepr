//! Steps of the journeys that drive the real app across two environments and by mouse (E2E-18): the second
//! environment (`wsl:Fake`, another instance's core reached through `ZOOKEEPR_TEST_ENVS`), clicks on the rail and
//! the tree, shell tabs checked for live input, notifications from a shell, and a working fake agent to close.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::{AppDriver, pseudo_env};
use zookeepr_testkit::journey::Journey;
use zookeepr_testkit::{GitFixture, Instance, PATIENCE, Repo, wait_for};

use crate::app_steps::new_shell_tab;
use crate::git_steps::{ok, s, until};

/// The pseudo distro's environment id.
pub const FAKE: &str = "wsl:Fake";

/// Two instances, each with a git repository: `a` is the app's native environment, `b` its pseudo distro.
pub struct TwoEnvs {
    pub a: Instance,
    pub b: Instance,
    pub repo_a: Repo,
}

/// A repository `name` (origin with two commits on `main`, one clone) in a git-fixture instance.
pub fn repo(inst: &Instance, name: &str) -> Repo {
    Repo::builder(inst)
        .origin(name, |o| o.commits("main", 2))
        .clone(name)
        .build()
}

/// The two instances; `b`'s repository is already a project of its core (added through its CLI, in its own
/// path syntax, since the app treats a distro's paths as Linux paths).
pub fn two_envs(j: &mut Journey) -> TwoEnvs {
    let a = j.instance(|b| b.git_fixture().fake_harnesses(&["claude"]));
    fake_claude(&a);
    let b = j.instance(|b| b.git_fixture());
    let repo_a = repo(&a, "app");
    let repo_b = repo(&b, "lib");
    ok(&b, &["project", "add", s(&repo_b.root)]);
    TwoEnvs { a, b, repo_a }
}

/// The app of `t.a` with `t.b` as the running distro `wsl:Fake`, once both environments are connected.
pub fn launch_two(t: &TwoEnvs) -> AppDriver {
    let mut app = AppDriver::launch_env(&t.a, &[], &[pseudo_env(&[(FAKE, &t.b)])]);
    // `$.phase` is only the shown environment's; the distro's link comes up on its own, and what its core does
    // before then (a `--focus`, an add) never reaches the app.
    until(&mut app, "both environments connected", |state| {
        let envs = state["facts"]["envs"].as_array()?;
        (envs.len() == 2 && envs.iter().all(|e| e["phase"] == "connected")).then_some(())
    });
    app
}

/// The main worktree id of `inst`'s project `name`.
pub fn main_worktree(inst: &Instance, name: &str) -> String {
    let listed = ok(inst, &["worktree", "list", "--project", name]);
    let main = listed
        .as_array()
        .and_then(|ws| ws.iter().find(|w| w["main"] == true))
        .unwrap_or_else(|| panic!("{name} has no main worktree: {listed}"));
    main["id"].as_str().expect("worktree id").to_owned()
}

/// Selects environment `id` with a click on its rail button; returns the state once the window shows it.
#[track_caller]
pub fn select_env(app: &mut AppDriver, id: &str) -> Value {
    app.click_shown(&format!("rail.env:{id}"));
    app.wait(json!({"path": "$.facts.env", "eq": id}))
}

/// Selects worktree `id` with a click on its tree row.
#[track_caller]
pub fn open_worktree(app: &mut AppDriver, id: &str) {
    app.click_shown(&format!("panel.tree.row:{id}"));
    app.wait(json!({"path": "$.selected_worktree", "eq": id}));
}

/// A new shell tab in the selected worktree, checked live (it echoes a probe); returns its terminal id.
#[track_caller]
pub fn live_shell(app: &mut AppDriver) -> String {
    let tab = new_shell_tab(app);
    app.check_invariants();
    tab
}

/// Runs `echo zk$((x*y))` in the visible shell (`sh` and PowerShell print the same) and waits for `zk<x*y>`, which
/// the typed line does not contain.
#[track_caller]
pub fn echo_product(app: &mut AppDriver, x: u32, y: u32) {
    app.type_text(&format!("echo zk$(({x}*{y}))\n"));
    let want = format!("zk{}", x * y);
    until(app, &format!("{want} on the visible tab"), |state| {
        screen_has(state, &want).then_some(())
    });
}

/// Whether the visible tab's screen contains `text`.
pub fn screen_has(state: &Value, text: &str) -> bool {
    state["screen"]
        .as_array()
        .is_some_and(|lines| lines.iter().any(|l| l.as_str().is_some_and(|l| l.contains(text))))
}

/// `zookeepr notify <body>` from the visible shell while the window is unfocused (a watched tab raises no
/// toast); returns the recorded toast's id once it is there, with the window focused again.
#[track_caller]
pub fn notify_from_shell(app: &mut AppDriver, body: &str) -> String {
    app.window_focus(false);
    app.type_text(&format!("zookeepr notify {body}\n"));
    let id = until(app, &format!("the toast {body}"), |state| {
        state["toasts"]
            .as_array()?
            .iter()
            .find(|t| t["body"] == body)
            .map(|t| t["id"].clone())
    });
    app.window_focus(true);
    id.as_str().expect("toast id").to_owned()
}

/// The fake `claude` every agent of these journeys runs: it waits for its control channel.
pub fn fake_claude(inst: &Instance) {
    inst.fake().plan("[default]\nscript = \"ctl.zkfake\"\n");
    inst.fake().script("ctl.zkfake", "wait ctl\n");
}

/// A fake `claude` spawned through `inst`'s CLI in the main checkout of `project`, reporting `working`, and made
/// the visible tab with a click on its tab; returns its terminal id. Closing it asks first (AC-TABS-20).
#[track_caller]
pub fn working_agent(app: &mut AppDriver, inst: &Instance, project: &str) -> String {
    let listed = ok(inst, &["worktree", "list", "--project", project]);
    let main = listed
        .as_array()
        .and_then(|ws| ws.iter().find(|w| w["main"] == true))
        .expect("main worktree");
    let cwd = main["path"].as_str().expect("path");
    let spawned = ok(inst, &["agent", "spawn", "claude", "--cwd", cwd]);
    let tab = spawned["terminal"]["id"].as_str().expect("terminal id").to_owned();
    let launch = wait_for("the fake launch", PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == tab.as_str())
    });
    inst.fake()
        .ctl(launch["pid"].as_u64().expect("pid"))
        .send("emit 7501 state=working msg=\"Building\"");
    wait_for("the agent working", PATIENCE, || {
        let list = ok(inst, &["terminal", "list"]);
        list.as_array()?
            .iter()
            .any(|x| x["id"] == tab.as_str() && x["status"]["word"] == "working")
            .then_some(())
    });
    app.click_shown(&format!("tabs.tab:{tab}"));
    app.wait(json!({"path": "$.active_tab", "eq": tab}));
    tab
}

/// A git repository with one commit at `dir` (made with `inst`'s environment), outside the git fixture.
pub fn plain_repo(inst: &Instance, dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).expect("create the repository dir");
    let identity = ["-c", "user.name=zk", "-c", "user.email=zk@example.invalid"];
    for args in [
        &["init", "-q", "-b", "main"][..],
        &[&identity[..], &["commit", "-q", "--allow-empty", "-m", "one"]].concat(),
    ] {
        let status = inst
            .command("git")
            .args(args)
            .current_dir(dir)
            .status()
            .expect("run git");
        assert!(status.success(), "git {args:?}: {status}");
    }
    dir.to_owned()
}
