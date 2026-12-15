//! Unit tests of stream-0 dispatch: handshake, management envelope across a refusal, the handler table,
//! admission while draining and error shapes (AC-PROTO-06, AC-PROTO-11, AC-CORE-11 role admission), and the D9
//! app methods: `core.settings`, `display.set`, `app.view`, `app.activate` and `status.app` (AC-PROTO-37,
//! AC-PROTO-39, AC-PROTO-41 decision parts).

use serde_json::{Map, Value, json};
use zookeepr_proto::error::{ErrorBody, ErrorCode, PROTO_MISMATCH_HINT};
use zookeepr_proto::handshake::{ConnState, Handshake, Persistence, RefusedCode, Role};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::layout::Platform;
use zookeepr_proto::mgmt::StartClass;
use zookeepr_proto::msg::{
    AutoBool, Reply, Response, Rgb, TerminalAttach, TerminalNew, TerminalRead, TerminalTarget, decode_client_msg,
};

use super::*;
use crate::core::info::{DaemonInfo, Live, env_info};

const PROTO: u32 = 9;

fn info() -> DaemonInfo {
    DaemonInfo {
        proto: PROTO,
        build: "0.1.0".to_owned(),
        pid: 77,
        started_ms: 5,
        env: env_info(Platform::Linux, None, "/home/u", Some("/bin/sh"), 1000),
        start_class: StartClass::Clean,
        safe_mode: false,
        persistence: Persistence::Durable,
        features: Vec::new(),
        warnings: Vec::new(),
        paths: Map::new(),
    }
}

struct Harness {
    info: DaemonInfo,
    conn: Conn,
    live: Live,
    draining: bool,
    test_clock: bool,
    /// The current app connection's view: `None` = no app attached, `Some(None)` = attached without a view.
    app: Option<Option<AppView>>,
}

impl Harness {
    fn new() -> Self {
        Self {
            info: info(),
            conn: Conn::default(),
            live: Live::default(),
            draining: false,
            test_clock: false,
            app: None,
        }
    }

    fn feed(&mut self, msg: Value) -> Action {
        let bytes = serde_json::to_vec(&msg).expect("json");
        let ctx = Ctx {
            info: &self.info,
            live: self.live,
            draining: self.draining,
            test_clock: self.test_clock,
            app: self.app.as_ref().map(|view| AppConn {
                id: 1,
                role: Some(Role::App),
                subscribed: true,
                view: view.as_ref(),
            }),
        };
        on_msg(&mut self.conn, decode_client_msg(&bytes), &ctx)
    }

    fn hello(&mut self, proto: u32, client: &str) -> Action {
        self.feed(json!({"hello":{"proto":proto,"client":client,"build":"t",
            "caller":{"terminal":"t_9f2c1a00","cwd":"/w"}}}))
    }

    fn request(&mut self, id: u64, m: &str, p: Value) -> Action {
        self.feed(json!({"id":id,"m":m,"p":p}))
    }
}

fn ok(action: &Action, want_id: u64) -> Value {
    match action {
        Action::Send(Outbound::Response(Response {
            id,
            reply: Reply::Ok(v),
        })) if *id == want_id => v.clone(),
        other => panic!("expected ok on {want_id}, got {other:?}"),
    }
}

fn err(action: &Action, want_id: u64) -> ErrorBody {
    match action {
        Action::Send(Outbound::Response(Response {
            id,
            reply: Reply::Err(e),
        })) if *id == want_id => e.clone(),
        other => panic!("expected err on {want_id}, got {other:?}"),
    }
}

fn stop(action: &Action, want_id: u64) -> (Value, StopKind) {
    match action {
        Action::Stop {
            reply: Response {
                id,
                reply: Reply::Ok(v),
            },
            kind,
        } if *id == want_id => (v.clone(), *kind),
        other => panic!("expected stop on {want_id}, got {other:?}"),
    }
}

fn reply_value(response: &Response, want_id: u64) -> Result<Value, ErrorBody> {
    assert_eq!(response.id, want_id);
    match &response.reply {
        Reply::Ok(v) => Ok(v.clone()),
        Reply::Err(e) => Err(e.clone()),
        Reply::Op(op) => panic!("unexpected op {op:?}"),
    }
}

fn nested(depth: usize) -> String {
    format!("{}{}", "[".repeat(depth), "]".repeat(depth))
}

