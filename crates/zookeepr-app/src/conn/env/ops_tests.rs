//! Worktree, project and usage operations over a live connection: replies, `op` progress and refusals.

use zookeepr_proto::agent::{AGENT_MARK_UNREAD, AGENT_RESTART};
use zookeepr_proto::closed::TERMINAL_CLOSED;
use zookeepr_proto::picture::{PictureFormat, PictureKey, PicturePart, TERMINAL_PICTURE};
use zookeepr_proto::terminal::{TERMINAL_PUT_FILE, TERMINAL_PUT_PART};
use zookeepr_proto::workspace::{PROJECT_REMOVE, PROJECT_UNDO_REMOVE};
use zookeepr_proto::worktree::WORKTREE_CREATE;
use zookeepr_proto::worktree::WORKTREE_REMOVE;

use super::*;
use crate::vm::close::Action;
use crate::vm::close_others::Beside;
use crate::vm::notice::NoticeKind;
use crate::vm::paste::send::Part;

#[test]
fn worktree_create_ends_on_op_done_or_the_final_reply_once() {
    let (mut c, rx, link) = live();
    assert!(c.create_worktree("p_00000001", "login-fix", Some("origin/main"), false));
    let req = last_request(&rx);
    assert_eq!(req.m, WORKTREE_CREATE);
    assert_eq!(
        req.p,
        json!({"name": "login-fix", "project": "p_00000001", "focus": false, "branch": "login-fix",
               "from": "origin/main"})
    );
    // The op reply starts it; `op.done` ends it; the final reply on the same id is then a duplicate.
    assert_eq!(c.on_item(link, op(req.id, 7), 2), []);
    let updates = c.on_item(link, op_done(7, zookeepr_proto::msg::OpOutcome::Ok(created_value())), 3);
    let [
        Update::Projects,
        Update::WorktreeCreated {
            worktree,
            created: true,
        },
    ] = &updates[..]
    else {
        panic!("{updates:?}");
    };
    assert_eq!(worktree.id.as_str(), "w_00000009");
    assert!(c.worktrees().iter().any(|w| w.id.as_str() == "w_00000009"));
    assert_eq!(c.on_item(link, ok(req.id, created_value()), 4), []);
    // The final reply first: a later `op.done` is a duplicate.
    assert!(c.create_worktree("p_00000001", "x", None, true));
    let req = last_request(&rx);
    assert_eq!(
        req.p,
        json!({"name": "x", "project": "p_00000001", "focus": false, "existing": "x"})
    );
    c.on_item(link, op(req.id, 8), 5);
    let err = ErrorBody::new(ErrorCode::PathExists, "taken");
    assert_eq!(
        c.on_item(
            link,
            Item::Msg(DaemonMsg::Response(Response {
                id: req.id,
                reply: Reply::Err(err.clone())
            })),
            6
        ),
        [Update::WorktreeCreateFailed {
            branch: "x".into(),
            message: "taken".into()
        }]
    );
    assert_eq!(
        c.on_item(link, op_done(8, zookeepr_proto::msg::OpOutcome::Err(err)), 7),
        []
    );
    // An op of another client is not ours.
    assert_eq!(
        c.on_item(link, op_done(9, zookeepr_proto::msg::OpOutcome::Ok(json!({}))), 8),
        []
    );
}

#[test]
fn worktree_remove_reports_result_and_refusal() {
    let (mut c, rx, link) = live();
    let request = RemoveWorktree {
        id: "w_00000009".into(),
        name: "login-fix".into(),
        delete_branch: true,
        ..RemoveWorktree::default()
    };
    assert!(c.remove_worktree(&request));
    let req = last_request(&rx);
    assert_eq!(req.m, WORKTREE_REMOVE);
    assert_eq!(
        req.p,
        json!({"id": "w_00000009", "force": false, "stop_busy": false, "delete_branch": true})
    );
    c.on_item(link, op(req.id, 1), 2);
    let err = ErrorBody::new(ErrorCode::DirtyWorktree, "dirty");
    assert_eq!(
        c.on_item(link, op_done(1, zookeepr_proto::msg::OpOutcome::Err(err)), 3),
        [Update::WorktreeRemoveFailed {
            request: request.clone(),
            code: ErrorCode::DirtyWorktree,
            message: "dirty".into()
        }]
    );
    assert!(c.remove_worktree(&request));
    let req = last_request(&rx);
    c.on_item(link, op(req.id, 2), 4);
    let removed = json!({"removed": true, "terminals_closed": [], "branch": "login-fix", "branch_deleted": true,
                         "warnings": []});
    let updates = c.on_item(link, ok(req.id, removed), 5);
    assert!(
        matches!(&updates[..], [Update::Projects, Update::WorktreeRemoved { result, .. }] if result.branch_deleted)
    );
    // A lost link forgets the running ops.
    assert!(c.remove_worktree(&request));
    let req = last_request(&rx);
    c.on_item(link, op(req.id, 3), 6);
    let updates = c.on_item(link, Item::Ended("gone".into()), 7);
    let failed = Update::WorktreeRemoveFailed {
        request,
        code: ErrorCode::Internal,
        message: "the connection ended".into(),
    };
    assert_eq!(updates[2..], [failed]);
    assert!(c.ops.is_empty());
}

