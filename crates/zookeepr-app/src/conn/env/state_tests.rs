//! STATE area `unit` criteria through one environment's connection: daemon frames in, banner and tooltip note
//! out (ACCEPTANCE §STATE; `s-disconnected-30s`, `s-degraded`, `s-update-refused`, `s-conpty-degraded`,
//! `s-outer-kill-job`).

use std::sync::mpsc;

use zookeepr_proto::handshake::{EnvInfo, EnvKind, PROTO, Persistence, Refused, RefusedCode};
use zookeepr_proto::msg::{CoreEvent, DaemonMsg, Event, EventBody};

use super::*;
use crate::vm::conn_state::{Banner, Phase};
use crate::vm::server::End;

fn spec() -> toml::Table {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    let text = std::fs::read_to_string(&path).expect("read ui-spec.toml");
    toml::from_str(&text).expect("parse ui-spec.toml")
}

fn copy(key: &str) -> String {
    spec()["copy"][key]
        .as_str()
        .unwrap_or_else(|| panic!("ui-spec has no copy.{key}"))
        .to_owned()
}

/// Environment `id` named `name` on an adopted wire: (connection, link, the client frames it sent).
fn conn(id: &str, name: &str) -> (EnvConn, u64, mpsc::Receiver<Vec<u8>>) {
    let spec = EnvSpec {
        id: id.into(),
        name: name.into(),
        launch: Some(Launch::native("/nowhere/zookeepr".into())),
    };
    let mut conn = EnvConn::new(0, spec, Settings::default(), display((8, 17), (80, 24)));
    let (tx, rx) = mpsc::channel();
    let link = conn.adopt(Wire::new(tx), 0);
    (conn, link, rx)
}

fn welcome(env: &str, kind: EnvKind, persistence: Persistence, warnings: &[&str]) -> Item {
    Item::Msg(DaemonMsg::Welcome(Box::new(Welcome {
        proto: PROTO,
        build: crate::conn::BUILD.into(),
        pid: 42,
        started_ms: 1,
        env: EnvInfo {
            id: env.into(),
            kind,
            home: "/home/u".into(),
            shell: "/bin/sh".into(),
            uid: Some(1000),
            automount_root: None,
        },
        ghostty: "1.1.0".into(),
        features: Vec::new(),
        harnesses: Vec::new(),
        harness_descriptors: Vec::new(),
        safe_mode: false,
        live_terminals: 0,
        persistence,
        warnings: warnings.iter().map(|w| (*w).to_owned()).collect(),
    })))
}

fn core_event(persistence: Persistence, warnings: &[&str]) -> Item {
    Item::Msg(DaemonMsg::Event(Event {
        seq: 1,
        body: EventBody::Core(CoreEvent {
            safe_mode: false,
            resuming: Vec::new(),
            persistence,
            warnings: warnings.iter().map(|w| (*w).to_owned()).collect(),
            updates: Vec::new(),
        }),
    }))
}

fn banner(c: &EnvConn, now: u64) -> Option<Banner> {
    c.state.banner(now, &c.spec.name)
}

/// AC-STATE-09: `limits.disconnected_fallback_s` after the loss the reconnect banner becomes `Core not running`
/// with `Restart core` and `Open logs folder`; a millisecond before it is still the reconnect banner.
#[test]
fn ac_state_09_reconnect_banner_falls_back_to_core_not_running() {
    let fallback_ms = spec()["limits"]["disconnected_fallback_s"]
        .as_integer()
        .expect("limits.disconnected_fallback_s") as u64
        * 1_000;
    let (mut c, link, _sent) = conn("wsl:Ubuntu", "Ubuntu");
    c.on_item(link, welcome("wsl:Ubuntu", EnvKind::Wsl, Persistence::Durable, &[]), 10);
    assert_eq!(banner(&c, 10), None);
    c.on_item(link, Item::Ended("EOF".into()), 1_000);
    assert_eq!(c.state.phase(), Phase::Disconnected { since: 1_000 });
    let before = banner(&c, 1_000 + fallback_ms - 1).expect("reconnect banner");
    assert_eq!(before.key(), "disconnected");
    assert!(before.actions().is_empty());
    assert_eq!(c.state.banner_changes_at(1_000), Some(1_000 + fallback_ms));
    let after = banner(&c, 1_000 + fallback_ms).expect("fallback banner");
    assert_eq!(after.key(), "reconnect_failed");
    assert_eq!(after.text(), "Core not running");
    assert_eq!(after.actions(), ["Restart core", "Open logs folder"]);
    assert_eq!(c.state.banner_changes_at(1_000 + fallback_ms), None);
}

