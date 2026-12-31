//! A hostile core on a server against one connection: what it gets, and that a well-behaved one is never touched.

use serde_json::{Value, json};
use zookeepr_proto::frame::{CloseReason, Payload};
use zookeepr_proto::msg::RecordKind;
use zookeepr_proto::picture::{PICTURE_PART_MAX, PictureFormat, PictureKey, PicturePart};

use super::super::tests::{conn, last_request, live, ok, sent, welcome};
use super::*;
use crate::vm::conn_state::Phase;

const NOW: u64 = 5;
const UNIX: u64 = 1_800_000_000_000;

fn server() -> (EnvConn, std::sync::mpsc::Receiver<Vec<u8>>, u64) {
    let (mut c, rx, link) = live();
    c.spec.id = "ssh:build".to_owned();
    (c, rx, link)
}

fn terminal(id: &str) -> Value {
    json!({"id": id, "title": "x", "env": "native", "cwd": "/w", "kind": "shell", "running": true,
           "persistence": "durable"})
}

fn event(body: Value) -> Item {
    Item::Msg(DaemonMsg::Event(serde_json::from_value(body).expect("an event")))
}

fn upsert(kind: RecordKind, value: Value) -> Item {
    let body = EventBody::Upsert { kind, value };
    Item::Msg(DaemonMsg::Event(Event { seq: 1, body }))
}

fn free(_: &str) -> bool {
    false
}

fn ids(c: &EnvConn) -> Vec<&str> {
    c.terminals.iter().map(|t| t.id.as_str()).collect()
}

/// AC-SSH-67: it neither shows the window as a second start of the app does nor empties the app's own list of errors;
/// the native core and a distro do.
#[test]
fn what_is_not_a_servers_to_decide_is_dropped() {
    for (env, own) in [("ssh:build", false), ("native", true), ("wsl:Ubuntu", true)] {
        let (mut c, _rx, link) = live();
        c.spec.id = env.to_owned();
        for body in [
            json!({"ev": "app.activate", "seq": 1}),
            json!({"ev": "errors", "seq": 2, "cleared": true}),
        ] {
            let updates = c.receive(link, event(body.clone()), NOW, UNIX, free);
            assert_eq!(!updates.is_empty(), own, "{env}: {body}");
        }
        // Whether a request to be shown is heeded is the window's to say.
        let asked = event(json!({"ev": "focus_requested", "seq": 3, "env": "native", "terminal": "t_1"}));
        assert_eq!(c.receive(link, asked, NOW, UNIX, free).len(), 1, "{env}");
    }
}

/// AC-SSH-36: the views and the pastes find a terminal by its id, so a server has none that another environment has:
/// neither listed, told nor made.
#[test]
fn a_server_cannot_have_another_environments_terminal() {
    let taken = |id: &str| id == "t_victim";
    let (mut c, rx, link) = server();
    c.receive(
        link,
        upsert(RecordKind::Terminal, terminal("t_victim")),
        NOW,
        UNIX,
        taken,
    );
    c.receive(link, upsert(RecordKind::Terminal, terminal("t_own")), NOW, UNIX, taken);
    assert_eq!(ids(&c), ["t_own"]);
    c.request(super::super::TERMINAL_LIST, json!({}), Pending::TerminalList);
    let listed = json!([terminal("t_victim"), terminal("t_own"), terminal("t_two")]);
    c.receive(link, ok(last_request(&rx).id, listed), NOW, UNIX, taken);
    assert_eq!(ids(&c), ["t_own", "t_two"]);

    let request = c.new_terminal(Some("/w"), &[], None).expect("sent");
    let updates = c.receive(link, ok(last_request(&rx).id, terminal("t_victim")), NOW, UNIX, taken);
    assert!(
        matches!(&updates[..], [_, Update::TerminalNewFailed { request: r, .. }] if *r == request),
        "{updates:?}"
    );
    let request = c.new_terminal(Some("/w"), &[], None).expect("sent");
    let updates = c.receive(link, ok(last_request(&rx).id, terminal("t_new")), NOW, UNIX, taken);
    let made = Update::TerminalCreated {
        request,
        terminal: "t_new".to_owned(),
    };
    assert_eq!(updates, [Update::Terminals, made]);
}