/// AC-ERR-05: whatever the user asked for says what became of it, also when the core could not tell what runs, and when the link
/// ended before the answer; what the app asks on its own says nothing.
#[test]
fn no_question_of_the_users_stays_without_an_answer() {
    type Ask = fn(&mut EnvConn);
    let hide = || {
        Action::HideWorktree(crate::vm::remove::HideWorktree {
            id: "w_1".into(),
            name: "fix".into(),
            ..Default::default()
        })
    };
    let asks: [(Ask, &str); 7] = [
        (|c| assert!(c.check_close("t_1")), "Could not close the tab: "),
        (
            |c| {
                assert!(c.check_close_others(Beside {
                    kept: "t_1".into(),
                    worktree: None,
                    tabs: vec!["t_2".into()],
                }));
            },
            "Could not close the other tabs: ",
        ),
        (|c| assert!(c.try_close("t_1")), "Could not close the tab: "),
        (|c| assert!(c.closed_tabs()), "Could not list the closed tabs: "),
        (
            |c| assert!(c.move_to_worktree("t_1", "w_1")),
            "Could not change the tab: ",
        ),
        (
            |c| assert!(c.restart_agent("t_1", false)),
            "Could not restart the agent: ",
        ),
        (|c| assert!(c.resume_all()), "Could not resume the terminals: "),
    ];
    for (ask, text) in asks {
        for ends in [false, true] {
            let (mut c, rx, link) = live();
            let features = &mut c.welcome.as_mut().unwrap().features;
            features.extend([AGENT_RESTART, TERMINAL_CLOSED].map(str::to_owned));
            ask(&mut c);
            let id = last_request(&rx).id;
            c.core_status();
            c.peek("t_1");
            let updates = if ends {
                c.on_item(link, Item::Ended("gone".into()), 2)
            } else {
                let err = ErrorBody::new(ErrorCode::Internal, "gone");
                c.on_item(
                    link,
                    Item::Msg(DaemonMsg::Response(Response {
                        id,
                        reply: Reply::Err(err),
                    })),
                    2,
                )
            };
            let told: Vec<&str> = updates
                .iter()
                .filter_map(|update| match update {
                    Update::Refused(notice) => Some(notice.text.as_str()),
                    _ => None,
                })
                .collect();
            let why = if ends { "the connection ended." } else { "gone." };
            assert_eq!(told, [format!("{text}{why}")]);
        }
    }
    let (mut c, _rx, link) = live();
    assert!(c.check_removal(&hide()));
    let updates = c.on_item(link, Item::Ended("gone".into()), 2);
    assert!(matches!(&updates[2..], [Update::WorktreeHideFailed { name, .. }] if name == "fix"));
}

#[test]
fn project_remove_refusal_is_reported() {
    let (mut c, rx, link) = live();
    assert!(c.remove_project("p_00000001", "zookeepr", false));
    let req = last_request(&rx);
    assert_eq!(
        (req.m.as_str(), req.p.clone()),
        (PROJECT_REMOVE, json!({"id": "p_00000001", "force": false}))
    );
    let err = ErrorBody::new(ErrorCode::Busy, "busy");
    assert_eq!(
        c.on_item(
            link,
            Item::Msg(DaemonMsg::Response(Response {
                id: req.id,
                reply: Reply::Err(err)
            })),
            2
        ),
        [Update::ProjectRemoveFailed {
            name: "zookeepr".into(),
            message: "busy".into()
        }]
    );
    assert!(c.remove_project("p_00000001", "zookeepr", false));
    let req = last_request(&rx);
    assert_eq!(
        c.on_item(link, ok(req.id, json!({"removed": true, "terminals_closed": []})), 3),
        []
    );
}

