//! `skill.*` requests of the Agent skills page (M3.U12).

use serde_json::json;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::msg::{DaemonMsg, Reply, Response};
use zookeepr_proto::skill::{SkillStatus, SkillTarget};

use super::tests::{conn, last_request, live, ok, sent};
use super::*;

#[test]
fn skill_requests_name_their_target_and_answer_as_updates() {
    use zookeepr_proto::skill::{SkillRow, SkillState};
    let (mut c, rx, link) = live();
    let row = |target, state| SkillRow {
        target,
        path: "/home/u/.claude/skills/zookeepr/SKILL.md".into(),
        state,
    };
    // `skill.status {}` has no target; Install and Update send `skill.install {target}`, Remove `skill.remove`.
    assert!(c.skill(SkillCall::Status));
    let req = last_request(&rx);
    assert_eq!((req.m.as_str(), &req.p), ("skill.status", &json!({})));
    let status = SkillStatus {
        targets: vec![row(SkillTarget::Claude, SkillState::Installed)],
    };
    assert_eq!(
        c.on_item(link, ok(req.id, serde_json::to_value(&status).unwrap()), 5),
        [Update::Skill {
            call: SkillCall::Status,
            result: Ok(status)
        }]
    );
    assert!(c.skill(SkillCall::Install(SkillTarget::Agents)));
    let req = last_request(&rx);
    assert_eq!(
        (req.m.as_str(), &req.p),
        ("skill.install", &json!({"target": "agents"}))
    );
    // A refusal names the call it answers: the page reads the status again after a failed write.
    let err = ErrorBody::new(ErrorCode::Conflict, "modified");
    assert_eq!(
        c.on_item(
            link,
            Item::Msg(DaemonMsg::Response(Response {
                id: req.id,
                reply: Reply::Err(err)
            })),
            6
        ),
        [Update::Skill {
            call: SkillCall::Install(SkillTarget::Agents),
            result: Err("modified".into())
        }]
    );
    assert!(c.skill(SkillCall::Remove(SkillTarget::Claude)));
    let req = last_request(&rx);
    assert_eq!((req.m.as_str(), &req.p), ("skill.remove", &json!({"target": "claude"})));
    // An answer that is not a status is an error, not an empty page.
    assert!(matches!(
        &c.on_item(link, ok(req.id, json!("nope")), 7)[..],
        [Update::Skill { result: Err(_), .. }]
    ));
}

#[test]
fn skill_requests_need_a_live_connection() {
    let (mut c, rx, _) = conn();
    // Not welcomed yet: nothing is sent.
    sent(&rx);
    assert!(!c.skill(SkillCall::Status));
    assert!(sent(&rx).is_empty());
}
