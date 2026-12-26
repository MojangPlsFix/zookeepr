//! Settings, display facts and app routing over real sockets, in-process, under a temp `ZOOKEEPR_HOME` (M1.D9):
//! `app.view` scoped to the app connection and cleared on EOF (AC-PROTO-37), `app.activate` routed only to the
//! attached app or answered `shown:false` (AC-PROTO-39), `focus_requested` dropped without an app and never
//! replayed to a later one (AC-PROTO-40 daemon side), and `core.settings` / `display.set` written to `core.json`
//! and in force after a restart with no app attached (AC-PROTO-41, AC-PROTO-42 and AC-PERSIST-23 daemon side).
//! Part of the mutation suite.
#![cfg(unix)]

use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use zookeepr::core::info::{DaemonInfo, env_info};
use zookeepr::core::queue::CLIENT_QUEUE_CAP;
use zookeepr::core::startup::{CORE_VERSION, CoreRecord};
use zookeepr::ipc::clock::DaemonClock;
use zookeepr::ipc::core_file::CoreFile;
use zookeepr::ipc::server::{Config, CoreLock, Lifecycle, Server};
use zookeepr::layout::{RealFacts, current_platform, prepare_run_dir};
use zookeepr::store::{self, RealFs, Schema, Writer};
use zookeepr_proto::frame::{Kind, Origin, read_frame, write_frame};
use zookeepr_proto::handshake::{LOCAL_APP, PROTO, Persistence, SSH_APP};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::layout::{Env, Inputs, Layout, resolve};
use zookeepr_proto::mgmt::StartClass;
use zookeepr_proto::msg::{DaemonMsg, EventBody, Reply, Response, Rgb, decode_daemon_msg};
use zookeepr_proto::notify::Notify;

const ENV_ID: &str = "native";

struct Home {
    root: PathBuf,
    layout: Layout,
}