/// AC-PROJ-42: a core that can puts back what was taken off the list here; an older one is not asked, and nothing is offered.
#[test]
fn what_is_off_the_list_can_be_brought_back() {
    let (mut c, rx, link) = live();
    let refused = |id, message: &str| {
        Item::Msg(DaemonMsg::Response(Response {
            id,
            reply: Reply::Err(ErrorBody::new(ErrorCode::Conflict, message)),
        }))
    };
    let hidden = |id: u64| {
        let record = json!({"id": "w_00000001", "project": "p_00000001", "env": "native", "name": "login",
                            "path": "/src/login", "main": false, "order": 1, "hidden": true});
        ok(id, record)
    };
    assert!(c.hide_worktree("w_00000001", "login", true, false));
    let req = last_request(&rx);
    assert_eq!(c.on_item(link, hidden(req.id), 2), [Update::Projects]);

    c.welcome
        .as_mut()
        .unwrap()
        .features
        .push(PROJECT_UNDO_REMOVE.to_owned());
    let off = |id: &str, name: &str| Update::OffList {
        id: id.into(),
        name: name.into(),
    };
    assert!(c.hide_worktree("w_00000001", "login", true, false));
    let req = last_request(&rx);
    let told = c.on_item(link, hidden(req.id), 3);
    assert_eq!(told, [Update::Projects, off("w_00000001", "login")]);
    assert!(c.remove_project("p_00000001", "shop", true));
    let req = last_request(&rx);
    let told = c.on_item(link, ok(req.id, json!({"removed": true, "terminals_closed": []})), 4);
    assert_eq!(told, [off("p_00000001", "shop")]);

    assert!(c.undo_removal("p_00000001", "shop"));
    let req = last_request(&rx);
    let want = (PROJECT_UNDO_REMOVE, json!({"id": "p_00000001"}));
    assert_eq!((req.m.as_str(), req.p.clone()), want);
    assert_eq!(c.on_item(link, ok(req.id, json!({})), 5), []);
    assert!(c.undo_removal("p_00000001", "shop"));
    let req = last_request(&rx);
    assert_eq!(
        c.on_item(link, refused(req.id, "shop is in the list again"), 6),
        [Update::UndoFailed {
            name: "shop".into(),
            message: "shop is in the list again".into()
        }]
    );
}

