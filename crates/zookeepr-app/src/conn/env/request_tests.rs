//! What a connection sends for each request, what it does with the reply, and the state the root view reads.

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::msg::{CORE_SETTINGS, DaemonMsg, Event, EventBody, FocusRequested, Reply, Response};
use zookeepr_proto::workspace::{FS_COMPLETE, PROJECT_UPDATE, WORKTREE_UPDATE};
use zookeepr_proto::worktree::{BranchInfo, WORKTREE_BRANCHES, WORKTREE_REMOVE, WorktreeRemoved};

use super::tests::{conn, info, last_request, live, ok, sent, welcome};
use super::*;
use crate::conn::Inbox;
use crate::vm::conn_state::Banner;
use crate::vm::notice::NoticeKind;
use zookeepr_proto::handshake::Persistence;

fn worktree(id: &str) -> Worktree {
    serde_json::from_value(json!({"id": id, "project": "p_00000001", "env": "native", "name": id,
                                  "path": "/src/z", "main": false, "order": 1, "branch": id}))
    .expect("worktree")
}

/// The methods and params of the requests sent since the last call.
fn requests(rx: &std::sync::mpsc::Receiver<Vec<u8>>) -> Vec<(String, Value)> {
    sent(rx)
        .iter()
        .filter_map(|f| match zookeepr_proto::msg::decode_client_msg(f.payload()) {
            Ok(zookeepr_proto::msg::ClientMsg::Request(r)) => Some((r.m, r.p)),
            _ => None,
        })
        .collect()
}

#[test]
fn project_and_worktree_requests_go_out_only_over_a_live_connection() {
    type Call = fn(&mut EnvConn) -> bool;
    let calls: [(Call, &str, Value); 5] = [
        (
            |c| c.update_project_order("p_1", 2),
            PROJECT_UPDATE,
            json!({"id": "p_1", "order": 2}),
        ),
        (
            |c| c.update_worktree_order("w_1", 3),
            WORKTREE_UPDATE,
            json!({"id": "w_1", "order": 3}),
        ),
        (
            |c| c.edit("group.create", json!({"name": "g"})),
            "group.create",
            json!({"name": "g"}),
        ),
        (
            |c| c.worktree_branches("p_1"),
            WORKTREE_BRANCHES,
            json!({"project": "p_1"}),
        ),
        (|c| c.fs_complete("~/s", "/s"), FS_COMPLETE, json!({"prefix": "/s"})),
    ];
    let (mut waiting, waiting_rx, _) = conn();
    sent(&waiting_rx);
    let (mut c, rx, _) = live();
    for (call, method, params) in calls {
        assert!(!call(&mut waiting), "{method} before the welcome");
        assert_eq!(requests(&waiting_rx), [], "{method} before the welcome");
        assert!(call(&mut c), "{method}");
        assert_eq!(requests(&rx), [(method.to_owned(), params)]);
    }
}

#[test]
fn branches_and_completions_answer_the_palette() {
    let (mut c, rx, link) = live();
    assert!(c.worktree_branches("p_1"));
    let id = last_request(&rx).id;
    let branches = Branches {
        base: "origin/main".into(),
        branches: Vec::<BranchInfo>::new(),
    };
    assert_eq!(
        c.on_item(link, ok(id, serde_json::to_value(&branches).unwrap()), 2),
        [Update::Branches {
            project: "p_1".into(),
            branches
        }]
    );
    // A routed prefix is answered in the typed spelling.
    assert!(c.fs_complete(r"\\wsl$\Ubuntu\src\zo", "/src/zo"));
    let id = last_request(&rx).id;
    assert_eq!(
        c.on_item(link, ok(id, json!(["/src/zookeepr"])), 2),
        [Update::Completed {
            prefix: r"\\wsl$\Ubuntu\src\zo".into(),
            paths: vec![r"\\wsl$\Ubuntu\src\zookeepr".into()]
        }]
    );
}