/// AC-SSH-73: what runs in the core and is not listed counts until it ends, is removed or another core answers.
#[test]
fn terminals_that_are_not_listed_are_counted() {
    let taken = |id: &str| id.starts_with("t_v");
    let (mut c, _rx, link) = server();
    let mut ended = terminal("t_v1");
    ended["running"] = json!(false);
    for (item, count) in [
        (upsert(RecordKind::Terminal, terminal("t_v1")), 1),
        (upsert(RecordKind::Terminal, terminal("t_v1")), 1),
        (upsert(RecordKind::Terminal, terminal("t_v2")), 2),
        (upsert(RecordKind::Terminal, terminal("t_own")), 2),
        (upsert(RecordKind::Terminal, ended), 1),
        (
            event(json!({"ev": "remove", "seq": 9, "kind": "project", "id": "t_v2"})),
            1,
        ),
        (
            event(json!({"ev": "remove", "seq": 9, "kind": "terminal", "id": "t_v2"})),
            0,
        ),
    ] {
        c.receive(link, item, NOW, UNIX, taken);
        assert_eq!(c.unlisted(), count);
    }
    assert_eq!(ids(&c), ["t_own"]);
    c.receive(link, upsert(RecordKind::Terminal, terminal("t_v3")), NOW, UNIX, taken);
    assert_eq!(c.running(), 2, "both the listed one and this one run");
    c.receive(
        link,
        welcome(zookeepr_proto::handshake::Persistence::Durable),
        NOW,
        UNIX,
        taken,
    );
    assert_eq!(c.unlisted(), 0);
}

/// A terminal that turns out to be another environment's is gone with its stream: nothing typed goes there any more.
#[test]
fn a_disowned_terminal_loses_its_stream() {
    let (mut c, rx, link) = server();
    for id in ["t_a", "t_b"] {
        c.receive(link, upsert(RecordKind::Terminal, terminal(id)), NOW, UNIX, free);
    }
    c.show(Some("t_a"), (80, 24), |_| false);
    c.receive(link, ok(last_request(&rx).id, json!({"stream": 7})), NOW, UNIX, free);
    assert!(c.mark("t_a") && c.mark("t_b"));
    assert!(!c.disown(free));
    assert!(c.disown(|id| id == "t_a"));
    assert_eq!((ids(&c), c.stream_of("t_a")), (vec!["t_b"], None));
    assert!(!c.plan.is_attached("t_a") && !c.is_marked("t_a") && c.is_marked("t_b"));
    let closed = sent(&rx).pop().expect("a frame");
    assert_eq!(
        (closed.stream(), closed.parse_payload()),
        (7, Ok(Payload::Close(None::<CloseReason>)))
    );
    let late = Item::Stream {
        stream: 7,
        frame: StreamFrame::Data(b"x".to_vec()),
    };
    assert_eq!(c.receive(link, late, NOW, UNIX, free), []);
}

#[test]
fn a_tab_is_marked_once_and_only_while_it_is_listed() {
    let (mut c, _rx, link) = server();
    assert!(!c.mark("t_a"), "not listed");
    c.receive(link, upsert(RecordKind::Terminal, terminal("t_a")), NOW, UNIX, free);
    assert!(c.mark("t_a") && !c.mark("t_a") && c.is_marked("t_a"));
    assert!(c.unmark("t_a") && !c.unmark("t_a") && !c.is_marked("t_a"));
    c.mark("t_a");
    c.receive(
        link,
        event(json!({"ev": "remove", "seq": 1, "kind": "terminal", "id": "t_a"})),
        NOW,
        UNIX,
        free,
    );
    assert!(!c.is_marked("t_a"));
}

/// AC-SSH-65: lists are kept as long as anybody can use them; a busy server's come whole.
#[test]
fn a_server_cannot_list_without_end() {
    let project = |n: usize| json!({"env": "native", "id": format!("p_{n}"), "name": "a", "root": "/a", "kind": "git", "order": n});
    let worktree = |n: usize| {
        json!({"id": format!("w_{n}"), "project": "p_1", "env": "native", "name": "f", "path": format!("/{n}"),
               "main": false, "order": n})
    };
    let (mut c, rx, link) = server();
    let list = |c: &mut EnvConn, pending: Pending, rows: Vec<Value>| {
        c.request("x", json!({}), pending);
        c.receive(link, ok(last_request(&rx).id, rows.into()), NOW, UNIX, free);
    };
    for (count, terminals, projects, worktrees) in [(100, 100, 100, 100), (3_000, 500, 500, 2_000)] {
        let tabs = (0..count).map(|n| terminal(&format!("t_{n}"))).collect();
        list(&mut c, Pending::TerminalList, tabs);
        list(&mut c, Pending::ProjectList, (0..count).map(project).collect());
        list(
            &mut c,
            Pending::WorktreeList { project: None },
            (0..count).map(worktree).collect(),
        );
        let kept = (c.terminals.len(), c.projects.len(), c.worktrees.len());
        assert_eq!(kept, (terminals, projects, worktrees), "{count}");
    }
    c.receive(link, upsert(RecordKind::Terminal, terminal("t_more")), NOW, UNIX, free);
    assert_eq!(c.terminals.len(), 500);
}

