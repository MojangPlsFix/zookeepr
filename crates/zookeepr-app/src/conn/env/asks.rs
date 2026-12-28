//! What a terminal of this environment asks of the app (`app.asked`), and the app's answer.

use serde_json::{Value, json};
use zookeepr_proto::app_ask::{APP_ANSWER, AppAnswer, AppAsked, AppOp};
use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::msg::FocusRequested;

use super::{EnvConn, Pending, Update};
use crate::vm::app_asks;

impl EnvConn {
    /// A core of this computer gets what it asks for. One behind SSH never does, whatever it calls itself: it is to learn
    /// nothing about the user's other machines (AC-SSH-74). To show a file or the changes of its own is answered `{}`
    /// whatever he does, and so is a `--focus`, at once: what becomes of it is decided afterwards, as for the event,
    /// since even that says when he types.
    pub(super) fn app_asked(&mut self, asked: AppAsked) -> Vec<Update> {
        if self.on_server()
            && let AppOp::Show(target) = &asked.op
        {
            let target = target.clone();
            self.answer(self.link_no, asked.ask, Ok(json!({})));
            return vec![Update::FocusRequested(FocusRequested {
                env: self.spec.id.clone(),
                project: target.project,
                worktree: target.worktree,
                terminal: target.terminal,
            })];
        }
        let own = matches!(asked.op, AppOp::FileOpen { .. } | AppOp::ChangesOpen { .. });
        let refused = if self.on_server() && !own {
            app_asks::for_a_server()
        } else if asked.op == AppOp::Unknown {
            app_asks::unknown()
        } else {
            return vec![Update::Asked(asked)];
        };
        self.answer(self.link_no, asked.ask, Err(refused));
        Vec::new()
    }

    /// Answers question `ask`, which came over link `link`; one that ended took it along.
    pub fn answer(&mut self, link: u64, ask: u64, result: Result<Value, ErrorBody>) {
        if link == self.link_no {
            let answer = serde_json::to_value(AppAnswer::new(ask, result)).unwrap_or_default();
            self.request(APP_ANSWER, answer, Pending::Fire(APP_ANSWER));
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use zookeepr_proto::error::ErrorCode;
    use zookeepr_proto::msg::{DaemonMsg, Event, EventBody};

    use super::super::Item;
    use super::super::tests::{last_request, live, sent};
    use super::*;

    fn asked(ask: u64, op: AppOp) -> (AppAsked, Item) {
        let asked = AppAsked { ask, by: None, op };
        let body = EventBody::AppAsked(asked.clone());
        (asked, Item::Msg(DaemonMsg::Event(Event { seq: 1, body })))
    }

    /// AC-SSH-74: whose core it is says the connection. That a server's calls itself `native` gets it nothing.
    #[test]
    fn a_question_of_a_server_is_refused_by_its_link() {
        let list = || asked(7, AppOp::EnvList);
        let (mut c, rx, link) = live();
        for here in ["native", "wsl:Ubuntu"] {
            c.spec.id = here.to_owned();
            assert_eq!(
                c.receive(link, list().1, 2, 2, |_| false),
                [Update::Asked(list().0)],
                "{here}"
            );
            assert!(sent(&rx).is_empty(), "the root answers");
        }
        for there in ["ssh:build", "future:x"] {
            c.spec.id = there.to_owned();
            assert_eq!(c.receive(link, list().1, 2, 2, |_| false), []);
            let answer = last_request(&rx);
            assert_eq!((answer.m.as_str(), &answer.p["ask"]), (APP_ANSWER, &json!(7)));
            assert_eq!(answer.p["err"]["code"], "not_available", "{there}");
        }
    }

    #[test]
    fn a_question_of_a_newer_build_is_answered_too() {
        let (mut c, rx, link) = live();
        assert_eq!(c.receive(link, asked(8, AppOp::Unknown).1, 2, 2, |_| false), []);
        assert_eq!(last_request(&rx).p["err"]["code"], "not_available");
    }

    /// The number of a question means something on its own link only.
    #[test]
    fn an_answer_goes_over_the_link_that_asked() {
        let (mut c, rx, link) = live();
        c.answer(link + 1, 9, Err(ErrorBody::new(ErrorCode::Busy, "x")));
        assert!(sent(&rx).is_empty());
        c.answer(link, 9, Ok(json!([1])));
        assert_eq!(last_request(&rx).p, json!({"ask": 9, "ok": [1]}));
    }
}