#[test]
fn a_removed_worktree_leaves_the_list_and_the_others_stay() {
    let (mut c, rx, link) = live();
    c.seed(Vec::new(), vec![worktree("w_1"), worktree("w_2")], Vec::new());
    let request = RemoveWorktree {
        id: "w_1".into(),
        ..RemoveWorktree::default()
    };
    assert!(c.remove_worktree(&request));
    let sent = last_request(&rx);
    assert_eq!(sent.m, WORKTREE_REMOVE);
    let result = WorktreeRemoved {
        removed: true,
        terminals_closed: Vec::new(),
        branch: None,
        branch_deleted: false,
        branch_kept_reason: None,
        warnings: Vec::new(),
        leftover_path: None,
    };
    c.on_item(link, ok(sent.id, serde_json::to_value(&result).unwrap()), 2);
    assert_eq!(c.worktrees(), [worktree("w_2")]);
}

#[test]
fn a_long_operation_fails_once_and_a_refused_tab_change_says_so() {
    let (mut c, rx, link) = live();
    let started = |c: &mut EnvConn, branch: &str, op: u32| {
        assert!(c.create_worktree("p_1", branch, None, false));
        let id = last_request(&rx).id;
        let reply = Reply::Op(zookeepr_proto::ids::OpId::from_u32(op));
        let item = Item::Msg(DaemonMsg::Response(Response { id, reply }));
        assert_eq!(c.on_item(link, item, 2), []);
        id
    };
    let first = started(&mut c, "a", 1);
    let second = started(&mut c, "b", 2);
    let failed = |id| {
        let reply = Reply::Err(zookeepr_proto::error::ErrorBody::new(ErrorCode::PathExists, "taken"));
        Item::Msg(DaemonMsg::Response(Response { id, reply }))
    };
    c.on_item(link, failed(first), 3);
    let done = zookeepr_proto::msg::OpDone {
        op: zookeepr_proto::ids::OpId::from_u32(2),
        outcome: zookeepr_proto::msg::OpOutcome::Err(zookeepr_proto::error::ErrorBody::new(
            ErrorCode::PathExists,
            "also taken",
        )),
    };
    let done = Item::Msg(DaemonMsg::Event(Event {
        seq: 1,
        body: EventBody::OpDone(done),
    }));
    assert_eq!(
        c.on_item(link, done, 4),
        [Update::WorktreeCreateFailed {
            branch: "b".into(),
            message: "also taken".into()
        }]
    );
    // The final reply repeats what `op.done` told.
    assert_eq!(c.on_item(link, failed(second), 5), []);
    let refused = Notice::new(NoticeKind::Error, "Could not change the tab: taken".into());
    assert_eq!(c.on_item(link, failed(TAB_UPDATE_IDS), 6), [Update::Refused(refused)]);
}

