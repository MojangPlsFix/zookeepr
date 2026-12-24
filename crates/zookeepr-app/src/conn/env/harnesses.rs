//! `agent.versions` and `agent.update` (User decisions 2026-12-22): asked only of a core that lists the feature; an
//! alpha 2 core does not, and the page then shows no versions.

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use zookeepr_proto::update::{
    AGENT_SESSION_UPDATE, AGENT_UPDATE, AGENT_VERSIONS, SessionUpdate, SessionUpdateOf, SessionUpdateOp,
    SessionUpdateParams,
};

use super::{EnvConn, Pending, Update};
use crate::vm::harness_versions::OlderCore;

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
        self.versions.older = (!self.has_feature(AGENT_SESSION_UPDATE)).then(|| OlderCore {
            restart: self.upgrade.banner().is_some(),
        });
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

    /// The user's answer to the question about `rounds`.
    pub fn answer_sessions(&mut self, rounds: Vec<SessionUpdateOf>, update: bool) -> bool {
        let op = if update {
            SessionUpdateOp::Update
        } else {
            SessionUpdateOp::Resume
        };
        self.versions.sessions.answered(&rounds);
        self.session_update(op, rounds)
    }

    /// `harness` is updated with its open sessions, or (`start` false) its update no longer waits for them.
    pub fn update_sessions(&mut self, harness: &str, start: bool) -> bool {
        let new = SessionUpdateOf {
            harness: harness.to_owned(),
            round: 0,
        };
        let (op, of) = if start {
            (SessionUpdateOp::Start, Some(new))
        } else {
            (SessionUpdateOp::Cancel, self.versions.sessions.round(harness))
        };
        of.is_some_and(|of| self.session_update(op, vec![of]))
    }

    /// `agent.session_update`: how it goes on comes with the `core` event.
    pub fn session_update(&mut self, op: SessionUpdateOp, harnesses: Vec<SessionUpdateOf>) -> bool {
        if !self.has_feature(AGENT_SESSION_UPDATE) || !self.admits() {
            return false;
        }
        let params = SessionUpdateParams { op, harnesses };
        let params = serde_json::to_value(params).unwrap_or_default();
        self.request(AGENT_SESSION_UPDATE, params, Pending::Fire(AGENT_SESSION_UPDATE))
    }

    /// The core's word on the harnesses it updates with their sessions. After one that is over the versions are read
    /// again, if they ever were.
    pub(super) fn sessions_told(&mut self, updates: &[SessionUpdate]) -> Option<Update> {
        if self.versions.sessions_told(updates)? && self.versions.answer.is_some() {
            self.read_versions();
        }
        Some(Update::Versions)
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

    /// Which agents work now, for what the page says of them; whether that changed.
    pub fn follow_agents(&mut self) -> bool {
        self.versions.follow(&self.terminals)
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
    use zookeepr_proto::error::{Busy, ErrorBody, ErrorCode};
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

    /// The Agents page tells a core that cannot bring sessions back apart, and whether the banner offers its restart.
    #[test]
    fn the_versions_know_an_older_core() {
        let (mut c, _rx, _link) = live();
        c.welcome.as_mut().unwrap().features.push(AGENT_UPDATE.to_owned());
        assert!(c.read_versions());
        assert_eq!(c.versions.older, Some(OlderCore { restart: false }));
        c.upgrade = Upgrade::Pending(Busy {
            live_terminals: 1,
            pending: 0,
        });
        c.read_versions();
        assert_eq!(c.versions.older, Some(OlderCore { restart: true }));
        c.welcome
            .as_mut()
            .unwrap()
            .features
            .push(AGENT_SESSION_UPDATE.to_owned());
        c.read_versions();
        assert_eq!(c.versions.older, None);
    }

    /// The core's rounds come with `core`, in its event and the first snapshot; once one is over the versions are read
    /// again, but only when they ever were.
    #[test]
    fn updates_with_sessions_are_asked_for_and_told() {
        let (mut c, rx, link) = live();
        sent(&rx);
        assert!(!c.update_sessions("pi", true), "an older core");
        assert!(sent(&rx).is_empty());
        let features = &mut c.welcome.as_mut().unwrap().features;
        features.extend([AGENT_UPDATE.to_owned(), AGENT_SESSION_UPDATE.to_owned()]);
        assert!(!c.update_sessions("pi", false), "nothing waits");
        assert!(c.update_sessions("pi", true));
        let req = last_request(&rx);
        assert_eq!(req.m, "agent.session_update");
        assert_eq!(
            req.p,
            json!({"op": "start", "harnesses": [{"harness": "pi", "round": 0}]})
        );

        let round = |phase: &str| json!([{"harness": "pi", "round": 7, "name": "Pi", "phase": phase}]);
        let event = |updates: Value| {
            let core =
                json!({"seq": 9, "ev": "core", "safe_mode": false, "persistence": "durable", "updates": updates});
            Item::Msg(DaemonMsg::Event(serde_json::from_value(core).unwrap()))
        };
        let told = |c: &mut EnvConn, updates: Value| c.on_item(link, event(updates), 2).contains(&Update::Versions);
        assert!(told(&mut c, round("updating")) && c.versions.sessions.updates("pi"));
        assert!(!told(&mut c, round("updating")), "no news");
        assert!(told(&mut c, json!([])) && !c.versions.sessions.updates("pi"));
        assert!(!requests(&rx).iter().any(|req| req.m == AGENT_VERSIONS), "never read");

        c.read_versions();
        c.on_item(link, ok(last_request(&rx).id, json!({"harnesses": []})), 3);
        assert!(told(&mut c, round("updating")) && sent(&rx).is_empty());
        assert!(told(&mut c, json!([])));
        assert!(requests(&rx).iter().any(|req| req.m == AGENT_VERSIONS));

        assert!(told(&mut c, round("waiting")) && c.update_sessions("pi", false));
        let of = json!([{"harness": "pi", "round": 7}]);
        assert_eq!(last_request(&rx).p, json!({"op": "cancel", "harnesses": of}));
        for (update, op) in [(true, "update"), (false, "resume")] {
            told(&mut c, json!([]));
            assert!(told(&mut c, round("asking")) && c.versions.sessions.asks());
            assert!(c.answer_sessions(vec![c.versions.sessions.round("pi").unwrap()], update));
            assert_eq!(last_request(&rx).p, json!({"op": op, "harnesses": of}));
            assert!(!c.versions.sessions.asks(), "answered");
        }
        told(&mut c, json!([]));
        told(&mut c, round("asking"));
        c.on_item(link, Item::Ended("gone".into()), 5);
        assert!(!c.versions.sessions.asks(), "the next link tells it again");
        assert!(!c.update_sessions("pi", true), "no link");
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
            assert!(!c.follow_agents(), "{case}: nobody told a status");
        }
    }

    #[test]
    fn the_page_hears_who_works_now() {
        let (mut c, rx, link) = live();
        c.welcome.as_mut().unwrap().features.push(AGENT_UPDATE.to_owned());
        assert!(c.read_versions());
        let rows =
            json!({"harnesses": [{"harness": "pi", "name": "Pi", "running": [{"terminal": "t_1", "title": "x"}]}]});
        c.on_item(link, ok(last_request(&rx).id, rows), 1);
        let info = json!({"id": "t_1", "title": "x", "env": "native", "cwd": "/w", "kind": "command", "running": true,
                          "persistence": "durable", "status": {"seq": 1, "word": "x", "state": "working"}});
        c.terminals = vec![serde_json::from_value(info).unwrap()];
        assert!(c.follow_agents() && !c.follow_agents());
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

    /// A core of the walk below: which harnesses are current there, and the requests it has not answered.
    struct Core {
        id: &'static str,
        conn: EnvConn,
        rx: std::sync::mpsc::Receiver<Vec<u8>>,
        link: u64,
        rows: Vec<(&'static str, bool)>,
        /// Each with what it told when it was asked: an answer may be older than what ended meanwhile.
        open: Vec<(Request, Value)>,
    }

    impl Core {
        fn new(id: &'static str, rows: &[(&'static str, bool)]) -> Core {
            let (mut conn, rx, link) = live();
            conn.welcome.as_mut().unwrap().features.push(AGENT_UPDATE.to_owned());
            sent(&rx);
            let rows = rows.to_vec();
            let open = Vec::new();
            Core {
                id,
                conn,
                rx,
                link,
                rows,
                open,
            }
        }

        fn updating(&self, key: &str) -> bool {
            self.open
                .iter()
                .any(|(request, _)| request.p == json!({"harnesses": [key]}))
        }

        /// Takes in what the app sent.
        fn hear(&mut self) {
            for request in requests(&self.rx) {
                let row = |(key, current): &(&str, bool)| {
                    json!({"harness": key, "name": key, "installed": if *current { "1.1" } else { "1.0" },
                           "latest": "1.1", "state": if *current { "current" } else { "newer" }, "updatable": true,
                           "updating": self.updating(key)})
                };
                let rows: Vec<Value> = self.rows.iter().map(row).collect();
                self.open.push((request, json!({"check": true, "harnesses": rows})));
            }
        }

        fn answer(&mut self, at: usize) {
            let (request, told) = self.open.remove(at);
            let told = if request.m == AGENT_UPDATE {
                let key = request.p["harnesses"][0].as_str().unwrap();
                self.rows.iter_mut().find(|row| row.0 == key).unwrap().1 = true;
                json!({"results": [{"harness": key, "name": key, "outcome": "updated", "from": "1.0", "to": "1.1"}]})
            } else {
                told
            };
            assert_eq!(
                self.conn.on_item(self.link, ok(request.id, told), 1),
                [Update::Versions]
            );
            self.hear();
        }
    }

    /// AC-PANEL-54: `Update agents` is there only while a harness is behind or being updated, in whatever order two
    /// environments answer, whether the rows are updated one by one or together, with a "Set up all" at any moment.
    #[test]
    fn update_agents_goes_once_every_harness_is_current() {
        use crate::vm::rail::EnvState;
        use crate::vm::setup::{Env, Known, Plan, Run, SetupCall};
        use crate::vm::skills::{Command, EnvInfo, Page, Stop};

        let (behind, now) = (false, true);
        let machines: [[&[(&str, bool)]; 2]; 3] = [
            [
                &[("claude", behind), ("omp", behind)],
                &[("claude", now), ("codex", behind), ("omp", now)],
            ],
            [&[("claude", behind), ("omp", behind)], &[("codex", now)]],
            [&[("claude", now)], &[("claude", behind), ("codex", behind)]],
        ];
        let status = |rows: &[(&str, bool)], state: &str, action: &str| {
            let row = |(key, _): &(&str, bool)| json!({"harness": key, "name": key, "state": state, "action": action});
            let rows: Vec<Value> = rows.iter().map(row).collect();
            serde_json::from_value(json!({"harnesses": rows, "answered": true})).unwrap()
        };
        let walk = |machine: &[&[(&'static str, bool)]; 2], together: bool, setup_at: usize, order: usize| {
            let mut cores = [Core::new("native", machine[0]), Core::new("wsl:Ubuntu", machine[1])];
            let info = |core: &Core| EnvInfo {
                id: core.id.to_owned(),
                label: core.id.to_owned(),
                state: EnvState::Connected,
                home: String::new(),
            };
            let mut page = Page::open(&cores.each_ref().map(info));
            for core in &mut cores {
                let rows = status(&core.rows, "not_installed", "install");
                page.answered(core.id, &rows, false, &SetupCall::Status);
                assert!(core.conn.read_versions());
                core.hear();
            }
            for step in 0..40 {
                if step == setup_at {
                    assert_eq!(page.activate(&Stop::InstallAll), Some(Command::InstallAll));
                    page.ran(None);
                }
                if step == setup_at + 2 {
                    let env = |core: &Core| Env {
                        id: core.id.to_owned(),
                        name: core.id.to_owned(),
                        state: EnvState::Connected,
                        known: Known::Nothing,
                    };
                    let (mut run, calls) = Run::start(&cores.each_ref().map(env), &Plan::All);
                    for (core, (id, call)) in cores.iter().zip(&calls) {
                        let done = status(&core.rows, "installed", "remove");
                        page.answered(id, &done, false, call);
                        assert!(run.answered(id, call, Ok(&done)));
                    }
                    page.ran(Some(&run));
                }
                // An agent starts somewhere: the versions are read again in the middle of it.
                if step == 2 {
                    cores.iter_mut().for_each(|core| {
                        core.conn.read_versions();
                        core.hear();
                    });
                }
                let open: Vec<(usize, usize)> = (0..2)
                    .flat_map(|core| (0..cores[core].open.len()).map(move |at| (core, at)))
                    .collect();
                let wanted = match open.len() {
                    0 if !page.offers_updates() && step > setup_at + 2 => break,
                    0 => true,
                    count => {
                        let (core, at) = open[(order >> (2 * (step % 4))) % count];
                        cores[core].answer(at);
                        !together
                    }
                };
                for core in &cores {
                    page.set_versions(core.id, &core.conn.versions);
                }
                let stops = page.stops();
                let next = if together {
                    stops.into_iter().find(|stop| *stop == Stop::UpdateAll)
                } else {
                    stops.into_iter().find(|stop| matches!(stop, Stop::Update { .. }))
                };
                if let Some(Command::Update(harnesses)) = next.filter(|_| wanted).and_then(|stop| page.activate(&stop))
                {
                    for (env, harness) in harnesses {
                        let core = cores.iter_mut().find(|core| core.id == env).unwrap();
                        assert!(core.conn.update_harness(&harness));
                        core.hear();
                        page.set_versions(core.id, &core.conn.versions);
                    }
                }
                let left = |core: &Core| core.rows.iter().any(|(key, current)| !current || core.updating(key));
                assert!(
                    !page.offers_updates() || cores.iter().any(left),
                    "nothing is left to update"
                );
            }
            for core in &cores {
                assert!(core.open.is_empty() && core.rows.iter().all(|(_, current)| *current));
                for (key, _) in &core.rows {
                    let shown = core.conn.versions.shown(key).unwrap();
                    assert_eq!((shown.version.as_deref(), shown.progress), (Some("1.1"), None));
                }
            }
            assert!(!page.offers_updates() && !page.stops().contains(&Stop::UpdateAll));
        };
        for machine in &machines {
            for together in [false, true] {
                for setup_at in [0, 1, 3, 20] {
                    for order in 0..256 {
                        walk(machine, together, setup_at, order);
                    }
                }
            }
        }
    }
}
