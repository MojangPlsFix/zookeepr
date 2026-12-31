//! What terminals ask of the app (`app.ask`): sent to the attached app as an event, and answered by it with `app.answer`.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use serde_json::Value;
use zookeepr_proto::app_ask::{AppAnswer, AppAsked, AppOp};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::handshake::Role;
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::msg::{EventBody, OpOutcome};

use super::{ClientId, Hub, Registry};

/// The questions the app has not answered.
#[derive(Default)]
pub(super) struct Asks {
    last: u64,
    open: HashMap<u64, Ask>,
}

struct Ask {
    from: ClientId,
    /// The connection that may answer.
    app: ClientId,
    answer: Sender<OpOutcome>,
}

impl Asks {
    /// Client `id` left: what it was asked gets no answer, and what it asked needs none.
    pub(super) fn left(&mut self, id: ClientId) {
        self.open.retain(|_, ask| ask.app != id && ask.from != id);
    }
}

impl Registry {
    /// Asks the newest app that is older than `before`: another computer's may be here too, and it does nothing for us.
    fn ask(&mut self, from: ClientId, before: ClientId, by: Option<TerminalId>, op: AppOp) -> Option<Asked> {
        // One that left meanwhile would leave the question here for good.
        if !self.clients.contains_key(&from) {
            return None;
        }
        let apps = self
            .clients
            .iter()
            .filter(|(_, e)| e.subscribed && e.answers && e.role == Some(Role::App));
        let app = apps.map(|(&id, _)| id).filter(|&id| id < before).max()?;
        self.asks.last += 1;
        let ask = self.asks.last;
        let (answer, told) = mpsc::channel();
        if self.send_event(&[app], &EventBody::AppAsked(AppAsked { ask, by, op })) {
            self.asks.open.insert(ask, Ask { from, app, answer });
        }
        Some(Asked { ask, app, told })
    }
}

/// A question on its way; `told` ends when the app leaves.
struct Asked {
    ask: u64,
    app: ClientId,
    told: Receiver<OpOutcome>,
}

/// What to do about `op` once nobody waits for its answer any more.
fn after_timeout(op: &AppOp) -> &'static str {
    match op {
        AppOp::EnvList
        | AppOp::Program { .. }
        | AppOp::ProgramList
        | AppOp::UpdateCheck
        | AppOp::ConfigList { .. }
        | AppOp::ConfigGet { .. }
        | AppOp::FileOpen { .. }
        | AppOp::ChangesOpen { .. }
        | AppOp::Show(_)
        | AppOp::Unknown => {
            "nothing was changed: run it again, and if that does not help, the user has to look at the zookeepr window"
        }
        AppOp::EnvAdd { .. }
        | AppOp::EnvEdit { .. }
        | AppOp::EnvRemove { .. }
        | AppOp::EnvConnect { .. }
        | AppOp::EnvDisconnect { .. }
        | AppOp::EnvShow { .. }
        | AppOp::EnvMove { .. } => "it may still go on: zookeepr env list shows how it stands",
        AppOp::ConfigSet { .. } | AppOp::ConfigReset { .. } => {
            "it may have been changed: zookeepr config get KEY shows how it stands"
        }
        AppOp::ProgramAdd { .. } | AppOp::ProgramEdit { .. } | AppOp::ProgramRemove { .. } => {
            "it may have been changed: zookeepr program list shows how it stands"
        }
    }
}

