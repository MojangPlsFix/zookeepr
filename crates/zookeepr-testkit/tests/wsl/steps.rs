//! Steps the WSL journeys share (testing/E2E.md §3.3): the real app showing only the test distros (`ZOOKEEPR_TEST_ENVS`
//! real entries), a stopped distro started from its notice, a distro kept running by a held `wsl.exe`, a git
//! repository inside the distro, and the deployed core's files.

use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::{AppDriver, TEST_ENVS};
use zookeepr_testkit::wsl::{Distro, WslSide, wsl_command};
use zookeepr_testkit::{Instance, Must, PATIENCE, journey, sh_quote, wait_for};

use crate::app_steps::shows;
use crate::envs2_steps::rail;
use crate::git_steps::until;

/// The app of `inst` showing `native` and the real `distros` (no other distro of the machine).
pub fn launch_real(inst: &Instance, distros: &[&Distro]) -> AppDriver {
    AppDriver::launch_env(inst, &[], &[real_envs(distros)])
}

/// [`launch_real`] with extra arguments (`--background`: the login launch).
pub fn launch_real_with(inst: &Instance, args: &[&str], distros: &[&Distro]) -> AppDriver {
    AppDriver::launch_env(inst, args, &[real_envs(distros)])
}

fn real_envs(distros: &[&Distro]) -> (String, String) {
    let list: Vec<Value> = distros
        .iter()
        .map(|d| json!({"id": d.env_id(), "real": true}))
        .collect();
    (TEST_ENVS.to_owned(), Value::Array(list).to_string())
}

/// A `wsl.exe -d <distro> --exec sleep` child: the distro runs while it lives (killed on drop).
pub struct Held(Child);

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts `distro` and keeps it running until the returned handle drops.
pub fn hold(distro: &Distro) -> Held {
    let child = wsl_command()
        .args(["--distribution", distro.name(), "--exec", "/bin/sleep", "86400"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .must("hold the distro");
    wait_for(&format!("{} running", distro.name()), PATIENCE, || {
        distro.is_running().then_some(())
    });
    Held(child)
}

/// Selects the distro's rail button; a stopped one is started from its notice and confirmed (D37); returns once the
/// app is connected to its core.
#[track_caller]
pub fn select_and_start(app: &mut AppDriver, distro: &Distro) -> Value {
    let id = distro.env_id();
    app.click_shown(&format!("rail.env:{id}"));
    app.wait(json!({"path": "$.facts.env", "eq": id}));
    let state = app.query();
    if rail(&state, &id)["state"] == "Stopped" {
        until(app, "the stopped notice", |s| {
            shows(s, "panel.notice.action:stopped").then_some(())
        });
        app.click_shown("panel.notice.action:stopped");
        app.wait(json!({"path": "$.palette", "exists": true}));
        app.keys("enter");
    }
    // A first connect deploys the core: the musl test build is tens of MB through the `wsl.exe` pipe.
    app.wait_within(json!({"path": "$.phase", "eq": "connected"}), Duration::from_secs(180))
}

/// Watches for `window` that `check` stays true (an observation window, E2E.md §2.12 rule 2), pumping the app.
#[track_caller]
pub fn observe(app: &mut AppDriver, what: &str, window: Duration, mut check: impl FnMut() -> bool) {
    let start = Instant::now();
    while start.elapsed() < window {
        assert!(check(), "{what} broke after {:?}", start.elapsed());
        app.idle();
    }
}

/// A git repository `name` with one commit in the side's distro, under the default user's home; its path.
pub fn distro_repo(side: &WslSide, name: &str) -> String {
    let path = format!("{}/repos/{name}", side.root());
    side.distro().sh(&format!(
        "set -e; mkdir -p {p}; cd {p}; git init -q -b main; \
         git -c user.name=zk -c user.email=zk@example.invalid commit -q --allow-empty -m one",
        p = sh_quote(&path)
    ));
    path
}

/// The versioned directories under `<root>/core/` (`<ver>-<hash8>`).
pub fn versioned_dirs(side: &WslSide) -> Vec<String> {
    let listed = side
        .distro()
        .sh(&format!("ls -1 {} 2>/dev/null || true", sh_quote(&side.path("core"))));
    listed.lines().map(str::to_owned).filter(|l| !l.is_empty()).collect()
}

/// `sha256sum` of a file in the distro.
pub fn sha256(side: &WslSide, path: &str) -> String {
    side.distro()
        .sh(&format!("sha256sum {} | cut -d' ' -f1", sh_quote(path)))
        .trim()
        .to_owned()
}

/// `(inode, mtime)` of a file in the distro: equal before and after means it was not written again.
pub fn identity(side: &WslSide, path: &str) -> String {
    side.distro()
        .sh(&format!("stat -c '%i %Y' {}", sh_quote(path)))
        .trim()
        .to_owned()
}

/// The core's `status` result as its own CLI in the distro reports it.
pub fn core_status(side: &WslSide) -> Value {
    side.ok(&["status"])["core"].clone()
}

/// Records that a step deliberately waits for a real timer of WSL.
pub fn note(what: &str) {
    journey::record("wsl", json!({"note": what}));
}

/// The visible screen's lines joined.
pub fn screen(state: &Value) -> String {
    state["screen"]
        .as_array()
        .map(|l| l.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"))
        .unwrap_or_default()
}

/// Quit and stop all terminals from the tray, confirmed in the window; returns once the app exited.
#[track_caller]
pub fn quit_and_stop(app: &mut AppDriver) {
    app.tray("quit_and_stop");
    app.wait(json!({"path": "$.dialog.action", "exists": true}));
    app.click("dialog.btn:action");
    assert!(
        app.wait_exit(PATIENCE * 3).is_some(),
        "the app exits once every core stopped"
    );
}