#[test]
fn lists_count_as_arrived_once_every_first_list_is_answered() {
    let (mut c, _rx, link) = conn();
    assert!(!c.listed(), "before the welcome");
    c.on_item(link, welcome(Persistence::Durable), 1);
    assert!(!c.listed(), "subscribe unanswered");
    c.on_item(link, ok(3, json!({"seq": 0})), 1);
    assert!(!c.listed(), "terminal and project lists unanswered");
    c.on_item(link, ok(5, json!([])), 1);
    assert!(!c.listed(), "terminal and worktree lists unanswered");
    c.on_item(link, ok(4, json!([])), 1);
    assert!(!c.listed(), "worktree list unanswered");
    c.on_item(link, ok(6, json!([])), 1);
    assert!(c.listed());
    c.on_item(link, Item::Ended("eof".into()), 2);
    assert!(!c.listed(), "the link is gone");

    let (mut c, _rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    c.on_item(link, ok(3, json!({"seq": 0})), 1);
    c.on_item(link, ok(4, json!([])), 1);
    assert!(!c.listed(), "project list unanswered");
}

#[test]
fn a_subscribe_reply_of_an_older_core_still_reports_degraded_persistence() {
    for (persistence, degraded) in [("degraded", true), ("durable", false)] {
        let (mut c, _rx, link) = conn();
        c.on_item(link, welcome(Persistence::Durable), 1);
        c.on_item(link, ok(3, json!({"core": {"persistence": persistence}})), 1);
        let shown = matches!(c.state.banner(1, "Linux"), Some(Banner::Degraded { .. }));
        assert_eq!(shown, degraded, "{persistence}");
    }
}

#[test]
fn focus_requests_reach_the_view() {
    let (mut c, _rx, link) = live();
    let target = FocusRequested {
        env: "native".into(),
        project: None,
        worktree: None,
        terminal: Some("t_1".parse().unwrap()),
    };
    let item = Item::Msg(DaemonMsg::Event(Event {
        seq: 1,
        body: EventBody::FocusRequested(target.clone()),
    }));
    assert_eq!(c.on_item(link, item, 2), [Update::FocusRequested(target)]);
}

#[test]
fn the_view_reads_the_seeded_lists_and_the_pending_close_check() {
    let terminal: TerminalInfo = serde_json::from_value(json!({"id": "t_1", "title": "sh", "env": "native",
        "cwd": "/", "kind": "shell", "running": true, "persistence": "durable"}))
    .expect("terminal");
    let (mut c, rx, link) = live();
    c.seed(Vec::new(), vec![worktree("w_1")], vec![terminal.clone()]);
    assert_eq!(c.terminals, [terminal]);
    assert_eq!(c.worktrees(), [worktree("w_1")]);
    assert!(!c.close_checking());
    assert!(c.check_close("t_1"));
    assert!(c.close_checking());
    c.on_item(link, ok(last_request(&rx).id, json!([])), 2);
    assert!(!c.close_checking());
}

#[test]
fn changed_settings_are_pushed_to_a_live_core() {
    let (mut c, rx, _) = live();
    let settings = Settings {
        shell: "/bin/zsh".into(),
        ..Settings::default()
    };
    c.push_settings(settings.clone());
    let request = last_request(&rx);
    assert_eq!(request.m, CORE_SETTINGS);
    assert_eq!(request.p["shell"], "/bin/zsh");
    assert_eq!(c.settings, Some(settings));
}

#[test]
fn every_link_gets_the_next_number() {
    let (mut c, _rx, first) = conn();
    let (tx, _second_rx) = std::sync::mpsc::channel();
    let second = c.adopt(Wire::new(tx), 1);
    assert_eq!((first, second), (1, 2));
    assert_eq!(c.bridge_pid(), None, "an adopted wire has no bridge");
}

/// `connect` spawns the bridge, numbers its link and drops the items of older ones.
#[cfg(target_os = "linux")]
#[test]
fn connect_spawns_the_bridge_as_the_next_link() {
    let mut launch = Launch::native("/bin/sh".into());
    // The bridge's stdout stays open (fd 3): once it closes, the link has ended and the bridge is reaped.
    launch.args = vec!["-c".into(), "exec cat 3>&1 >/dev/null".into()];
    launch.zookeepr = None;
    let spec = EnvSpec {
        id: "native".into(),
        name: "Linux".into(),
        launch: Some(launch),
    };
    let mut c = EnvConn::new(0, spec, Settings::default(), display((8, 17), (80, 24)));
    let inbox = Inbox::default();
    for link in 1..=2 {
        assert_eq!(c.connect(&inbox, 0), Ok(()));
        let pid = c.bridge_pid().expect("a running bridge");
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).expect("the bridge runs");
        let parent = stat
            .rsplit_once(')')
            .and_then(|(_, rest)| rest.split_whitespace().nth(1));
        assert_eq!(parent, Some(std::process::id().to_string().as_str()));
        assert_eq!(
            c.on_item(link - 1, welcome(Persistence::Durable), 1),
            [],
            "an older link"
        );
        assert_eq!(
            c.on_item(link, welcome(Persistence::Durable), 1),
            [Update::Phase],
            "link {link}"
        );
    }
}

#[test]
fn connect_refuses_an_environment_without_a_core() {
    let spec = EnvSpec {
        id: "wsl:Arch".into(),
        name: "Arch".into(),
        launch: None,
    };
    let mut c = EnvConn::new(0, spec, Settings::default(), display((8, 17), (80, 24)));
    assert_eq!(
        c.connect(&Inbox::default(), 0),
        Err("wsl:Arch is not deployed".to_owned())
    );
}