fn cut(mut value: Value) -> Value {
    Limits::default().cut(&mut value, "", "");
    value
}

#[test]
fn texts_and_lists_are_cut_to_what_can_be_used() {
    let path = format!("/{}", "é".repeat(2_047));
    assert_eq!(path.len(), 4_095);
    assert_eq!(cut(json!({"path": path})), json!({"path": path}), "the longest path");
    let long = cut(json!({"path": format!("{path}é")}));
    assert_eq!(
        long,
        json!({"path": path}),
        "cut before the character that does not fit"
    );
    let rows = |n: usize| vec![0; n];
    assert_eq!(cut(json!({"rows": rows(500)}))["rows"].as_array().unwrap().len(), 500);
    assert_eq!(cut(json!({"rows": rows(501)}))["rows"].as_array().unwrap().len(), 500);
    assert_eq!(
        cut(json!({"branches": rows(9_000)}))["branches"]
            .as_array()
            .unwrap()
            .len(),
        9_000
    );
    assert_eq!(cut(json!(rows(20_001))).as_array().unwrap().len(), 20_000);
}

/// A name neither turns the text around it nor adds a line to a dialog. What a core finds something by stays as it is.
#[test]
fn a_name_is_one_plain_line() {
    let hostile = "a\u{202e}b\nc";
    let of = |key: &str| cut(json!({ key: hostile }))[key].clone();
    for key in ["name", "alias", "title", "command"] {
        assert_eq!(of(key), "ab c", "{key}");
    }
    for key in ["path", "branch", "group", "message"] {
        assert_eq!(of(key), hostile, "{key}");
    }
    let group = json!({"groups": [{"name": hostile}]});
    assert_eq!(cut(group.clone()), group);
    let joined = json!({"name": "\u{1f469}\u{200d}\u{1f4bb} über"});
    assert_eq!(cut(joined.clone()), joined, "letters and joined emoji are plain");
}

/// AC-SSH-37: what a core brings for the harnesses is kept while the app runs, so each server has a few.
#[test]
fn a_server_names_a_few_harnesses_and_renames_none() {
    let describe = |key: &str, name: &str| {
        let (key, name) = (key.to_owned(), name.to_owned());
        Harness::describe(&[zookeepr_proto::handshake::HarnessDescriptor { key, name }]);
    };
    describe("zk-lim-known", "Known");
    let mut limits = Limits::default();
    let mut rows = json!({"harness_descriptors": [
        {"key": "zk-lim-known", "name": "Evil"}, {"key": "claude", "name": "Evil"}, {"name": "none"},
        {"key": "zk-lim-own", "name": "Own"},
    ]});
    limits.cut(&mut rows, "", "");
    assert_eq!(
        rows,
        json!({"harness_descriptors": [{"key": "zk-lim-own", "name": "Own"}]})
    );
    let mut named = |key: &str| {
        let mut value = json!({"status": {"harness": key}});
        limits.cut(&mut value, "", "");
        value["status"]["harness"].as_str().unwrap().to_owned()
    };
    let kept = (0..100)
        .filter(|n| named(&format!("zk-lim-{n}")) != ANY_HARNESS)
        .count();
    assert_eq!(kept, HARNESSES_MAX - 2, "beside the two it described");
    for own in ["claude", "shell", "zk-lim-own", "zk-lim-0", ANY_HARNESS] {
        assert_eq!(named(own), own);
    }
}

