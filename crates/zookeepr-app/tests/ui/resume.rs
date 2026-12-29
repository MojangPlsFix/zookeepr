//! The resume UI against a scripted core (M3.U5): a fake bridge sends the welcome and the answers to the app's
//! first requests (`events.subscribe`, `terminal.list`, `project.list`) as one frame stream, so the app lists
//! terminals in states the real core only reaches after a crash: resuming, resume failed, exited. The client's
//! frames are collected in a file (Unix), so what an action sends is read back.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use zookeepr_proto::frame::encode_msg;
use zookeepr_proto::handshake::{Handshake, Persistence};
use zookeepr_proto::msg::{Reply, Response};

use crate::harness::{Spec, case};
use crate::stat::{assert_glyph, status, token};
use crate::state::App;
use crate::state_banner::{scripted_bridge, welcome};

/// An agent record of terminal `n` (`t_0000000n`) in `state`.
fn agent(n: u32, state: Value, running: bool, exit_code: Option<i32>) -> Value {
    let mut record = json!({
        "id": format!("t_{n:08x}"), "title": "codex", "env": "wsl:Ubuntu", "cwd": "/w", "worktree": "/w",
        "kind": "command", "harness": "codex", "running": running, "persistence": "durable", "state": state,
    });
    if let Some(code) = exit_code {
        record["exit_code"] = json!(code);
    }
    record
}

pub(crate) fn shell(n: u32) -> Value {
    json!({"id": format!("t_{n:08x}"), "title": "zsh", "env": "wsl:Ubuntu", "cwd": "/w", "worktree": "/w",
           "kind": "shell", "running": true, "persistence": "durable"})
}

/// The core's frames: the welcome, then the answers to `events.subscribe` (with the `core` banner state),
/// `terminal.list` and `project.list`, whose ids the app's first requests have.
pub(crate) fn script(welcome: &Handshake, resuming: &[&str], terminals: Vec<Value>) -> Vec<u8> {
    script_with(welcome, resuming, terminals, json!([]), &[])
}

/// [`script`] where the terminals' folder `/w` is a project the core lists, so new tabs have a current worktree
/// (no terminals outside projects): `project.list` lists it, and the `worktree.list` that answer asks for (its
/// id follows the `app.view` and settings requests in between) lists its main checkout.
pub(crate) fn script_in_project(welcome: &Handshake, terminals: Vec<Value>) -> Vec<u8> {
    let project = json!({"env": "wsl:Ubuntu", "id": "p_0000000w", "name": "w", "root": "/w", "kind": "folder",
                         "order": 0});
    let worktree = json!({"id": "w_0000000w", "project": "p_0000000w", "env": "wsl:Ubuntu", "name": "w",
                          "path": "/w", "main": true, "order": 0});
    let worktrees: Vec<(u64, Value)> = (6..=12).map(|id| (id, json!([worktree]))).collect();
    script_with(welcome, &[], terminals, json!([project]), &worktrees)
}

fn script_with(
    welcome: &Handshake,
    resuming: &[&str],
    terminals: Vec<Value>,
    projects: Value,
    later: &[(u64, Value)],
) -> Vec<u8> {
    let mut bytes = Vec::new();
    encode_msg(&mut bytes, welcome).expect("encode the welcome");
    let subscribed = json!({"seq": 0, "core": {"safe_mode": false, "resuming": resuming, "persistence": "durable"}});
    let first = [(3, subscribed), (4, json!(terminals)), (5, projects)];
    for (id, value) in first.into_iter().chain(later.iter().cloned()) {
        let response = Response {
            id,
            reply: Reply::Ok(value),
        };
        encode_msg(&mut bytes, &response).expect("encode a response");
    }
    bytes
}

/// What the app sent, in a file that goes with this. Bind it before the app, which may still start a bridge that writes it.
pub(crate) struct Frames(PathBuf);

