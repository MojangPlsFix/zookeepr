//! The harness versions of one environment as its core answered last, and the updates asked for from this app (User
//! decisions 2026-12-22, "Agent versions and updates"). Pure: the requests are `conn::env::harnesses`'.

use zookeepr_proto::update::{AgentUpdated, AgentVersions, HarnessVersion, UpdateOutcome, UpdateResult, VersionState};

/// What the app knows of one environment's harness versions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HarnessVersions {
    /// The core's last answer; `None` until the first one.
    pub answer: Option<AgentVersions>,
    /// Why the last request had no answer.
    pub error: Option<String>,
    /// An answer is on its way.
    pub asking: bool,
    /// The harness keys whose update this app asked for and that has not ended.
    updating: Vec<String>,
    /// How the last update of each harness ended.
    ended: Vec<UpdateResult>,
}

impl HarnessVersions {
    pub fn asked(&mut self) {
        self.asking = true;
    }

    /// The answer to `agent.versions`; a failure keeps the rows of the last one.
    pub fn answered(&mut self, answer: Result<AgentVersions, String>) {
        self.asking = false;
        match answer {
            Ok(answer) => (self.answer, self.error) = (Some(answer), None),
            Err(error) => self.error = Some(error),
        }
    }

    pub fn update_asked(&mut self, harness: &str) {
        self.ended.retain(|row| row.harness != harness);
        self.updating.push(harness.to_owned());
    }

    /// The end of the update of `harness`: its row, or why there is none.
    pub fn update_ended(&mut self, harness: &str, answer: Result<AgentUpdated, String>) {
        self.updating.retain(|other| other != harness);
        let row = answer.and_then(|done| {
            done.results
                .into_iter()
                .find(|row| row.harness == harness)
                .ok_or_else(|| "the core named no result".to_owned())
        });
        let mut rows = self.answer.iter().flat_map(|answer| &answer.harnesses);
        let known = rows.find(|row| row.harness == harness);
        let row = row.unwrap_or_else(|message| UpdateResult {
            harness: harness.to_owned(),
            name: known.map_or(harness, |row| row.name.as_str()).to_owned(),
            outcome: UpdateOutcome::Failed,
            log: vec![message],
            ..UpdateResult::default()
        });
        self.ended.retain(|other| other.harness != harness);
        self.ended.push(row);
    }

    /// The link is gone, and the answers with it: an update may still run in the core, which its next rows say.
    pub fn lost(&mut self) {
        self.asking = false;
        self.updating.clear();
    }

    /// Whether an update of `row`'s harness runs, whoever asked for it.
    pub fn is_updating(&self, row: &HarnessVersion) -> bool {
        row.updating || self.updating.contains(&row.harness)
    }

    /// Whether Update is offered for `row`: a newer version its own updater can install, and nothing in the way.
    pub fn offers(&self, row: &HarnessVersion) -> bool {
        row.state == VersionState::Newer && row.updatable && row.running.is_empty() && !self.is_updating(row)
    }

    /// The harness keys Update all covers.
    pub fn offered(&self) -> Vec<String> {
        let rows = self.answer.iter().flat_map(|answer| &answer.harnesses);
        rows.filter(|row| self.offers(row))
            .map(|row| row.harness.clone())
            .collect()
    }

    /// How the last update of `harness` ended, until the next one is asked for.
    pub fn ended(&self, harness: &str) -> Option<&UpdateResult> {
        self.ended.iter().find(|row| row.harness == harness)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn store(rows: Value) -> HarnessVersions {
        let mut store = HarnessVersions::default();
        store.answered(Ok(
            serde_json::from_value(json!({"harnesses": rows, "check": true})).unwrap()
        ));
        store
    }

    #[test]
    fn update_is_offered_only_when_it_can_succeed() {
        let row = |key: &str, change: Value| {
            let mut row = json!({"harness": key, "name": key, "state": "newer", "updatable": true});
            row.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
            row
        };
        let mut store = store(json!([
            row("free", json!({})),
            row("current", json!({"state": "current"})),
            row("future", json!({"state": "zz_future"})),
            row("managed", json!({"updatable": false})),
            row("runs", json!({"running": [{"terminal": "t_1", "title": "x"}]})),
            row("elsewhere", json!({"updating": true})),
            row("second", json!({})),
        ]));
        assert_eq!(store.offered(), ["free", "second"]);
        store.update_asked("free");
        assert_eq!(store.offered(), ["second"], "asked for once");
        // The end of one says nothing about another.
        store.update_asked("second");
        store.update_ended("second", Err("no".to_owned()));
        assert_eq!(store.offered(), ["second"]);
        store.lost();
        assert_eq!(store.offered(), ["free", "second"]);
    }

    #[test]
    fn an_update_keeps_its_end_until_the_next_one() {
        let mut store = store(json!([{"harness": "x", "name": "X"}, {"harness": "pi", "name": "Pi"}]));
        store.update_asked("pi");
        assert!(store.ended("pi").is_none());
        let done = json!({"results": [{"harness": "pi", "name": "Pi", "outcome": "updated", "to": "1.2.0"}]});
        store.update_ended("pi", Ok(serde_json::from_value(done).unwrap()));
        let to = |store: &HarnessVersions| store.ended("pi").map(|row| (row.outcome, row.to.clone()));
        assert_eq!(to(&store), Some((UpdateOutcome::Updated, Some("1.2.0".to_owned()))));
        store.update_asked("pi");
        assert_eq!(to(&store), None);
        // Without a row of its own, an answer is a failure that says why.
        for (answer, why) in [
            (Err("busy".to_owned()), "busy"),
            (Ok(AgentUpdated::default()), "the core named no result"),
        ] {
            store.update_ended("pi", answer);
            let row = store.ended("pi").unwrap();
            assert_eq!((row.outcome, row.log.join("")), (UpdateOutcome::Failed, why.to_owned()));
            assert_eq!(row.name, "Pi");
        }
    }

    #[test]
    fn a_failed_question_keeps_the_last_rows() {
        let mut store = store(json!([{"harness": "pi", "name": "Pi"}]));
        store.asked();
        store.answered(Err("no".to_owned()));
        assert_eq!((store.asking, store.error.as_deref()), (false, Some("no")));
        assert_eq!(store.answer.as_ref().unwrap().harnesses.len(), 1);
        store.answered(Ok(AgentVersions::default()));
        assert_eq!(store.error, None);
    }
}
