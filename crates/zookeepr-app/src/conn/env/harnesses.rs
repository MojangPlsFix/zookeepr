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
        if !self.updates_harnesses() || !self.admits() {
            return false;
        }
        !self.versions.ask(&self.terminals)
            || self.request(AGENT_VERSIONS, json!({}), Pending::Harness(HarnessCall::Versions))
    }

    /// `agent.update` of `harness` alone, so every row ends by itself (a long operation), after the ones asked for
    /// before; answered like [`EnvConn::read_versions`], which follows it.
    pub fn update_harness(&mut self, harness: &str) -> bool {
        if !self.updates_harnesses() || !self.admits() {
            return false;
        }
        !self.versions.update_asked(harness) || self.send_update(harness)
    }

    fn send_update(&mut self, harness: &str) -> bool {
        let call = Pending::Harness(HarnessCall::Update(harness.to_owned()));
        self.request(AGENT_UPDATE, json!({ "harnesses": [harness] }), call)
    }

    /// Whether an agent started or ended since the versions were asked for, or `[agents] check_updates` changed, so
    /// they are read again.
    pub fn versions_outdated(&self) -> bool {
        self.versions.outdated(&self.terminals)
    }

    pub(super) fn harness_answer(&mut self, call: HarnessCall, answer: Result<Value, String>) -> Vec<Update> {
        match call {
            HarnessCall::Versions => {
                if self.versions.answered(read(answer)) {
                    self.read_versions();
                }
            }
            HarnessCall::Update(harness) => {
                self.versions.update_ended(&harness, read(answer));
                // An updater that failed may have left no harness to set up.
                self.read_setup();
                // Read once, after the last one: a read runs every harness, and the next update would wait for it.
                match self.versions.next().map(str::to_owned) {
                    Some(next) => self.send_update(&next),
                    None => self.read_versions(),
                };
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
    use zookeepr_proto::msg::{
        ClientMsg, DaemonMsg, EventBody, OpDone, OpOutcome, Reply, Request, Response, decode_client_msg,
    };
    use zookeepr_proto::update::UpdateOutcome;

    use super::super::tests::{last_request, live, ok, sent};
    use super::super::*;
    use super::*;

    fn requests(rx: &std::sync::mpsc::Receiver<Vec<u8>>) -> Vec<Request> {
        let request = |frame: &zookeepr_proto::frame::Frame| match decode_client_msg(frame.payload()) {
            Ok(ClientMsg::Request(request)) => request,
            other => panic!("{other:?}"),
        };
        sent(rx).iter().map(request).collect()
    }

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

        assert!(c.update_harness("pi") && c.versions.updates());
        c.on_item(link, Item::Ended("gone".into()), 5);
        assert!(!c.versions.updates(), "nothing waits for an answer that cannot come");
        assert!(!c.update_harness("pi") && !c.read_versions(), "no link");
    }

    #[test]
    fn updates_are_asked_for_one_at_a_time() {
        let (mut c, rx, link) = live();
        c.welcome.as_mut().unwrap().features.push(AGENT_UPDATE.to_owned());
        sent(&rx);
        assert!(c.update_harness("pi") && c.update_harness("omp"));
        let asked = requests(&rx);
        assert_eq!(asked.len(), 1, "{asked:?}");
        let refused = Reply::Err(ErrorBody::new(ErrorCode::Internal, "no"));
        assert_eq!(c.on_item(link, reply(asked[0].id, refused), 1), [Update::Versions]);
        let asked = requests(&rx);
        assert_eq!(asked.len(), 1, "the versions are read after the last one: {asked:?}");
        assert_eq!(
            (asked[0].m.as_str(), &asked[0].p),
            ("agent.update", &json!({"harnesses": ["omp"]}))
        );
        let refused = Reply::Err(ErrorBody::new(ErrorCode::Internal, "no"));
        c.on_item(link, reply(asked[0].id, refused), 2);
        let asked: Vec<String> = requests(&rx).into_iter().map(|req| req.m).collect();
        assert_eq!(asked, ["agent.versions"]);
    }

    #[test]
    fn versions_asked_for_during_an_answer_are_read_after_it() {
        let (mut c, rx, link) = live();
        c.welcome.as_mut().unwrap().features.push(AGENT_UPDATE.to_owned());
        sent(&rx);
        assert!(c.read_versions() && c.read_versions());
        let asked = requests(&rx);
        assert_eq!(asked.len(), 1);
        c.on_item(link, ok(asked[0].id, json!({"harnesses": []})), 1);
        let asked = requests(&rx);
        assert_eq!(asked.len(), 1);
        c.on_item(link, ok(asked[0].id, json!({"harnesses": []})), 2);
        assert!(sent(&rx).is_empty() && !c.versions.asking);
    }

    /// The core names `t_1`. Each case: the harness its record showed when the versions were asked for, and the
    /// terminals now. No event tells a terminal's `foreground`.
    #[test]
    fn versions_are_outdated_once_an_agent_starts_or_ends() {
        type Now<'a> = &'a [(&'a str, Option<&'a str>, bool)];
        let terminals = |list: Now<'_>| -> Vec<_> {
            let info = |(id, harness, running): &(&str, Option<&str>, bool)| {
                let info = json!({"id": id, "title": "x", "env": "native", "cwd": "/w", "kind": "shell",
                                  "running": running, "harness": harness, "persistence": "durable"});
                serde_json::from_value(info).unwrap()
            };
            list.iter().map(info).collect()
        };
        let pi = Some("pi");
        let cases: [(Option<&str>, Now<'_>, bool, &str); 10] = [
            (pi, &[("t_1", pi, true)], false, "it still runs"),
            (pi, &[("t_1", None, true)], true, "back at the prompt"),
            (pi, &[("t_1", Some("omp"), true)], true, "another agent"),
            (pi, &[("t_1", pi, false)], true, "it ended"),
            (pi, &[], true, "its tab is closed"),
            (pi, &[("t_1", pi, true), ("t_2", pi, true)], true, "another one started"),
            (pi, &[("t_1", pi, true), ("t_2", None, true)], false, "a shell"),
            (
                None,
                &[("t_1", None, true)],
                false,
                "typed, and its record never showed it",
            ),
            (None, &[("t_1", pi, true)], true, "typed, and its first status came"),
            (None, &[], true, "typed, and its tab is closed"),
        ];
        for (then, now, want, case) in cases {
            let (mut c, rx, link) = live();
            c.welcome.as_mut().unwrap().features.push(AGENT_UPDATE.to_owned());
            c.terminals = terminals(&[("t_1", then, true)]);
            assert!(!c.versions_outdated(), "nothing was read yet");
            assert!(c.read_versions());
            let rows =
                json!({"harnesses": [{"harness": "pi", "name": "Pi", "running": [{"terminal": "t_1", "title": "x"}]}]});
            c.on_item(link, ok(last_request(&rx).id, rows), 1);
            c.terminals = terminals(now);
            assert_eq!(c.versions_outdated(), want, "{case}");
        }
    }

    /// AC-PANEL-53: with another `[agents] check_updates` nothing that was published before counts, also not in an
    /// answer still on its way.
    #[test]
    fn a_changed_check_voids_what_was_published() {
        let (mut c, rx, link) = live();
        c.welcome.as_mut().unwrap().features.push(AGENT_UPDATE.to_owned());
        let newer = json!({"check": true, "harnesses": [
            {"harness": "pi", "name": "Pi", "installed": "1.1.0", "latest": "1.2.0", "state": "newer", "updatable": true}
        ]});
        assert!(c.read_versions());
        c.on_item(link, ok(last_request(&rx).id, newer.clone()), 1);
        let mut settings = zookeepr_proto::msg::Settings::default();
        settings.resume.harness_hooks = false;
        c.push_settings(settings.clone());
        assert_eq!((c.versions.offered().len(), c.versions_outdated()), (1, false));

        assert!(c.read_versions());
        let old = last_request(&rx).id;
        settings.agents.check_updates = false;
        c.push_settings(settings);
        assert!(c.versions.offered().is_empty());
        let shown = |c: &EnvConn| c.versions.shown("pi").and_then(|row| row.version);
        assert_eq!(shown(&c).as_deref(), Some("1.1.0"));
        c.on_item(link, ok(old, newer.clone()), 2);
        assert!(c.versions.offered().is_empty() && c.versions_outdated());
        assert!(c.read_versions() && !c.versions_outdated());
        c.on_item(link, ok(last_request(&rx).id, newer), 3);
        assert_eq!(c.versions.offered(), ["pi"], "the core's word of now");
    }

    /// AC-PANEL-55: an updater may leave no harness behind, so the setup is read again with the versions.
    #[test]
    fn the_setup_is_read_again_after_an_update() {
        use zookeepr_proto::setup::SETUP_STATUS;
        let (mut c, rx, link) = live();
        let features = &mut c.welcome.as_mut().unwrap().features;
        features.extend([AGENT_UPDATE.to_owned(), SETUP_STATUS.to_owned()]);
        assert!(c.update_harness("pi"));
        let refused = Reply::Err(ErrorBody::new(ErrorCode::Internal, "no"));
        c.on_item(link, reply(last_request(&rx).id, refused), 1);
        let asked: Vec<String> = requests(&rx).into_iter().map(|request| request.m).collect();
        assert_eq!(asked, ["setup.status", "agent.versions"]);
    }
}