/// AC-STATE-11: a `persistence:"degraded"` distro says `Terminals in Ubuntu won't survive closing WSL windows`
/// in its banner and its environment tooltip; a `core` event back to durable clears both.
#[test]
fn ac_state_11_degraded_distro_banner_and_tooltip_text() {
    let want = "Terminals in Ubuntu won't survive closing WSL windows";
    let (mut c, link, _sent) = conn("wsl:Ubuntu", "Ubuntu");
    c.on_item(
        link,
        welcome("wsl:Ubuntu", EnvKind::Wsl, Persistence::Degraded, &["no_interop"]),
        5,
    );
    let b = banner(&c, 5).expect("degraded banner");
    assert_eq!((b.key(), b.text().as_str()), ("degraded", want));
    assert!(b.actions().is_empty(), "the banner has no action");
    assert_eq!(c.state.note(5, &c.spec.name).as_deref(), Some(want));
    c.on_item(link, core_event(Persistence::Durable, &[]), 6);
    assert_eq!(banner(&c, 6), None);
    assert_eq!(c.state.note(6, &c.spec.name), None);
    c.on_item(link, core_event(Persistence::Degraded, &[]), 7);
    assert_eq!(c.state.note(7, &c.spec.name).as_deref(), Some(want));
}

/// AC-STATE-13: a refused handshake (`proto_mismatch`, N−2, 4 live terminals, no `pty_holder` feature: the core
/// owns its PTYs) shows `copy.update_pending_title` with `Restart core (ends 4 terminals)` from
/// `refused.live_terminals`; the bridge's end keeps it (no reconnect loop), and nothing is retried. A refusing core
/// that advertises `pty_holder` offers `Restart core (4 terminals keep running)`.
#[test]
fn ac_state_13_refused_core_shows_the_update_banner_with_the_live_count() {
    let (mut c, link, _sent) = conn("wsl:Ubuntu", "Ubuntu");
    let refused = Refused {
        code: RefusedCode::ProtoMismatch,
        have: PROTO - 2,
        build: "old".into(),
        live_terminals: 4,
        features: Vec::new(),
    };
    c.on_item(link, Item::Msg(DaemonMsg::Refused(refused)), 5);
    c.on_item(link, Item::Ended("EOF".into()), 6);
    assert_eq!(c.state.phase(), Phase::Refused { live_terminals: 4 });
    let b = banner(&c, 60_000).expect("update banner");
    assert_eq!(b.key(), "update");
    assert_eq!(b.text(), copy("update_pending_title"));
    let action = copy("restart_core_ends_action").replace("{n}", "4");
    assert_eq!(b.actions(), [action.as_str()]);
    assert_eq!(action, "Restart core (ends 4 terminals)");
    assert_eq!(c.state.retry_at(6), None, "a refusing core is not retried");

    let (mut c, link, _sent) = conn("wsl:Ubuntu", "Ubuntu");
    let refused = Refused {
        code: RefusedCode::ProtoMismatch,
        have: PROTO + 1,
        build: "new".into(),
        live_terminals: 4,
        features: vec![zookeepr_proto::handshake::PTY_HOLDER.into()],
    };
    c.on_item(link, Item::Msg(DaemonMsg::Refused(refused)), 5);
    let action = copy("restart_core_action").replace("{n}", "4");
    assert_eq!(banner(&c, 60_000).expect("update banner").actions(), [action.as_str()]);
    assert_eq!(action, "Restart core (4 terminals keep running)");
}

/// AC-STATE-17: a native core on the inbox ConPTY (`warnings: ["conpty_inbox"]`, durable) adds the muted line
/// `Status degraded (inbox ConPTY)` to its tooltip and shows no banner.
#[test]
fn ac_state_17_inbox_conpty_adds_the_tooltip_line() {
    let (mut c, link, _sent) = conn("native", "Windows");
    c.on_item(
        link,
        welcome("native", EnvKind::Native, Persistence::Durable, &["conpty_inbox"]),
        5,
    );
    assert_eq!(banner(&c, 5), None);
    assert_eq!(
        c.state.note(5, &c.spec.name).as_deref(),
        Some("Status degraded (inbox ConPTY)")
    );
    // Both notes, one per line, when the same core is also degraded.
    c.on_item(
        link,
        core_event(Persistence::Degraded, &["conpty_inbox", "outer_kill_job"]),
        6,
    );
    let note = c.state.note(6, &c.spec.name).expect("note");
    assert_eq!(
        note.lines().collect::<Vec<_>>(),
        [copy("outer_kill_job").as_str(), "Status degraded (inbox ConPTY)"]
    );
    let (mut plain, link, _sent) = conn("native", "Windows");
    plain.on_item(link, welcome("native", EnvKind::Native, Persistence::Durable, &[]), 5);
    assert_eq!(plain.state.note(5, &plain.spec.name), None);
}