#[test]
fn a_refusal_of_branches_completion_or_stop_reaches_its_asker() {
    let (mut c, rx, link) = live();
    let refused = |c: &mut EnvConn| {
        let id = last_request(&rx).id;
        let reply = Reply::Err(zookeepr_proto::error::ErrorBody::bad_request("no"));
        c.on_item(link, Item::Msg(DaemonMsg::Response(Response { id, reply })), 2)
    };
    assert!(c.worktree_branches("p_1"));
    assert_eq!(
        refused(&mut c),
        [Update::BranchesFailed {
            project: "p_1".into(),
            message: "no".into()
        }]
    );
    assert!(c.fs_complete("~/s", "/s"));
    assert_eq!(
        refused(&mut c),
        [Update::Completed {
            prefix: "~/s".into(),
            paths: Vec::new()
        }]
    );
    assert!(c.stop_core());
    assert_eq!(refused(&mut c), [Update::Stopped(StopResult::Failed("no".into()))]);
}

/// A lost link answers no `worktree.branches`: the step that holds a Create for it learns that.
#[test]
fn a_lost_link_fails_the_pending_branches() {
    let (mut c, _rx, link) = live();
    assert!(c.worktree_branches("p_1"));
    let updates = c.on_item(link, Item::Ended("eof".into()), 2);
    assert!(
        updates.contains(&Update::BranchesFailed {
            project: "p_1".into(),
            message: "the connection ended".into()
        }),
        "{updates:?}"
    );
}

/// AC-STATE-16: an exited tab is closed once; a close that could not be sent is not taken as done.
#[test]
fn an_exited_tab_is_closed_once_a_close_can_be_sent() {
    let tab = |id: &str, running: bool, exit_code: i32| -> TerminalInfo {
        serde_json::from_value(
            json!({"id": id, "title": "sh", "env": "native", "cwd": "/", "kind": "shell",
            "running": running, "exit_code": exit_code, "persistence": "durable"}),
        )
        .expect("terminal")
    };
    let (mut c, rx, link) = conn();
    // One that runs and one that failed stay open.
    let tabs = vec![tab("t_1", false, 0), tab("t_2", true, 0), tab("t_3", false, 1)];
    c.seed(Vec::new(), Vec::new(), tabs.clone());
    let closed = |c: &mut EnvConn| -> Vec<Value> {
        c.close_exited();
        let sent = requests(&rx).into_iter().filter(|(m, _)| m == TERMINAL_CLOSE);
        sent.map(|(_, p)| p["id"].clone()).collect()
    };
    assert_eq!(closed(&mut c), [] as [Value; 0], "nothing is sent before the welcome");
    c.on_item(link, welcome(Persistence::Durable), 1);
    assert_eq!(closed(&mut c), [json!("t_1")], "the unsent close is tried again");
    assert_eq!(closed(&mut c), [] as [Value; 0], "once sent, once only");
    // Gone from the list, it is forgotten: listed again, it is closed again.
    c.seed(Vec::new(), Vec::new(), tabs[1..].to_vec());
    assert_eq!(closed(&mut c), [] as [Value; 0]);
    c.seed(Vec::new(), Vec::new(), tabs);
    assert_eq!(closed(&mut c), [json!("t_1")]);
}

/// AC-MODAL-40: the stop always asks for the terminals back; that they come back is told only by a core that knows the
/// wish, while `[resume]` is on.
#[test]
fn a_stop_brings_back_only_what_its_core_says_and_the_settings_allow() {
    let (mut c, rx, link) = live();
    assert!(!c.resumes_stopped(), "an older core");
    let features = &mut c.welcome.as_mut().expect("a welcome").features;
    features.push("core.stop.resume".into());
    assert!(c.resumes_stopped());
    c.settings.as_mut().expect("settings").resume.enabled = false;
    assert!(!c.resumes_stopped());
    // The core keeps its last ones, which the app does not know.
    c.settings = None;
    assert!(c.resumes_stopped());
    // The core has to answer before it gets the stop.
    assert!(c.stop_core());
    let ready = last_request(&rx);
    assert_eq!((ready.m.as_str(), ready.p), ("core.status", json!({})));
    assert_eq!(c.on_item(link, ok(ready.id, json!({})), 3), []);
    let request = last_request(&rx);
    assert_eq!(
        (request.m.as_str(), request.p),
        ("core.stop", json!({"resume": true, "for_good": true}))
    );
    let stopped = c.on_item(link, ok(request.id, json!({})), 4);
    assert_eq!(stopped, [Update::Stopped(StopResult::Stopped)]);
}

