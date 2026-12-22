//! A spawned agent the user quit leaves its tab to a login shell (Agent decisions 2026-12-21, retest 5): its record becomes a
//! `pending` shell that the resume engine starts at once, and nothing shows the exit 0 that would close the tab; any
//! other end stays an exited agent (D41, AC-STATE-16).

use zookeepr_proto::model::{Retry, Word};

use super::*;

const U: &str = "0b5e2c1a-3f4d-4e6b-8a7c-9d0e1f2a3b4c";

/// The resume engine's side: which terminals were queued again, and how many live terminals held the daemon open.
#[cfg(target_os = "linux")]
struct Engine {
    running: Arc<AtomicU32>,
    requeued: Mutex<Vec<(TerminalId, u32)>>,
}

#[cfg(target_os = "linux")]
impl Engine {
    fn new(f: &Fixture) -> Arc<Self> {
        Arc::new(Self {
            running: Arc::clone(&f.terms.running),
            requeued: Mutex::new(Vec::new()),
        })
    }
}

#[cfg(target_os = "linux")]
impl Watch for Engine {
    fn output(&self, _id: &TermId) {}

    fn exited(&self, _id: &TermId, _exit: (Option<i32>, Option<i32>), _retry: Option<&Retry>) -> Option<(Retry, u64)> {
        None
    }

    fn settle(&self, _id: &TermId, _launch: u64, _retry: Option<&Retry>) {}

    fn cancel(&self, _id: &TermId) {}

    fn requeue(&self, id: &TermId) {
        lock(&self.requeued).push((id.clone(), self.running.load(Ordering::Acquire)));
    }
}

/// A Claude Code agent whose program runs `script`, its status idle as its harness reported, once it ended.
#[cfg(target_os = "linux")]
fn ended_agent(f: &Fixture, script: &str) -> TerminalId {
    let params = TerminalNew {
        argv: vec!["sh".to_owned(), "-c".to_owned(), script.to_owned()],
        ..TerminalNew::default()
    };
    let kind = TermKind::Agent {
        harness: "claude".to_owned(),
        session_id: U.to_owned(),
    };
    let id = f
        .terms
        .create_agent(params, kind, false, Creator::App, &Settings::default(), None)
        .expect("spawned")
        .id;
    wait_until("the agent's end", || {
        !f.terms.is_live(&id) && f.terms.running.load(Ordering::Acquire) == 0
    });
    id
}

fn idle() -> AgentStatus {
    AgentStatus {
        word: Some(Word::Idle),
        app: Some("claude-code".to_owned()),
        seq: 1,
        ..AgentStatus::default()
    }
}

/// The last upsert of `id`.
#[cfg(target_os = "linux")]
fn last_upsert(f: &Fixture, id: &TerminalId) -> serde_json::Value {
    lock(&f.events.bodies)
        .iter()
        .rev()
        .find_map(|body| match body {
            EventBody::Upsert { value, .. } if value["id"] == id.as_str() => Some(value.clone()),
            _ => None,
        })
        .expect("an upsert")
}

#[cfg(target_os = "linux")]
#[test]
fn an_agent_quit_with_0_becomes_a_pending_shell_in_its_tab() {
    let f = fixture(Vec::new(), None);
    let engine = Engine::new(&f);
    f.terms.set_watch(Arc::clone(&engine) as Arc<dyn Watch>);
    let id = ended_agent(&f, "exit 0");
    let rec = f.recs().into_iter().find(|rec| rec.id == id).expect("kept");
    assert_eq!((&rec.kind, &rec.state), (&TermKind::Shell, &TermState::Pending));
    let queued = lock(&engine.requeued);
    assert!(
        matches!(queued.as_slice(), [(queued_id, 1)] if queued_id == &id),
        "the shell was not queued while the agent still held the daemon open: {queued:?}"
    );
    let upsert = last_upsert(&f, &id);
    assert_eq!(upsert["running"], false);
    assert_eq!(
        upsert["exit_code"],
        serde_json::Value::Null,
        "an exit 0 would close the tab"
    );
    assert_eq!(upsert["harness"], serde_json::Value::Null);
    assert!(!f.log().iter().any(|line| line.starts_with("end ")), "{:?}", f.log());
}

#[cfg(target_os = "linux")]
#[test]
fn any_other_end_of_an_agent_stays_an_exited_agent() {
    let f = fixture(Vec::new(), None);
    let engine = Engine::new(&f);
    f.terms.set_watch(Arc::clone(&engine) as Arc<dyn Watch>);
    let id = ended_agent(&f, "exit 3");
    let rec = f.recs().into_iter().find(|rec| rec.id == id).expect("kept");
    assert!(matches!(rec.kind, TermKind::Agent { .. }), "{:?}", rec.kind);
    assert_eq!(rec.state, TermState::Exited { code: Some(3) });
    assert!(lock(&engine.requeued).is_empty());
    assert_eq!(last_upsert(&f, &id)["exit_code"], 3);
}

#[cfg(target_os = "linux")]
#[test]
fn without_a_resume_engine_an_agent_quit_ends_as_before() {
    let f = fixture(Vec::new(), None);
    let id = ended_agent(&f, "exit 0");
    let rec = f.recs().into_iter().find(|rec| rec.id == id).expect("kept");
    assert_eq!(rec.state, TermState::Exited { code: Some(0) });
}

#[test]
fn only_a_running_agent_that_exits_0_quits_to_a_shell() {
    let agent = TermKind::Agent {
        harness: "claude".to_owned(),
        session_id: U.to_owned(),
    };
    let rec = |kind: &TermKind, state: TermState| earlier(1, kind.clone(), &["claude"], state);
    assert!(report::quits_to_shell(&rec(&agent, TermState::Running), Some(0)));
    for code in [Some(1), Some(-1), None] {
        assert!(
            !report::quits_to_shell(&rec(&agent, TermState::Running), code),
            "{code:?}"
        );
    }
    let stopped = TermState::Stopped {
        reason: STOPPED_BY_USER.to_owned(),
    };
    assert!(
        !report::quits_to_shell(&rec(&agent, stopped), Some(0)),
        "a user stop keeps its own"
    );
    let command = TermKind::Command {
        argv: vec!["make".to_owned()],
    };
    for kind in [TermKind::Shell, command] {
        assert!(
            !report::quits_to_shell(&rec(&kind, TermState::Running), Some(0)),
            "{kind:?}"
        );
    }
}

#[test]
fn an_agent_quit_to_a_shell_keeps_nothing_of_the_agent() {
    let mut rec = earlier(
        1,
        TermKind::Agent {
            harness: "codex".to_owned(),
            session_id: String::new(),
        },
        &["codex"],
        TermState::Running,
    );
    rec.retry = Some(Retry {
        failures: 1,
        next_at_ms: 5,
        eligible: true,
    });
    rec.session_ambiguous = true;
    rec.status = idle();
    report::to_shell(&mut rec, 70);
    assert_eq!((&rec.kind, &rec.state), (&TermKind::Shell, &TermState::Pending));
    assert_eq!((rec.retry, rec.session_ambiguous), (None, false));
    assert_eq!((rec.status.word, rec.status.app, rec.status.since_ms), (None, None, 70));
}