#[test]
fn depth_guard_counts_brackets_outside_strings() {
    assert!(within_depth(b"", 0));
    assert!(within_depth(b"1", 0));
    assert!(!within_depth(b"{}", 0));
    assert!(within_depth(nested(3).as_bytes(), 3));
    assert!(!within_depth(nested(4).as_bytes(), 3));
    // Siblings do not add up: closing brackets lower the depth.
    assert!(within_depth(b"[[],[],{\"a\":1}]", 2));
    assert!(!within_depth(b"[[],{\"a\":[]}]", 2));
    assert!(!within_depth(b"[[],[[]]]", 2));
    // Brackets inside strings, escaped quotes and escaped backslashes are not structure.
    assert!(within_depth(br#"["[[[[{{{{"]"#, 1));
    assert!(within_depth(br#"["\"[[[[", "\\"]"#, 1));
    assert!(!within_depth(br#"["\\", [[]]]"#, 2));
    assert!(within_depth(br#"{"a\\":"b"}"#, 1));
    // Stray closers never go below zero.
    assert!(!within_depth(b"]][[", 1));
}

#[test]
fn decode_refuses_deep_messages_before_parsing() {
    let ok_msg = format!(r#"{{"id":1,"m":"status","p":{{"x":{}}}}}"#, nested(MAX_JSON_DEPTH - 2));
    assert!(decode(ok_msg.as_bytes()).is_ok());
    let deep = format!(r#"{{"id":1,"m":"status","p":{{"x":{}}}}}"#, nested(MAX_JSON_DEPTH - 1));
    let refused = decode(deep.as_bytes()).expect_err("too deep");
    assert_eq!((refused.id, refused.error.code), (None, ErrorCode::BadRequest));
    assert!(decode(b"[]").is_err());
}

#[test]
fn table_routes_exactly_the_skeleton_methods() {
    assert_eq!(Method::route("core.status"), Some(Method::CoreStatus));
    assert_eq!(Method::route("core.stop"), Some(Method::CoreStop));
    assert_eq!(Method::route("core.restart"), Some(Method::CoreRestart));
    assert_eq!(Method::route("status"), Some(Method::Status));
    assert_eq!(Method::route("events.subscribe"), Some(Method::EventsSubscribe));
    assert_eq!(Method::route("core.settings"), Some(Method::CoreSettings));
    assert_eq!(Method::route("display.set"), Some(Method::DisplaySet));
    assert_eq!(Method::route("app.view"), Some(Method::AppView));
    assert_eq!(Method::route("app.activate"), Some(Method::AppActivate));
    assert_eq!(Method::route("nope.nope"), None);
    assert_eq!(Method::route(""), None);
    let clock = cfg!(feature = "test-hooks").then_some(Method::TestClock);
    assert_eq!(Method::route("test.clock"), clock);
    assert_eq!(Method::route("terminal.new"), Some(Method::TerminalNew));
    assert_eq!(Method::route("terminal.list"), Some(Method::TerminalList));
    assert_eq!(Method::route("terminal.read"), Some(Method::TerminalRead));
    assert_eq!(Method::route("terminal.kill"), Some(Method::TerminalKill));
    assert_eq!(Method::route("terminal.close"), Some(Method::TerminalClose));
    assert_eq!(Method::route("terminal.attach"), Some(Method::TerminalAttach));
    assert_eq!(Method::route("project.add"), Some(Method::ProjectAdd));
    assert_eq!(Method::route("project.list"), Some(Method::ProjectList));
    assert_eq!(Method::route("project.remove"), Some(Method::ProjectRemove));
    assert_eq!(Method::route("project.update"), Some(Method::ProjectUpdate));
    assert_eq!(Method::route("terminal.update"), Some(Method::TerminalUpdate));
    assert_eq!(Method::route("worktree.list"), Some(Method::WorktreeList));
    assert_eq!(Method::route("worktree.update"), Some(Method::WorktreeUpdate));
    assert_eq!(Method::route("fs.complete"), Some(Method::FsComplete));
    assert_eq!(Method::route("project.rename"), Some(Method::ProjectRename));
    assert_eq!(Method::route("worktree.rename"), Some(Method::WorktreeRename));
    assert_eq!(Method::route("worktree.move"), Some(Method::WorktreeMove));
    assert_eq!(Method::route("group.create"), Some(Method::GroupCreate));
    assert_eq!(Method::route("group.rename"), Some(Method::GroupRename));
    assert_eq!(Method::route("group.remove"), Some(Method::GroupRemove));
    assert_eq!(Method::route("worktree.create"), Some(Method::WorktreeCreate));
    assert_eq!(Method::route("worktree.remove"), Some(Method::WorktreeRemove));
    assert_eq!(Method::route("worktree.branches"), Some(Method::WorktreeBranches));
    assert_eq!(Method::route("op.result"), Some(Method::OpResult));
    assert_eq!(Method::route("worktree.current"), Some(Method::WorktreeCurrent));
    assert_eq!(METHODS.len(), 34);
}

#[test]
fn worktree_mutations_are_long_operations_with_the_caller() {
    use zookeepr_proto::handshake::Caller;
    use zookeepr_proto::worktree::{WorktreeBranches, WorktreeCreate, WorktreeRemove};

    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    let caller = Caller {
        terminal: Some("t_9f2c1a00".parse().unwrap()),
        cwd: Some("/w".into()),
    };
    let create = h.request(4, "worktree.create", json!({"name":"feat/x","from":"v1"}));
    let params = WorktreeCreate {
        name: "feat/x".into(),
        from: Some("v1".into()),
        ..WorktreeCreate::default()
    };
    let want = LongOp::WorktreeCreate {
        params,
        caller: caller.clone(),
    };
    assert_eq!(want.method(), "worktree.create");
    assert_eq!(create, Action::Long { id: 4, op: want });
    let remove = h.request(5, "worktree.remove", json!({"id":"w_1","force":true}));
    let params = WorktreeRemove {
        id: "w_1".into(),
        force: true,
        delete_branch: false,
    };
    let want = LongOp::WorktreeRemove { params, caller };
    assert_eq!(want.method(), "worktree.remove");
    assert_eq!(remove, Action::Long { id: 5, op: want });
    for m in ["worktree.create", "worktree.remove", "op.result", "worktree.branches"] {
        assert_eq!(
            err(&h.request(6, m, json!({"x":1})), 6).code,
            ErrorCode::BadRequest,
            "{m}"
        );
    }
    assert_eq!(
        h.request(7, "op.result", json!({"op":"op_3f1a"})),
        Action::OpResult {
            id: 7,
            op: "op_3f1a".parse().unwrap()
        }
    );
    assert_eq!(
        h.request(8, "worktree.branches", json!({"project":"app"})),
        Action::Project {
            id: 8,
            op: ProjectOp::WorktreeBranches(WorktreeBranches { project: "app".into() })
        }
    );

    // An app has no caller: the default one.
    let mut app = Harness::new();
    app.hello(PROTO, "app");
    let mut conn = app.conn.clone();
    conn.caller = None;
    app.conn = conn;
    match app.request(9, "worktree.remove", json!({"id":"w_1"})) {
        Action::Long {
            op: LongOp::WorktreeRemove { caller, .. },
            ..
        } => assert_eq!(caller, Caller::default()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn metadata_methods_decode_their_params_for_the_model() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    let op = |h: &mut Harness, m: &str, p: Value| match h.request(1, m, p) {
        Action::Project { id: 1, op } => op,
        other => panic!("{m}: {other:?}"),
    };
    let s = |v: &str| Some(v.to_owned());
    let p = json!({"id":"app","name":"","icon":"md-owl","color":"none"});
    let want = ProjectRename {
        id: "app".into(),
        name: s(""),
        icon: s("md-owl"),
        color: s("none"),
    };
    assert_eq!(op(&mut h, "project.rename", p), ProjectOp::Rename(want));
    let want = ProjectRename {
        id: "app".into(),
        ..Default::default()
    };
    assert_eq!(
        op(&mut h, "project.rename", json!({"id":"app"})),
        ProjectOp::Rename(want)
    );
    let c = zookeepr_proto::handshake::Caller {
        terminal: Some("t_9f2c1a00".parse().unwrap()),
        cwd: Some("/w".into()),
    };
    let want = WorktreeRename {
        id: "w_1".into(),
        name: "X".into(),
    };
    let got = op(&mut h, "worktree.rename", json!({"id":"w_1","name":"X"}));
    assert_eq!(got, ProjectOp::WorktreeRename(want, c.clone()));
    let want = WorktreeMove {
        id: "w_1".into(),
        group: "none".into(),
    };
    let got = op(&mut h, "worktree.move", json!({"id":"w_1","group":"none"}));
    assert_eq!(got, ProjectOp::WorktreeMove(want, c.clone()));
    assert_eq!(
        op(&mut h, "worktree.current", json!({"x":1})),
        ProjectOp::WorktreeCurrent(c.clone())
    );
    let p = json!({"project":"app","name":"Sub","parent":"Features","color":"sage"});
    let want = GroupCreate {
        project: "app".into(),
        name: "Sub".into(),
        icon: None,
        color: s("sage"),
    };
    assert_eq!(op(&mut h, "group.create", p), ProjectOp::GroupCreate(want, c.clone()));
    let p = json!({"project":"app","group":"F","icon":"none"});
    let want = GroupRename {
        project: "app".into(),
        group: "F".into(),
        icon: s("none"),
        ..Default::default()
    };
    assert_eq!(op(&mut h, "group.rename", p), ProjectOp::GroupRename(want, c.clone()));
    let want = GroupRemove {
        project: "app".into(),
        group: "F".into(),
    };
    let got = op(&mut h, "group.remove", json!({"project":"app","group":"F"}));
    assert_eq!(got, ProjectOp::GroupRemove(want, c.clone()));
    // An omitted group project is empty: the caller's.
    let want = GroupRemove {
        project: String::new(),
        group: "F".into(),
    };
    assert_eq!(
        op(&mut h, "group.remove", json!({"group":"F"})),
        ProjectOp::GroupRemove(want, c)
    );
    for m in [
        "project.rename",
        "worktree.rename",
        "worktree.move",
        "group.create",
        "group.rename",
        "group.remove",
    ] {
        assert_eq!(
            err(&h.request(2, m, json!({"id":1})), 2).code,
            ErrorCode::BadRequest,
            "{m}"
        );
    }
}

#[test]
fn fs_complete_plans_the_listing_or_refuses() {
    let mut h = Harness::new();
    h.hello(PROTO, "app");
    let (prefix, dir) = if cfg!(windows) {
        ("C:\\src\\zo", "C:\\src\\")
    } else {
        ("/src/zo", "/src/")
    };
    assert_eq!(
        h.request(3, "fs.complete", json!({ "prefix": prefix })),
        Action::Complete {
            id: 3,
            listing: fs_complete::Listing {
                dir: dir.into(),
                head: dir.into(),
                partial: "zo".into(),
            },
        }
    );
    assert_eq!(
        err(&h.request(4, "fs.complete", json!({ "prefix": "src" })), 4).code,
        ErrorCode::BadRequest
    );
    assert_eq!(
        err(&h.request(5, "fs.complete", json!({})), 5).code,
        ErrorCode::BadRequest
    );
}

#[test]
fn worktree_methods_decode_their_params_for_the_model() {
    let mut h = Harness::new();
    h.hello(PROTO, "app");
    assert_eq!(
        h.request(1, "worktree.list", json!({})),
        Action::Project {
            id: 1,
            op: ProjectOp::WorktreeList(WorktreeList::default()),
        }
    );
    assert_eq!(
        h.request(2, "worktree.list", json!({"project":"app","refresh":true})),
        Action::Project {
            id: 2,
            op: ProjectOp::WorktreeList(WorktreeList {
                project: Some("app".to_owned()),
                refresh: true,
            }),
        }
    );
    assert_eq!(
        h.request(3, "worktree.update", json!({"id":"w_0000000a","order":1})),
        Action::Project {
            id: 3,
            op: ProjectOp::WorktreeUpdate(WorktreeUpdate {
                id: "w_0000000a".to_owned(),
                order: 1,
            }),
        }
    );
    for (id, m, p) in [
        (10, "worktree.list", json!({"project":1})),
        (11, "worktree.update", json!({"id":"w_1"})),
    ] {
        assert_eq!(err(&h.request(id, m, p), id).code, ErrorCode::BadRequest, "{m}");
    }
}

#[test]
fn project_methods_decode_their_params_for_the_model() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    assert_eq!(
        h.request(
            1,
            "project.add",
            json!({"path":"/srv/app","folder":true,"name":"App","focus":true})
        ),
        Action::Project {
            id: 1,
            op: ProjectOp::Add(ProjectAdd {
                path: "/srv/app".to_owned(),
                name: Some("App".to_owned()),
                folder: true,
                focus: true,
            }),
        }
    );
    assert_eq!(
        h.request(2, "project.add", json!({"path":"/srv/repo"})),
        Action::Project {
            id: 2,
            op: ProjectOp::Add(ProjectAdd {
                path: "/srv/repo".to_owned(),
                name: None,
                folder: false,
                focus: false,
            }),
        }
    );
    assert_eq!(
        h.request(3, "project.list", json!({})),
        Action::Project {
            id: 3,
            op: ProjectOp::List
        }
    );
    assert_eq!(
        h.request(4, "project.remove", json!({"id":"p_1"})),
        Action::Project {
            id: 4,
            op: ProjectOp::Remove(ProjectRemove {
                id: "p_1".to_owned(),
                force: false,
            }),
        }
    );
    assert_eq!(
        h.request(5, "project.update", json!({"id":"app","order":2})),
        Action::Project {
            id: 5,
            op: ProjectOp::Update(ProjectUpdate {
                id: "app".to_owned(),
                order: 2,
            }),
        }
    );
    for (n, m) in ["project.add", "project.remove", "project.update"]
        .into_iter()
        .enumerate()
    {
        let id = 10 + n as u64;
        let e = err(&h.request(id, m, json!({"path":1,"id":2})), id);
        assert_eq!(e.code, ErrorCode::BadRequest, "{m}");
    }
    h.draining = true;
    assert_eq!(err(&h.request(20, "project.list", json!({})), 20).code, ErrorCode::Busy);
}

#[test]
fn matching_hello_is_welcomed_with_the_role() {
    let mut h = Harness::new();
    h.live.live_terminals = 3;
    let action = h.hello(PROTO, "app");
    let Action::Send(Outbound::Handshake(Handshake::Welcome(w))) = action else {
        panic!("expected welcome, got {action:?}");
    };
    assert_eq!((w.proto, w.pid, w.live_terminals), (PROTO, 77, 3));
    assert_eq!(h.conn.role(), Some(Role::App));
    assert_eq!(h.conn.state(), ConnState::Accepted(Role::App));
}

#[test]
fn second_hello_closes_the_connection() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    assert!(matches!(h.hello(PROTO, "cli"), Action::Close(_)));
}

#[test]
fn mismatched_proto_is_refused_but_management_still_answers() {
    let mut h = Harness::new();
    h.live.live_terminals = 2;
    let action = h.hello(PROTO + 1, "cli");
    let Action::Send(Outbound::Handshake(Handshake::Refused(r))) = action else {
        panic!("expected refused, got {action:?}");
    };
    assert_eq!(
        (r.code, r.have, r.live_terminals),
        (RefusedCode::ProtoMismatch, PROTO, 2)
    );
    assert_eq!(h.conn.role(), None);

    assert_eq!(ok(&h.request(1, "core.status", json!({})), 1)["running"], true);
    for (id, m) in [(2, "status"), (3, "events.subscribe"), (4, "nope.nope")] {
        let e = err(&h.request(id, m, json!({})), id);
        assert_eq!(e.code, ErrorCode::ProtoMismatch);
        assert_eq!(e.hint.as_deref(), Some(PROTO_MISMATCH_HINT));
    }
    assert_eq!(stop(&h.request(5, "core.stop", json!({})), 5).1, StopKind::Stop);
    assert_eq!(
        stop(&h.request(6, "core.restart", json!({"if_idle":false})), 6).1,
        StopKind::Restart
    );
}

#[test]
fn second_keeper_is_refused_already() {
    let mut h = Harness::new();
    h.live.keeper_connected = true;
    let action = h.hello(PROTO, "keepalive");
    assert!(matches!(
        &action,
        Action::Send(Outbound::Handshake(Handshake::Refused(r))) if r.code == RefusedCode::Already
    ));
    assert_eq!(err(&h.request(1, "status", json!({})), 1).code, ErrorCode::BadRequest);
    assert_eq!(ok(&h.request(2, "core.status", json!({})), 2)["pid"], 77);

    let mut first = Harness::new();
    assert!(matches!(
        first.hello(PROTO, "keepalive"),
        Action::Send(Outbound::Handshake(Handshake::Welcome(_)))
    ));
    assert_eq!(first.conn.role(), Some(Role::Keepalive));
}

#[test]
fn reporter_requests_are_answered_like_any_other() {
    let mut h = Harness::new();
    h.hello(PROTO, "reporter");
    assert_eq!(ok(&h.request(1, "core.status", json!({})), 1)["running"], true);
}

#[test]
fn request_before_hello_is_a_bad_request_on_its_id() {
    let mut h = Harness::new();
    let e = err(&h.request(4, "core.status", json!({})), 4);
    assert_eq!(e.code, ErrorCode::BadRequest);
}

#[test]
fn unknown_method_is_a_bad_request_naming_it() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    let e = err(&h.request(8, "nope.nope", json!({})), 8);
    assert_eq!(e.code, ErrorCode::BadRequest);
    assert!(e.message.contains("nope.nope"), "{}", e.message);
}

#[test]
fn bad_messages_answer_on_their_id_or_close() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    assert_eq!(err(&h.feed(json!({"id":3,"p":{}})), 3).code, ErrorCode::BadRequest);
    assert!(matches!(h.feed(json!({"m":"core.status"})), Action::Close(_)));
    assert!(matches!(h.feed(json!([1, 2])), Action::Close(_)));
}

#[test]
fn draining_daemon_answers_busy() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    h.draining = true;
    for (id, m) in [(1, "core.status"), (2, "nope.nope"), (3, "core.stop")] {
        assert_eq!(err(&h.request(id, m, json!({})), id).code, ErrorCode::Busy);
    }
}

#[test]
fn core_status_reports_live_state() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    h.live = Live {
        live_terminals: 4,
        pending: 0,
        app_attached: true,
        keeper_connected: false,
    };
    let v = ok(&h.request(1, "core.status", json!({"extra":1})), 1);
    assert_eq!(
        (v["live_terminals"].clone(), v["app_attached"].clone()),
        (json!(4), json!(true))
    );
    assert_eq!(v["proto"], PROTO);
    assert_eq!(
        err(&h.request(2, "core.status", json!("x")), 2).code,
        ErrorCode::BadRequest
    );
}

#[test]
fn status_wraps_core_status_and_the_handshake_caller() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    let v = ok(&h.request(1, "status", json!({"unknown":true})), 1);
    assert_eq!(v["core"]["pid"], 77);
    assert_eq!(v["caller"], json!({"terminal":"t_9f2c1a00"}));
    assert_eq!(v["ops"], json!([]));
    assert!(v.get("app").is_none());

    let mut anonymous = Harness::new();
    anonymous.feed(json!({"hello":{"proto":PROTO,"client":"cli","build":"t"}}));
    assert_eq!(ok(&anonymous.request(1, "status", json!({})), 1)["caller"], json!({}));
}

#[test]
fn status_reports_the_attached_apps_view() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    let t = TerminalId::from_u32(7);
    h.app = Some(Some(AppView {
        visible: true,
        focused: true,
        selected_project: None,
        visible_terminal: Some(t.clone()),
    }));
    let v = ok(&h.request(1, "status", json!({})), 1);
    assert_eq!(v["app"], json!({"focused":true,"visible_terminal":t.as_str()}));

    h.app = Some(None);
    assert_eq!(
        ok(&h.request(2, "status", json!({})), 2)["app"],
        json!({"focused":false})
    );

    h.app = None;
    assert!(ok(&h.request(3, "status", json!({})), 3).get("app").is_none());
}

#[test]
fn settings_push_is_handed_over_with_defaults_filled() {
    let mut h = Harness::new();
    h.hello(PROTO, "app");
    let action = h.request(
        4,
        "core.settings",
        json!({"scrollback":{"lines":1000},"agents":{"codex_no_daemon":false},"future_key":1}),
    );
    let Action::Prefs {
        id: 4,
        push: Push::Settings(settings),
    } = action
    else {
        panic!("expected a settings push, got {action:?}");
    };
    assert_eq!(settings.scrollback.lines, 1000);
    assert_eq!(settings.scrollback.max_bytes, 8 << 20);
    assert_eq!(settings.agents.codex_no_daemon, AutoBool::Fixed(false));
    assert_eq!(settings.shell, "auto");

    let e = err(
        &h.request(5, "core.settings", json!({"scrollback":{"lines":"many"}})),
        5,
    );
    assert_eq!(e.code, ErrorCode::BadRequest);
}

#[test]
fn display_push_is_validated() {
    let mut h = Harness::new();
    h.hello(PROTO, "app");
    let display = json!({"fg":"#d0d0d0","bg":"#000000","cursor":"#D0D0D0","palette":["#010203"],
                         "cell":[8,15],"grid":[130,48]});
    let action = h.request(6, "display.set", display.clone());
    let Action::Prefs {
        id: 6,
        push: Push::Display(d),
    } = action
    else {
        panic!("expected a display push, got {action:?}");
    };
    assert_eq!((d.bg, d.cursor), (Rgb([0, 0, 0]), Rgb([0xd0, 0xd0, 0xd0])));
    assert_eq!(
        (d.palette.clone(), d.cell, d.grid),
        (vec![Rgb([1, 2, 3])], [8, 15], [130, 48])
    );

    let mut bad = display;
    bad["bg"] = json!("black");
    assert_eq!(err(&h.request(7, "display.set", bad), 7).code, ErrorCode::BadRequest);
}

#[test]
fn app_view_only_from_an_app_connection() {
    let mut h = Harness::new();
    h.hello(PROTO, "app");
    let view = json!({"visible":true,"focused":false,"selected_project":"p_1"});
    match h.request(8, "app.view", view.clone()) {
        Action::View { id: 8, view } => {
            assert!(view.visible && !view.focused);
            assert_eq!(view.selected_project.as_ref().map(|p| p.as_str()), Some("p_1"));
            assert_eq!(view.visible_terminal, None);
        }
        other => panic!("expected a view, got {other:?}"),
    }
    assert_eq!(
        err(&h.request(9, "app.view", json!({"visible":1})), 9).code,
        ErrorCode::BadRequest
    );

    let mut cli = Harness::new();
    cli.hello(PROTO, "cli");
    let e = err(&cli.request(10, "app.view", view), 10);
    assert_eq!(e.code, ErrorCode::BadRequest);
    assert!(e.message.contains("app connection"), "{}", e.message);
}

#[test]
fn app_activate_is_handed_to_the_router() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    match h.request(11, "app.activate", json!({"terminal":"t_00000001"})) {
        Action::Activate { id: 11, target } => {
            assert_eq!(target.terminal, Some(TerminalId::from_u32(1)));
            assert_eq!((target.project, target.worktree), (None, None));
        }
        other => panic!("expected an activation, got {other:?}"),
    }
    assert_eq!(
        err(&h.request(12, "app.activate", json!({"terminal":"x"})), 12).code,
        ErrorCode::BadRequest
    );
}

#[test]
fn app_method_replies() {
    assert_eq!(reply_value(&done(3), 3), Ok(json!({})));
    assert_eq!(reply_value(&prefs_reply(4, Ok(())), 4), Ok(json!({})));
    let e = reply_value(&prefs_reply(5, Err("disk full".to_owned())), 5).expect_err("an error");
    assert_eq!((e.code, e.message.as_str()), (ErrorCode::Internal, "disk full"));
    assert_eq!(reply_value(&activate_reply(6, true), 6), Ok(json!({"shown":true})));
    assert_eq!(reply_value(&activate_reply(7, false), 7), Ok(json!({"shown":false})));
}

#[test]
fn subscribe_is_handed_to_the_registry() {
    let mut h = Harness::new();
    h.hello(PROTO, "app");
    assert_eq!(
        h.request(11, "events.subscribe", json!({})),
        Action::Subscribe { id: 11 }
    );
}

#[test]
fn snapshot_carries_seq_and_empty_collections() {
    let r = snapshot(11, 41, &info(), Live::default());
    assert_eq!(r.id, 11);
    let Reply::Ok(v) = r.reply else {
        panic!("expected ok");
    };
    assert_eq!(v["seq"], 41);
    for key in ["projects", "worktrees", "terminals", "agents", "usage"] {
        assert_eq!(v[key], json!([]), "{key}");
    }
    assert_eq!(v["core"]["safe_mode"], false);
    assert_eq!(v["core"]["persistence"], "durable");
}

#[test]
fn core_stop_reports_stopped_terminals() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    h.live.live_terminals = 2;
    let (v, kind) = stop(&h.request(1, "core.stop", json!({})), 1);
    assert_eq!((v, kind), (json!({"stopped":true,"terminals":2}), StopKind::Stop));
    assert_eq!(err(&h.request(2, "core.stop", json!(5)), 2).code, ErrorCode::BadRequest);
}

#[test]
fn restart_if_idle_refuses_while_busy() {
    let mut h = Harness::new();
    h.hello(PROTO, "app");
    for live in [(1, 0), (0, 1)] {
        h.live.live_terminals = live.0;
        h.live.pending = live.1;
        let e = err(&h.request(1, "core.restart", json!({"if_idle":true})), 1);
        assert_eq!(e.code, ErrorCode::Busy);
        let busy = e.busy.expect("busy details");
        assert_eq!((busy.live_terminals, busy.pending), live);
    }
    h.live.live_terminals = 3;
    h.live.pending = 0;
    let (v, kind) = stop(&h.request(2, "core.restart", json!({"if_idle":false})), 2);
    assert_eq!((v, kind), (json!({"restarted":true,"terminals":3}), StopKind::Restart));
    h.live.live_terminals = 0;
    let (v, _) = stop(&h.request(3, "core.restart", json!({"if_idle":true})), 3);
    assert_eq!(v, json!({"restarted":true,"terminals":0}));
    assert_eq!(
        err(&h.request(4, "core.restart", json!({"if_idle":"y"})), 4).code,
        ErrorCode::BadRequest
    );
}

#[test]
fn test_clock_only_with_the_virtual_clock() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    let e = err(&h.request(1, "test.clock", json!({"advance_ms":60000})), 1);
    assert_eq!(e.code, ErrorCode::BadRequest);
    assert!(e.message.contains("unknown method test.clock"), "{}", e.message);
    h.test_clock = true;
    if !cfg!(feature = "test-hooks") {
        // Without the feature the method does not exist, whatever the clock.
        let e = err(&h.request(2, "test.clock", json!({"advance_ms":60000})), 2);
        assert!(e.message.contains("unknown method test.clock"), "{}", e.message);
        return;
    }
    assert_eq!(
        h.request(2, "test.clock", json!({"advance_ms":60000})),
        Action::AdvanceClock { id: 2, ms: 60_000 }
    );
    assert_eq!(
        err(&h.request(3, "test.clock", json!({})), 3).code,
        ErrorCode::BadRequest
    );
    // Other methods are unaffected by the hook.
    assert_eq!(ok(&h.request(4, "core.status", json!({})), 4)["pid"], 77);
    let r = clock_reply(5, 60_000);
    assert_eq!(
        serde_json::to_value(&r).expect("json"),
        json!({"id":5,"ok":{"now_ms":60000}})
    );
}

#[test]
fn outbound_serializes_as_the_wire_shapes() {
    let welcome = Outbound::Handshake(Handshake::Refused(
        info().refused(RefusedCode::ProtoMismatch, Live::default()),
    ));
    let v = serde_json::to_value(&welcome).expect("json");
    assert_eq!(v["refused"]["code"], "proto_mismatch");
    let resp = Outbound::Response(Response {
        id: 7,
        reply: Reply::Ok(json!([])),
    });
    assert_eq!(serde_json::to_value(&resp).expect("json"), json!({"id":7,"ok":[]}));
}

#[test]
fn terminal_methods_decode_their_params_for_the_registry() {
    let mut h = Harness::new();
    h.hello(PROTO, "app");
    let id = TerminalId::from_u32(0x9f2c_1a00);
    assert_eq!(
        h.request(1, "terminal.new", json!({"argv":["sh","-c","exit 3"],"title":"t"})),
        Action::Terminal {
            id: 1,
            op: TermOp::New {
                params: TerminalNew {
                    cwd: None,
                    title: Some("t".to_owned()),
                    argv: vec!["sh".to_owned(), "-c".to_owned(), "exit 3".to_owned()],
                    focus: false,
                },
                by: Creator::App,
            },
        }
    );
    assert_eq!(
        h.request(2, "terminal.list", json!({"project":"p_1"})),
        Action::Terminal {
            id: 2,
            op: TermOp::List
        }
    );
    assert_eq!(
        h.request(3, "terminal.read", json!({"id":"t_9f2c1a00","lines":5})),
        Action::Terminal {
            id: 3,
            op: TermOp::Read(TerminalRead {
                id: id.clone(),
                lines: Some(5),
            }),
        }
    );
    let target = TerminalTarget { id: id.clone() };
    assert_eq!(
        h.request(4, "terminal.kill", json!({"id":"t_9f2c1a00","signal":"HUP"})),
        Action::Terminal {
            id: 4,
            op: TermOp::Kill(target.clone()),
        }
    );
    assert_eq!(
        h.request(5, "terminal.close", json!({"id":"t_9f2c1a00"})),
        Action::Terminal {
            id: 5,
            op: TermOp::Close(target),
        }
    );
    assert_eq!(
        h.request(
            6,
            "terminal.attach",
            json!({"id":"t_9f2c1a00","cols":130,"rows":48,"owner":true})
        ),
        Action::Terminal {
            id: 6,
            op: TermOp::Attach(TerminalAttach {
                id,
                cols: 130,
                rows: 48,
                owner: true,
            }),
        }
    );
    assert_eq!(
        h.request(7, "terminal.update", json!({"id":"t_9f2c1a00","order":2})),
        Action::Terminal {
            id: 7,
            op: TermOp::Update(TerminalUpdate {
                id: TerminalId::from_u32(0x9f2c_1a00),
                order: Some(2),
                title: None,
            }),
        }
    );
    assert_eq!(
        h.request(8, "terminal.update", json!({"id":"t_9f2c1a00","title":"logs"})),
        Action::Terminal {
            id: 8,
            op: TermOp::Update(TerminalUpdate {
                id: TerminalId::from_u32(0x9f2c_1a00),
                order: None,
                title: Some("logs".to_owned()),
            }),
        }
    );
    for (n, m) in [
        "terminal.new",
        "terminal.read",
        "terminal.kill",
        "terminal.close",
        "terminal.attach",
        "terminal.update",
    ]
    .into_iter()
    .enumerate()
    {
        let id = 10 + n as u64;
        let e = err(&h.request(id, m, json!({"id":"x_1","argv":"sh"})), id);
        assert_eq!(e.code, ErrorCode::BadRequest, "{m}");
    }
    h.draining = true;
    assert_eq!(err(&h.request(20, "terminal.new", json!({})), 20).code, ErrorCode::Busy);
}

#[test]
fn cli_terminals_are_recorded_with_their_caller() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    let Action::Terminal {
        op: TermOp::New { by, .. },
        ..
    } = h.request(1, "terminal.new", json!({}))
    else {
        panic!("terminal.new is performed by the registry");
    };
    assert_eq!(
        by,
        Creator::Cli {
            caller: Some(TerminalId::from_u32(0x9f2c_1a00))
        }
    );
}

