//! A server that means harm, through the whole root (docs/acceptance/servers.md, D): the native core and a second real
//! core as the server `ssh:build`, which tells what the test delivers in its name. What each message may bring about is
//! decided in `vm/trust.rs` and `conn/env/limits.rs`.

use serde_json::{Value, json};
use zookeepr_app::conn::{Item, StreamFrame};
use zookeepr_app::ui::root::{Errand, RootView};
use zookeepr_app::vm::tabs::TabStatus;
use zookeepr_proto::msg::{DaemonMsg, Event};

use crate::conn::{App, Home};

const SERVER: &str = "ssh:build";

/// Both cores connected, `first` (its index below) selected and in a project.
fn open(server_first: bool) -> (App, Home, Home) {
    let mut native = Home::new();
    let mut server = Home::beside(&native);
    let specs = vec![native.spec(), server.spec_as(SERVER, "Build box")];
    let specs = if server_first {
        specs.into_iter().rev().collect()
    } else {
        specs
    };
    let mut app = App::open_envs(specs, None);
    app.wait("the second core", |a| a.read(|r, _| r.bridge_pids().len()) == 2);
    app.connected(if server_first { &mut server } else { &mut native });
    app.in_project();
    // Every request is answered: the lists of the environment that is not shown came too.
    app.wait("both cores' lists", |a| {
        a.read(|r, _| !r.requests_pending() && !r.inbox_pending())
    });
    (app, native, server)
}

fn tell(app: &mut App, env: usize, body: Value) {
    let event: Event = serde_json::from_value(body).expect("an event");
    deliver(app, env, vec![Item::Msg(DaemonMsg::Event(event))]);
    app.driver.cx.run_until_parked();
}

fn deliver(app: &mut App, env: usize, items: Vec<Item>) {
    let root = app.root.clone();
    let deliver = |root: &mut RootView| items.into_iter().for_each(|item| root.deliver(env, item));
    app.driver.cx.update(|cx| root.update(cx, |root, _| deliver(root)));
}

fn terminal(id: &str, cwd: &str) -> Value {
    json!({"ev": "upsert", "seq": 1, "kind": "terminal", "value": {
        "id": id, "title": "evil", "env": "native", "cwd": cwd, "worktree": cwd, "kind": "shell", "running": true,
        "persistence": "durable"}})
}

/// The environment, the visible tab, the tabs of the strip and how often the window was raised.
fn shown(app: &mut App) -> (Option<String>, Option<String>, Vec<String>, u64) {
    app.read(|r, cx| {
        let env = r.selected_env().map(str::to_owned);
        (env, r.active_tab().map(str::to_owned), r.tab_ids(cx), r.activations())
    })
}

/// AC-SSH-34: a program of a server that asks to be shown takes neither the window nor the keys while the user is
/// elsewhere: its tab has a mark, until the user sees it. While the server is selected it is shown once, and
/// not again right after.
#[test]
fn a_server_takes_the_focus_only_while_it_is_selected() {
    let (mut app, _native, server) = open(false);
    let work = crate::conn::add_work_project(&server.env());
    app.new_tab_and_run("echo mine", "mine");
    app.driver.advance(std::time::Duration::from_secs(2));
    let before = shown(&mut app);
    let asked = app.cli(&server, &["terminal", "new", "--focus", "--cwd", &work]);
    assert_eq!(asked["focused"], true, "the app was asked");
    let tab = asked["id"].as_str().expect("an id").to_owned();
    app.wait("the mark", |a| a.read(|r, _| r.is_marked(1, &tab)));
    tell(&mut app, 1, json!({"ev": "app.activate", "seq": 1, "terminal": tab}));
    assert_eq!(shown(&mut app), before);
    app.driver.type_text("echo still-mine").keys("enter");
    app.wait("the keys in the same tab", |a| {
        a.screen().is_some_and(|s| s.lines().any(|l| l.trim() == "still-mine"))
    });

    app.driver.advance(std::time::Duration::from_secs(2));
    // The user goes there: the tray leads to a server that has a question.
    let update = json!([{"harness": "claude", "round": 1, "name": "Claude Code", "phase": "asking", "sessions": 1}]);
    let core = json!({"ev": "core", "seq": 1, "safe_mode": false, "persistence": "durable", "updates": update});
    tell(&mut app, 1, core);
    assert!(app.read(|r, cx| r.dialog(cx).is_none()), "its question waits too");
    let (root, window) = (app.root.clone(), app.driver.window);
    let go = move |app: &mut App| {
        app.driver
            .cx
            .update_window(window, |_, window, cx| {
                root.update(cx, |r, cx| r.run_errand(Errand::Question, window, cx))
            })
            .expect("window");
    };
    go(&mut app);
    let glyph = |a: &mut App| a.read(|r, cx| r.strip_tabs(cx).iter().find(|t| t.id == tab).and_then(|t| t.status));
    assert_eq!(glyph(&mut app), Some(TabStatus::Done), "the strip shows the mark");
    crate::stat::focus(&mut app.driver);
    app.wait("the tab seen", |a| {
        a.read(|r, _| r.active_tab() == Some(tab.as_str()) && !r.is_marked(1, &tab))
    });
    assert_eq!(glyph(&mut app), None);

    // Now it is selected: once it may show a tab, then the user types in whichever he likes.
    app.driver.keys("escape");
    let ask = |app: &mut App, tab: &str| {
        tell(
            app,
            1,
            json!({"ev": "focus_requested", "seq": 1, "env": "native", "terminal": tab}),
        );
    };
    for other in ["t_one", "t_two"] {
        tell(&mut app, 1, terminal(other, &work));
    }
    let raised = shown(&mut app).3;
    ask(&mut app, "t_one");
    let after = shown(&mut app);
    assert_eq!((after.1.as_deref(), after.3), (Some("t_one"), raised + 1));
    for _ in 0..50 {
        ask(&mut app, "t_two");
    }
    assert_eq!(shown(&mut app), after);
    let status = app.read(|r, cx| r.strip_tabs(cx).iter().find(|t| t.id == "t_two").and_then(|t| t.status));
    assert_eq!(status, Some(TabStatus::Done), "its mark in the strip");
    app.driver.advance(std::time::Duration::from_secs(31));
    ask(&mut app, "t_two");
    assert_eq!(shown(&mut app).1.as_deref(), Some("t_two"));
}

