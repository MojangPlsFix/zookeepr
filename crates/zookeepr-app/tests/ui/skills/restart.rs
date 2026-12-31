//! The Agents page over a scripted core that this app's build is about to replace (AC-PANEL-35, AC-PANEL-52,
//! AC-PANEL-53): until the guarded restart is answered it takes no request, so the page asks nothing and waits for
//! nothing; a core that is busy stays, and is read then. The frames the app sends are collected in a file, which only
//! the Unix bridge does.
#![cfg(unix)]

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use zookeepr_app::conn::Item;
use zookeepr_app::conn::env::EnvSpec;
use zookeepr_app::vm::skills::{Body, OLDER_CORE, Section};
use zookeepr_proto::error::{Busy, ErrorBody, ErrorCode};
use zookeepr_proto::frame::{Decoder, Origin, encode_msg};
use zookeepr_proto::handshake::{Handshake, Persistence};
use zookeepr_proto::msg::{ClientMsg, DaemonMsg, Reply, Request, Response, decode_client_msg};

use super::versions::open_page;
use crate::conn::App;
use crate::state_banner::{scripted_bridge, welcome};

/// A core of another build with `features`, whose answers the test gives.
struct Core {
    log: PathBuf,
}

impl Core {
    fn open(name: &str, features: &[&str]) -> (Core, App) {
        let Handshake::Welcome(mut welcome) = welcome(Persistence::Durable, false) else {
            unreachable!("a welcome")
        };
        welcome.build = "0.0.1+0ld0ld00".to_owned();
        welcome.live_terminals = 1;
        welcome.features = features.iter().map(|&feature| feature.to_owned()).collect();
        let mut frame = Vec::new();
        encode_msg(&mut frame, &Handshake::Welcome(welcome)).expect("encode the welcome");
        let log = std::env::temp_dir().join(format!("zk-skills-{name}-{}.frames", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let spec = EnvSpec {
            id: "native".into(),
            name: "Linux".into(),
            launch: Some(scripted_bridge(&frame, Some(&log))),
        };
        (Core { log }, App::open_envs(vec![spec], None))
    }

    fn requests(&self) -> Vec<Request> {
        requests(&self.log)
    }

    /// Answers the last `method` the app sent, once it did.
    fn answer(&self, app: &mut App, method: &str, reply: Reply) {
        let mut id = None;
        app.wait(method, |_| {
            id = self.requests().iter().rfind(|r| r.m == method).map(|r| r.id);
            id.is_some()
        });
        let id = id.expect("a request");
        app.read(|r, _| r.deliver(0, Item::Msg(DaemonMsg::Response(Response { id, reply }))));
        app.driver.cx.run_until_parked();
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.log);
    }
}

fn requests(log: &Path) -> Vec<Request> {
    let mut decoder = Decoder::new(Origin::Client);
    decoder.feed(&std::fs::read(log).unwrap_or_default());
    let frames = std::iter::from_fn(|| decoder.next_frame().ok().flatten());
    let requests = frames.filter_map(|frame| match decode_client_msg(frame.payload()) {
        Ok(ClientMsg::Request(request)) => Some(request),
        _ => None,
    });
    requests.collect()
}

fn section(app: &mut App) -> Section {
    let page = app.read(|r, cx| r.skills_page(cx)).expect("the page");
    page.sections()[0].clone()
}

/// The page opened while the core still decides about its restart, which it then refuses.
fn opened_too_early(name: &str, features: &[&str]) -> (Core, App) {
    let (core, mut app) = Core::open(name, features);
    app.wait("the guarded restart", |a| {
        a.read(|r, _| r.core_pid().is_some()) && !core.requests().is_empty()
    });
    open_page(&mut app);
    let early = section(&mut app);
    assert!(matches!(early.body, Body::Starting(_)), "{:?}", early.body);
    assert!(!early.versions.asking);
    let busy = ErrorBody {
        busy: Some(Busy {
            live_terminals: 1,
            pending: 0,
        }),
        ..ErrorBody::new(ErrorCode::Busy, "the core has live terminals")
    };
    core.answer(&mut app, "core.restart", Reply::Err(busy));
    (core, app)
}

fn keys(section: &Section) -> Vec<&str> {
    match &section.body {
        Body::Rows(rows) => rows.iter().map(|row| row.key.as_str()).collect(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn ac_panel_52_the_page_reads_an_alpha_2_core_once_its_restart_is_refused() {
    let (core, mut app) = opened_too_early("alpha2", &[]);
    let skills = json!({"targets": [{"target": "claude", "path": "/h/SKILL.md", "state": "installed"}]});
    core.answer(&mut app, "skill.status", Reply::Ok(skills));
    let now = section(&mut app);
    assert_eq!((keys(&now), now.note), (vec!["claude"], Some(OLDER_CORE)));
}

#[test]
fn ac_panel_53_the_page_reads_an_alpha_3_core_once_its_restart_is_refused() {
    let (core, mut app) = opened_too_early("alpha3", &["setup.status", "agent.update"]);
    assert!(section(&mut app).versions.asking);
    let row = |more: Value| {
        let mut row = json!({"harness": "claude", "name": "Claude Code"});
        row.as_object_mut()
            .expect("a row")
            .extend(more.as_object().expect("more").clone());
        json!({"harnesses": [row], "answered": true, "check": true})
    };
    let setup = row(json!({"state": "installed", "action": "remove"}));
    core.answer(&mut app, "setup.answer", Reply::Ok(setup));
    let versions = row(json!({"installed": "2.1.356", "state": "unknown"}));
    core.answer(&mut app, "agent.versions", Reply::Ok(versions));
    let now = section(&mut app);
    assert_eq!(keys(&now), ["claude"]);
    let version = now.shown("claude").and_then(|shown| shown.version);
    assert_eq!((version.as_deref(), now.versions.asking), (Some("2.1.356"), false));
}

/// AC-PANEL-51: a "Set up all" in that moment says why it leaves the environment out.
#[test]
fn ac_panel_51_set_up_all_skips_a_core_that_restarts() {
    let (core, mut app) = Core::open("all", &["setup.status"]);
    app.wait("the guarded restart", |_| !core.requests().is_empty());
    let (root, window) = (app.root.clone(), app.driver.window);
    let ran = app.driver.cx.update_window(window, |_, window, cx| {
        root.update(cx, |r, cx| r.hand(cx).run_action("agents.install_all", window, cx))
    });
    assert!(ran.expect("a window"));
    let notice = app.read(|r, _| r.notice().map(|notice| notice.text.clone()));
    let notice = notice.expect("a summary");
    assert!(notice.ends_with(" (still starting)."), "{notice}");
    assert!(core.requests().iter().all(|request| request.m == "core.restart"));
}