#[test]
fn usage_follows_the_snapshot_and_events_and_reloads_are_answered() {
    let reading = json!({"provider": "claude", "env": "native", "status": "ok", "source": "claude_oauth",
                         "windows": [{"kind": "five_hour", "used_pct": 42.0, "window_min": 300}],
                         "observed_at_ms": 1, "checked_at_ms": 1});
    let (mut c, rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    let updates = c.on_item(link, ok(3, json!({"seq": 0, "usage": [reading]})), 1);
    assert_eq!(updates, [Update::Subscribed, Update::Phase, Update::Usage]);
    assert_eq!(c.usage.readings().len(), 1);
    let changed = |readings| {
        event(EventBody::UsageChanged {
            env: "native".into(),
            readings,
        })
    };
    assert_eq!(c.on_item(link, changed(json!([reading])), 2), [], "nothing new");
    assert_eq!(c.on_item(link, changed(json!([])), 2), [Update::Usage]);
    assert!(c.usage.readings().is_empty());
    sent(&rx);
    // A reload is a long operation; its answer records what it skipped.
    assert!(c.usage_refresh());
    let req = last_request(&rx);
    assert_eq!((req.m.as_str(), req.p.clone()), (USAGE_REFRESH, json!({})));
    assert_eq!(c.on_item(link, op(req.id, 7), 3), []);
    let answer = json!({"readings": [], "throttled": [{"provider": "codex", "until_ms": 9, "reason": "min_interval"}]});
    let done = op_done(7, zookeepr_proto::msg::OpOutcome::Ok(answer));
    assert_eq!(c.on_item(link, done, 4), [Update::Usage]);
    assert_eq!((c.usage.answers(), c.usage.throttled().len()), (1, 1));
    // A refusal is reported and clears the throttle.
    assert!(c.usage_refresh());
    let req = last_request(&rx);
    let err = ErrorBody::new(ErrorCode::UsageDisabled, "off");
    let refused = Item::Msg(DaemonMsg::Response(Response {
        id: req.id,
        reply: Reply::Err(err),
    }));
    assert_eq!(
        c.on_item(link, refused, 5),
        [
            Update::Usage,
            Update::Refused(Notice::new(NoticeKind::Error, "Could not reload the usage: off".into()))
        ]
    );
    assert_eq!((c.usage.answers(), c.usage.throttled().len()), (2, 0));
}

/// An image paste's `terminal.put_file`: the path, the core's refusal, or the link's end comes back for its terminal;
/// only a core that lists the feature takes it.
#[test]
fn put_file_answers_with_the_path_or_why_not() {
    let (mut c, rx, link) = live();
    assert!(!c.takes_files(), "a welcome without the feature");
    if let Some(w) = c.welcome.as_mut() {
        w.features.push(TERMINAL_PUT_FILE.to_owned());
    }
    assert!(c.takes_files());
    assert!(c.put_file("t_00000001", "image.png", "aGk=".to_owned()));
    let req = last_request(&rx);
    assert_eq!(req.m, TERMINAL_PUT_FILE);
    assert_eq!(req.p, json!({"id": "t_00000001", "name": "image.png", "data": "aGk="}));
    assert_eq!(
        c.on_item(link, ok(req.id, json!({"path": "/s/files/t_00000001/image.png"})), 2),
        [Update::FilePut {
            terminal: "t_00000001".into(),
            result: Ok("/s/files/t_00000001/image.png".into()),
        }]
    );
    assert!(c.put_file("t_00000001", "image.png", "aGk=".to_owned()));
    let req = last_request(&rx);
    let refused = Item::Msg(DaemonMsg::Response(Response {
        id: req.id,
        reply: Reply::Err(ErrorBody::bad_request("the file is larger than 8 MiB")),
    }));
    assert_eq!(
        c.on_item(link, refused, 3),
        [Update::FilePut {
            terminal: "t_00000001".into(),
            result: Err("the file is larger than 8 MiB".into()),
        }]
    );
    assert!(c.put_file("t_00000002", "image.png", "aGk=".to_owned()));
    let req = last_request(&rx);
    assert!(matches!(
        &c.on_item(link, ok(req.id, json!({"nope": 1})), 4)[..],
        [Update::FilePut { result: Err(_), .. }]
    ));
    assert!(c.put_file("t_00000002", "image.png", "aGk=".to_owned()));
    let updates = c.on_item(link, Item::Ended("gone".into()), 5);
    assert!(
        updates.contains(&Update::FilePut {
            terminal: "t_00000002".into(),
            result: Err("the connection ended".into()),
        }),
        "{updates:?}"
    );
    assert!(!c.put_file("t_00000002", "image.png", "aGk=".to_owned()), "no link");
}

/// Files for a server go with `terminal.put_part`: the first part tells the total and the name, and the paths, the core's
/// refusal or the link's end comes back for the terminal.
#[test]
fn put_part_answers_with_the_paths_or_why_not() {
    let (mut c, rx, link) = live();
    let part = |first: bool| Part {
        total: first.then_some(5),
        name: first.then(|| "a.png".to_owned()),
        data: "aGk=".into(),
        last: !first,
    };
    let answer = |result: Result<Vec<String>, String>| {
        vec![Update::PartPut {
            terminal: "t_00000001".into(),
            result,
        }]
    };
    assert!(c.put_part("t_00000001", part(true)));
    let req = last_request(&rx);
    assert_eq!(
        (req.m.as_str(), req.p),
        (
            TERMINAL_PUT_PART,
            json!({"id": "t_00000001", "total": 5, "name": "a.png", "data": "aGk=", "last": false})
        )
    );
    assert_eq!(
        c.on_item(link, ok(req.id, json!({"paths": []})), 2),
        answer(Ok(Vec::new()))
    );
    assert!(c.put_part("t_00000001", part(false)));
    let req = last_request(&rx);
    assert_eq!(req.p, json!({"id": "t_00000001", "data": "aGk=", "last": true}));
    assert_eq!(
        c.on_item(link, ok(req.id, json!({"paths": ["/s/a.png"]})), 3),
        answer(Ok(vec!["/s/a.png".into()]))
    );
    assert!(c.put_part("t_00000001", part(true)));
    let req = last_request(&rx);
    let refused = Item::Msg(DaemonMsg::Response(Response {
        id: req.id,
        reply: Reply::Err(ErrorBody::new(ErrorCode::Unavailable, "the disk is full")),
    }));
    assert_eq!(c.on_item(link, refused, 4), answer(Err("the disk is full".into())));
    // A core that shuts down answers so until its connection ends.
    assert!(c.put_part("t_00000001", part(true)));
    let req = last_request(&rx);
    let ending = Item::Msg(DaemonMsg::Response(Response {
        id: req.id,
        reply: Reply::Err(ErrorBody::new(ErrorCode::Busy, "the core is shutting down")),
    }));
    let ended = answer(Err("the connection ended".into()));
    assert_eq!(c.on_item(link, ending, 4), ended);
    assert!(c.put_part("t_00000001", part(true)));
    let updates = c.on_item(link, Item::Ended("gone".into()), 5);
    assert!(
        updates.contains(&answer(Err("the connection ended".into()))[0]),
        "{updates:?}"
    );
    assert!(!c.put_part("t_00000001", part(true)), "no link");
}

/// A picture is asked for part by part; none comes back for one the core no longer has, and nothing is said of it.
#[test]
fn a_picture_comes_or_not() {
    let (mut c, rx, link) = live();
    let key = PictureKey([7; 16]);
    assert!(c.ask_picture("t_00000001", key, 300));
    let req = last_request(&rx);
    let ask = json!({"id": "t_00000001", "key": "07".repeat(16), "from": 300});
    assert_eq!((req.m.as_str(), req.p), (TERMINAL_PICTURE, ask));
    let part = PicturePart {
        format: PictureFormat::Png,
        width: 4,
        height: 3,
        size: 302,
        data: "aGk=".into(),
    };
    let answer = serde_json::to_value(&part).expect("json");
    let updates = c.on_item(link, ok(req.id, answer), 2);
    assert_eq!(updates, [Update::Picture { key, part: Some(part) }]);
    assert!(c.ask_picture("t_00000001", key, 0));
    let refused = Item::Msg(DaemonMsg::Response(Response {
        id: last_request(&rx).id,
        reply: Reply::Err(ErrorBody::new(ErrorCode::NotAvailable, "gone")),
    }));
    assert_eq!(c.on_item(link, refused, 3), [Update::Picture { key, part: None }]);
    assert!(!c.ask_picture("p_1", key, 0), "a tab without a terminal");
    c.on_item(link, Item::Ended("gone".into()), 4);
    assert!(!c.ask_picture("t_00000001", key, 0), "no link");
}

/// A cell's size goes to the core when it changes, and to the next one on connecting.
#[test]
fn a_new_cell_size_is_told() {
    let (mut c, rx, link) = live();
    let cell = c.display.cell;
    sent(&rx);
    c.set_cell(cell, [9, 9]);
    assert_eq!(sent(&rx).len(), 0);
    c.set_cell([18, 40], [90, 30]);
    let req = last_request(&rx);
    assert_eq!((req.m.as_str(), &req.p["cell"]), ("display.set", &json!([18, 40])));
    assert_eq!(req.p["grid"], json!([90, 30]));
    c.on_item(link, Item::Ended("gone".into()), 4);
    c.set_cell([9, 20], [90, 30]);
    assert_eq!(c.display.cell, [9, 20]);
}

/// `agent.mark_unread` is offered only with a core that lists the feature: an alpha 2 core does not.
#[test]
fn mark_unread_needs_the_cores_feature() {
    let (mut c, rx, _link) = live();
    assert!(!c.marks_unread(), "a welcome without the feature");
    if let Some(w) = c.welcome.as_mut() {
        w.features.push(AGENT_MARK_UNREAD.to_owned());
    }
    assert!(c.marks_unread());
    sent(&rx);
    assert!(c.mark_unread("t_1"));
    let req = last_request(&rx);
    assert_eq!((req.m.as_str(), req.p), (AGENT_MARK_UNREAD, json!({"id": "t_1"})));
}

/// AC-PANEL-61: a result is marked as read like one that was looked at.
#[test]
fn a_result_is_marked_as_read() {
    let (mut c, rx, _link) = live();
    sent(&rx);
    assert!(c.mark_read("t_1"));
    let req = last_request(&rx);
    assert_eq!(
        (req.m.as_str(), req.p),
        ("terminal.update", json!({"id": "t_1", "seen": true}))
    );
}

/// AC-PANEL-59: a pin is offered only with a core that lists the feature: an older one would leave it out in silence.
#[test]
fn a_pin_needs_the_cores_feature() {
    let (mut c, rx, _link) = live();
    assert!(!c.pins());
    if let Some(w) = c.welcome.as_mut() {
        w.features.push("terminal.pin".to_owned());
    }
    assert!(c.pins());
    sent(&rx);
    assert!(c.pin("t_1", true));
    let req = last_request(&rx);
    assert_eq!(
        (req.m.as_str(), req.p),
        ("terminal.update", json!({"id": "t_1", "pinned": true}))
    );
}
