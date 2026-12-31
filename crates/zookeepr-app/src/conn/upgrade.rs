//! The upgrade flow through one environment's connection, frames out (AC-UPG-07, AC-UPG-11 unit; AC-STATE-12
//! decision part). The decisions are `vm/upgrade.rs`; `conn::env` sends them.

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{self, Receiver};

    use serde_json::{Value, json};
    use zookeepr_proto::error::{Busy, ErrorBody, ErrorCode};
    use zookeepr_proto::frame::{Decoder, Kind, Origin};
    use zookeepr_proto::handshake::{EnvInfo, EnvKind, PROTO, PTY_HOLDER, Persistence, Refused, RefusedCode, Welcome};
    use zookeepr_proto::msg::{
        ClientMsg, DaemonMsg, Event, EventBody, Reply, Request, Response, Settings, decode_client_msg,
    };

    use crate::conn::env::{EnvConn, EnvSpec, Update, display};
    use crate::conn::{Item, Launch, Wire};
    use crate::vm::conn_state::{Banner, EnvView, Phase};
    use crate::vm::server::End;
    use crate::vm::setup::{Known, SetupCall};
    use crate::vm::upgrade::Upgrade;

    const OLD: &str = "0.0.1+0ld0ld00";
    /// The build the links' bridges start.
    const CURRENT: &str = "0.1.0+32be7311";

    fn busy(live_terminals: u32, pending: u32) -> Busy {
        Busy {
            live_terminals,
            pending,
        }
    }

    fn err(code: ErrorCode, busy: Option<Busy>) -> ErrorBody {
        let mut err = ErrorBody::new(code, "refused");
        err.busy = busy;
        err
    }

    /// A connection on an adopted wire: (connection, link, the client frames it sends).
    fn conn() -> (EnvConn, u64, Receiver<Vec<u8>>) {
        let spec = EnvSpec {
            id: "native".into(),
            name: "Linux".into(),
            launch: Some(Launch::native("/nowhere/zookeepr".into())),
        };
        let mut conn = EnvConn::new(0, spec, Settings::default(), display((8, 17), (80, 24)));
        let (tx, rx) = mpsc::channel();
        let link = conn.adopt(Wire::new(tx), 0);
        conn.on_item(link, Item::Build(CURRENT.into()), 0);
        (conn, link, rx)
    }

    #[test]
    fn another_binary_of_the_same_version_is_another_build() {
        // The user's WSL core of 2026-12-17: the app's version, another binary. The guarded restart goes alone.
        let (mut c, link, rx) = conn();
        c.on_item(link, welcome("0.1.0+47de1fda", 0), 1);
        let first = requests(&rx);
        assert_eq!(
            (names(&first), restarts(&first)),
            (vec!["core.restart"], vec![json!(true)])
        );
        assert_ne!(c.upgrade(), Upgrade::Current);
        // The build of the bridge's binary: the usual connect sequence.
        let (mut c, link, rx) = conn();
        c.on_item(link, welcome(CURRENT, 0), 1);
        assert_eq!(c.upgrade(), Upgrade::Current);
        assert_eq!(
            names(&requests(&rx)),
            ["core.settings", "display.set", "events.subscribe"]
        );
    }

    /// The requests sent since the last call (the `hello` left out).
    fn requests(rx: &Receiver<Vec<u8>>) -> Vec<Request> {
        let mut dec = Decoder::new(Origin::Client);
        for bytes in rx.try_iter() {
            dec.feed(&bytes);
        }
        let mut out = Vec::new();
        while let Ok(Some(frame)) = dec.next_frame() {
            if frame.kind() != Kind::Msg {
                continue;
            }
            if let Ok(ClientMsg::Request(r)) = decode_client_msg(frame.payload()) {
                out.push(r);
            }
        }
        out
    }

    fn names(requests: &[Request]) -> Vec<&str> {
        requests.iter().map(|r| r.m.as_str()).collect()
    }

    /// The banner counts what runs now, not what ran when the core refused the silent restart.
    #[test]
    fn the_banner_counts_the_terminals_of_now() {
        let (mut c, link, rx) = conn();
        c.on_item(link, welcome(OLD, 1), 1);
        let guarded = requests(&rx)[0].id;
        c.on_item(
            link,
            reply(guarded, Reply::Err(err(ErrorCode::Busy, Some(busy(1, 0))))),
            2,
        );
        let action = |c: &EnvConn| c.banner(3).expect("the update banner").actions();
        assert_eq!(
            action(&c),
            ["Restart core (1 terminal keeps running)"],
            "not listed yet"
        );
        let subscribed = requests(&rx).iter().find(|r| r.m == "events.subscribe").map(|r| r.id);
        c.on_item(
            link,
            reply(subscribed.expect("subscribed"), Reply::Ok(json!({"seq": 0}))),
            2,
        );
        let list = requests(&rx).iter().find(|r| r.m == "terminal.list").map(|r| r.id);
        let tab = |id: &str, running: bool| {
            json!({"id": id, "title": "x", "env": "native", "cwd": "/", "kind": "shell", "running": running,
                "persistence": "durable"})
        };
        let tabs = json!([tab("t_1", true), tab("t_2", true), tab("t_3", false)]);
        c.on_item(link, reply(list.expect("listed"), Reply::Ok(tabs)), 3);
        assert_eq!(action(&c), ["Restart core (2 terminals keep running)"]);
    }

    /// The `core.restart` requests among `requests`, by their `if_idle`.
    fn restarts(requests: &[Request]) -> Vec<Value> {
        requests
            .iter()
            .filter(|r| r.m == "core.restart")
            .map(|r| r.p["if_idle"].clone())
            .collect()
    }

    fn welcome(build: &str, live_terminals: u32) -> Item {
        Item::Msg(DaemonMsg::Welcome(Box::new(Welcome {
            proto: PROTO,
            build: build.into(),
            pid: 42,
            started_ms: 1,
            env: EnvInfo {
                id: "native".into(),
                kind: EnvKind::Native,
                home: "/home/u".into(),
                shell: "/bin/sh".into(),
                uid: Some(1000),
                automount_root: None,
            },
            ghostty: "1.1.0".into(),
            features: vec![PTY_HOLDER.into()],
            harnesses: Vec::new(),
            harness_descriptors: Vec::new(),
            safe_mode: false,
            live_terminals,
            persistence: Persistence::Durable,
            warnings: Vec::new(),
        })))
    }

    fn reply(id: u64, reply: Reply) -> Item {
        Item::Msg(DaemonMsg::Response(Response { id, reply }))
    }

    /// The user acts on everything a connection offers: shows a tab, opens one, pushes its view and settings.
    fn act(c: &mut EnvConn) {
        c.show(Some("t_00000001"), (100, 30), |_| false);
        c.new_terminal(Some("/w"), &[], Some((100, 30)));
        c.push_view(crate::vm::conn_state::EnvView {
            visible: true,
            ..Default::default()
        });
        c.push_settings(Settings::default());
        c.resume_all();
    }

    #[test]
    fn never_restart_silently_with_work() {
        // AC-UPG-07: a core of another build gets exactly the guarded restart first, whatever it reports live; `busy`
        // shows the banner and nothing restarts until the user confirms, which sends the unguarded restart once.
        for (what, live, answer) in [
            ("3 live terminals", 3, busy(3, 0)),
            ("0 live terminals and a queued resume", 0, busy(0, 1)),
        ] {
            let (mut c, link, rx) = conn();
            c.on_item(link, welcome(OLD, live), 1);
            let first = requests(&rx);
            assert_eq!(
                (names(&first), restarts(&first)),
                (vec!["core.restart"], vec![json!(true)]),
                "{what}"
            );
            act(&mut c);
            assert_eq!(
                names(&requests(&rx)),
                Vec::<&str>::new(),
                "{what}: nothing else before the answer"
            );
            let refused = err(ErrorCode::Busy, Some(answer));
            c.on_item(link, reply(first[0].id, Reply::Err(refused)), 2);
            assert_eq!(
                c.state.banner(2, "Linux"),
                Some(Banner::Update {
                    live_terminals: answer.live_terminals,
                    holder: true
                }),
                "{what}"
            );
            // The usual connect sequence follows; the app works, and still nothing restarts.
            let connect = requests(&rx);
            assert_eq!(
                names(&connect),
                ["core.settings", "display.set", "events.subscribe"],
                "{what}"
            );
            act(&mut c);
            assert_eq!(
                restarts(&requests(&rx)),
                Vec::<Value>::new(),
                "{what}: no restart before consent"
            );
            assert!(c.restart_core(), "{what}: the confirmation sends");
            assert!(!c.restart_core(), "{what}: once");
            assert_eq!(restarts(&requests(&rx)), [json!(false)], "{what}");
            // A terminal that grew into the bar's place would send the draining core a resize.
            assert!(
                c.state.banner(3, "Linux").is_some(),
                "{what}: the banner stays until the link ends"
            );
        }

        // 0 live terminals and nothing pending: `ok`, the core drains; its end reconnects at once to the app's build.
        let (mut c, link, rx) = conn();
        c.on_item(link, welcome(OLD, 0), 1);
        let first = requests(&rx);
        assert_eq!(restarts(&first), [json!(true)]);
        c.on_item(
            link,
            reply(first[0].id, Reply::Ok(json!({"restarted": true, "terminals": 0}))),
            2,
        );
        assert_eq!(c.state.banner(2, "Linux"), None, "no banner");
        act(&mut c);
        assert_eq!(
            names(&requests(&rx)),
            Vec::<&str>::new(),
            "nothing goes to a draining core"
        );
        assert!(!c.restart_core(), "no further restart");
        c.on_item(link, Item::Ended("eof".into()), 3);
        assert_eq!(c.state.retry_at(3), Some(3), "reconnects at once");
        let (tx, rx) = mpsc::channel();
        let link = c.adopt(Wire::new(tx), 3);
        c.on_item(link, Item::Build(CURRENT.into()), 4);
        c.on_item(link, welcome(CURRENT, 0), 4);
        assert_eq!(c.welcome.as_ref().map(|w| w.build.as_str()), Some(CURRENT));
        assert_eq!(c.state.phase(), Phase::Connected);
        let connect = requests(&rx);
        assert_eq!(names(&connect), ["core.settings", "display.set", "events.subscribe"]);
    }

    /// The welcome of a Windows core of `build`; `network`: a login over the network started it.
    fn windows_welcome(build: &str, network: bool) -> Item {
        let Item::Msg(DaemonMsg::Welcome(mut core)) = welcome(build, 0) else {
            panic!("a welcome")
        };
        core.env.uid = None;
        core.warnings = if network {
            vec!["network_login".into()]
        } else {
            Vec::new()
        };
        Item::Msg(DaemonMsg::Welcome(core))
    }

    /// AC-SSH-99: the app at the desktop and one that comes over SSH, of whatever versions, never replace each other's core.
    #[test]
    fn two_apps_of_different_versions_do_not_fight_over_a_windows_core() {
        const NEWER: &str = "99.0.0+00000000";
        for (id, network, replaced) in [
            ("native", false, true),
            ("native", true, false),
            ("ssh:pc", true, true),
            ("ssh:pc", false, false),
        ] {
            for build in [OLD, NEWER] {
                let (mut c, link, rx) = conn();
                c.spec.id = id.into();
                c.on_item(link, windows_welcome(build, network), 1);
                // On a server a newer one stays in any case.
                let replaced = replaced && (build == OLD || id == "native");
                let sent = requests(&rx);
                assert_eq!(
                    restarts(&sent),
                    vec![json!(true); usize::from(replaced)],
                    "{id} {network} {build}"
                );
                assert_eq!(c.upgrade() == Upgrade::Current, !replaced, "{id} {network} {build}");
            }
        }
    }

    /// AC-SSH-100: the hint stays until it is read, and only the click moves the core: it stops with everything in it, and
    /// this app starts the next one at once, though the stop is one that tells other apps to wait for a click.
    #[test]
    fn a_core_from_outside_starts_again_here_only_on_a_click() {
        let hint = |c: &EnvConn| match c.banner(5) {
            Some(Banner::Server(banner)) if banner.key == "network_login" => Some(banner.actions.len()),
            None => None,
            other => panic!("{other:?}"),
        };
        let (mut c, link, rx) = conn();
        c.on_item(link, windows_welcome(CURRENT, true), 1);
        assert_eq!(hint(&c), Some(2));
        requests(&rx);
        assert!(c.restart_here() && !c.restart_here(), "once");
        let sent = requests(&rx);
        assert_eq!(names(&sent), ["core.stop"]);
        assert_eq!(sent[0].p, json!({"resume": true, "for_good": true}));
        assert_eq!(hint(&c), None);
        let stopped = EventBody::CoreStopped { removed: false };
        c.on_item(link, Item::Msg(DaemonMsg::Event(Event { seq: 1, body: stopped })), 2);
        c.on_item(link, reply(sent[0].id, Reply::Ok(json!({}))), 2);
        c.on_item(link, Item::Ended("eof".into()), 3);
        assert_eq!(c.state.retry_at(3), Some(3), "the next one at once");

        // Refused, it stays as it was.
        let (mut c, link, rx) = conn();
        c.on_item(link, windows_welcome(CURRENT, true), 1);
        requests(&rx);
        assert!(c.restart_here());
        let id = requests(&rx)[0].id;
        c.on_item(link, reply(id, Reply::Err(err(ErrorCode::Internal, None))), 2);
        assert_eq!(hint(&c), Some(2));
        c.read_network();
        assert_eq!(hint(&c), None);
        c.on_item(link, Item::Ended("eof".into()), 3);
        let (tx, _rx) = mpsc::channel();
        let link = c.adopt(Wire::new(tx), 4);
        c.on_item(link, windows_welcome(CURRENT, true), 5);
        assert_eq!(hint(&c), None, "told once");

        // Over SSH the core is where it belongs: nothing here can move it.
        let (mut c, link, _rx) = conn();
        c.spec.id = "ssh:pc".into();
        c.on_item(link, windows_welcome(CURRENT, true), 1);
        assert_eq!(hint(&c), Some(1));
        assert!(!c.restart_here());
        let (mut c, link, _rx) = conn();
        c.on_item(link, windows_welcome(CURRENT, false), 1);
        assert_eq!(hint(&c), None, "the desktop's own");
    }

    /// AC-UPG-16: a core that refuses the confirmed restart is as it was before the click: the banner is back, and it
    /// gets the settings and the view it missed. It was "starting" until its link ended.
    #[test]
    fn a_refused_restart_leaves_the_core_in_use() {
        let view = |focused| EnvView {
            visible: true,
            focused,
            ..EnvView::default()
        };
        for (code, counts, live) in [(ErrorCode::Internal, None, 0), (ErrorCode::Busy, Some(busy(4, 0)), 4)] {
            let (mut c, link, rx) = conn();
            c.on_item(link, welcome(OLD, 1), 1);
            let guarded = requests(&rx)[0].id;
            c.on_item(
                link,
                reply(guarded, Reply::Err(err(ErrorCode::Busy, Some(busy(1, 0))))),
                2,
            );
            c.push_view(view(false));
            requests(&rx);
            assert!(c.restart_core());
            let restart = requests(&rx)[0].id;
            c.push_view(view(true));
            assert!(!c.admits() && requests(&rx).is_empty());

            let updates = c.on_item(link, reply(restart, Reply::Err(err(code, counts))), 3);
            assert!(
                matches!(updates[..], [Update::Phase, Update::Refused(_)]),
                "{updates:?}"
            );
            assert!(c.admits(), "{code:?}");
            let banner = Banner::Update {
                live_terminals: live,
                holder: true,
            };
            assert_eq!(c.state.banner(3, "Linux"), Some(banner));
            assert_eq!(names(&requests(&rx)), ["core.settings", "display.set", "app.view"]);
            assert!(c.restart_core(), "it can be tried again");
        }

        // A core that is stopping refuses without counts: its end reconnects.
        let (mut c, link, rx) = conn();
        c.on_item(link, welcome(OLD, 1), 1);
        let guarded = requests(&rx)[0].id;
        c.on_item(
            link,
            reply(guarded, Reply::Err(err(ErrorCode::Busy, Some(busy(1, 0))))),
            2,
        );
        requests(&rx);
        assert!(c.restart_core());
        let restart = requests(&rx)[0].id;
        c.on_item(link, reply(restart, Reply::Err(err(ErrorCode::Busy, None))), 3);
        assert!(!c.admits() && requests(&rx).is_empty());
        assert_eq!(c.state.banner(3, "Linux"), None);
    }

    /// AC-PANEL-53: what a page asks for before the guarded restart is answered is not sent, so nothing waits for it.
    #[test]
    fn a_page_waits_for_nothing_before_the_guarded_answer() {
        let (mut c, link, rx) = conn();
        let Item::Msg(DaemonMsg::Welcome(mut old)) = welcome(OLD, 1) else {
            unreachable!("a welcome")
        };
        old.features = ["agent.update", "setup.status"].map(str::to_owned).to_vec();
        c.on_item(link, Item::Msg(DaemonMsg::Welcome(old)), 1);
        let restart = requests(&rx)[0].id;
        assert!(!c.admits());
        assert!(!c.read_versions() && !c.update_harness("pi") && !c.request_setup(SetupCall::Status));
        assert!(!c.versions.asking && !c.versions.updates());
        assert!(requests(&rx).is_empty());

        let refused = err(ErrorCode::Busy, Some(busy(1, 0)));
        c.on_item(link, reply(restart, Reply::Err(refused)), 2);
        requests(&rx);
        assert!(c.admits() && c.read_versions() && c.request_setup(SetupCall::Status));
        assert_eq!(names(&requests(&rx)), ["agent.versions", "setup.status"]);
        c.on_item(link, Item::Ended("eof".into()), 3);
        assert!(!c.admits());
    }

    /// AC-CONFIG-19: the builds the settings page tells are those of the link: the core's own word, also from one that
    /// refuses the app, and none once the link is gone.
    #[test]
    fn the_builds_at_both_ends_are_known_while_the_link_is_up() {
        let refused = Item::Msg(DaemonMsg::Refused(Refused {
            code: RefusedCode::ProtoMismatch,
            have: PROTO - 1,
            build: OLD.into(),
            live_terminals: 0,
            features: Vec::new(),
        }));
        for (answer, core) in [(welcome(CURRENT, 0), CURRENT), (refused, OLD)] {
            let (mut c, _, _) = conn();
            let (tx, _rx) = mpsc::channel();
            let link = c.adopt(Wire::new(tx), 0);
            assert_eq!((c.link_build(), c.core_build()), (None, None));
            c.on_item(link, Item::Build(CURRENT.into()), 0);
            c.on_item(link, answer, 1);
            assert_eq!((c.link_build(), c.core_build()), (Some(CURRENT), Some(core)));
            c.on_item(link, Item::Ended("eof".into()), 2);
            assert_eq!((c.link_build(), c.core_build()), (None, None));
        }
    }

    /// AC-SSH-25: a server's core of a newer version is used as it is, also idle, and one of a newer protocol ends the link
    /// for good: nothing restarts either, not even on a click. An older one is restarted as everywhere.
    #[test]
    fn an_older_app_restarts_no_core_of_a_server() {
        let server = || {
            let (mut c, _, _) = conn();
            c.spec.id = "ssh:build".into();
            let (tx, rx) = mpsc::channel();
            let link = c.adopt(Wire::new(tx), 0);
            c.on_item(link, Item::Build("0.1.0-alpha.6+32be7311".into()), 0);
            (c, link, rx)
        };
        let refused = |have| {
            Item::Msg(DaemonMsg::Refused(Refused {
                code: RefusedCode::ProtoMismatch,
                have,
                build: "0.1.0-alpha.7+47de1fda".into(),
                live_terminals: 0,
                features: Vec::new(),
            }))
        };
        let (mut c, link, rx) = server();
        c.on_item(link, welcome("0.1.0-alpha.7+47de1fda", 0), 1);
        assert_eq!(
            names(&requests(&rx)),
            ["core.settings", "display.set", "events.subscribe"]
        );
        assert!(!c.restart_core());
        let (mut c, link, rx) = server();
        c.on_item(link, welcome("0.1.0-alpha.5+47de1fda", 0), 1);
        assert_eq!(restarts(&requests(&rx)), [json!(true)]);

        let (mut c, link, rx) = server();
        c.on_item(link, refused(PROTO + 1), 1);
        assert_eq!((c.state.end(), c.state.retry_at(1)), (Some(&End::NewerCore), None));
        assert!(!c.restart_core() && requests(&rx).is_empty() && c.wire().is_none());
        // One of an older protocol, and one that refuses for another reason, get the banner, as everywhere.
        for have in [PROTO - 1, PROTO] {
            let (mut c, link, rx) = server();
            c.on_item(link, refused(have), 1);
            assert_eq!(c.state.phase(), Phase::Refused { live_terminals: 0 });
            assert!(c.restart_core());
            assert_eq!(restarts(&requests(&rx)), [json!(false)]);
        }
    }

    /// AC-SSH-12: the program's way to a server shows while it lasts.
    #[test]
    fn installing_shows_until_the_bridge_runs_or_the_link_ends() {
        let (mut c, link, _rx) = conn();
        for end in [Item::Build(CURRENT.into()), Item::Ended("cut".into())] {
            assert_eq!(c.on_item(link, Item::Installing(40), 1), [Update::Phase]);
            assert_eq!(c.installing, Some(40));
            c.on_item(link, end, 2);
            assert_eq!(c.installing, None);
        }
    }

    #[test]
    fn mismatch_uses_envelope_only() {
        // AC-UPG-11 (unit): after `refused`, only management-envelope requests go to that core; the confirmation sends
        // the unguarded restart.
        let (mut c, link, rx) = conn();
        let refused = Item::Msg(DaemonMsg::Refused(Refused {
            code: RefusedCode::ProtoMismatch,
            have: PROTO - 1,
            build: OLD.into(),
            live_terminals: 2,
            features: Vec::new(),
        }));
        c.on_item(link, refused, 1);
        assert_eq!(c.state.phase(), Phase::Refused { live_terminals: 2 });
        assert_eq!(c.setup(), Known::Failed, "it holds up no question to the others");
        act(&mut c);
        c.core_status();
        c.add_project("/srv/repo");
        assert_eq!(
            names(&requests(&rx)),
            Vec::<&str>::new(),
            "no subscribe, attach or anything else"
        );
        assert!(c.stop_core(), "a stop goes through the envelope");
        assert!(c.restart_core(), "and so does core.restart");
        let sent = requests(&rx);
        assert_eq!(names(&sent), ["core.status", "core.restart"]);
        c.on_item(link, reply(sent[0].id, Reply::Ok(json!({}))), 2);
        assert_eq!(names(&requests(&rx)), ["core.stop"]);
        assert_eq!(restarts(&sent), [json!(false)]);
    }
}