impl Home {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "zkset-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("home");
        let mut env = Env::new();
        env.insert("ZOOKEEPR_HOME", root.to_str().expect("utf-8 temp dir"));
        let layout = resolve(&Inputs {
            platform: current_platform(),
            env: &env,
            cwd: "/",
            facts: &RealFacts::new(),
        })
        .expect("layout");
        std::fs::create_dir_all(&layout.state).expect("state dir");
        prepare_run_dir(&layout).expect("run dir");
        Self { root, layout }
    }

    fn config(&self) -> Config {
        Config {
            socket: self.layout.socket.clone(),
            queue_cap: CLIENT_QUEUE_CAP,
            info: DaemonInfo {
                proto: PROTO,
                build: "0.0.0-test".to_owned(),
                pid: 4242,
                started_ms: 1_765_612_345_123,
                env: env_info(self.layout.platform, None, "/home/u", Some("/bin/zsh"), 1000),
                start_class: StartClass::Clean,
                rebooted: false,
                safe_mode: false,
                logout_ends: false,
                persistence: Persistence::Durable,
                features: Vec::new(),
                warnings: Vec::new(),
                paths: Map::new(),
            },
        }
    }

    fn lock(&self) -> CoreLock {
        CoreLock::try_acquire(&self.layout.core_lock())
            .expect("lock")
            .expect("free")
    }

    /// A server with `core.json` in memory only.
    fn serve(&self) -> Server {
        Server::start(self.lock(), self.config()).expect("serve")
    }

    fn core_path(&self) -> PathBuf {
        self.layout.state.join("core.json")
    }

    fn store_env(&self) -> store::Env {
        store::Env {
            fs: Arc::new(RealFs),
            clock: Arc::new(DaemonClock::real()),
            pid: std::process::id(),
        }
    }

    /// A daemon serving over `core.json` as `core serve` does: the previous record (if any) carries over.
    fn serve_persisted(&self) -> Server {
        let env = self.store_env();
        let prev = store::load::<CoreRecord>(&env, &self.core_path(), &Schema::new(CORE_VERSION))
            .expect("load core.json")
            .value;
        let record = CoreRecord {
            version: CORE_VERSION,
            pid: 4242,
            build: "0.0.0-test".to_owned(),
            proto: PROTO,
            started_ms: 1,
            boot_id: None,
            boot_time_ms: None,
            clean_exit: false,
            unclean_starts_ms: Vec::new(),
            run_dir: None,
            rest: prev.map(|p| p.rest).unwrap_or_default(),
        };
        let writer = Writer::new(env, self.core_path());
        let core = Arc::new(CoreFile::new(record, writer));
        let life = Lifecycle {
            clock: Arc::new(DaemonClock::real()),
            live_terminals: 1,
            pending: 0,
        };
        Server::start_persisted(self.lock(), self.config(), life, core).expect("serve")
    }

    fn core_json(&self) -> Value {
        serde_json::from_slice(&std::fs::read(self.core_path()).expect("core.json")).expect("json")
    }

    fn client(&self, role: &str) -> Client {
        self.client_with(role, &[])
    }

    fn client_with(&self, role: &str, features: &[&str]) -> Client {
        let sock = UnixStream::connect(&self.layout.socket).expect("connect");
        sock.set_read_timeout(Some(Duration::from_secs(20))).expect("timeout");
        let mut client = Client { sock };
        client.send(&json!({"hello":{"proto":PROTO,"client":role,"build":"t","features":features}}));
        assert!(matches!(client.recv(), Some(DaemonMsg::Welcome(_))));
        client
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct Client {
    sock: UnixStream,
}

impl Client {
    fn send(&mut self, msg: &Value) {
        let bytes = serde_json::to_vec(msg).expect("json");
        write_frame(&mut self.sock, 0, Kind::Msg, &bytes).expect("send");
    }

    fn recv(&mut self) -> Option<DaemonMsg> {
        let frame = read_frame(&mut self.sock, Origin::Daemon).expect("read")?;
        Some(decode_daemon_msg(frame.payload()).expect("daemon message"))
    }

    /// The response to `m`; an event arriving first fails the test (no test here expects one).
    fn call(&mut self, id: u64, m: &str, p: Value) -> Response {
        self.send(&json!({"id":id,"m":m,"p":p}));
        match self.recv() {
            Some(DaemonMsg::Response(r)) if r.id == id => r,
            other => panic!("expected the response to {id}, got {other:?}"),
        }
    }

    fn ok(&mut self, id: u64, m: &str, p: Value) -> Value {
        match self.call(id, m, p).reply {
            Reply::Ok(v) => v,
            other => panic!("{m} failed: {other:?}"),
        }
    }

    fn subscribe(&mut self) -> Value {
        self.ok(1, "events.subscribe", json!({}))
    }

    /// The events received before the `marker` notification (published to every subscriber afterwards).
    fn events_before(&mut self, marker: &str) -> Vec<EventBody> {
        let mut seen = Vec::new();
        loop {
            match self.recv() {
                Some(DaemonMsg::Event(e)) => match e.body {
                    EventBody::Notify(Notify { ref body, .. }) if body == marker => return seen,
                    body => seen.push(body),
                },
                other => panic!("expected an event, got {other:?}"),
            }
        }
    }
}

fn marker(server: &Server, text: &str) {
    server.publish(&EventBody::Notify(Notify {
        terminal: None,
        title: None,
        body: text.to_owned(),
    }));
}

fn status_until(cli: &mut Client, mut done: impl FnMut(&Value) -> bool) -> Value {
    let start = Instant::now();
    let mut id = 100;
    loop {
        id += 1;
        let v = cli.ok(id, "status", json!({}));
        if done(&v) {
            return v;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "status never matched: {v}");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn app_view_cleared_on_eof() {
    let home = Home::new();
    let _server = home.serve();
    let mut cli = home.client("cli");
    let before = cli.ok(1, "status", json!({}));
    assert!(before.get("app").is_none(), "{before}");
    assert_eq!(before["core"]["app_attached"], false);

    let mut app = home.client("app");
    let attached = status_until(&mut cli, |v| v["core"]["app_attached"] == true);
    assert_eq!(attached["app"], json!({"focused":false}), "attached, no view yet");

    let t = TerminalId::from_u32(0x7a01_c3e2);
    let view = json!({"visible":true,"focused":true,"selected_project":"p_9f0c11aa","visible_terminal":t.as_str()});
    assert_eq!(app.ok(2, "app.view", view.clone()), json!({}));
    let v = cli.ok(3, "status", json!({}));
    assert_eq!(v["app"], json!({"focused":true,"visible_terminal":t.as_str()}));

    let refused = cli.call(4, "app.view", view);
    assert!(
        matches!(refused.reply, Reply::Err(_)),
        "a cli connection cannot set the view"
    );
    assert_eq!(cli.ok(5, "status", json!({}))["app"]["focused"], true);

    drop(app);
    let after = status_until(&mut cli, |v| v.get("app").is_none());
    assert_eq!(after["core"]["app_attached"], false);
    assert_eq!(cli.ok(6, "core.status", json!({}))["app_attached"], false);

    let mut next = home.client("app");
    let fresh = status_until(&mut cli, |v| v["core"]["app_attached"] == true);
    assert_eq!(
        fresh["app"],
        json!({"focused":false}),
        "the old view died with its connection"
    );
    next.ok(2, "app.view", json!({"visible":false,"focused":false}));
}

#[test]
fn app_activate_routing() {
    let home = Home::new();
    let server = home.serve();
    let mut cli = home.client("cli");
    cli.subscribe();
    let t = TerminalId::from_u32(1);
    let params = json!({"terminal":t.as_str()});
    assert_eq!(cli.ok(2, "app.activate", params.clone()), json!({"shown":false}));

    let mut app = home.client("app");
    assert_eq!(
        cli.ok(3, "app.activate", params.clone()),
        json!({"shown":false}),
        "an app that has not subscribed yet is not sent events"
    );
    let snapshot = app.subscribe();
    assert_eq!(cli.ok(4, "app.activate", params), json!({"shown":true}));
    marker(&server, "end");

    let app_events = app.events_before("end");
    match app_events.as_slice() {
        [EventBody::AppActivate(a)] => {
            assert_eq!(a.terminal, Some(t));
            assert_eq!((&a.project, &a.worktree), (&None, &None));
        }
        other => panic!("the app must get exactly one app.activate, got {other:?} (snapshot {snapshot})"),
    }
    assert_eq!(
        cli.events_before("end"),
        Vec::<EventBody>::new(),
        "other connections get nothing"
    );
}

#[test]
fn newest_subscribed_app_connection_is_the_target() {
    let home = Home::new();
    let server = home.serve();
    let mut old = home.client("app");
    old.subscribe();
    let mut running = home.client("app");
    running.subscribe();
    // A second launch connects as an app and only asks the running one to come forward.
    let mut second = home.client("app");
    assert_eq!(second.ok(2, "app.activate", json!({})), json!({"shown":true}));
    marker(&server, "end");
    assert!(matches!(
        running.events_before("end").as_slice(),
        [EventBody::AppActivate(_)]
    ));
    assert_eq!(old.events_before("end"), Vec::<EventBody>::new());
    let mut cli = home.client("cli");
    assert_eq!(cli.ok(2, "status", json!({}))["app"], json!({"focused":false}));
}

#[test]
fn focus_requested_dropped_without_app() {
    let home = Home::new();
    let server = home.serve();
    let mut cli = home.client("cli");
    cli.subscribe();
    let t = TerminalId::from_u32(0x0b2f_6c1e);
    assert!(!server.request_focus(None, None, Some(t.clone())), "no app: dropped");

    let mut app = home.client("app");
    let snapshot = app.subscribe();
    assert!(!snapshot.to_string().contains("focus_requested"), "{snapshot}");
    marker(&server, "first");
    assert_eq!(app.events_before("first"), Vec::<EventBody>::new(), "never replayed");

    assert!(
        !server.request_focus(None, None, Some(TerminalId::from_u32(2))),
        "sent, but it never said that it has a window"
    );
    marker(&server, "bare");
    assert!(matches!(
        app.events_before("bare").as_slice(),
        [EventBody::FocusRequested(_)]
    ));
    // Also one in the tray, which opens its window for it.
    app.ok(2, "app.view", json!({"visible": false, "focused": false}));
    assert!(server.request_focus(None, None, Some(t.clone())));
    marker(&server, "second");
    match app.events_before("second").as_slice() {
        [EventBody::FocusRequested(f)] => {
            assert_eq!((f.env.as_str(), f.terminal.as_ref()), (ENV_ID, Some(&t)));
            assert_eq!((&f.project, &f.worktree), (&None, &None));
        }
        other => panic!("expected one focus_requested, got {other:?}"),
    }
    for mark in ["first", "bare"] {
        assert_eq!(cli.events_before(mark), Vec::<EventBody>::new());
    }
    assert_eq!(
        cli.events_before("second"),
        Vec::<EventBody>::new(),
        "only the app connection"
    );
}

fn display() -> Value {
    json!({"fg":"#d0d0d0","bg":"#000000","cursor":"#d0d0d0","palette":["#1d1f21","#cc6666"],
           "cell":[8,15],"grid":[130,48]})
}

#[test]
fn settings_persisted() {
    let home = Home::new();
    let server = home.serve_persisted();
    assert_eq!(server.settings().scrollback.lines, 10_000, "defaults before any push");
    assert_eq!(server.display(), None);

    let mut app = home.client("app");
    let settings = json!({"shell":"/bin/fish","scrollback":{"lines":1000},"resume":{"enabled":false},
                          "usage":{"claude":{"poll":false}}});
    assert_eq!(app.ok(2, "core.settings", settings), json!({}));
    assert_eq!(app.ok(3, "display.set", display()), json!({}));
    app.subscribe();

    let core = home.core_json();
    assert_eq!(core["settings"]["scrollback"]["lines"], 1000);
    assert_eq!(core["settings"]["scrollback"]["max_bytes"], 8 << 20);
    assert_eq!(core["settings"]["shell"], "/bin/fish");
    assert_eq!(
        core["settings"]["resume"],
        json!({"enabled":false,"max_parallel_agents":2,"harness_hooks":true})
    );
    assert_eq!(core["settings"]["usage"]["claude"]["poll"], false);
    assert_eq!(core["display"], display());
    assert_eq!(core["clean_exit"], false, "the daemon's own keys are kept");
    assert_eq!(server.settings().scrollback.lines, 1000);

    // A reload pushes again; the new values replace the old ones.
    assert_eq!(
        app.ok(4, "core.settings", json!({"scrollback":{"lines":2000}})),
        json!({})
    );
    assert_eq!(home.core_json()["settings"]["shell"], "auto");
    assert_eq!(home.core_json()["settings"]["scrollback"]["lines"], 2000);
    drop(app);
    drop(server);

    // Restart with no app attached: the cached facts are in force.
    let server = home.serve_persisted();
    let cached = server.display().expect("cached display");
    assert_eq!(cached.bg, Rgb([0, 0, 0]));
    assert_eq!((cached.fg, cached.grid), (Rgb([0xd0, 0xd0, 0xd0]), [130, 48]));
    assert_eq!(cached.palette, vec![Rgb([0x1d, 0x1f, 0x21]), Rgb([0xcc, 0x66, 0x66])]);
    assert_eq!(server.settings().scrollback.lines, 2000);
}

#[test]
fn bad_pushes_change_nothing() {
    let home = Home::new();
    let server = home.serve();
    let mut app = home.client("app");
    let mut bad = display();
    bad["bg"] = json!("#00000");
    assert!(matches!(app.call(2, "display.set", bad).reply, Reply::Err(_)));
    let r = app.call(3, "core.settings", json!({"shell_integration":"yes"}));
    assert!(matches!(r.reply, Reply::Err(_)));
    assert_eq!(server.display(), None);
    assert!(server.settings().shell_integration);
    assert!(!home.core_path().exists(), "a memory-only server writes no core.json");
}

/// AC-SSH-89: two computers on one core. The settings and the display in force are those of the app the user is at; the
/// other's come with the focus of its window.
#[test]
fn the_settings_follow_the_user_to_another_app() {
    let home = Home::new();
    let server = home.serve_persisted();
    let app = |lines: u32, bg: &str| {
        let mut app = home.client_with("app", &[SSH_APP]);
        app.ok(1, "core.settings", json!({"scrollback": {"lines": lines}}));
        let mut display = display();
        display["bg"] = json!(bg);
        app.ok(2, "display.set", display);
        app.subscribe();
        app
    };
    let view = |app: &mut Client, focused: bool| {
        app.ok(3, "app.view", json!({"visible": true, "focused": focused}));
    };
    let in_force = || {
        (
            server.settings().scrollback.lines,
            server.display().expect("a display").bg,
        )
    };
    let (of_desk, of_laptop) = ((1000, Rgb([0; 3])), (2000, Rgb([1; 3])));
    let mut desk = app(1000, "#000000");
    view(&mut desk, true);
    let mut laptop = app(2000, "#010101");
    view(&mut laptop, false);
    assert_eq!(in_force(), of_desk, "the laptop only connected");
    view(&mut laptop, true);
    view(&mut desk, false);
    assert_eq!(in_force(), of_laptop);
    assert_eq!(home.core_json()["settings"]["scrollback"]["lines"], 2000, "kept too");
    desk.ok(
        4,
        "core.settings",
        json!({"scrollback": {"lines": 1000}, "shell": "/bin/fish"}),
    );
    assert_eq!(in_force(), of_laptop, "a reload on the computer he left");
    view(&mut laptop, false);
    view(&mut desk, true);
    assert_eq!((in_force(), server.settings().shell.as_str()), (of_desk, "/bin/fish"));
    drop((desk, laptop));

    let mut cli = home.client("cli");
    status_until(&mut cli, |status| status["core"]["app_attached"] == false);
    assert_eq!(in_force(), of_desk, "the last one's stay");
    for m in ["core.settings", "display.set"] {
        assert!(matches!(cli.call(1, m, json!({})).reply, Reply::Err(_)), "{m}");
    }
}

/// AC-SSH-89: while no window has the focus (both apps in the tray), the settings in force stay, whichever app connects, leaves
/// or comes first after a restart of the core.
#[test]
fn an_app_without_the_focus_leaves_the_settings_in_force() {
    let home = Home::new();
    let mut server = home.serve_persisted();
    let push = |app: &mut Client, id: u64, lines: u32| {
        app.ok(id, "core.settings", json!({"scrollback": {"lines": lines}}));
        let mut display = display();
        display["cell"] = json!([8, lines / 100]);
        app.ok(id + 1, "display.set", display);
    };
    let tray = |lines: u32| {
        let mut app = home.client_with("app", &[SSH_APP]);
        push(&mut app, 1, lines);
        app.subscribe();
        app.ok(3, "app.view", json!({"visible": false, "focused": false}));
        app
    };
    let in_force = |server: &Server| {
        let cell = server.display().expect("a display").cell[1];
        (server.settings().scrollback.lines, u32::from(cell) * 100)
    };
    let left = |home: &Home| {
        let mut cli = home.client("cli");
        status_until(&mut cli, |status| status["core"]["app_attached"] == false);
    };

    let mut desk = tray(1000);
    assert_eq!(in_force(&server), (1000, 1000), "the first that ever comes");
    let mut laptop = tray(2000);
    assert_eq!(in_force(&server), (1000, 1000), "the laptop only connected");
    push(&mut laptop, 4, 2500);
    assert_eq!(in_force(&server), (1000, 1000), "and has others in its file now");
    push(&mut desk, 4, 1500);
    assert_eq!(in_force(&server), (1500, 1500), "whose are in force changes them");

    drop((desk, laptop));
    left(&home);
    let laptop = tray(2500);
    assert_eq!(in_force(&server), (1500, 1500), "back first, and alone");
    drop(laptop);
    drop(server);
    server = home.serve_persisted();
    let mut laptop = tray(2500);
    assert_eq!(in_force(&server), (1500, 1500), "after a restart of the core");
    laptop.ok(6, "app.view", json!({"visible": true, "focused": true}));
    assert_eq!(in_force(&server), (2500, 2500), "the user is there");
    let desk = tray(1500);
    drop(laptop);
    let mut cli = home.client("cli");
    status_until(&mut cli, |status| status["app"]["focused"] == false);
    assert_eq!(in_force(&server), (2500, 2500), "the one left was not looked at");
    drop(desk);
}

/// AC-SSH-89: the app of the core's own computer always sets, in the tray too and with a file that changed while it was
/// closed; another computer's app never does while it is there.
#[test]
fn the_app_of_this_computer_always_sets() {
    let home = Home::new();
    let mut server = home.serve_persisted();
    let tray = |features: &[&str], lines: u32| {
        let mut app = home.client_with("app", features);
        app.ok(1, "core.settings", json!({"scrollback": {"lines": lines}}));
        app.subscribe();
        app.ok(2, "app.view", json!({"visible": false, "focused": false}));
        app
    };
    let lines = |server: &Server| server.settings().scrollback.lines;
    let here = [LOCAL_APP];
    drop(tray(&here, 1000));
    drop(server);
    server = home.serve_persisted();
    let mut laptop = tray(&[SSH_APP], 2000);
    laptop.ok(3, "app.view", json!({"visible": true, "focused": true}));
    assert_eq!(lines(&server), 2000, "no app of this computer runs");
    let mut desk = tray(&here, 1500);
    assert_eq!(lines(&server), 1500);
    laptop.ok(4, "app.view", json!({"visible": true, "focused": false}));
    laptop.ok(5, "app.view", json!({"visible": true, "focused": true}));
    laptop.ok(6, "core.settings", json!({"scrollback": {"lines": 2500}}));
    assert_eq!(lines(&server), 1500, "the laptop's window");
    desk.ok(3, "core.settings", json!({"scrollback": {"lines": 1600}}));
    assert_eq!(lines(&server), 1600);
}

/// AC-SSH-89: an app older than the words, as after a downgrade, is not stuck with the settings of an app that is gone. It
/// sets while it is the only one, and changes nothing beside another.
#[test]
fn an_older_app_alone_sets() {
    let home = Home::new();
    let server = home.serve_persisted();
    let tray = |features: &[&str], lines: u32| {
        let mut app = home.client_with("app", features);
        app.ok(1, "core.settings", json!({"scrollback": {"lines": lines}}));
        app.subscribe();
        app.ok(2, "app.view", json!({"visible": false, "focused": false}));
        app
    };
    let until = |lines: u32| {
        let start = Instant::now();
        while server.settings().scrollback.lines != lines {
            assert!(start.elapsed() < Duration::from_secs(5), "{lines}");
            thread::sleep(Duration::from_millis(5));
        }
    };
    let newer = tray(&[LOCAL_APP], 1000);
    let older = tray(&[], 2000);
    assert_eq!(server.settings().scrollback.lines, 1000);
    drop(newer);
    until(2000);
    let laptop = tray(&[], 3000);
    assert_eq!(server.settings().scrollback.lines, 2000, "one of two");
    drop(older);
    until(3000);
    drop(laptop);
}