/// AC-SSH-56: a core that hung while the user decided to stay gets no stop when it goes on.
#[test]
fn a_withdrawn_stop_is_never_sent() {
    let (mut c, rx, link) = live();
    assert!(c.stop_core());
    let ready = last_request(&rx).id;
    c.withdraw_stop();
    assert_eq!(c.on_item(link, ok(ready, json!({})), 3), []);
    assert!(sent(&rx).is_empty());
    // Asked again, it is.
    assert!(c.stop_core());
    let ready = last_request(&rx).id;
    c.on_item(link, ok(ready, json!({})), 4);
    assert_eq!(last_request(&rx).m, "core.stop");
}

/// AC-MODAL-40: what a core said before it was asked does not count until it answers, and never when it refuses.
#[test]
fn an_old_list_says_nothing_about_what_runs_now() {
    let (mut c, rx, link) = live();
    let list = |c: &mut EnvConn, id| c.on_item(link, ok(id, json!([info("t_1")])), 3);
    assert_eq!(c.programs(), None, "never listed");
    assert!(c.check_quit());
    let id = last_request(&rx).id;
    list(&mut c, id);
    assert_eq!(
        c.programs().map(|(tabs, detached)| (tabs.len(), detached.len())),
        Some((1, 0))
    );
    assert!(c.check_quit());
    assert_eq!(c.programs(), None, "asked again");
    let id = last_request(&rx).id;
    let refused = Reply::Err(ErrorBody::new(ErrorCode::Internal, "no"));
    let refused = Item::Msg(DaemonMsg::Response(Response { id, reply: refused }));
    assert!(c.on_item(link, refused, 4).contains(&Update::QuitChecked));
    assert_eq!(c.programs(), None, "refused");
    assert!(c.check_quit());
    let id = last_request(&rx).id;
    list(&mut c, id);
    assert!(c.programs().is_some());
}

/// AC-MODAL-40: a core that can is asked for what runs outside its terminals too, and has told nothing until it has.
#[test]
fn what_runs_outside_the_terminals_is_asked_before_the_list() {
    let (mut c, rx, link) = live();
    let features = &mut c.welcome.as_mut().expect("a welcome").features;
    features.push("terminal.jobs".into());
    let ask = |c: &mut EnvConn| {
        assert!(c.check_quit());
        let asked = sent(&rx);
        let ids: Vec<u64> = asked
            .iter()
            .filter_map(|frame| match zookeepr_proto::msg::decode_client_msg(frame.payload()) {
                Ok(zookeepr_proto::msg::ClientMsg::Request(request)) => Some((request.m, request.id)),
                _ => None,
            })
            .zip(["terminal.detached", "terminal.list"])
            .map(|((method, id), want)| {
                assert_eq!(method, want);
                id
            })
            .collect();
        <[u64; 2]>::try_from(ids).expect("two requests")
    };
    let [detached, list] = ask(&mut c);
    assert_eq!(c.on_item(link, ok(detached, json!({"programs": ["tmux"]})), 3), []);
    assert_eq!(c.programs(), None);
    c.on_item(link, ok(list, json!([])), 3);
    assert_eq!(
        c.programs().map(|(_, detached)| detached),
        Some(&["tmux".to_owned()][..])
    );

    let [detached, list] = ask(&mut c);
    let refused = Reply::Err(ErrorBody::new(ErrorCode::Internal, "no"));
    let refused = Item::Msg(DaemonMsg::Response(Response {
        id: detached,
        reply: refused,
    }));
    c.on_item(link, refused, 4);
    assert!(c.on_item(link, ok(list, json!([])), 4).contains(&Update::QuitChecked));
    assert_eq!(c.programs(), None, "refused");
}

