//! The harness versions of one environment as its core answered last, and the updates asked for from this app (User
//! decisions 2026-12-22, "Agent versions and updates"), with what the Agents page says of each ([`Shown`]). Pure: the
//! requests are `conn::env::harnesses`'.

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::msg::TerminalInfo;
use zookeepr_proto::update::{
    AgentUpdated, AgentVersions, HarnessVersion, RunningIn, UpdateOutcome, UpdateResult, VersionState,
};

use crate::vm::remove::sentence;

/// How many terminals a note names; more are counted.
const NAMED: usize = 3;

/// How far the update of a harness is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Asked for here, behind another one of this environment.
    Waiting,
    Running,
}

/// A line under a harness's name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub text: String,
    /// Something went wrong or needs the user.
    pub alert: bool,
    /// The updater's last lines, to look up.
    pub detail: String,
}

/// What the page says of one harness's version.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    /// `2.1.356`, or `2.1.356 → 2.1.360`.
    pub version: Option<String>,
    /// The version Update installs, when it is offered.
    pub update_to: Option<String>,
    pub progress: Option<Progress>,
    pub notes: Vec<Note>,
    /// What the user runs instead of an Update.
    pub command: Option<String>,
}

/// What the app knows of one environment's harness versions.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HarnessVersions {
    /// The core's last answer; `None` until the first one.
    pub answer: Option<AgentVersions>,
    /// Why the last request had no answer.
    pub error: Option<String>,
    /// An answer is on its way.
    pub asking: bool,
    /// Asked for again before the answer came: that one may be older than what asked.
    again: bool,
    /// An update ended, or the preference changed, before the answer came: that one may still tell what was so before.
    outrun: bool,
    /// The comparison with what is published is void, and was not asked for again yet.
    unpublished: bool,
    /// The running terminals when the last question was asked, with the harness each showed.
    seen: Vec<(TerminalId, Option<String>)>,
    /// The harness keys whose update this app asked for and that has not ended: the first one runs, since two updaters
    /// may use one package manager.
    updating: Vec<String>,
    /// How the last update of each harness ended.
    ended: Vec<UpdateResult>,
}

/// The running ones of `terminals`, with the harness each shows.
fn running(terminals: &[TerminalInfo]) -> impl Iterator<Item = (&TerminalId, Option<&str>)> {
    let running = terminals.iter().filter(|info| info.running);
    running.map(|info| (&info.id, info.harness.as_deref()))
}

/// Whether this update was not done.
fn failed(row: &UpdateResult) -> bool {
    matches!(row.outcome, UpdateOutcome::Failed | UpdateOutcome::Refused)
}

impl HarnessVersions {
    /// The versions are wanted while `terminals` are there; whether to ask the core now. While an answer is on its way,
    /// the next one follows it.
    pub fn ask(&mut self, terminals: &[TerminalInfo]) -> bool {
        self.again = self.asking;
        if self.asking {
            return false;
        }
        self.asking = true;
        self.unpublished = false;
        self.seen = running(terminals)
            .map(|(id, harness)| (id.clone(), harness.map(str::to_owned)))
            .collect();
        true
    }

    /// The answer to `agent.versions`; a failure keeps the rows of the last one. Whether to ask once more.
    pub fn answered(&mut self, answer: Result<AgentVersions, String>) -> bool {
        self.asking = false;
        let outrun = std::mem::take(&mut self.outrun);
        match answer {
            Ok(_) if outrun => {}
            Ok(answer) => (self.answer, self.error) = (Some(answer), None),
            Err(error) => self.error = Some(error),
        }
        std::mem::take(&mut self.again)
    }

    /// `[agents] check_updates` changed: nothing is known of what is published until the versions are read again.
    pub fn unpublish(&mut self) {
        self.unpublished = true;
        self.outrun = self.asking;
        for row in self.answer.iter_mut().flat_map(|answer| &mut answer.harnesses) {
            (row.latest, row.checked_ms, row.state) = (None, None, VersionState::Unknown);
        }
    }

