//! Unit tests of the registry's decisions that race a terminal's reports: each decision and the act it guards
//! happen under the lock the report needs (the reader holds the VT, then the info), so a report lands before the
//! decision or after the act. A stand-in for the reader applies its report at the seam between the two when
//! nothing holds that lock, as the reader would.

use std::sync::atomic::AtomicBool;

use zookeepr_proto::frame::CloseReason;
use zookeepr_proto::model::Word;

use zookeepr_proto::terminal::{TerminalClose, TerminalSend};

use super::*;

/// A live terminal standing for an agent (its harness set as a root report naming one would).
fn agent(f: &Fixture) -> Arc<Entry> {
    let info = create(f, &["sleep", "30"]).expect("created");
    let entry = f.terms.find(&info.id).expect("live");
    lock(&entry.info).harness = Some("pi".to_owned());
    entry
}

/// `agent wait` registers (`then`) at the moment its agents' states are read: a live agent's result lands before
/// the read or reaches the waiter after it (never in both, where the waiter counted it as seen), and a resume of
/// an earlier run's agent waits too.
#[test]
fn an_agent_waits_registration_and_its_states_are_one_moment() {
    let pi = TermKind::Agent {
        harness: "pi".to_owned(),
        session_id: String::new(),
    };
    let f = fixture(vec![earlier(7, pi, &["pi"], TermState::Pending)], None);
    let live = agent(&f);
    // The same terminal twice: its info is locked once.
    let ids = [live.id.clone(), TerminalId::from_u32(7), live.id.clone()];
    let mut landed = false;
    let (startable, states) = f.terms.agent_states(&ids, || {
        if let Ok(mut info) = live.info.try_lock() {
            info.status.completion_gen += 1;
            landed = true;
        }
        f.terms.lifecycle.try_lock().is_ok()
    });
    assert!(!landed, "a result landed between the registration and the read");
    assert!(!startable, "a resume could start between the registration and the read");
    let states = states.expect("agents");
    let seen: Vec<(bool, u32, Option<TermState>)> = states
        .into_iter()
        .map(|state| (state.running, state.status.completion_gen, state.state))
        .collect();
    assert_eq!(
        seen,
        [(true, 0, None), (false, 0, Some(TermState::Pending)), (true, 0, None)]
    );
    f.terms.close(&target(&live.id)).expect("closed");
}

/// Only agents are waited on or read as agents: a live terminal without a harness and an earlier run's shell are
/// `not_an_agent`, an unknown id `terminal_not_found`.
#[test]
fn agent_states_refuse_what_is_no_agent() {
    let f = fixture(vec![earlier(7, TermKind::Shell, &["sh"], TermState::Lost)], None);
    let shell = create(&f, &["sleep", "30"]).expect("created");
    for (id, code) in [
        (shell.id.clone(), ErrorCode::NotAnAgent),
        (TerminalId::from_u32(7), ErrorCode::NotAnAgent),
        (TerminalId::from_u32(9), ErrorCode::TerminalNotFound),
    ] {
        let ((), states) = f.terms.agent_states(std::slice::from_ref(&id), || ());
        assert_eq!(states.err().map(|err| err.code), Some(code), "{id}");
        assert_eq!(f.terms.agent_state(&id).err().map(|err| err.code), Some(code), "{id}");
    }
    f.terms.close(&target(&shell.id)).expect("closed");
}

/// A blocked report racing `terminal.send` lands before the send's check (the send is refused) or after its
/// admission: the send holds the VT, which the reader parses the report under, from the check to the admission.
#[test]
fn a_blocked_report_lands_before_a_sends_check_or_after_its_admission() {
    let f = fixture(Vec::new(), None);
    let entry = agent(&f);
    entry.session.signals().lock().works();
    let blocked = AgentStatus {
        word: Some(Word::Blocked),
        ..AgentStatus::default()
    };
    let send = TerminalSend {
        id: entry.id.clone(),
        text: "y".to_owned(),
        enter: false,
        force: false,
    };
    let mut landed = false;
    let sent = f.terms.send_checked(&send, false, false, |entry| {
        if let Some(_vt) = entry.session.try_vt() {
            lock(&entry.info).status = blocked.clone();
            landed = true;
        }
    });
    assert!(!landed, "a blocked report landed between the check and the admission");
    assert_eq!(sent.expect("admitted"), 1);
    lock(&entry.info).status = blocked;
    assert_eq!(f.terms.send(&send).unwrap_err().code, ErrorCode::TargetBlocked);
    f.terms.close(&target(&entry.id)).expect("closed");
}

/// A working agent is `busy` to a guarded close; a `working` report racing the close of an idle one lands before
/// the busy check (refused) or with the tab already removed (dropped with it), never between check and close.
#[test]
fn a_working_report_lands_before_a_guarded_closes_check_or_after_it() {
    let f = fixture(Vec::new(), None);
    let entry = agent(&f);
    let close = TerminalClose {
        id: entry.id.clone(),
        force: false,
    };
    lock(&entry.info).status.word = Some(Word::Working);
    assert_eq!(f.terms.close_guarded(&close).unwrap_err().code, ErrorCode::Busy);
    lock(&entry.info).status = AgentStatus::default();
    let landed = Arc::new(AtomicBool::new(false));
    *lock(&f.book.before_remove) = Some(Box::new({
        let (entry, landed) = (Arc::clone(&entry), Arc::clone(&landed));
        move || {
            if let Ok(mut info) = entry.info.try_lock() {
                info.status.word = Some(Word::Working);
                landed.store(true, Ordering::Relaxed);
            }
        }
    }));
    let closed = f.terms.close_guarded(&close).expect("an idle agent closes");
    assert!(
        !landed.load(Ordering::Relaxed),
        "a working report landed between the busy check and the close"
    );
    assert!(closed.closed);
    assert!(lock(&entry.info).removed, "a later report is dropped with the tab");
    assert!(f.recs().is_empty());
}

/// A core that goes away has let go of its terminals before its clients hear of it: a message that waited there is not told
/// that the agent, which runs on, has ended.
#[test]
fn a_terminal_of_a_core_that_goes_away_is_not_called_ended() {
    let f = fixture(Vec::new(), None);
    let entry = agent(&f);
    let id = entry.id.clone();
    drop(entry);
    f.terms.hang_up(&CloseReason::Lost);
    let read = TerminalRead {
        id: id.clone(),
        lines: None,
    };
    assert_eq!(f.terms.read(&read).unwrap_err().code, ErrorCode::Unavailable);
    let send = TerminalSend {
        id,
        text: "hello".to_owned(),
        enter: true,
        force: false,
    };
    assert_eq!(f.terms.send(&send).unwrap_err().code, ErrorCode::Unavailable);
    let state = f.terms.agent_state(&read.id).map(|state| state.running);
    assert_eq!(state.unwrap_err().code, ErrorCode::Unavailable);
}