/// AC-CLI-51: the tabs take the order the core tells, whoever moved them. While a move of the strip is unanswered, what the
/// core tells of the moves before it takes nothing back.
#[test]
fn tabs_take_the_order_of_their_project() {
    let (mut c, _rx, link) = live();
    let tab = |id: &str| {
        serde_json::from_value(json!({"id": id, "title": id, "env": "native", "cwd": "/src/z",
        "kind": "shell", "running": true, "persistence": "durable"}))
    };
    let tabs = ["t_00000001", "t_00000002", "t_00000003", "t_00000004"];
    c.seed(
        vec![],
        vec![],
        tabs.iter().map(|id| tab(id).expect("a terminal")).collect(),
    );
    let mut seq = 0;
    let mut told = |c: &mut EnvConn, order: [usize; 3]| {
        seq += 1;
        let value = json!({"id": "p_00000001", "name": "z", "root": "/src/z", "kind": "folder", "order": 0,
            "env": "native", "worktrees": [{"path": "/src/z", "tab_order": order.map(|i| tabs[i - 1])}]});
        let kind = zookeepr_proto::msg::RecordKind::Project;
        let body = EventBody::Upsert { kind, value };
        c.on_item(link, Item::Msg(DaemonMsg::Event(Event { seq, body })), 5)
    };
    let order = |c: &EnvConn| {
        c.terminals
            .iter()
            .map(|t| t.id.as_str()[9..].to_owned())
            .collect::<String>()
    };
    let answered =
        |c: &mut EnvConn, id, reply| c.on_item(link, Item::Msg(DaemonMsg::Response(Response { id, reply })), 6);
    let ok = || Reply::Ok(json!({}));

    assert_eq!(told(&mut c, [3, 1, 2]), [Update::Projects, Update::Terminals]);
    assert_eq!(order(&c), "3124", "a tab of another worktree keeps its place");

    // Two moves of the strip: the core tells of the first while the second is on its way.
    c.tab_moved(TAB_UPDATE_IDS + 1);
    assert_eq!(told(&mut c, [1, 3, 2]), [Update::Projects]);
    assert_eq!(answered(&mut c, TAB_UPDATE_IDS, ok()), []);
    assert_eq!(order(&c), "3124");
    assert_eq!(told(&mut c, [1, 2, 3]), [Update::Projects]);
    assert_eq!(answered(&mut c, TAB_UPDATE_IDS + 1, ok()), [Update::Terminals]);
    assert_eq!(order(&c), "1234");
    assert_eq!(told(&mut c, [2, 1, 3]), [Update::Projects, Update::Terminals]);
}

/// AC-MODAL-40: before quitting the terminals are read again; an event, which does not tell the program in front, leaves
/// what was read until the terminal ends.
#[test]
fn the_check_before_quitting_reads_which_programs_run() {
    let (mut c, rx, link) = live();
    assert!(c.check_quit());
    let request = last_request(&rx);
    assert_eq!(request.m, "terminal.list");
    let mut busy = info("t_1");
    busy["foreground"] = json!("nvim");
    busy["jobs"] = json!(["npm"]);
    busy["resumable"] = json!(true);
    let updates = c.on_item(link, ok(request.id, json!([busy])), 3);
    assert_eq!(updates, [Update::Terminals, Update::QuitChecked]);
    let mut seq = 0;
    let mut told = |c: &mut EnvConn, value: Value| {
        seq += 1;
        let event = json!({"seq": seq, "ev": "upsert", "kind": "terminal", "value": value});
        let event = serde_json::from_value(event).expect("an event");
        c.on_item(link, Item::Msg(DaemonMsg::Event(event)), 4);
        let told = &c.terminals[0];
        (told.foreground.clone(), told.jobs.len(), told.resumable)
    };
    let mut titled = info("t_1");
    titled["title"] = json!("another");
    assert_eq!(told(&mut c, titled), (Some("nvim".into()), 1, true));
    let mut ended = info("t_1");
    ended["running"] = json!(false);
    assert_eq!(told(&mut c, ended), (None, 0, false));
}