    /// The update of `harness` is wanted; whether to ask the core now. A later one waits for its turn
    /// ([`HarnessVersions::next`]).
    pub fn update_asked(&mut self, harness: &str) -> bool {
        if self.updating.iter().any(|other| other == harness) {
            return false;
        }
        self.ended.retain(|row| row.harness != harness);
        self.updating.push(harness.to_owned());
        self.updating.len() == 1
    }

    /// The update whose turn it is.
    pub fn next(&self) -> Option<&str> {
        self.updating.first().map(String::as_str)
    }

    /// The end of the update of `harness`: its row, or why there is none. One refused for the agents that run is told by
    /// the versions' own row, which knows when they are gone. After one that went well the version is the new one, after
    /// one that left no harness behind there is none, and nothing newer is known until the versions are read again.
    pub fn update_ended(&mut self, harness: &str, answer: Result<AgentUpdated, String>) {
        self.updating.retain(|other| other != harness);
        self.outrun = self.asking;
        let row = answer.and_then(|done| {
            done.results
                .into_iter()
                .find(|row| row.harness == harness)
                .ok_or_else(|| "the core named no result".to_owned())
        });
        let mut rows = self.answer.iter_mut().flat_map(|answer| &mut answer.harnesses);
        let mut known = rows.find(|row| row.harness == harness);
        // A read during the update found it running; a refused one may have met another that still runs.
        if let (Ok(row), Some(known)) = (&row, &mut known)
            && row.outcome != UpdateOutcome::Refused
        {
            known.updating = false;
        }
        let row = match (row, known) {
            (Ok(row), Some(known)) if row.outcome == UpdateOutcome::Refused && !row.running.is_empty() => {
                known.running = row.running;
                return;
            }
            (Ok(row), Some(known))
                if matches!(row.outcome, UpdateOutcome::Updated | UpdateOutcome::Current)
                    || (row.outcome == UpdateOutcome::Failed && row.to.is_none()) =>
            {
                known.installed.clone_from(&row.to);
                known.state = VersionState::Unknown;
                known.warning = None;
                row
            }
            (Ok(row), _) => row,
            (Err(message), known) => UpdateResult {
                harness: harness.to_owned(),
                name: known.map_or(harness, |row| row.name.as_str()).to_owned(),
                outcome: UpdateOutcome::Failed,
                log: vec![message],
                ..UpdateResult::default()
            },
        };
        self.ended.retain(|other| other.harness != harness);
        self.ended.push(row);
    }

    /// The link is gone, and the answers with it: an update may still run in the core, which its next rows say.
    pub fn lost(&mut self) {
        self.asking = false;
        self.again = false;
        self.outrun = false;
        self.updating.clear();
    }

    /// The page opens: an update that went well is no news any more, a failed one still is.
    pub fn opened(&mut self) {
        self.ended.retain(failed);
    }

    /// How far the update of `row`'s harness is, whoever asked for it.
    pub fn progress(&self, row: &HarnessVersion) -> Option<Progress> {
        match self.updating.iter().position(|other| *other == row.harness) {
            Some(0) => Some(Progress::Running),
            _ if row.updating => Some(Progress::Running),
            Some(_) => Some(Progress::Waiting),
            None => None,
        }
    }

    /// Whether an update asked for here has not ended.
    pub fn updates(&self) -> bool {
        !self.updating.is_empty()
    }

    /// Whether an update runs that something else asked for (the CLI, this app before its link broke): nothing tells
    /// its end.
    pub fn updates_elsewhere(&self) -> bool {
        let mut rows = self.answer.iter().flat_map(|answer| &answer.harnesses);
        rows.any(|row| row.updating && !self.updating.contains(&row.harness))
    }

    /// Whether the versions are to be asked for again: what is published became void, or an agent started or ended since,
    /// going by the `terminals` there now: one that shows a harness, or one the answer names. Compared with what was seen then and never with the answer: the core
    /// also knows agents typed into a shell that no terminal's record shows, which would then look gone for ever.
    pub fn outdated(&self, terminals: &[TerminalInfo]) -> bool {
        let Some(answer) = &self.answer else {
            return self.unpublished;
        };
        let counts = |(id, harness): (&TerminalId, Option<&str>)| {
            let mut named = answer.harnesses.iter().flat_map(|row| &row.running);
            harness.is_some() || named.any(|at| at.terminal == *id)
        };
        let seen = || self.seen.iter().map(|(id, harness)| (id, harness.as_deref()));
        self.unpublished
            || running(terminals).any(|now| counts(now) && !seen().any(|then| then == now))
            || seen().any(|then| counts(then) && !running(terminals).any(|now| now == then))
    }

