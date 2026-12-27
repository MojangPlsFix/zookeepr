//! The update-pending flow against a scripted core (M5.D1; AC-STATE-12, AC-STATE-23): the fake bridge welcomes
//! with another build of the app's protocol and answers the app's first request, the guarded `core.restart
//! {if_idle:true}`, with `busy` or `ok`. The client's frames are collected in a file (Unix), so what the app sends
//! is read back; on Windows the banner is checked alone.

use std::path::{Path, PathBuf};

use zookeepr_app::vm::upgrade::Upgrade;
use zookeepr_proto::error::{Busy, ErrorBody, ErrorCode};
use zookeepr_proto::frame::encode_msg;
use zookeepr_proto::handshake::{Handshake, PTY_HOLDER, Persistence};
use zookeepr_proto::msg::{Reply, Response};

use crate::harness::case;
use crate::state::{App, copy};
use crate::state_banner::{assert_banner_layout, banner_app_on, scripted_bridge, welcome};

/// The build of the scripted core: never this app's.
const OLD: &str = "0.0.1+0ld0ld00";

/// The core's frames: a welcome of build [`OLD`] with `live_terminals`, then the answer to request 1.
fn script(live_terminals: u32, answer: Reply) -> Vec<u8> {
    let Handshake::Welcome(mut welcome) = welcome(Persistence::Durable, false) else {
        unreachable!("a welcome")
    };
    welcome.build = OLD.to_owned();
    welcome.live_terminals = live_terminals;
    // A core of this protocol with the PTY holder: its terminals keep running across the restart.
    welcome.features = vec![PTY_HOLDER.to_owned()];
    let mut bytes = Vec::new();
    encode_msg(&mut bytes, &Handshake::Welcome(welcome)).expect("encode the welcome");
    encode_msg(&mut bytes, &Response { id: 1, reply: answer }).expect("encode the answer");
    bytes
}

fn busy(live_terminals: u32, pending: u32) -> Reply {
    let mut err = ErrorBody::new(ErrorCode::Busy, "the core has live terminals or pending work");
    err.busy = Some(Busy {
        live_terminals,
        pending,
    });
    Reply::Err(err)
}

