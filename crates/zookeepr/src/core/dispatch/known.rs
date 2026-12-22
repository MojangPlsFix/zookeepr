//! Params whose enum this build does not know are a `bad_request`: acting on a guess could do something else than
//! asked, or nothing while answering success.

use zookeepr_proto::agent::{AgentList, AgentWait, Until};
use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::model::Shown;
use zookeepr_proto::setup::{Answer, SetupAnswer};
use zookeepr_proto::skill::{SkillParams, SkillTarget};
use zookeepr_proto::usage::{Provider, UsageRefresh};

fn check<P>(params: P, unknown: bool, what: &str) -> Result<P, ErrorBody> {
    if unknown {
        Err(ErrorBody::bad_request(format!("unknown {what}")))
    } else {
        Ok(params)
    }
}

pub fn agent_list(params: AgentList) -> Result<AgentList, ErrorBody> {
    let unknown = params.state == Some(Shown::Unknown);
    check(params, unknown, "agent state")
}

pub fn agent_wait(params: AgentWait) -> Result<AgentWait, ErrorBody> {
    let unknown = params.until == Until::Unknown;
    check(params, unknown, "`until` mode")
}

pub fn skill(params: SkillParams) -> Result<SkillParams, ErrorBody> {
    let unknown = params.target == Some(SkillTarget::Unknown);
    check(params, unknown, "skill target")
}

pub fn setup_answer(params: SetupAnswer) -> Result<SetupAnswer, ErrorBody> {
    let unknown = params.answer == Answer::Unknown;
    check(params, unknown, "setup answer")
}

pub fn usage_refresh(params: UsageRefresh) -> Result<UsageRefresh, ErrorBody> {
    let unknown = params.provider == Some(Provider::Unknown);
    check(params, unknown, "usage provider")
}

#[cfg(test)]
mod tests {
    use serde::de::DeserializeOwned;
    use serde_json::{Value, json};
    use zookeepr_proto::error::ErrorCode;

    use super::*;

    fn decide<P: DeserializeOwned>(check: fn(P) -> Result<P, ErrorBody>, params: Value) -> Result<(), ErrorCode> {
        let params = serde_json::from_value(params).expect("params decode");
        check(params).map(|_| ()).map_err(|err| err.code)
    }

    #[test]
    fn a_value_this_build_does_not_know_is_a_bad_request() {
        let bad = Err(ErrorCode::BadRequest);
        assert_eq!(decide(agent_list, json!({"state": "zz_future"})), bad);
        assert_eq!(decide(agent_list, json!({"state": "idle"})), Ok(()));
        assert_eq!(decide(agent_list, json!({})), Ok(()));
        assert_eq!(decide(agent_wait, json!({"ids": [], "until": "zz_future"})), bad);
        assert_eq!(decide(agent_wait, json!({"ids": [], "until": "turn-end"})), Ok(()));
        assert_eq!(decide(skill, json!({"target": "zz_future"})), bad);
        assert_eq!(decide(skill, json!({"target": "agents"})), Ok(()));
        assert_eq!(decide(setup_answer, json!({"answer": "zz_future"})), bad);
        assert_eq!(decide(setup_answer, json!({"answer": "not_now"})), Ok(()));
        assert_eq!(decide(usage_refresh, json!({"provider": "zz_future"})), bad);
        assert_eq!(decide(usage_refresh, json!({"provider": "codex"})), Ok(()));
    }
}