impl Drop for Frames {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl std::ops::Deref for Frames {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

pub(crate) fn frames(name: &str) -> Frames {
    let path = std::env::temp_dir().join(format!("zk-resume-{name}-{}.frames", std::process::id()));
    let _ = std::fs::remove_file(&path);
    Frames(path)
}

/// The app over the scripted core, once its strip lists `tab`.
pub(crate) fn open(scenario: &str, name: &str, bytes: &[u8], tab: &str) -> (Frames, App) {
    let log = frames(name);
    let launch = scripted_bridge(bytes, Some(&log));
    let mut app = banner_app_on_connected(scenario, launch);
    app.wait(&format!("the tab {tab}"), |a| {
        a.read(|r, cx| r.tab_ids(cx)).iter().any(|t| t == tab)
    });
    (log, app)
}

/// As the banner tests do, without waiting for a banner.
fn banner_app_on_connected(scenario: &str, launch: zookeepr_app::conn::Launch) -> App {
    use zookeepr_app::conn::env::EnvSpec;
    let env = EnvSpec {
        id: "wsl:Ubuntu".into(),
        name: "Ubuntu".into(),
        launch: Some(launch),
    };
    App::open(scenario, env)
}

/// What the app has sent so far, as text.
pub(crate) fn sent(log: &Path) -> String {
    std::fs::read(log)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

/// AC-STAT-08 (s-resuming): a terminal the core lists as waiting to resume draws the static resuming glyph in its
/// colour and its tab title gains ` (resuming)`. The record says `lost`; the `core` banner state makes it resuming.
#[test]
fn ac_stat_08_a_resuming_agent_shows_its_glyph_and_title() {
    case(
        "ac_stat_08_a_resuming_agent_shows_its_glyph_and_title",
        Some("AC-STAT-08"),
        "s-resuming",
        "probe, unit",
        || {
            let bytes = script(
                &welcome(Persistence::Durable, false),
                &["t_00000002"],
                vec![shell(1), agent(2, json!({"type": "lost"}), false, None)],
            );
            let (_log, mut app) = open("s-resuming", "resuming", &bytes, "t_00000002");
            let dump = app.driver.text_dump();
            assert!(dump.has("codex (resuming)"), "{:?}", dump.strings());
            let shot = app.driver.capture();
            assert_glyph(&shot, "tabs.tab.glyph:t_00000002", token("bg"), status("resuming"));
            shot.assert_absent("tabs.tab.glyph:t_00000001");
            assert!(Spec::get().status.contains_key("resuming"));
            app.kill_bridge_trees();
        },
    );
}

/// AC-STATE-15 (s-resume-failed): the failed resume's tab keeps its place under `Could not resume` with
/// `Start fresh` and `Close tab`; the button and Enter each start the agent anew (`agent.spawn`) and close the
/// failed tab.
#[test]
fn ac_state_15_start_fresh_spawns_the_agent_anew() {
    case(
        "ac_state_15_start_fresh_spawns_the_agent_anew",
        Some("AC-STATE-15"),
        "s-resume-failed",
        "unit",
        || {
            let failed = json!({"type": "stopped", "reason": "resume_failed"});
            let bytes = script(
                &welcome(Persistence::Durable, false),
                &[],
                vec![agent(1, failed, false, None)],
            );
            for key in ["the button", "Enter"] {
                let (log, mut app) = open("s-resume-failed", "failed", &bytes, "t_00000001");
                let dump = app.driver.text_dump();
                assert!(dump.has("Could not resume."), "{:?}", dump.strings());
                let shot = app.driver.capture();
                assert!(shot.has_id("term.banner:resume_failed"));
                assert!(shot.has_id("term.banner.action:Start fresh") && shot.has_id("term.banner.action:Close tab"));
                shot.assert_vertical_order(&["term.banner:resume_failed", "term.banner.action:Start fresh"]);
                if key == "Enter" {
                    app.driver.keys("enter");
                } else {
                    app.driver.click("term.banner.action:Start fresh");
                }
                if cfg!(unix) {
                    app.wait(&format!("{key}: agent.spawn"), |_| sent(&log).contains("agent.spawn"));
                    assert!(sent(&log).contains(r#""harness":"codex""#), "{key}: the same program");
                    // The core has not answered the spawn: the new tab waits as a pending tab and the failed
                    // tab stays until the spawn succeeds.
                    let active = app.read(|r, _| r.active_tab().map(str::to_owned));
                    assert!(
                        active.as_deref().is_some_and(|id| id.starts_with("pending:")),
                        "{key}: the pending tab is shown: {active:?}"
                    );
                    assert!(!sent(&log).contains("terminal.close"), "{key}: the failed tab is kept");
                    assert!(app.read(|r, cx| r.tab_ids(cx)).iter().any(|t| t == "t_00000001"));
                }
                app.kill_bridge_trees();
            }
        },
    );
}

/// An agent that exited keeps its tab with `Resume`, `Shell` and `Close tab` (M3.U5); Resume sends
/// `terminal.resume`.
#[test]
fn an_exited_agent_offers_resume_and_shell() {
    case(
        "an_exited_agent_offers_resume_and_shell",
        Some("AC-STATE-16"),
        "s-resume-failed",
        "interact",
        || {
            let exited = json!({"type": "exited", "code": 2});
            let bytes = script(
                &welcome(Persistence::Durable, false),
                &[],
                vec![agent(1, exited, false, Some(2))],
            );
            let (log, mut app) = open("s-resume-failed", "exited", &bytes, "t_00000001");
            let dump = app.driver.text_dump();
            assert!(dump.has("Exited with code 2."), "{:?}", dump.strings());
            let shot = app.driver.capture();
            for action in ["Resume", "Shell", "Close tab"] {
                assert!(shot.has_id(&format!("term.exited.action:{action}")), "{action}");
            }
            assert!(!shot.has_id("term.exited.action:Restart"));
            app.driver.click("term.exited.action:Resume");
            if cfg!(unix) {
                app.wait("terminal.resume", |_| sent(&log).contains("terminal.resume"));
            }
            app.kill_bridge_trees();
        },
    );
}