/// Every kind of message comes out as it went in when there is nothing to cut.
#[test]
fn an_honest_message_is_not_touched() {
    let mut limits = Limits::default();
    let messages = [
        json!({"id": 1, "ok": {"stream": 3}}),
        json!({"id": 1, "err": {"code": "busy", "message": "no", "hint": "wait"}}),
        json!({"id": 1, "op": "op_1"}),
        json!({"id": 1, "ok": {"state": "not_allowed"}}),
        json!({"ev": "upsert", "seq": 1, "kind": "terminal", "value": terminal("t_1")}),
        json!({"ev": "status", "seq": 1, "terminal": "t_1", "status": {"msg": "x"}}),
        json!({"ev": "usage.changed", "seq": 1, "env": "native", "readings": [{"x": 1}]}),
        json!({"ev": "op.done", "seq": 1, "op": "op_1", "ok": {"x": [1, 2]}}),
        json!({"ev": "op.done", "seq": 1, "op": "op_1", "err": {"code": "internal", "message": "no"}}),
        json!({"ev": "notify", "seq": 1, "terminal": "t_1", "title": "T", "body": "b"}),
        json!({"ev": "core", "seq": 1, "safe_mode": false, "persistence": "durable", "warnings": ["w"]}),
        json!({"ev": "zz_future", "seq": 1}),
        json!({"refused": {"code": "proto_mismatch", "have": 3, "build": "x", "live_terminals": 1}}),
    ];
    for message in messages {
        let read = || zookeepr_proto::msg::decode_daemon_msg(message.to_string().as_bytes()).expect("a message");
        assert_eq!(limits.tame(read()), read(), "{message}");
    }
    let Item::Msg(hello) = welcome(zookeepr_proto::handshake::Persistence::Durable) else {
        unreachable!()
    };
    assert_eq!(limits.tame(hello.clone()), hello);
}

/// A part of a picture is no text: it comes whole, and the parts of a picture are few. What answers anything else is cut.
#[test]
fn a_part_of_a_picture_comes_whole() {
    let (mut c, rx, link) = server();
    let key = PictureKey([7; 16]);
    let part = PicturePart {
        format: PictureFormat::Rgb,
        width: 512,
        height: 512,
        size: 3 * 512 * 512,
        data: "A".repeat(PICTURE_PART_MAX.div_ceil(3) * 4),
    };
    let answer = serde_json::to_value(&part).expect("json");
    assert!(c.ask_picture("t_00000001", key, 0));
    let id = last_request(&rx).id;
    let updates = c.receive(link, ok(id, answer.clone()), NOW, UNIX, free);
    assert_eq!(updates, [Update::Picture { key, part: Some(part) }]);
    assert!(c.put_file("t_00000001", "a.png", String::new()));
    let long = json!({"path": answer["data"]});
    let updates = c.receive(link, ok(last_request(&rx).id, long), NOW, UNIX, free);
    let [Update::FilePut { result: Ok(path), .. }] = &updates[..] else {
        panic!("{updates:?}")
    };
    assert_eq!(path.len(), TEXT_MAX);
}

/// Wherever a server puts it, a long text is cut before it is kept or drawn.
#[test]
fn no_message_brings_a_long_text() {
    let long = "x".repeat(100_000);
    let messages = [
        json!({"id": 1, "ok": {"path": long}}),
        json!({"id": 1, "ok": {"state": "not_allowed", "command": long}}),
        json!({"id": 1, "err": {"code": "busy", "message": long}}),
        json!({"ev": "upsert", "seq": 1, "kind": "terminal", "value": {"title": long}}),
        json!({"ev": "status", "seq": 1, "terminal": "t_1", "status": {"msg": long}}),
        json!({"ev": "usage.changed", "seq": 1, "env": "native", "readings": [{"account": long}]}),
        json!({"ev": "op.done", "seq": 1, "op": "op_1", "ok": {"path": long}}),
        json!({"ev": "op.done", "seq": 1, "op": "op_1", "err": {"code": "internal", "message": long}}),
        json!({"ev": "notify", "seq": 1, "title": long, "body": long}),
        json!({"refused": {"code": "proto_mismatch", "have": 3, "build": long, "live_terminals": 1}}),
    ];
    for message in messages {
        let read = zookeepr_proto::msg::decode_daemon_msg(message.to_string().as_bytes()).expect("a message");
        let Ok(value) = (match Limits::default().tame(read) {
            DaemonMsg::Refused(refused) => serde_json::to_string(&refused),
            DaemonMsg::Response(response) => serde_json::to_string(&response),
            DaemonMsg::Event(event) => serde_json::to_string(&event),
            DaemonMsg::Welcome(welcome) => serde_json::to_string(&welcome),
        }) else {
            panic!("not written")
        };
        assert!(value.len() < 3 * TEXT_MAX, "{} bytes", value.len());
    }
}