/// The frames log of test `name` (one per test: two tests of a scenario may run at once).
fn log_path(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("zk-update-{name}-{}.frames", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

/// How many `core.restart` requests with `if_idle` went out so far (Unix; Windows has no log: 0).
fn restarts(log: &Path, if_idle: bool) -> usize {
    let sent = std::fs::read(log).unwrap_or_default();
    String::from_utf8_lossy(&sent)
        .matches(&format!(r#""m":"core.restart","p":{{"if_idle":{if_idle}}}"#))
        .count()
}

/// The root over the scripted core of `scenario` for test `name`, once its update banner shows.
fn pending_app(name: &str, scenario: &str, live_terminals: u32, pending: u32) -> (App, PathBuf) {
    let log = log_path(name);
    let launch = scripted_bridge(&script(live_terminals, busy(live_terminals, pending)), Some(&log));
    (banner_app_on(scenario, launch, "update"), log)
}

/// AC-STATE-12 (s-update-pending): exactly one guarded restart first; on `busy {7, 0}` the update banner with
/// `Restart core (7 terminals keep running)`; no unguarded restart until the action, then exactly one.
#[test]
fn ac_state_12_update_pending_restarts_only_on_consent() {
    case(
        "ac_state_12_update_pending_restarts_only_on_consent",
        Some("AC-STATE-12"),
        "s-update-pending",
        "unit, interact",
        || {
            let (mut app, log) = pending_app("consent", "s-update-pending", 7, 0);
            let banner = app.banner().expect("the banner");
            let action = copy("restart_core_action").replace("{n}", "7");
            assert_eq!(banner.text(), copy("update_pending_title"));
            assert_eq!(banner.actions(), std::slice::from_ref(&action));
            if cfg!(unix) {
                app.wait("the guarded restart", |_| restarts(&log, true) == 1);
                assert_eq!(restarts(&log, false), 0, "no unguarded restart before consent");
            }
            app.driver.click(&format!("term.banner.action:{action}"));
            if cfg!(unix) {
                app.wait("the confirmed restart", |_| restarts(&log, false) == 1);
                assert_eq!(restarts(&log, true), 1, "one guarded restart in all");
            }
            // The bar stays until the link ends: a terminal that grew into its place would resize the draining core's.
            let banner = app.banner().expect("the banner stays");
            assert_eq!(banner.text(), copy("update_restarting_title"));
            assert!(banner.actions().is_empty(), "nothing to click meanwhile");
            assert_eq!(restarts(&log, false), usize::from(cfg!(unix)), "sent once");
            app.kill_bridge_trees();
            let _ = std::fs::remove_file(&log);
        },
    );
}

/// AC-STATE-12 (s-update-pending-work): 0 live terminals and a queued resume: `busy {0, 1}` shows the banner with
/// `Restart core (0 terminals keep running)`, and nothing restarts without the action.
#[test]
fn ac_state_12_update_pending_with_work_never_restarts_silently() {
    case(
        "ac_state_12_update_pending_with_work_never_restarts_silently",
        Some("AC-STATE-12"),
        "s-update-pending-work",
        "unit",
        || {
            let (mut app, log) = pending_app("work", "s-update-pending-work", 0, 1);
            let banner = app.banner().expect("the banner");
            assert_eq!(banner.text(), copy("update_pending_title"));
            assert_eq!(banner.actions(), [copy("restart_core_action").replace("{n}", "0")]);
            if cfg!(unix) {
                app.wait("the guarded restart", |_| restarts(&log, true) == 1);
                assert_eq!(restarts(&log, false), 0, "no unguarded restart before the action");
            }
            app.kill_bridge_trees();
            let _ = std::fs::remove_file(&log);
        },
    );
}

/// AC-STATE-12 (s-update-pending-idle): nothing live and nothing pending: the guarded restart is answered `ok`, no
/// banner appears and no further restart is sent.
#[test]
fn ac_state_12_update_pending_idle_restarts_silently() {
    case(
        "ac_state_12_update_pending_idle_restarts_silently",
        Some("AC-STATE-12"),
        "s-update-pending-idle",
        "unit",
        || {
            let log = log_path("idle");
            let ok = Reply::Ok(serde_json::json!({"restarted": true, "terminals": 0}));
            let launch = scripted_bridge(&script(0, ok), Some(&log));
            let mut app = crate::state_banner::open_on("s-update-pending-idle", launch);
            app.wait("the core's yes", |a| {
                a.read(|r, _| r.upgrade()) == Some(Upgrade::Restarting)
            });
            assert_eq!(app.banner(), None, "no banner");
            if cfg!(unix) {
                app.wait("the guarded restart", |_| restarts(&log, true) == 1);
                assert_eq!(restarts(&log, false), 0, "no further restart");
            }
            app.kill_bridge_trees();
            let _ = std::fs::remove_file(&log);
        },
    );
}

/// AC-STATE-23 (s-update-pending): the update-pending banner follows the AC-STATE-20 banner layout.
#[test]
fn ac_state_23_update_pending_banner_follows_the_banner_layout() {
    case(
        "ac_state_23_update_pending_banner_follows_the_banner_layout",
        Some("AC-STATE-23"),
        "s-update-pending",
        "probe",
        || {
            let (mut app, log) = pending_app("layout", "s-update-pending", 7, 0);
            let (dump, shot) = (app.driver.text_dump(), app.driver.capture());
            app.kill_bridge_trees();
            let _ = std::fs::remove_file(&log);
            let action = copy("restart_core_action").replace("{n}", "7");
            assert_banner_layout(&shot, &dump, "update", &copy("update_pending_title"), &[action]);
        },
    );
}
