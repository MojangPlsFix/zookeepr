//! The requests about the agents' setup (User decisions 2026-12-22): `setup.*`, or `skill.*` to a core that has only
//! the skill (alpha 2), whose answers take the same form ([`skill_rows`]).

use serde_json::{Value, json};
use zookeepr_proto::json::Json as _;
use zookeepr_proto::setup::{
    Answer, SETUP_ANSWER, SETUP_INSTALL, SETUP_REMOVE, SETUP_STATUS, SetupAnswer, SetupInstall, SetupRemove,
    SetupStatus,
};
use zookeepr_proto::skill::{SKILL_INSTALL, SKILL_REMOVE, SKILL_STATUS, SkillParams, SkillStatus};

use super::{EnvConn, Listing, Pending, Update, params};
use crate::vm::conn_state::Phase;
use crate::vm::setup::{Known, SetupCall, skill_rows, skill_target};

/// `call` as a core with `setup.*` takes it.
fn setup_request(call: &SetupCall) -> (&'static str, Value) {
    match call {
        SetupCall::Status => (SETUP_STATUS, json!({})),
        SetupCall::Install(harnesses) => {
            let harnesses = harnesses.clone();
            (SETUP_INSTALL, params(SetupInstall { harnesses }))
        }
        SetupCall::Remove(harness) => {
            let harness = harness.clone();
            (SETUP_REMOVE, params(SetupRemove { harness }))
        }
        SetupCall::Answer { choose } => {
            let answer = if *choose { Answer::Choose } else { Answer::NotNow };
            (SETUP_ANSWER, params(SetupAnswer { answer }))
        }
    }
}

/// `call` as an alpha 2 core takes it; it has no offers, and installs one skill root at a time.
fn skill_request(call: &SetupCall) -> Option<(&'static str, Value)> {
    let on = |key: &str| {
        let target = Some(skill_target(key)?);
        Some(params(SkillParams { target }))
    };
    match call {
        SetupCall::Status => Some((SKILL_STATUS, json!({}))),
        SetupCall::Install(Some(keys)) => match keys.as_slice() {
            [key] => Some((SKILL_INSTALL, on(key)?)),
            _ => None,
        },
        SetupCall::Remove(key) => Some((SKILL_REMOVE, on(key)?)),
        SetupCall::Install(None) | SetupCall::Answer { .. } => None,
    }
}

/// Whether `call` answers what is offered.
fn takes_offer(call: &SetupCall) -> bool {
    !matches!(call, SetupCall::Status | SetupCall::Remove(_))
}

/// The offer in `status` is taken now, not when the core says so: it is never made twice.
fn take_offer(status: &mut SetupStatus) {
    status.answered = true;
    status.harnesses.iter_mut().for_each(|row| row.offer = false);
}

impl EnvConn {
    /// Whether the core has `setup.*`; an older one knows only the skill.
    pub fn sets_up(&self) -> bool {
        self.has_feature(SETUP_STATUS)
    }

    /// What the core told of its agents' setup on this connection. One of another protocol cannot tell.
    pub fn setup(&self) -> Known<'_> {
        match &self.setup {
            _ if matches!(self.state.phase(), Phase::Refused { .. }) => Known::Failed,
            _ if self.welcome.is_some() && !self.sets_up() => Known::SkillOnly,
            Some(Ok(status)) => Known::Status(status),
            Some(Err(_)) => Known::Failed,
            None => Known::Nothing,
        }
    }

    /// Sends `call`; its answer comes as [`Update::Setup`]. False (nothing sent) without a live connection, or when an
    /// older core has nothing like it.
    pub fn request_setup(&mut self, call: SetupCall) -> bool {
        let request = if self.sets_up() {
            Some(setup_request(&call))
        } else {
            skill_request(&call)
        };
        let Some((method, params)) = request else { return false };
        let answers = takes_offer(&call);
        let sent = self.live_request(method, params, Pending::Setup(call));
        if sent
            && answers
            && let Some(Ok(status)) = &mut self.setup
        {
            take_offer(status);
        }
        sent
    }

    /// Reads what is set up, for what the app offers. An older core has nothing to offer.
    pub fn read_setup(&mut self) {
        if self.sets_up() {
            self.request_setup(SetupCall::Status);
        }
    }

    /// `call`, sent as request `id`, was answered with `reply`, or refused.
    pub(super) fn setup_answered(&mut self, id: u64, call: SetupCall, reply: Result<Value, String>) -> Vec<Update> {
        let void = id < self.setup_from;
        let result = reply.and_then(|value| {
            if self.sets_up() {
                SetupStatus::from_json(value)
            } else {
                SkillStatus::from_json(value).map(|status| skill_rows(&status))
            }
            .map_err(|err| format!("the core's answer cannot be read: {err}"))
        });
        match &result {
            _ if void => {}
            Ok(status) => {
                let mut status = status.clone();
                // An answer still on its way was sent after this was asked: the core did not know it yet.
                if self
                    .pending
                    .values()
                    .any(|p| matches!(p, Pending::Setup(call) if takes_offer(call)))
                {
                    take_offer(&mut status);
                }
                self.setup = Some(Ok(status));
            }
            // What was read before stays.
            Err(why) if call == SetupCall::Status && self.setup.is_none() => self.setup = Some(Err(why.clone())),
            _ => {}
        }
        // It looked for the harnesses with the login shell's `PATH` for this, which its first list may be older than.
        if self.sets_up() && self.listing == Listing::Early {
            let from = self.next_id;
            if self.core_status() {
                self.listing = Listing::Asked(from);
            }
        }
        vec![Update::Setup { call, result, void }]
    }
}

#[cfg(test)]
#[path = "setup_tests.rs"]
mod tests;