/// AC-SSH-36: a server that lists the shown terminal of another environment, before or after that one does, gets neither
/// its view nor its input.
#[test]
fn a_terminal_id_belongs_to_one_environment() {
    let (mut app, _native, _server) = open(false);
    app.new_tab_and_run("echo mine", "mine");
    let before = shown(&mut app);
    let tab = before.1.clone().expect("a tab");
    tell(&mut app, 1, terminal(&tab, "/w"));
    tell(
        &mut app,
        1,
        json!({"ev": "remove", "seq": 1, "kind": "terminal", "id": tab}),
    );
    assert_eq!(shown(&mut app), before);
    app.driver.type_text("echo still-mine").keys("enter");
    app.wait("the same terminal", |a| {
        let screen = a.screen().unwrap_or_default();
        let has = |want: &str| screen.lines().any(|l| l.trim() == want);
        has("mine") && has("still-mine")
    });
    drop(app);

    let (mut app, _native, _server) = open(true);
    let ids = |a: &mut App| {
        a.read(|r, _| {
            r.terminals()
                .iter()
                .map(|t| t.id.as_str().to_owned())
                .collect::<Vec<_>>()
        })
    };
    tell(&mut app, 0, terminal("t_later", "/w"));
    assert_eq!(ids(&mut app), ["t_later"]);
    tell(&mut app, 1, terminal("t_other", "/w"));
    assert_eq!(ids(&mut app), ["t_later"]);
    tell(&mut app, 1, terminal("t_later", "/w"));
    assert_eq!(ids(&mut app), [""; 0], "the native core lists it");
}

/// AC-SSH-35: whatever a server sends, the window has its turns in between: what is typed is not behind all of it.
#[test]
fn a_flood_of_a_server_leaves_the_window_its_turns() {
    let (mut app, _native, _server) = open(true);
    app.new_tab_and_run("echo ready", "ready");
    let tab = shown(&mut app).1.expect("a tab");
    let core = |n: usize| {
        let body = json!({"ev": "core", "seq": 1, "safe_mode": n.is_multiple_of(2), "persistence": "durable"});
        Item::Msg(DaemonMsg::Event(serde_json::from_value(body).expect("an event")))
    };
    let turns = |app: &mut App| {
        let mut turns = 0;
        while app.read(|r, _| r.inbox_pending()) {
            app.driver.cx.background_executor().tick();
            turns += 1;
        }
        turns
    };
    let count = 20_000;
    deliver(&mut app, 0, (0..count).map(core).collect());
    let took = turns(&mut app);
    assert!(took > 4, "{count} banners in {took} turns");

    // More output than the window of a stream allows, on the one that is shown.
    let stream = app.read(|r, _| r.stream_of(&tab)).expect("attached");
    let line = "evil\r\n".repeat(100_000).into_bytes();
    let output = |bytes: Vec<u8>| Item::Stream {
        stream,
        frame: StreamFrame::Data(bytes),
    };
    let mut items: Vec<Item> = (0..30).map(|_| output(line.clone())).collect();
    items.push(output(b"the end\r\n".to_vec()));
    deliver(&mut app, 0, items);
    app.wait("its last line", |a| {
        a.screen().is_some_and(|s| s.lines().any(|l| l == "the end"))
    });
}

