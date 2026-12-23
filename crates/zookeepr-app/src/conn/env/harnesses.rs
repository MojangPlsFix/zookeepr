//! `agent.versions` and `agent.update` (User decisions 2026-12-22): asked only of a core that lists the feature; an
//! alpha 2 core does not, and the page then shows no versions.

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use zookeepr_proto::update::{AGENT_UPDATE, AGENT_VERSIONS};

use super::{EnvConn, Pending, Update};

/// A request about the harnesses' versions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum HarnessCall {
    Versions,
    Update(String),
}

impl EnvConn {
    /// Whether the core reads versions and runs updates.
    pub fn updates_harnesses(&self) -> bool {
        self.has_feature(AGENT_UPDATE)
    }

    /// `agent.versions {}` into [`EnvConn::versions`], told by [`Update::Versions`]. False (nothing sent) without a
    /// live connection to a core that takes it.
    pub fn read_versions(&mut self) -> bool {
        let sent = self.updates_harnesses()
            && self.live_request(AGENT_VERSIONS, json!({}), Pending::Harness(HarnessCall::Versions));
        if sent {
            self.versions.asked();
        }
        sent
    }

    /// `agent.update` of `harness` alone, so every row ends by itself (a long operation); answered like
    /// [`EnvConn::read_versions`], which follows it.
    pub fn update_harness(&mut self, harness: &str) -> bool {
        let call = Pending::Harness(HarnessCall::Update(harness.to_owned()));
        let sent = self.updates_harnesses() && self.live_request(AGENT_UPDATE, json!({ "harnesses": [harness] }), call);
        if sent {
            self.versions.update_asked(harness);
        }
        sent
    }

    pub(super) fn harness_answer(&mut self, call: HarnessCall, answer: Result<Value, String>) -> Vec<Update> {
        match call {
            HarnessCall::Versions => self.versions.answered(read(answer)),
            HarnessCall::Update(harness) => {
                self.versions.update_ended(&harness, read(answer));
                self.read_versions();
            }
        }
        vec![Update::Versions]
    }
}

fn read<T: DeserializeOwned>(answer: Result<Value, String>) -> Result<T, String> {
    serde_json::from_value(answer?).map_err(|err| format!("the core's answer: {err}"))
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::error::{ErrorBody, ErrorCode};
    use zookeepr_proto::msg::{DaemonMsg, EventBody, OpDone, OpOutcome, Reply, Response};
    use zookeepr_proto::update::UpdateOutcome;

    use super::super::tests::{last_request, live, ok, sent};
    use super::super::*;
    use super::*;

    fn reply(id: u64, reply: Reply) -> Item {
        Item::Msg(DaemonMsg::Response(Response { id, reply }))
    }

    #[test]
    fn an_older_core_is_never_asked() {
        let (mut c, rx, _link) = live();
        sent(&rx);
        assert!(!c.updates_harnesses() && !c.read_versions() && !c.update_harness("pi"));
        assert!(sent(&rx).is_empty());
        assert_eq!(c.versions, HarnessVersions::default());
    }

    #[test]
    fn versions_and_updates_answer_into_the_store() {
        let (mut c, rx, link) = live();
        c.welcome.as_mut().unwrap().features.push(AGENT_UPDATE.to_owned());
        assert!(c.read_versions() && c.versions.asking);
        let req = last_request(&rx);
        assert_eq!((req.m.as_str(), &req.p), ("agent.versions", &json!({})));
        let rows = json!({"check": true, "harnesses": [
            {"harness": "pi", "name": "Pi", "installed": "1.1.0", "latest": "1.2.0", "state": "newer", "updatable": true}
        ]});
        assert_eq!(c.on_item(link, ok(req.id, rows), 1), [Update::Versions]);
        assert_eq!(c.versions.offered(), ["pi"]);

        // A long operation: its op id first, its end as `op.done` when that comes before the reply.
        assert!(c.update_harness("pi") && c.versions.offered().is_empty());
        let req = last_request(&rx);
        assert_eq!(
            (req.m.as_str(), &req.p),
            ("agent.update", &json!({"harnesses": ["pi"]}))
        );
        let op: zookeepr_proto::ids::OpId = "op_1".parse().unwrap();
        assert!(c.on_item(link, reply(req.id, Reply::Op(op.clone())), 2).is_empty());
        let outcome = OpOutcome::Ok(json!({"results": [{"harness": "pi", "name": "Pi", "outcome": "updated"}]}));
        let done = EventBody::OpDone(OpDone { op, outcome });
        let event = Item::Msg(DaemonMsg::Event(zookeepr_proto::msg::Event { seq: 9, body: done }));
        assert_eq!(c.on_item(link, event, 3), [Update::Versions]);
        assert_eq!(c.versions.ended("pi").unwrap().outcome, UpdateOutcome::Updated);
        // The versions are read again.
        let req = last_request(&rx);
        assert_eq!(req.m, "agent.versions");
        let refused = Reply::Err(ErrorBody::new(ErrorCode::Internal, "no"));
        assert_eq!(c.on_item(link, reply(req.id, refused), 4), [Update::Versions]);
        assert_eq!(c.versions.error.as_deref(), Some("no"));

        assert!(c.update_harness("pi"));
        c.on_item(link, Item::Ended("gone".into()), 5);
        assert_eq!(
            c.versions.offered(),
            ["pi"],
            "nothing waits for an answer that cannot come"
        );
        assert!(!c.update_harness("pi") && !c.read_versions(), "no link");
    }
}
