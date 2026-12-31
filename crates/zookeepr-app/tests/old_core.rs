//! This build's app on the core of the release before, which runs on after an update until its restart: it attaches, types,
//! scrolls, resizes, and asks for nothing that core does not know; one unknown frame would end the connection.
//! `ZOOKEEPR_PREVIOUS_BIN` names that release's `zookeepr` (the nightly run downloads it); the core's `going_back.rs` holds
//! the list of what is new against the same binary.
#![cfg(target_os = "linux")]

use std::process::Stdio;
use std::time::Instant;

use serde_json::Value;
use zookeepr_app::conn::env::{EnvConn, EnvSpec, Update};
use zookeepr_app::conn::{Inbox, Launch};
use zookeepr_app::vm::files::ask::{Ask, Call};
use zookeepr_proto::clone::{ClonePlan, PROJECT_CLONE};
use zookeepr_proto::frame::SizeMsg;
use zookeepr_proto::msg::Settings;
use zookeepr_testkit::{Instance, PATIENCE, skip_without, wait_for};

struct App {
    conn: EnvConn,
    inbox: Inbox,
    start: Instant,
    seen: Vec<Update>,
}

impl App {
    fn now(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn pump(&mut self) {
        for incoming in self.inbox.drain() {
            let now = self.now();
            let updates = self.conn.on_item(incoming.link, incoming.item, now);
            self.seen.extend(updates);
        }
    }

    fn until(&mut self, what: &str, mut done: impl FnMut(&mut App) -> bool) {
        wait_for(what, PATIENCE, || {
            self.pump();
            done(self).then_some(())
        });
    }
}

/// The answer of `zookeepr` `program` run on the instance's home.
fn cli(inst: &Instance, program: &str, args: &[&str]) -> Value {
    let mut command = inst.command(program);
    command.args(args).stdout(Stdio::piped());
    let out = command.output().expect("zookeepr runs");
    let answer: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    assert_eq!(answer["ok"], true, "{args:?}: {answer} {}", inst.core_log());
    answer["result"].clone()
}

#[test]
fn this_app_works_on_the_released_core() {
    // AC-PERSIST-37
    let Some(previous) = std::env::var_os("ZOOKEEPR_PREVIOUS_BIN") else {
        return skip_without("previous-release", "ZOOKEEPR_PREVIOUS_BIN names no released zookeepr");
    };
    let previous = previous.to_str().expect("a UTF-8 path").to_owned();
    let inst = Instance::builder().build();
    let dir = inst.path("src/w");
    std::fs::create_dir_all(&dir).unwrap();
    let cwd = dir.to_str().unwrap().to_owned();
    // The released program starts its core, with a shell in it: an update leaves that running.
    cli(&inst, &previous, &["project", "add", "--folder", &cwd]);
    let t = cli(&inst, &previous, &["terminal", "new", "--cwd", &cwd])["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let program = inst.zookeepr();
    let mut launch = Launch::native(program);
    launch.env = inst
        .command("true")
        .get_envs()
        .filter_map(|(name, value)| Some((name.to_owned(), value?.to_owned())))
        .collect();
    launch.clear_env = true;
    let spec = EnvSpec {
        id: "native".to_owned(),
        name: "This computer".to_owned(),
        launch: Some(launch),
    };
    let grey = serde_json::json!("#808080");
    let display = serde_json::json!({"fg": grey, "bg": grey, "cursor": grey, "cell": [8, 16], "grid": [80, 24]});
    let display = serde_json::from_value(display).expect("a display");
    let mut app = App {
        conn: EnvConn::new(0, spec, Settings::default(), display),
        inbox: Inbox::default(),
        start: Instant::now(),
        seen: Vec::new(),
    };
    let now = app.now();
    app.conn.connect(&app.inbox, now).expect("the bridge starts");
    app.until("the old core's terminals", |app| {
        app.conn.admits() && app.conn.terminals.iter().any(|info| info.id.as_str() == t)
    });
    // An address in the add step: this app asks a core that does not list clones nothing, and says what helps.
    let help = app.conn.cannot_clone();
    let older = help.as_ref().is_some_and(|help| help.contains("Restart core"));
    let features = &app.conn.welcome.as_ref().unwrap().features;
    assert_eq!(older, !features.iter().any(|f| f == PROJECT_CLONE), "{help:?}");
    let question = ClonePlan {
        address: "https://github.com/ada/zoo".to_owned(),
        path: "~".to_owned(),
    };
    assert_eq!(app.conn.plan_clone(&question).is_err(), older);

    app.conn.show(Some(&t), (80, 24), |_| false);
    app.until("the attach", |app| app.conn.stream_of(&t).is_some());
    let stream = app.conn.stream_of(&t).unwrap();
    let screen = |inst: &Instance| cli(inst, &previous, &["terminal", "read", &t]);
    let says = |app: &mut App, typed: &str, said: &str| {
        app.conn.wire().unwrap().data(stream, typed.as_bytes());
        app.until(said, |_| {
            screen(&inst)["text"]
                .as_str()
                .is_some_and(|text| text.lines().any(|line| line == said))
        });
    };
    says(&mut app, "echo ty''ped\r", "typed");
    // The wheel as arrow keys: to this core plain input.
    app.conn.wire().unwrap().wheel(stream, b"\x1b[B");
    says(&mut app, "echo whe''el\r", "wheel");
    app.conn.wire().unwrap().resize(
        stream,
        SizeMsg {
            seq: 1,
            cols: 100,
            rows: 30,
        },
    );
    app.until("the new size", |_| screen(&inst)["cols"] == 100);

    // What the released core has of the newest is asked for, the rest is not sent.
    let ask = Ask {
        worktree: "w_00000001".to_owned(),
        serial: 1,
        call: Call::Comments,
    };
    assert_eq!(app.conn.ask_files(ask), app.conn.has_comments());
    assert_eq!(app.conn.closed_tabs(), app.conn.keeps_closed());
    // A message of this build's program goes in.
    cli(
        &inst,
        inst.zookeepr().to_str().unwrap(),
        &["terminal", "send", &t, "echo se''nt"],
    );
    says(&mut app, "echo af''ter\r", "after");

    assert_eq!(app.conn.link_no(), 1, "the connection held");
    let refused: Vec<_> = app.seen.iter().filter(|u| matches!(u, Update::Refused(_))).collect();
    assert!(refused.is_empty(), "{refused:?}");
}