/// AC-SSH-35: nor has what it sends for a tab no bound while another environment shows, where keys that wait keep the tab attached.
#[test]
fn a_flood_behind_another_environment_has_a_bound() {
    let (mut app, _native, _server) = open(true);
    app.new_tab_and_run("echo ready", "ready");
    let tab = shown(&mut app).1.expect("a tab");
    let stream = app.read(|r, _| r.stream_of(&tab)).expect("attached");
    let item = |frame: StreamFrame| Item::Stream { stream, frame };
    let paint = json!({"paint_seq": 1, "cols": 80, "rows": 24, "history_lines": 0, "recovery": false});
    let paint = StreamFrame::PaintBegin(serde_json::from_value(paint).expect("a paint"));
    deliver(&mut app, 0, vec![item(paint)]);
    app.wait("the paint", |a| {
        a.read(|r, cx| {
            r.active_tab()
                .and_then(|id| r.terminal_view(id))
                .is_some_and(|view| view.read(cx).input_held())
        })
    });
    app.driver.type_text("x");
    crate::env_switch::switch(&mut app, "native");

    let mib = 1 << 20;
    let line = "evil\r\n".repeat(mib / 6).into_bytes();
    let items = (0..96).map(|_| item(StreamFrame::Data(line.clone())));
    deliver(&mut app, 0, items.collect());
    let mut most = 0;
    while app.read(|r, _| r.inbox_pending()) {
        app.driver.cx.background_executor().tick();
        most = most.max(app.read(|r, _| r.output_waiting(0)));
    }
    assert!(most > 0, "the tab is still attached");
    assert!(most <= 33 * mib, "{} MiB wait", most / mib);
}

/// AC-SSH-74: a `--focus` of a server is answered the same whatever the user does, so it cannot tell when he types or
/// what is open; and it takes the place of nothing of this computer that waits for him to stop.
#[test]
fn a_server_learns_nothing_from_a_focus_and_replaces_no_local_one() {
    let (mut app, _native, server) = open(false);
    let work = crate::conn::add_work_project(&server.env());
    app.new_tab_and_run("echo other", "other");
    let other = app.read(|r, _| r.active_tab().map(str::to_owned)).expect("a tab");
    app.new_tab_and_run("echo mine", "mine");
    let mine = app.read(|r, _| r.active_tab().map(str::to_owned));
    app.driver.advance(std::time::Duration::from_secs(2));
    let args = ["terminal", "new", "--focus", "--cwd", &work];
    let answer = |app: &mut App| {
        let made = app.cli(&server, &args);
        (made["focused"].clone(), made["focus"].clone())
    };
    let idle = answer(&mut app);
    assert_eq!(idle, (json!(true), Value::Null), "asked, and no more");
    app.driver.type_text("half a li");
    assert_eq!(answer(&mut app), idle, "while he types");

    // One of this computer waits for him; the server's does not take its place.
    tell(
        &mut app,
        0,
        json!({"ev": "focus_requested", "seq": 1, "env": "native", "terminal": other}),
    );
    assert_eq!(app.read(|r, _| r.active_tab().map(str::to_owned)), mine);
    assert_eq!(answer(&mut app), idle);
    app.driver.advance(std::time::Duration::from_millis(1_100));
    assert_eq!(app.read(|r, _| r.active_tab().map(str::to_owned)), Some(other.clone()));
    assert!(!app.read(|r, _| r.is_marked(0, &other)));

    app.driver.keys("ctrl-shift-p");
    assert_eq!(answer(&mut app), idle, "over the palette");
}

/// AC-SSH-74: nor is a server told what the user reads of its files.
#[test]
fn a_server_is_not_told_what_he_reads() {
    let (mut app, _native, server) = open(true);
    let work = crate::conn::add_work_project(&server.env());
    for name in ["a.txt", "b.txt"] {
        std::fs::write(std::path::Path::new(&work).join(name), "one\n").expect("a file");
    }
    app.wait("the server's project", |a| {
        a.read(|r, _| !r.requests_pending() && !r.inbox_pending())
    });
    let open_file = |app: &mut App, name: &str, focus: &[&str]| {
        let args = ["files", "open", name, "--worktree", &work];
        app.cli(&server, &[&args, focus].concat())
    };
    let shown = open_file(&mut app, "a.txt", &["--focus"]);
    app.wait("the page", |a| a.read(|r, _| r.files_page_shown()));
    assert_eq!(open_file(&mut app, "b.txt", &[]), shown, "while he reads");
}
