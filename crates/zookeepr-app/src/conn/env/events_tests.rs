//! Events from the core (upserts, removals, banners) as updates to the tab and project lists.

use zookeepr_proto::model::Shown;
use zookeepr_proto::msg::CoreEvent;
use zookeepr_proto::msg::EVENTS_SUBSCRIBE;
use zookeepr_proto::workspace::{PROJECT_LIST, WORKTREE_LIST};

use super::*;

#[test]
fn events_update_tabs_projects_and_banners() {
    let (mut c, rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    c.on_item(link, ok(3, json!({"seq": 0})), 2);
    c.on_item(link, ok(4, json!([info("t_1"), info("t_2")])), 2);
    assert_eq!(c.terminals.len(), 2);
    c.on_item(
        link,
        event(EventBody::Upsert {
            kind: RecordKind::Terminal,
            value: info("t_3"),
        }),
        3,
    );
    c.on_item(
        link,
        event(EventBody::Remove {
            kind: RecordKind::Terminal,
            id: "t_1".into(),
        }),
        3,
    );
    let ids: Vec<&str> = c.terminals.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["t_2", "t_3"]);

    let project = |id: &str, order: u64| json!({"env": "native", "id": id, "name": id, "root": format!("/{id}"), "kind": "git", "order": order});
    let worktree = |id: &str, project: &str, order: u64| {
        json!({"id": id, "project": project, "env": "native", "name": id, "path": format!("/{id}"),
               "main": order == 0, "order": order})
    };
    // The project list is published with its worktrees: until they are listed, no worktree would be current.
    assert_eq!(
        c.on_item(link, ok(5, json!([project("p_b", 1), project("p_a", 0)])), 4),
        []
    );
    let ids = |c: &EnvConn| {
        c.projects()
            .iter()
            .map(|p| p.project.id.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&c), ["p_a", "p_b"]);
    // The worktrees of every project follow the project list, in project order then worktree order.
    let list = methods(&sent(&rx)).last().cloned().unwrap();
    assert_eq!(list.1, WORKTREE_LIST);
    let listed = json!([
        worktree("w_b0", "p_b", 0),
        worktree("w_a1", "p_a", 1),
        worktree("w_a0", "p_a", 0)
    ]);
    assert_eq!(c.on_item(link, ok(list.0, listed), 4), [Update::Projects]);
    let wts = |c: &EnvConn| {
        c.worktrees()
            .iter()
            .map(|w| w.id.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(wts(&c), ["w_a0", "w_a1", "w_b0"]);
    let upsert = |value| {
        event(EventBody::Upsert {
            kind: RecordKind::Worktree,
            value,
        })
    };
    assert_eq!(
        c.on_item(link, upsert(worktree("w_b1", "p_b", 1)), 4),
        [Update::Projects]
    );
    assert_eq!(
        c.on_item(link, upsert(worktree("w_a1", "p_a", 2)), 4),
        [Update::Projects]
    );
    assert_eq!(c.on_item(link, upsert(json!({"id": "bad"})), 4), []);
    assert_eq!(wts(&c), ["w_a0", "w_a1", "w_b0", "w_b1"]);
    assert_eq!(c.worktrees()[1].order, 2);
    let remove = |kind, id: &str| event(EventBody::Remove { kind, id: id.into() });
    assert_eq!(
        c.on_item(link, remove(RecordKind::Worktree, "w_a1"), 4),
        [Update::Projects]
    );
    assert_eq!(wts(&c), ["w_a0", "w_b0", "w_b1"]);
    // A project's order change re-sorts its worktrees with it.
    c.on_item(
        link,
        event(EventBody::Upsert {
            kind: RecordKind::Project,
            value: project("p_a", 2),
        }),
        4,
    );
    assert_eq!(ids(&c), ["p_b", "p_a"]);
    assert_eq!(wts(&c), ["w_b0", "w_b1", "w_a0"]);
    c.on_item(link, remove(RecordKind::Project, "p_a"), 4);
    assert_eq!(ids(&c), ["p_b"]);
    assert_eq!(wts(&c), ["w_b0", "w_b1"]);

    // `project.add` lists the new project's worktrees, replacing only that project's.
    assert!(c.add_project("/p_c"));
    let add = methods(&sent(&rx)).last().map(|(id, _)| *id).unwrap();
    assert_eq!(
        c.on_item(link, ok(add, project("p_c", 3)), 4),
        [Update::Projects, Update::ProjectAdded("p_c".into())]
    );
    let (list, method) = methods(&sent(&rx)).last().cloned().unwrap();
    assert_eq!(method, WORKTREE_LIST);
    c.on_item(link, ok(list, json!([worktree("w_c0", "p_c", 0)])), 4);
    assert_eq!(wts(&c), ["w_b0", "w_b1", "w_c0"]);

    assert!(c.add_project("/srv/x"));
    let id = methods(&sent(&rx)).last().map(|(id, _)| *id).unwrap();
    let err = Item::Msg(DaemonMsg::Response(Response {
        id,
        reply: Reply::Err(zookeepr_proto::error::ErrorBody::bad_request("nope")),
    }));
    assert_eq!(
        c.on_item(link, err, 5),
        [Update::ProjectAddFailed {
            path: "/srv/x".into(),
            message: "nope".into()
        }]
    );

    // No repository: added again as a plain folder; a second refusal is shown.
    let last_add = |rx: &Receiver<Vec<u8>>| {
        let frames = sent(rx);
        let Ok(ClientMsg::Request(req)) = decode_client_msg(frames.last().unwrap().payload()) else {
            panic!("a request")
        };
        assert_eq!(req.m, "project.add");
        (req.id, req.p)
    };
    let refuse = |id, code| {
        Item::Msg(DaemonMsg::Response(Response {
            id,
            reply: Reply::Err(zookeepr_proto::error::ErrorBody::new(code, "no")),
        }))
    };
    // A bare repository or `.git` directory is refused, never added as a folder.
    assert!(c.add_project("/srv/app.git"));
    let (id, _) = last_add(&rx);
    let bare = Item::Msg(DaemonMsg::Response(Response {
        id,
        reply: Reply::Err(
            zookeepr_proto::error::ErrorBody::new(ErrorCode::NotARepo, "bare")
                .with_detail(zookeepr_proto::error::NO_WORK_TREE),
        ),
    }));
    assert_eq!(
        c.on_item(link, bare, 5),
        [Update::ProjectAddFailed {
            path: "/srv/app.git".into(),
            message: "bare".into()
        }]
    );
    assert!(sent(&rx).is_empty(), "no folder retry");

    assert!(c.add_project("/srv/notes"));
    let (id, p) = last_add(&rx);
    assert_eq!(p, json!({"path": "/srv/notes", "folder": false, "focus": false}));
    assert!(c.on_item(link, refuse(id, ErrorCode::NotARepo), 5).is_empty());
    let (id, p) = last_add(&rx);
    assert_eq!(p, json!({"path": "/srv/notes", "folder": true, "focus": false}));
    assert_eq!(
        c.on_item(link, refuse(id, ErrorCode::NotARepo), 5),
        [Update::ProjectAddFailed {
            path: "/srv/notes".into(),
            message: "no".into()
        }]
    );

    let core = zookeepr_proto::msg::CoreEvent {
        safe_mode: false,
        resuming: Vec::new(),
        persistence: Persistence::Degraded,
        warnings: Vec::new(),
        updates: Vec::new(),
        clones: Vec::new(),
    };
    c.on_item(link, event(EventBody::Core(core)), 6);
    assert_eq!(c.state.banner(6, "Linux").map(|b| b.key()), Some("degraded"));
    let activate = event(EventBody::AppActivate(Activate::default()));
    assert_eq!(c.on_item(link, activate, 7), [Update::Activate(Activate::default())]);
}

/// A failed worktree list still shows the project list it waited for, with the failure.
#[test]
fn a_failed_worktree_list_shows_the_projects() {
    let (mut c, rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    let project = json!({"env": "native", "id": "p_a", "name": "a", "root": "/a", "kind": "git", "order": 0});
    let (sub, _) = methods(&sent(&rx))
        .into_iter()
        .find(|(_, m)| m == EVENTS_SUBSCRIBE)
        .unwrap();
    c.on_item(link, ok(sub, json!({"seq": 0})), 2);
    let (list, _) = methods(&sent(&rx))
        .into_iter()
        .find(|(_, m)| m == PROJECT_LIST)
        .unwrap();
    assert_eq!(c.on_item(link, ok(list, json!([project])), 2), []);
    let (list, method) = methods(&sent(&rx)).last().cloned().unwrap();
    assert_eq!(method, WORKTREE_LIST);
    let err = Item::Msg(DaemonMsg::Response(Response {
        id: list,
        reply: Reply::Err(zookeepr_proto::error::ErrorBody::bad_request("nope")),
    }));
    assert_eq!(c.on_item(link, err, 3), [Update::Projects]);
    assert_eq!(c.projects().len(), 1);
}

/// The glyph is paced, the status is not: a status held for the glyph is already the terminal's latest
/// (`status_now`), which the `attention` toast that follows it tells, not the message before it.
#[test]
fn a_status_held_for_the_glyph_is_already_the_latest() {
    let (mut c, _rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    c.on_item(link, ok(3, json!({"seq": 0})), 2);
    c.on_item(link, ok(4, json!([info("t_1")])), 2);
    let status = |state: &str, msg: &str| {
        event(EventBody::Status {
            terminal: "t_1".parse().unwrap(),
            status: json!({"word": state, "msg": msg, "seq": 1, "since_ms": 0, "state": state, "error": false}),
        })
    };
    let msg = |view: Option<&zookeepr_proto::model::StatusView>| view.and_then(|v| v.status.msg.clone());
    assert_eq!(c.status_now("t_1"), None);
    c.on_item(link, status("working", "Reading files"), 1_000);
    assert_eq!(msg(c.status_now("t_1")).as_deref(), Some("Reading files"));
    assert_eq!(
        c.on_item(link, status("blocked", "Allow edit?"), 1_010),
        [Update::StatusDue(1_250)]
    );
    assert_eq!(msg(c.status_now("t_1")).as_deref(), Some("Allow edit?"));
    assert_eq!(
        msg(c.terminals[0].status.as_ref()).as_deref(),
        Some("Reading files"),
        "the glyph's, held"
    );
    c.release_statuses(1_250);
    assert_eq!(msg(c.status_now("t_1")).as_deref(), Some("Allow edit?"));
    assert_eq!(c.status_now("t_2"), None);
}

/// AC-STAT-13: a terminal's status changes show at most four times a second: the first at once, those inside its
/// window as the latest of them when it ends (`release_statuses`); an upsert carries the whole record and drops what
/// was held, and a tray-only app shows everything held at once (`release_all_statuses`).
#[test]
fn ac_stat_13_status_events_are_paced_per_terminal() {
    let (mut c, _rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    c.on_item(link, ok(3, json!({"seq": 0})), 2);
    c.on_item(link, ok(4, json!([info("t_1"), info("t_2")])), 2);
    let status = |terminal: &str, state: &str| {
        event(EventBody::Status {
            terminal: terminal.parse().unwrap(),
            status: json!({"word": state, "seq": 1, "since_ms": 0, "state": state, "error": false}),
        })
    };
    let shown = |c: &EnvConn, id: &str| {
        let t = c.terminals.iter().find(|t| t.id.as_str() == id).unwrap();
        t.status.as_ref().and_then(|s| s.state)
    };
    assert_eq!(c.on_item(link, status("t_1", "working"), 1_000), [Update::Terminals]);
    assert_eq!(
        c.on_item(link, status("t_1", "blocked"), 1_010),
        [Update::StatusDue(1_250)]
    );
    assert_eq!(c.on_item(link, status("t_1", "done"), 1_020), []);
    assert_eq!(shown(&c, "t_1"), Some(Shown::Working), "held");
    assert_eq!(c.next_status_due(), Some(1_250));
    // Another terminal has its own window.
    assert_eq!(c.on_item(link, status("t_2", "idle"), 1_030), [Update::Terminals]);
    assert_eq!(c.release_statuses(1_249), []);
    assert_eq!(c.release_statuses(1_250), [Update::Terminals]);
    assert_eq!(shown(&c, "t_1"), Some(Shown::Done), "the latest of those held");
    assert_eq!(c.next_status_due(), None);
    // An upsert supersedes a held status.
    assert_eq!(
        c.on_item(link, status("t_1", "working"), 1_260),
        [Update::StatusDue(1_500)]
    );
    c.on_item(
        link,
        event(EventBody::Upsert {
            kind: RecordKind::Terminal,
            value: info("t_1"),
        }),
        1_270,
    );
    assert_eq!(c.release_statuses(2_000), []);
    // Tray-only: held at once.
    assert_eq!(c.on_item(link, status("t_2", "working"), 3_000), [Update::Terminals]);
    assert_eq!(
        c.on_item(link, status("t_2", "blocked"), 3_010),
        [Update::StatusDue(3_250)]
    );
    assert_eq!(c.release_all_statuses(3_011), [Update::Terminals]);
    assert_eq!(shown(&c, "t_2"), Some(Shown::Blocked));
    assert_eq!(c.release_all_statuses(3_012), []);
}

/// M5.X3: a git project added in a distro under `/mnt/<drive>` brings the drvfs notice, and no other add does.
#[test]
fn adding_a_project_on_a_windows_drive_in_a_distro_brings_the_drvfs_notice() {
    let (mut c, rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    c.on_item(link, ok(3, json!({"seq": 0})), 2);
    c.on_item(link, ok(4, json!([])), 2);
    let added = |c: &mut EnvConn, env: &str, root: &str, kind: &str| {
        c.spec.id = env.to_owned();
        assert!(c.add_project(root));
        let id = methods(&sent(&rx)).last().map(|(id, _)| *id).unwrap();
        let view = json!({"env": env, "id": "p_x", "name": "app", "root": root, "kind": kind, "order": 0});
        c.on_item(link, ok(id, view), 4)
    };
    let notice = |c: &mut EnvConn, env: &str, root: &str, kind: &str| {
        added(c, env, root, kind).into_iter().find_map(|u| match u {
            Update::ProjectNotice(n) => Some(n.text),
            _ => None,
        })
    };
    assert_eq!(
        notice(&mut c, "wsl:Ubuntu", "/mnt/c/src/app", "git").as_deref(),
        Some("app is on a Windows drive, which is slow in WSL. Prefer the Windows environment.")
    );
    assert_eq!(notice(&mut c, "wsl:Ubuntu", "/home/u/app", "git"), None);
    assert_eq!(notice(&mut c, "wsl:Ubuntu", "/mnt/c/Users/u", "folder"), None);
    assert_eq!(notice(&mut c, "native", "C:\\src\\app", "git"), None);
}

/// The tabs are the core's own from its list until the link ends; what else it tells before leaves the cached ones old.
#[test]
fn the_terminals_are_live_once_listed_on_the_current_link() {
    let (mut c, _rx, link) = conn();
    let cached = serde_json::from_value(info("t_1")).expect("tab");
    c.seed(Vec::new(), Vec::new(), vec![cached]);
    c.on_item(link, welcome(Persistence::Durable), 1);
    c.on_item(link, ok(3, json!({"seq": 0})), 1);
    c.on_item(link, ok(5, json!([])), 1);
    c.on_item(link, ok(6, json!([])), 1);
    assert!(!c.terminals_live(), "only the projects are listed");
    c.on_item(link, ok(4, json!([info("t_1")])), 1);
    assert!(c.terminals_live());
    c.on_item(link, Item::Ended("gone".into()), 2);
    assert!(!c.terminals_live());
    assert_eq!(c.terminals.len(), 1, "kept as the cache");
}

/// Records that arrive equal, and a status or banner told again, change nothing: no update, so nothing is rebuilt or
/// drawn for them.
#[test]
fn what_arrives_equal_updates_nothing() {
    let (mut c, _rx, link) = live();
    let upsert = |kind, value: Value| event(EventBody::Upsert { kind, value });
    let project = json!({"env": "native", "id": "p_a", "name": "a", "root": "/a", "kind": "git", "order": 0});
    let worktree = json!({"id": "w_a", "project": "p_a", "env": "native", "name": "a", "path": "/a", "main": true,
                          "order": 0, "branch": "main"});
    for (kind, record, field, update) in [
        (RecordKind::Terminal, info("t_1"), "title", Update::Terminals),
        (RecordKind::Project, project, "name", Update::Projects),
        (RecordKind::Worktree, worktree, "branch", Update::Projects),
    ] {
        assert_eq!(
            c.on_item(link, upsert(kind, record.clone()), 1),
            std::slice::from_ref(&update),
            "new"
        );
        assert_eq!(c.on_item(link, upsert(kind, record.clone()), 1), [], "{kind:?} again");
        let mut changed = record;
        changed[field] = json!("changed");
        assert_eq!(c.on_item(link, upsert(kind, changed.clone()), 1), [update], "{field}");
        assert_eq!(c.on_item(link, upsert(kind, changed), 1), []);
    }
    let activity = event(EventBody::Activity {
        terminal: "t_1".parse().unwrap(),
    });
    assert_eq!(c.on_item(link, activity, 1), []);

    // Each report has its number: a program that draws its screen again after a resize sends one that says the same.
    let mut seq = 0;
    let mut status = |state: &str| {
        seq += 1;
        event(EventBody::Status {
            terminal: "t_1".parse().unwrap(),
            status: json!({"word": state, "seq": seq, "since_ms": 5, "state": state}),
        })
    };
    assert_eq!(c.on_item(link, status("working"), 10), [Update::Terminals]);
    assert_eq!(c.on_item(link, status("working"), 11), [], "shown already");
    let due = 10 + crate::vm::status_pace::WINDOW_MS;
    assert_eq!(c.on_item(link, status("done"), 12), [Update::StatusDue(due)]);
    assert_eq!(c.on_item(link, status("done"), 13), [], "held already");
    // Back to what shows before the held one did: nothing is left to show.
    assert_eq!(c.on_item(link, status("working"), 14), []);
    assert_eq!(c.release_statuses(due), []);
    assert_eq!(c.next_status_due(), None);

    let core = |safe_mode, resuming: &[&str]| {
        event(EventBody::Core(CoreEvent {
            safe_mode,
            resuming: resuming.iter().map(|id| id.parse().unwrap()).collect(),
            persistence: Persistence::Durable,
            warnings: Vec::new(),
            updates: Vec::new(),
            clones: Vec::new(),
        }))
    };
    assert_eq!(c.on_item(link, core(false, &[]), 20), []);
    assert_eq!(c.on_item(link, core(true, &[]), 20), [Update::Phase]);
    assert_eq!(c.on_item(link, core(true, &[]), 20), []);
}

/// AC-TABS-43: a pinned tab that is opened again stands behind the pinned ones here as in the core, so that a tab opened beside
/// it gets the place the core reads.
#[test]
fn a_pinned_tab_that_comes_stands_behind_the_pinned_ones() {
    let (mut c, rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    c.on_item(link, ok(3, json!({"seq": 0})), 2);
    let tab = |id: &str, pinned: bool| {
        let mut tab = info(id);
        tab["pinned"] = json!(pinned);
        tab
    };
    c.on_item(link, ok(4, json!([tab("t_1", true), tab("t_2", false)])), 2);
    let ids = |c: &EnvConn| -> Vec<String> { c.terminals.iter().map(|t| t.id.as_str().to_owned()).collect() };
    for (id, pinned) in [("t_3", true), ("t_4", false)] {
        let come = EventBody::Upsert {
            kind: RecordKind::Terminal,
            value: tab(id, pinned),
        };
        c.on_item(link, event(come), 3);
    }
    assert_eq!(ids(&c), ["t_1", "t_3", "t_2", "t_4"]);
    sent(&rx);
    c.place_beside("t_4", "t_1");
    assert_eq!(ids(&c), ["t_1", "t_3", "t_4", "t_2"]);
    let orders: Vec<Value> = sent(&rx)
        .iter()
        .filter_map(|frame| match decode_client_msg(frame.payload()) {
            Ok(ClientMsg::Request(r)) => Some(r.p),
            _ => None,
        })
        .collect();
    assert_eq!(orders, [json!({"id": "t_4", "order": 2})]);
}
