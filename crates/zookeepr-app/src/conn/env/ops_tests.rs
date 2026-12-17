//! Worktree and project operations over a live connection: replies, `op` progress and refusals.

use super::*;

#[test]
fn worktree_create_ends_on_op_done_or_the_final_reply_once() {
    let (mut c, rx, link) = live();
    assert!(c.create_worktree("p_00000001", "login-fix", Some("origin/main"), false));
    let req = last_request(&rx);
    assert_eq!(req.m, WORKTREE_CREATE);
    assert_eq!(
        req.p,
        json!({"name": "login-fix", "project": "p_00000001", "focus": true, "branch": "login-fix",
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
        json!({"name": "x", "project": "p_00000001", "focus": true, "existing": "x"})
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
    c.on_item(link, Item::Ended("gone".into()), 7);
    assert!(c.ops.is_empty());
}

#[test]
fn project_remove_refusal_is_reported() {
    let (mut c, rx, link) = live();
    assert!(c.remove_project("p_00000001", "zookeepr"));
    let req = last_request(&rx);
    assert_eq!(
        (req.m.as_str(), req.p.clone()),
        (PROJECT_REMOVE, json!({"id": "p_00000001"}))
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
    assert!(c.remove_project("p_00000001", "zookeepr"));
    let req = last_request(&rx);
    assert_eq!(
        c.on_item(link, ok(req.id, json!({"removed": true, "terminals_closed": []})), 3),
        []
    );
}