/// AC-STATE-18: a native core in an outer kill-on-close launcher job (`persistence:"degraded"`, warning
/// `outer_kill_job`) shows `copy.outer_kill_job` in `term.banner:degraded` and the `rail.env:native` tooltip; no
/// text says `Can't start a persistent core`.
#[test]
fn ac_state_18_outer_kill_job_reads_the_launcher_copy() {
    let want = copy("outer_kill_job");
    let (mut c, link, _sent) = conn("native", "Windows");
    c.on_item(
        link,
        welcome("native", EnvKind::Native, Persistence::Degraded, &["outer_kill_job"]),
        5,
    );
    let b = banner(&c, 5).expect("degraded banner");
    assert_eq!(b.key(), "degraded");
    assert_eq!(b.text(), want);
    let note = c.state.note(5, &c.spec.name).expect("tooltip note");
    assert_eq!(note, want);
    for text in [b.text(), note] {
        assert!(!text.contains("Can't start a persistent core"), "{text}");
        assert!(!text.contains("WSL"), "not the distro text: {text}");
    }
}

/// A distro hidden by a reload is disconnected as if its link was lost, then has nothing to connect.
#[test]
fn set_launch_none_ends_the_link_and_leaves_nothing_to_deploy() {
    let (mut c, link, _sent) = conn("wsl:Arch", "Arch");
    c.on_item(link, welcome("wsl:Arch", EnvKind::Wsl, Persistence::Durable, &[]), 1);
    assert_eq!(
        c.set_launch(None, 2),
        [Update::Lost { freed: Vec::new() }, Update::Phase]
    );
    assert_eq!(c.state.phase(), Phase::NotDeployed);
    assert!(c.wire().is_none());
    assert_eq!(c.set_launch(None, 3), []);
}

/// AC-RAIL-23: an unregistered distro's connection keeps none of its lists, so one registered under the same name
/// starts empty; the link number goes on, so an old link's queued items are never taken for a new one's.
#[test]
fn a_forgotten_environment_keeps_no_lists() {
    let (mut c, link, _sent) = conn("wsl:Arch", "Arch");
    let tab: TerminalInfo = serde_json::from_value(json!({
        "id": "t_00000001", "title": "t", "env": "wsl:Arch", "cwd": "/home/u", "worktree": "/home/u",
        "kind": "shell", "running": true, "persistence": "durable",
    }))
    .expect("tab");
    c.seed(Vec::new(), Vec::new(), vec![tab]);
    c.forget();
    assert!(c.terminals.is_empty() && c.wire().is_none());
    assert_eq!(c.state.phase(), Phase::NotDeployed);
    assert_eq!(c.spec.launch, None);
    let (tx, _rx) = mpsc::channel();
    assert_eq!(c.adopt(Wire::new(tx), 0), link + 1);
}

/// The reason a server's link ended comes just before its end, and decides whether it is tried again.
#[test]
fn a_link_says_why_it_ends_before_it_ends() {
    for (end, again) in [(End::UnknownHost, false), (End::Lost, true)] {
        let (mut c, link, _sent) = conn("ssh:build", "Build box");
        assert_eq!(c.on_item(link, Item::Why(end.clone()), 10), []);
        c.on_item(link, Item::Ended("exit 255".into()), 10);
        assert_eq!((c.state.end(), c.state.retry_at(10).is_some()), (Some(&end), again));
    }
}

/// AC-SSH-24: the 45 s deadline is for a bridge on this computer; a server's link times itself.
#[cfg(unix)]
#[test]
fn only_a_server_has_no_connect_deadline() {
    let server = crate::vm::server::Server {
        key: zookeepr_proto::model::ServerKey::new("build").expect("a key"),
        destination: crate::vm::server::Destination::new("build").expect("a destination"),
        name: None,
    };
    let mut to_server = Launch::server(&server, false);
    // Nothing to connect with: only the start of the attempt counts here.
    to_server.program = "/nowhere/ssh".into();
    let mut local = Launch::native("/bin/sh".into());
    local.args = vec!["-c".into(), "exec cat >/dev/null".into()];
    for (id, launch, deadline) in [("ssh:build", to_server, false), ("native", local, true)] {
        let spec = EnvSpec {
            id: id.into(),
            name: id.into(),
            launch: Some(launch),
        };
        let mut c = EnvConn::new(0, spec, Settings::default(), display((8, 17), (80, 24)));
        c.connect(&Inbox::default(), 0).expect("an attempt");
        assert_eq!(c.watchdog.is_some(), deadline, "{id}");
    }
}