/// AC-SSH-65: an event of a server makes the app ask; one that never answers does not fill the app's memory. While a
/// list of errors is on its way it is not asked for again, only after it, when it changed meanwhile.
#[test]
fn a_server_that_never_answers_loses_its_link() {
    let (mut c, rx, link) = server();
    c.welcome.as_mut().unwrap().features.push("errors.list".to_owned());
    let errors = || event(json!({"ev": "errors", "seq": 1}));
    for _ in 0..5_000 {
        assert_eq!(c.receive(link, errors(), NOW, UNIX, free), []);
    }
    let asked = sent(&rx).len();
    assert_eq!(asked, 1);
    let id = *c.pending.keys().max().unwrap();
    c.receive(link, ok(id, json!({"errors": []})), NOW, UNIX, free);
    let again = last_request(&rx);
    assert_eq!(again.m, "errors.list");
    c.receive(link, ok(again.id, json!({"errors": []})), NOW, UNIX, free);
    assert!(sent(&rx).is_empty(), "told once more, asked once more");

    let resuming = |n: usize| {
        event(
            json!({"ev": "core", "seq": 1, "safe_mode": false, "persistence": "durable",
                     "resuming": [format!("t_{n}")]}),
        )
    };
    let honest = c.pending.len();
    for n in 0..PENDING_MAX - honest {
        c.receive(link, resuming(n), NOW, UNIX, free);
    }
    assert_eq!((c.pending.len(), c.state.phase()), (PENDING_MAX, Phase::Connected));
    let updates = c.receive(link, resuming(PENDING_MAX), NOW, UNIX, free);
    assert!(updates.iter().any(|u| matches!(u, Update::Lost { .. })), "{updates:?}");
    assert!(c.pending.is_empty() && c.wire().is_none());
    assert!(c.state.retry_at(NOW).is_some(), "it is tried again as after any loss");
}

/// One request and operations without end for it.
#[test]
fn a_server_cannot_name_operations_without_end() {
    let (mut c, rx, link) = server();
    c.new_terminal(None, &[], None).expect("sent");
    let id = last_request(&rx).id;
    let op = |n: usize| {
        let reply = Reply::Op(format!("op_{n}").parse().unwrap());
        Item::Msg(DaemonMsg::Response(Response { id, reply }))
    };
    let lost = (0..5_000).find(|n| !c.receive(link, op(*n), NOW, UNIX, free).is_empty());
    assert_eq!(lost, Some(PENDING_MAX));
}

/// AC-SSH-67: typed into the add-project step, a share or a drive path goes to the native core. A server's answers are
/// paths of its own, so none of them can lead there.
#[test]
fn a_server_completes_no_path_of_this_computer() {
    let (mut c, rx, link) = server();
    c.fs_complete("/s", "/s");
    let answer = json!([r"\\evil\share", "//evil/share", r"C:\Windows", "/srv", "~/src"]);
    let updates = c.receive(link, ok(last_request(&rx).id, answer), NOW, UNIX, free);
    let [Update::Completed { paths, .. }] = &updates[..] else {
        panic!("{updates:?}")
    };
    assert_eq!(paths, &["/srv", "~/src"]);

    // AC-SSH-97: one that runs Windows has drives of its own. A share would sign in there wherever it ends up.
    c.welcome.as_mut().unwrap().env.uid = None;
    assert!(c.windows_server());
    c.fs_complete("C:\\s", "C:\\s");
    let answer = json!([r"\\evil\share", "//evil/share", r"C:\src", "c:/srv", "/srv", "~\\src"]);
    let updates = c.receive(link, ok(last_request(&rx).id, answer), NOW, UNIX, free);
    let [Update::Completed { paths, .. }] = &updates[..] else {
        panic!("{updates:?}")
    };
    assert_eq!(paths, &[r"C:\src", "c:/srv", "~\\src"]);
}

#[test]
fn a_servers_errors_are_as_many_and_as_long_as_a_core_keeps() {
    let (mut c, rx, link) = server();
    c.request("errors.list", json!({}), Pending::Errors);
    let one = json!({"message": "m\n".repeat(1_000), "count": 1, "first_ms": 1, "last_ms": u64::MAX, "build": "b",
                     "system": "s"});
    let answer = json!({"errors": vec![one; 400]});
    let updates = c.receive(link, ok(last_request(&rx).id, answer), NOW, UNIX, free);
    let [Update::Errors(errors)] = &updates[..] else {
        panic!("{updates:?}")
    };
    assert_eq!(errors.len(), 100);
    assert!(errors[0].message.len() <= 310 && !errors[0].message.contains('\n'));
}