    /// Whether Update is offered for `row`: a newer version its own updater can install, and nothing in the way.
    pub fn offers(&self, row: &HarnessVersion) -> bool {
        row.state == VersionState::Newer && row.updatable && row.running.is_empty() && self.progress(row).is_none()
    }

    /// The harness keys `Update agents` covers.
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

    /// The updates that were not done, until the next one is asked for.
    pub fn failures(&self) -> impl Iterator<Item = &UpdateResult> {
        self.ended.iter().filter(|row| failed(row))
    }

    /// What `row` says of its harness, without how its last update ended.
    fn known(&self, row: &HarnessVersion) -> Shown {
        let newer = row.latest.as_ref().filter(|_| row.state == VersionState::Newer);
        let progress = self.progress(row);
        let mut shown = Shown {
            version: row.installed.as_ref().map(|installed| match newer {
                Some(latest) => format!("{installed} → {latest}"),
                None => installed.clone(),
            }),
            update_to: newer.filter(|_| self.offers(row)).cloned(),
            progress,
            ..Shown::default()
        };
        if progress.is_some() {
            return shown;
        }
        let mut note = |text: String, alert| {
            shown.notes.push(Note {
                text,
                alert,
                detail: String::new(),
            });
        };
        if let Some(warning) = &row.warning {
            note(sentence(warning), true);
        }
        if newer.is_some() {
            match &row.manual {
                Some(manual) => {
                    note(sentence(&manual.reason), false);
                    shown.command.clone_from(&manual.command);
                }
                None if !row.running.is_empty() => note(runs_in(&row.running), false),
                None => {}
            }
        }
        shown
    }

    /// What the page says of `harness`; `None` while nothing is known. How its update failed is said also of one that is
    /// no longer there.
    pub fn shown(&self, harness: &str) -> Option<Shown> {
        let mut rows = self.answer.iter().flat_map(|answer| &answer.harnesses);
        let row = rows.find(|row| row.harness == harness);
        let mut shown = row.map(|row| self.known(row)).unwrap_or_default();
        if shown.progress.is_some() {
            return Some(shown);
        }
        match self.ended(harness) {
            Some(end) if end.outcome == UpdateOutcome::Updated => {
                if let Some(from) = &end.from {
                    shown.notes.push(Note {
                        text: format!("Updated from {from}."),
                        alert: false,
                        detail: String::new(),
                    });
                }
            }
            // Updated by hand since, its failure is no news.
            Some(end) if failed(end) && row.is_none_or(|row| row.state != VersionState::Current) => {
                let log = end.log.join("\n");
                let (why, detail) = match &end.error {
                    Some(error) => (error.message.clone(), log),
                    None => (log, String::new()),
                };
                shown.notes.push(Note {
                    text: format!("Not updated: {}", sentence(&why)),
                    alert: true,
                    detail,
                });
            }
            _ => {}
        }
        Some(shown).filter(|shown| *shown != Shown::default())
    }
}

