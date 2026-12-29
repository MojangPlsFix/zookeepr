//! `setup.*` and `skill.*`: their params, decoded into what the setup thread performs (`ipc/server/setup.rs`).

use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::msg::Request;
use zookeepr_proto::setup::{Answer, SetupAnswer, SetupInstall, SetupRemove};
use zookeepr_proto::skill::{SkillParams, SkillTarget};

use super::{Action, known, send};
use crate::agent::harness::{self, Harness, Mark};
use crate::skill::Op as SkillOp;

/// A `setup.*` request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupOp {
    Status,
    /// These harnesses, or every one found without a complete setup.
    Install(Option<Vec<Harness>>),
    /// Also of a harness that is no longer supported.
    Remove(Mark),
    Answer(Answer),
}

fn setup(req: &Request, op: Result<SetupOp, ErrorBody>) -> Action {
    match op {
        Ok(op) => Action::Setup { id: req.id, op },
        Err(err) => send(req.id, Err(err)),
    }
}

pub fn install(req: &Request) -> Action {
    let only = req.params::<SetupInstall>().and_then(|params| {
        let named = params
            .harnesses
            .map(|keys| keys.iter().map(|key| Harness::named(key)).collect());
        named.transpose()
    });
    setup(req, only.map(SetupOp::Install))
}

pub fn remove(req: &Request) -> Action {
    let one = req.params::<SetupRemove>().and_then(|params| {
        let key = &params.harness;
        harness::mark(key).ok_or_else(|| ErrorBody::bad_request(format!("unknown harness {key}")))
    });
    setup(req, one.map(SetupOp::Remove))
}

pub fn answer(req: &Request) -> Action {
    let answer = req.params::<SetupAnswer>().and_then(known::setup_answer);
    setup(req, answer.map(|params| SetupOp::Answer(params.answer)))
}

/// A `skill.install|remove` request: its target, or both when omitted; any other target is a `bad_request`.
pub fn skill(req: &Request, op: fn(Option<SkillTarget>) -> SkillOp) -> Action {
    match req.params::<SkillParams>().and_then(known::skill) {
        Ok(params) => Action::Skill {
            id: req.id,
            op: op(params.target),
        },
        Err(err) => send(req.id, Err(err)),
    }
}