impl Hub {
    /// Asks the attached app for `op` on behalf of client `from`, in terminal `by`, and waits up to `wait` for its answer.
    /// One that does not do it leaves it to the next.
    pub(crate) fn ask_app(
        &self,
        from: ClientId,
        by: Option<TerminalId>,
        op: &AppOp,
        wait: Duration,
    ) -> Result<Value, ErrorBody> {
        let until = Instant::now() + wait;
        let mut refused = if self.lock().app().is_some() {
            ErrorBody::new(
                ErrorCode::NotAvailable,
                "the zookeepr app that runs is too old for this",
            )
            .with_hint("the user has to quit it and start the installed one")
        } else {
            ErrorBody::new(ErrorCode::NotAvailable, "no zookeepr app is connected here")
                .with_hint("the zookeepr app does this: it has to run, in the window or in the tray")
        };
        let mut before = ClientId::MAX;
        loop {
            let asked = self.lock().ask(from, before, by.clone(), op.clone());
            let Some(Asked { ask, app, told }) = asked else {
                return Err(refused);
            };
            before = app;
            match told.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(OpOutcome::Ok(value)) => return Ok(value),
                Ok(OpOutcome::Err(error)) if error.code == ErrorCode::NotAvailable => refused = error,
                Ok(OpOutcome::Err(error)) => return Err(error),
                Err(RecvTimeoutError::Disconnected) => {
                    // What it began it may have done: nobody else is asked for it again.
                    let left = "the zookeepr app left before it answered";
                    return Err(ErrorBody::new(ErrorCode::NotAvailable, left));
                }
                Err(RecvTimeoutError::Timeout) => {
                    self.lock().asks.open.remove(&ask);
                    let late = format!("the zookeepr app did not finish within {} s", wait.as_secs());
                    return Err(ErrorBody::new(ErrorCode::Timeout, late).with_hint(after_timeout(op)));
                }
            }
        }
    }

    /// Client `id` said that it answers questions.
    pub(crate) fn answers(&self, id: ClientId) {
        if let Some(entry) = self.lock().clients.get_mut(&id) {
            entry.answers = true;
        }
    }

    /// The app behind client `app` answered; nobody waits for a late answer or one to what another app was asked.
    pub(crate) fn app_answered(&self, app: ClientId, answer: AppAnswer) {
        let mut reg = self.lock();
        if reg.asks.open.get(&answer.ask).is_some_and(|ask| ask.app == app)
            && let Some(ask) = reg.asks.open.remove(&answer.ask)
        {
            // Its asker may have given up just now.
            let _ = ask.answer.send(answer.outcome);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::thread;

    use serde_json::json;
    use zookeepr_proto::handshake::Role;

    use super::*;
    use crate::core::dispatch::Admission;
    use crate::ipc::conn::ClientQueue;
    use crate::ipc::platform::Stream;

    const LONG: Duration = Duration::from_secs(20);

    /// A client in `role`, an app subscribed; the other end of its socket keeps it.
    fn client(hub: &Arc<Hub>, role: Role) -> (Stream, ClientId) {
        let (peer, sock) = Stream::pair().unwrap();
        let id = hub.add(Arc::new(ClientQueue::new(
            1 << 16,
            sock,
            Arc::new(crate::ipc::clock::DaemonClock::virtual_at(0)),
        )));
        hub.decide(id, |_, _, _| ((), Some(role), Admission::None));
        if role == Role::App {
            hub.answers(id);
            hub.subscribe(id, |_, _, _| Some(Arc::from(&b"x"[..])));
        }
        (peer, id)
    }

    /// The question that waits for `app`, once it is there.
    fn asked(hub: &Hub, app: ClientId) -> u64 {
        loop {
            let open = hub
                .lock()
                .asks
                .open
                .iter()
                .find(|(_, ask)| ask.app == app)
                .map(|(&ask, _)| ask);
            if let Some(ask) = open {
                return ask;
            }
            thread::yield_now();
        }
    }

    fn ask(hub: &Hub, from: ClientId, wait: Duration) -> Result<Value, ErrorBody> {
        hub.ask_app(from, None, &AppOp::EnvList, wait)
    }

    #[test]
    fn without_an_app_nothing_is_asked() {
        let hub = Arc::new(Hub::default());
        let (_cli, from) = client(&hub, Role::Cli);
        let refused = ask(&hub, from, LONG).unwrap_err();
        assert_eq!(refused.code, ErrorCode::NotAvailable);
        assert!(refused.hint.is_some_and(|hint| hint.contains("app")));
    }

    /// An app of before `app.asked` would never answer: nobody waits for it, and one behind it that answers is asked.
    #[test]
    fn an_app_that_answers_no_question_is_not_asked() {
        let hub = Arc::new(Hub::default());
        let (_a, able) = client(&hub, Role::App);
        let (_b, old) = client(&hub, Role::App);
        hub.lock().clients.get_mut(&old).unwrap().answers = false;
        let (_cli, from) = client(&hub, Role::Cli);
        thread::scope(|s| {
            let answer = s.spawn(|| ask(&hub, from, LONG));
            hub.app_answered(able, AppAnswer::new(asked(&hub, able), Ok(json!("done"))));
            assert_eq!(answer.join().unwrap(), Ok(json!("done")));
        });
        hub.remove(able);
        let refused = ask(&hub, from, LONG).unwrap_err();
        assert_eq!(refused.code, ErrorCode::NotAvailable);
        assert!(refused.message.contains("too old"), "{refused:?}");
    }

    /// `env list` shows how a change goes on, and nothing about what changes nothing.
    #[test]
    fn a_late_answer_has_the_hint_of_its_question() {
        let hub = Arc::new(Hub::default());
        let (_app, _) = client(&hub, Role::App);
        let (_cli, from) = client(&hub, Role::Cli);
        let connect = AppOp::EnvConnect { env: "box".into() };
        for (op, listed) in [
            (AppOp::EnvList, false),
            (AppOp::UpdateCheck, false),
            (AppOp::Program { name: "x".into() }, false),
            (AppOp::ProgramList, false),
            (AppOp::ConfigReset { key: "x".into() }, false),
            (AppOp::ProgramRemove { name: "x".into() }, false),
            (connect, true),
        ] {
            let late = hub.ask_app(from, None, &op, Duration::from_millis(1)).unwrap_err();
            let hint = late.hint.unwrap();
            assert_eq!(hint.contains("zookeepr env list"), listed, "{op:?}: {hint}");
        }
    }

    /// Another computer's app may be the newest one here, and does nothing for this one's terminals.
    #[test]
    fn the_next_app_is_asked_when_one_does_not_do_it() {
        let hub = Arc::new(Hub::default());
        let ((_a, first), (_b, second)) = (client(&hub, Role::App), client(&hub, Role::App));
        let (_cli, from) = client(&hub, Role::Cli);
        thread::scope(|s| {
            let answer = s.spawn(|| ask(&hub, from, LONG));
            let not_here = ErrorBody::new(ErrorCode::NotAvailable, "x");
            hub.app_answered(second, AppAnswer::new(asked(&hub, second), Err(not_here)));
            let at = asked(&hub, first);
            // Who was not asked answers nothing.
            hub.app_answered(second, AppAnswer::new(at, Ok(json!("forged"))));
            hub.app_answered(first, AppAnswer::new(at, Ok(json!("done"))));
            assert_eq!(answer.join().unwrap(), Ok(json!("done")));
        });
        thread::scope(|s| {
            let answer = s.spawn(|| ask(&hub, from, LONG));
            let failed = ErrorBody::new(ErrorCode::Busy, "x");
            hub.app_answered(second, AppAnswer::new(asked(&hub, second), Err(failed.clone())));
            assert_eq!(answer.join().unwrap(), Err(failed), "any other error is the answer");
        });
        assert!(hub.lock().asks.open.is_empty());
    }

    #[test]
    fn a_question_ends_with_its_time_its_app_or_who_asked() {
        let hub = Arc::new(Hub::default());
        let (_app, app) = client(&hub, Role::App);
        let (_cli, from) = client(&hub, Role::Cli);
        let late = ask(&hub, from, Duration::from_millis(1)).unwrap_err();
        assert_eq!(late.code, ErrorCode::Timeout);
        assert!(hub.lock().asks.open.is_empty(), "a late answer finds nobody");
        thread::scope(|s| {
            let answer = s.spawn(|| ask(&hub, from, LONG));
            asked(&hub, app);
            hub.remove(from);
            assert_eq!(answer.join().unwrap().unwrap_err().code, ErrorCode::NotAvailable);
        });
        assert!(ask(&hub, from, LONG).is_err(), "one that left asks nothing");
        thread::scope(|s| {
            let (_peer, id) = client(&hub, Role::Cli);
            let hub = &hub;
            let answer = s.spawn(move || ask(hub, id, LONG));
            asked(hub, app);
            hub.remove(app);
            assert_eq!(answer.join().unwrap().unwrap_err().code, ErrorCode::NotAvailable);
        });
    }
}
