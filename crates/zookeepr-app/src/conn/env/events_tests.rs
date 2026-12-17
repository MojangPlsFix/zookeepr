//! Events from the core (upserts, removals, banners) as updates to the tab and project lists.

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
    assert_eq!(p, json!({"path": "/srv/notes", "folder": false}));
    assert!(c.on_item(link, refuse(id, ErrorCode::NotARepo), 5).is_empty());
    let (id, p) = last_add(&rx);
    assert_eq!(p, json!({"path": "/srv/notes", "folder": true}));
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
    assert_eq!(
        c.on_item(link, err, 3),
        [Update::Projects, Update::Failed("nope".into())]
    );
    assert_eq!(c.projects().len(), 1);
}