/// Why there is no Update while agents run in `at`.
fn runs_in(at: &[RunningIn]) -> String {
    let named: Vec<String> = at.iter().take(NAMED).map(|at| format!("“{}”", at.title)).collect();
    let more = at.len().saturating_sub(NAMED);
    let names = match (named.split_last(), more) {
        (Some((last, rest)), 0) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        (_, 0) => named.join(""),
        _ => format!("{} and {more} more", named.join(", ")),
    };
    let them = if at.len() == 1 { "it" } else { "them" };
    format!("Runs in {names}. Quit {them} there to update.")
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

    /// An updater that fails after it removed its harness: nothing is left to update, also while others still wait for
    /// theirs and the versions are not read again. One that left the old version can be tried again.
    #[test]
    fn a_harness_its_failed_updater_removed_is_not_offered() {
        let row = |key: &str| {
            json!({"harness": key, "name": key, "installed": "1.0", "latest": "1.1", "state": "newer",
                   "updatable": true})
        };
        for (left, offered, version) in [
            (None, &["omp"][..], None),
            (Some("1.0"), &["pi", "omp"], Some("1.0 → 1.1")),
        ] {
            let mut store = store(json!([row("pi"), row("omp"), row("codex")]));
            assert!(store.update_asked("pi") && !store.update_asked("codex"));
            let done =
                json!({"results": [{"harness": "pi", "name": "Pi", "outcome": "failed", "from": "1.0", "to": left}]});
            store.update_ended("pi", serde_json::from_value(done).map_err(|err| err.to_string()));
            assert_eq!(store.next(), Some("codex"), "no versions are read before it ends");
            assert_eq!(store.offered(), offered);
            assert_eq!(store.shown("pi").unwrap().version.as_deref(), version);
        }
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
        assert!(store.ask(&[]));
        assert!(!store.answered(Err("no".to_owned())));
        assert_eq!((store.asking, store.error.as_deref()), (false, Some("no")));
        assert_eq!(store.answer.as_ref().unwrap().harnesses.len(), 1);
        store.answered(Ok(AgentVersions::default()));
        assert_eq!(store.error, None);
    }

    /// One harness's row, what is told of it, and the notes' texts.
    fn shown(store: &HarnessVersions) -> (Shown, Vec<String>) {
        let shown = store.shown("claude").unwrap_or_default();
        let notes = shown.notes.iter().map(|note| note.text.clone()).collect();
        (shown, notes)
    }

    fn one(change: Value) -> HarnessVersions {
        let mut row = json!({"harness": "claude", "name": "Claude Code", "installed": "2.1.356", "latest": "2.1.360",
                             "state": "newer", "updatable": true});
        row.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        store(json!([row]))
    }

    #[test]
    fn a_row_says_the_newest_version_only_when_it_differs() {
        let (newer, notes) = shown(&one(json!({})));
        assert_eq!(newer.version.as_deref(), Some("2.1.356 → 2.1.360"));
        assert_eq!((newer.update_to.as_deref(), notes.len()), (Some("2.1.360"), 0));
        let (current, _) = shown(&one(json!({"state": "current", "installed": "2.1.360"})));
        assert_eq!((current.version.as_deref(), current.update_to), (Some("2.1.360"), None));
        // The check is off, or the publisher never answered.
        let (alone, _) = shown(&one(json!({"state": "unknown", "latest": null})));
        assert_eq!((alone.version.as_deref(), alone.update_to), (Some("2.1.356"), None));
        // Nothing known, nothing said: no version, no such row, no answer yet.
        assert_eq!(
            one(json!({"state": "unknown", "installed": null, "latest": null})).shown("claude"),
            None
        );
        assert_eq!(one(json!({})).shown("pi"), None);
        assert_eq!(HarnessVersions::default().shown("claude"), None);
    }

    #[test]
    fn a_row_says_why_it_offers_no_update() {
        let runs = |titles: &[&str]| -> String {
            let at: Vec<Value> = titles
                .iter()
                .map(|title| json!({"terminal": "t_1", "title": title}))
                .collect();
            let (row, notes) = shown(&one(json!({"running": at})));
            assert_eq!((row.update_to, row.command), (None, None));
            notes.join("|")
        };
        assert_eq!(runs(&["fix login"]), "Runs in “fix login”. Quit it there to update.");
        assert_eq!(runs(&["a", "b"]), "Runs in “a” and “b”. Quit them there to update.");
        assert_eq!(
            runs(&["a", "b", "c"]),
            "Runs in “a”, “b” and “c”. Quit them there to update."
        );
        assert_eq!(
            runs(&["a", "b", "c", "d", "e"]),
            "Runs in “a”, “b”, “c” and 2 more. Quit them there to update."
        );
        // Without a newer version neither the agents nor the installer matter.
        let managed = json!({"reason": "installed with npm for all users", "command": "sudo npm install -g x@latest"});
        let current = json!({"state": "current", "updatable": false, "manual": managed,
                             "running": [{"terminal": "t_1", "title": "x"}]});
        let (row, notes) = shown(&one(current));
        assert_eq!((row.command, notes.len()), (None, 0));
        let (row, notes) = shown(&one(json!({"updatable": false, "manual": managed})));
        assert_eq!(notes, ["Installed with npm for all users."]);
        assert_eq!(row.command.as_deref(), Some("sudo npm install -g x@latest"));
        assert_eq!(row.update_to, None);
        let (row, notes) = shown(&one(json!({"state": "current", "warning": "it is too old"})));
        assert_eq!((notes, row.notes[0].alert), (vec!["It is too old.".to_owned()], true));
    }

    #[test]
    fn a_row_says_how_its_update_goes_and_ended() {
        let mut store = one(json!({"warning": "it is too old"}));
        assert!(store.update_asked("claude"));
        let (row, notes) = shown(&store);
        assert_eq!(
            (row.progress, row.update_to, notes.len()),
            (Some(Progress::Running), None, 0)
        );
        assert!(store.updates());

        let end = |change: Value| -> Result<AgentUpdated, String> {
            let mut row = json!({"harness": "claude", "name": "Claude Code"});
            row.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
            Ok(serde_json::from_value(json!({"results": [row]})).unwrap())
        };
        let mut store = one(json!({}));
        let failed = json!({"outcome": "failed", "to": "2.1.356",
                            "error": {"code": "update_failed", "message": "the updater ended"},
                            "log": ["one", "two"]});
        store.update_asked("claude");
        store.update_ended("claude", end(failed));
        assert!(!store.updates());
        let (row, notes) = shown(&store);
        assert_eq!(notes, ["Not updated: The updater ended."]);
        assert_eq!((row.notes[0].alert, row.notes[0].detail.as_str()), (true, "one\ntwo"));
        assert!(row.update_to.is_some(), "it can be tried again");
        // Kept for the next look at the page, until the harness is current all the same.
        store.opened();
        assert_eq!(shown(&store).1.len(), 1);
        let current = json!([{"harness": "claude", "name": "Claude Code", "state": "current"}]);
        store.answered(Ok(serde_json::from_value(json!({"harnesses": current})).unwrap()));
        assert_eq!(store.shown("claude"), None);

        // Without an answer there is only the reason.
        let mut store = one(json!({}));
        store.update_ended("claude", Err("the link ended".to_owned()));
        let (row, notes) = shown(&store);
        assert_eq!(notes, ["Not updated: The link ended."]);
        assert_eq!(row.notes[0].detail, "");

        // Refused for running agents: their note is the versions' own, gone with them.
        let mut store = one(json!({}));
        let running = json!([{"terminal": "t_1", "title": "api"}]);
        let refused = json!({"outcome": "refused", "running": running, "error": {"code": "busy", "message": "runs"}});
        store.update_ended("claude", end(refused));
        assert_eq!(shown(&store).1, ["Runs in “api”. Quit it there to update."]);
        assert!(store.ended("claude").is_none() && store.offered().is_empty());
        // Refused for anything else.
        let mut store = one(json!({}));
        store.update_ended(
            "claude",
            end(json!({"outcome": "refused", "error": {"code": "busy", "message": "busy"}})),
        );
        assert_eq!(shown(&store).1, ["Not updated: Busy."]);

        // Done: said until the page opens again.
        let mut store = one(json!({"state": "current"}));
        store.update_ended("claude", end(json!({"outcome": "updated", "from": "2.1.355"})));
        let (row, notes) = shown(&store);
        assert_eq!(
            (notes, row.notes[0].alert),
            (vec!["Updated from 2.1.355.".to_owned()], false)
        );
        store.opened();
        assert_eq!(shown(&store).1.len(), 0);
    }

    /// Until the versions are read again, the row is the new version's: another click would run the updater once more.
    #[test]
    fn an_update_that_went_well_is_not_offered_again() {
        let done = |outcome: &str| -> Result<AgentUpdated, String> {
            let row = json!({"harness": "claude", "name": "Claude Code", "outcome": outcome, "from": "2.1.356",
                             "to": "2.1.360"});
            Ok(serde_json::from_value(json!({"results": [row]})).unwrap())
        };
        for outcome in ["updated", "current"] {
            let mut store = one(json!({"warning": "it is too old"}));
            let before = store.answer.clone().unwrap();
            store.update_asked("claude");
            // A question from before its end, whose answer comes after it and tells the old version.
            assert!(store.ask(&[]));
            store.update_ended("claude", done(outcome));
            assert!(!store.ask(&[]));
            for _ in 0..2 {
                let (row, notes) = shown(&store);
                assert_eq!(
                    (row.version.as_deref(), row.update_to, row.progress),
                    (Some("2.1.360"), None, None)
                );
                assert!(store.offered().is_empty() && !notes.contains(&"It is too old.".to_owned()));
                store.answered(Ok(before.clone()));
            }
            // The next answer counts again.
            assert_eq!(store.offered(), ["claude"]);
        }
    }

    #[test]
    fn a_failure_outlives_its_harness() {
        let mut store = one(json!({}));
        store.update_asked("claude");
        store.update_ended("claude", Err("no space left".to_owned()));
        store.answered(Ok(AgentVersions::default()));
        store.opened();
        assert_eq!(shown(&store).1, ["Not updated: No space left."]);
    }

    #[test]
    fn updates_take_turns() {
        let row = |key: &str, updating| json!({"harness": key, "name": key, "updating": updating});
        let mut store = store(json!([row("a", false), row("b", false), row("c", true)]));
        assert!(store.updates_elsewhere(), "c was not asked for here");
        assert!(store.update_asked("a"));
        assert!(
            !store.update_asked("b") && !store.update_asked("a"),
            "b waits, a is asked once"
        );
        let progress =
            |store: &HarnessVersions| ["a", "b", "c"].map(|key| store.shown(key).and_then(|row| row.progress));
        use Progress::{Running, Waiting};
        assert_eq!(progress(&store), [Some(Running), Some(Waiting), Some(Running)]);
        store.update_ended("a", Err("no".to_owned()));
        assert_eq!(store.next(), Some("b"));
        assert_eq!(progress(&store)[1], Some(Running));
        store.update_ended("b", Err("no".to_owned()));
        assert_eq!(store.next(), None);
        store.update_asked("c");
        assert!(!store.updates_elsewhere());
    }

    /// The versions are read after the last update only, so a row read during its own must not say `Updating…` till then.
    #[test]
    fn a_row_read_during_its_update_is_done_with_it() {
        let row = |key: &str| json!({"harness": key, "name": key, "installed": "1.0", "updating": key == "a"});
        for (outcome, progress) in [
            ("updated", None),
            ("failed", None),
            // Something else updates it.
            ("refused", Some(Progress::Running)),
        ] {
            let mut store = store(json!([row("a"), row("b")]));
            store.update_asked("a");
            store.update_asked("b");
            let done = json!({"results": [{"harness": "a", "name": "a", "outcome": outcome, "to": "1.1"}]});
            store.update_ended("a", Ok(serde_json::from_value(done).unwrap()));
            assert_eq!(store.shown("a").and_then(|shown| shown.progress), progress, "{outcome}");
            assert_eq!(store.updates_elsewhere(), progress.is_some());
        }
    }

    #[test]
    fn a_question_during_an_answer_follows_it() {
        let mut store = HarnessVersions::default();
        assert!(store.ask(&[]));
        assert!(!store.answered(Ok(AgentVersions::default())));
        assert!(store.ask(&[]) && !store.ask(&[]));
        assert!(store.answered(Ok(AgentVersions::default())), "once more");
        assert!(store.ask(&[]) && !store.answered(Ok(AgentVersions::default())));
        assert!(store.ask(&[]) && !store.ask(&[]));
        store.lost();
        assert!(
            store.ask(&[]) && !store.answered(Ok(AgentVersions::default())),
            "a new link"
        );
    }
}