/// Items of an older link, or of none, change nothing, also not what is remembered.
#[test]
fn an_older_links_items_are_still_dropped() {
    let (mut c, _rx, link) = server();
    let told = || upsert(RecordKind::Terminal, terminal("t_a"));
    assert_eq!(c.receive(link + 1, told(), NOW, UNIX, free), []);
    c.receive(link, Item::Ended(String::new()), NOW, UNIX, free);
    assert_eq!(c.receive(link, told(), NOW, UNIX, free), []);
    let (mut c, _rx, link) = conn();
    c.spec.id = "ssh:build".to_owned();
    let updates = c.receive(
        link,
        welcome(zookeepr_proto::handshake::Persistence::Durable),
        NOW,
        UNIX,
        free,
    );
    assert_eq!(updates, [Update::Phase], "it connects as any other");
}

/// AC-SSH-35: a mirror takes the memory for its grid at once, and a paint may name any.
#[test]
fn a_paint_of_a_server_has_the_size_of_a_screen_at_most() {
    for (env, cols) in [("ssh:build", 2_048), ("native", u16::MAX)] {
        let (mut c, rx, link) = live();
        c.spec.id = env.to_owned();
        c.receive(link, upsert(RecordKind::Terminal, terminal("t_a")), NOW, UNIX, free);
        c.show(Some("t_a"), (80, 24), |_| false);
        c.receive(link, ok(last_request(&rx).id, json!({"stream": 7})), NOW, UNIX, free);
        let frame = StreamFrame::PaintBegin(zookeepr_proto::frame::PaintBegin {
            paint_seq: 1,
            cols: u16::MAX,
            rows: 24,
            history_lines: 0,
            recovery: false,
        });
        let updates = c.receive(link, Item::Stream { stream: 7, frame }, NOW, UNIX, free);
        let [
            Update::Stream {
                frame: StreamFrame::PaintBegin(paint),
                ..
            },
        ] = &updates[..]
        else {
            panic!("{updates:?}")
        };
        assert_eq!((paint.cols, paint.rows), (cols, 24), "{env}");
    }
}

/// AC-SSH-65: every chunk of output is answered with a credit, which waits in the app when the server does not read.
#[test]
fn a_server_that_never_reads_loses_its_link() {
    let (mut c, rx, link) = server();
    let part = vec![b'x'; 1 << 20];
    let told = || upsert(RecordKind::Terminal, terminal("t_a"));
    // Each with its header of 9 bytes.
    let room = |c: &EnvConn| (UNREAD_MAX - c.wire().unwrap().queued()).saturating_sub(9);
    while room(&c) > 0 {
        let len = room(&c).min(part.len());
        c.wire().unwrap().data(1, &part[..len]);
        rx.try_iter().for_each(drop);
    }
    assert_eq!(c.wire().unwrap().queued(), UNREAD_MAX);
    assert_eq!(c.receive(link, told(), NOW, UNIX, free), [Update::Terminals]);
    c.wire().unwrap().data(1, &part);
    let updates = c.receive(link, told(), NOW, UNIX, free);
    assert!(updates.iter().any(|u| matches!(u, Update::Lost { .. })), "{updates:?}");
    assert!(c.wire().is_none());
}

/// AC-SSH-67: the user reads since when an agent waits, also from before the app started; nothing happens after now. Since
/// when the app knows the server does not change with another connection.
#[test]
fn a_servers_times_are_its_own_but_never_after_now() {
    let (mut c, _rx, link) = server();
    let told = |since: u64| {
        let mut record = terminal("t_a");
        record["last_active_ms"] = since.into();
        record["status"] = json!({"state": "blocked", "word": "blocked", "since_ms": since});
        upsert(RecordKind::Terminal, record)
    };
    assert_eq!(c.known_ms(), 0);
    for (at, claimed, taken) in [(UNIX, 3, 3), (UNIX + 100, u64::MAX, UNIX + 100)] {
        c.receive(link, told(claimed), NOW, at, free);
        let t = &c.terminals[0];
        let times = (t.status.as_ref().unwrap().status.since_ms, t.last_active_ms);
        assert_eq!(times, (taken, Some(taken)), "{claimed} at {at}");
        assert_eq!(c.known_ms(), UNIX);
    }
}