#[test]
fn performed_results_become_responses() {
    assert_eq!(
        serde_json::to_value(result(3, Ok(json!({"stream":1})))).expect("json"),
        json!({"id":3,"ok":{"stream":1}})
    );
    let e = ErrorBody::new(ErrorCode::TerminalNotFound, "no terminal t_1");
    assert_eq!(reply_value(&result::<Value>(4, Err(e.clone())), 4), Err(e));
}

#[test]
fn only_git_and_waiting_project_ops_leave_the_reader_thread() {
    let add = |folder| {
        ProjectOp::Add(ProjectAdd {
            path: "/srv/x".to_owned(),
            name: None,
            folder,
            focus: false,
        })
    };
    assert!(add(false).blocks(), "git resolution");
    assert!(!add(true).blocks(), "a folder never runs git");
    assert!(
        ProjectOp::Remove(ProjectRemove {
            id: "p".to_owned(),
            force: false
        })
        .blocks()
    );
    assert!(ProjectOp::WorktreeList(WorktreeList::default()).blocks());
    assert!(
        ProjectOp::WorktreeBranches(zookeepr_proto::worktree::WorktreeBranches {
            project: "p".to_owned()
        })
        .blocks()
    );
    assert!(!ProjectOp::List.blocks());
    assert!(
        !ProjectOp::Update(ProjectUpdate {
            id: "p".to_owned(),
            order: 0
        })
        .blocks()
    );
}
