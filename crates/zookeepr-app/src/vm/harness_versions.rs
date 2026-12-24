//! The harness versions of one environment as its core answered last, and the updates asked for from this app (User
//! decisions 2026-12-22, "Agent versions and updates"), with what the Agents page says of each ([`Shown`]). Pure: the
//! requests are `conn::env::harnesses`'.

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::Shown as State;
use zookeepr_proto::msg::TerminalInfo;
use zookeepr_proto::update::{
    AgentUpdated, AgentVersions, HarnessVersion, RunningIn, SessionPhase, SessionUpdate, UpdateOutcome, UpdateResult,
    VersionState,
};

use crate::vm::remove::sentence;
use crate::vm::session_updates::{self, SessionUpdates};
use crate::vm::skills::{CANCEL, UPDATE, UPDATE_SESSIONS, UPDATING, WAITING};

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
    /// The open sessions Update ends and brings back; none: nothing of the harness runs.
    pub sessions: usize,
    /// The update waits for an agent that works, and can be called off.
    pub waits: bool,
    pub progress: Option<Progress>,
    pub notes: Vec<Note>,
    /// What the user runs instead of an Update.
    pub command: Option<String>,
}

impl Shown {
    /// The word beside the version: what a press does, or how far the update is.
    pub fn word(&self) -> Option<&'static str> {
        match (self.progress, &self.update_to) {
            _ if self.waits => Some(CANCEL),
            (Some(Progress::Running), _) => Some(UPDATING),
            (Some(Progress::Waiting), _) => Some(WAITING),
            (None, Some(_)) if self.sessions > 0 => Some(UPDATE_SESSIONS),
            (None, Some(_)) => Some(UPDATE),
            (None, None) => None,
        }
    }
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
    /// The running terminals when the last question was asked, and what each has told since.
    seen: Vec<Agent>,
    /// An agent took up another session since, or that of one the last answer could not bring back may be there ([`HarnessVersions::follow`]).
    moved: bool,
    /// The harness keys whose update this app asked for and that has not ended: the first one runs, since two updaters
    /// may use one package manager.
    updating: Vec<String>,
    /// How the last update of each harness ended.
    ended: Vec<UpdateResult>,
    /// The harnesses the core updates together with their sessions.
    pub sessions: SessionUpdates,
    /// The core is from before it could do that, as of the last question.
    pub older: Option<OlderCore>,
}

/// A core that updates no harness with open sessions and does not tell which would come back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OlderCore {
    /// The bar above the terminal offers `Restart core`, which brings one that does.
    pub restart: bool,
}

/// A running terminal as the versions depend on it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Agent {
    id: TerminalId,
    /// The harness it shows.
    harness: Option<String>,
    /// What its agent tells.
    state: Option<State>,
    /// How many turns ended.
    turns: u32,
    /// Which session its record holds ([`TerminalInfo::sessions`]).
    sessions: u32,
}

impl Agent {
    fn is(&self, other: &Agent) -> bool {
        self.id == other.id && self.harness == other.harness
    }

    /// Whether the session of one that was `then` may be there only since: it first tells what it does, or a turn of it
    /// ended.
    fn may_return_since(&self, then: &Agent) -> bool {
        let rests = matches!(self.state, Some(State::Idle | State::Done));
        (then.state.is_none() && self.state.is_some())
            || (rests && (self.state, self.turns) != (then.state, then.turns))
    }
}

/// The running ones of `terminals`.
fn running(terminals: &[TerminalInfo]) -> impl Iterator<Item = Agent> {
    let running = terminals.iter().filter(|info| info.running);
    running.map(|info| Agent {
        id: info.id.clone(),
        harness: info.harness.clone(),
        state: info.status.as_ref().and_then(|status| status.state),
        turns: info.status.as_ref().map_or(0, |status| status.status.completion_gen),
        sessions: info.sessions,
    })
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
        self.moved = false;
        self.seen = running(terminals).collect();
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

    /// The core's word on the harnesses it updates with their sessions: `None` when it is no news, else whether one is over.
    /// That one leaves a row as an update asked for here does.
    pub fn sessions_told(&mut self, updates: &[SessionUpdate]) -> Option<bool> {
        let over = self.sessions.told(updates)?;
        let any = !over.is_empty();
        let sessions = &self.sessions;
        self.ended.retain(|row| !sessions.holds(&row.harness));
        for one in over {
            let failed = one.phase == SessionPhase::Failed;
            let mut rows = self.answer.iter_mut().flat_map(|answer| &mut answer.harnesses);
            if let Some(known) = rows.find(|row| row.harness == one.harness)
                && !failed
            {
                // Read again; until then nothing newer is known, and nothing of it ran a moment ago.
                known.state = VersionState::Unknown;
                known.installed = one.to.clone().or_else(|| known.installed.take());
                known.running.clear();
                known.warning = None;
            }
            self.ended.retain(|row| row.harness != one.harness);
            self.ended.push(UpdateResult {
                harness: one.harness,
                name: one.name,
                outcome: if failed {
                    UpdateOutcome::Failed
                } else {
                    UpdateOutcome::Updated
                },
                from: one.from,
                to: one.to,
                error: one.error,
                log: one.log,
                ..UpdateResult::default()
            });
        }
        Some(any)
    }

    /// The link is gone, and the answers with it: an update may still run in the core, which its next rows say.
    pub fn lost(&mut self) {
        self.asking = false;
        self.again = false;
        self.outrun = false;
        self.updating.clear();
        self.sessions.lost();
    }

    /// The page opens: an update that went well is no news any more, a failed one still is.
    pub fn opened(&mut self) {
        self.ended.retain(failed);
    }

    /// How far the update of `row`'s harness is, whoever asked for it.
    pub fn progress(&self, row: &HarnessVersion) -> Option<Progress> {
        match self.updating.iter().position(|other| *other == row.harness) {
            Some(0) => Some(Progress::Running),
            _ if row.updating || self.sessions.updates(&row.harness) => Some(Progress::Running),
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
    /// going by the `terminals` there now: one that shows a harness, or one the answer names. Compared with what was seen
    /// then and never with the answer: the core also knows agents typed into a shell that no terminal's record shows, which
    /// would then look gone for ever. An agent the core could not bring back is asked about again when its session may be there
    /// ([`HarnessVersions::follow`]).
    pub fn outdated(&self, terminals: &[TerminalInfo]) -> bool {
        let Some(answer) = &self.answer else {
            return self.unpublished;
        };
        let counts = |agent: &Agent| {
            let mut named = answer.harnesses.iter().flat_map(|row| &row.running);
            agent.harness.is_some() || named.any(|at| at.terminal == agent.id)
        };
        let new = |now: Agent| counts(&now) && !self.seen.iter().any(|then| then.is(&now));
        let gone = |then: &Agent| counts(then) && !running(terminals).any(|now| now.is(then));
        self.unpublished || self.moved || running(terminals).any(new) || self.seen.iter().any(gone)
    }

    /// Takes in what the agents tell in `terminals` now: which of those the last answer names work or are blocked (whether
    /// that changed), and whether one it could not bring back may return now, or one took up another session, which the
    /// answer does not know.
    pub fn follow(&mut self, terminals: &[TerminalInfo]) -> bool {
        let mut changed = false;
        for now in running(terminals) {
            let rows = self.answer.iter_mut().flat_map(|answer| &mut answer.harnesses);
            // What an answer on its way says of it is not known.
            let mut returns = !self.asking;
            let mut empty = false;
            for at in rows.flat_map(|row| &mut row.running).filter(|at| at.terminal == now.id) {
                returns &= at.returns;
                empty |= at.empty;
                let busy = match now.state {
                    Some(state) => matches!(state, State::Working | State::Blocked),
                    None => at.busy,
                };
                changed |= std::mem::replace(&mut at.busy, busy) != busy;
            }
            if let Some(then) = self.seen.iter_mut().find(|then| then.is(&now)) {
                self.moved |= now.sessions != then.sessions || (!returns && now.may_return_since(then));
                // Whatever an agent does that nobody had written to, it may be used by now.
                self.moved |= empty && now.state != then.state;
                *then = now;
            }
        }
        changed
    }

    /// Whether Update is offered for `row`: a newer version its own updater can install, and nothing in the way.
    pub fn offers(&self, row: &HarnessVersion) -> bool {
        self.could(row) && row.running.is_empty()
    }

    /// The open sessions an update of `row` ends and brings back, when that is offered: the core can bring each back, or
    /// start anew what has none yet.
    fn offers_sessions(&self, row: &HarnessVersion) -> Option<usize> {
        let all = !row.running.is_empty() && row.running.iter().all(RunningIn::comes_back);
        (all && self.could(row)).then_some(row.running.len())
    }

    fn could(&self, row: &HarnessVersion) -> bool {
        let free = self.progress(row).is_none() && !self.sessions.holds(&row.harness);
        row.state == VersionState::Newer && row.updatable && free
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
        let sessions = self.offers_sessions(row);
        let mut shown = Shown {
            version: row.installed.as_ref().map(|installed| match newer {
                Some(latest) => format!("{installed} → {latest}"),
                None => installed.clone(),
            }),
            update_to: newer.filter(|_| self.offers(row) || sessions.is_some()).cloned(),
            sessions: sessions.unwrap_or_default(),
            waits: self.sessions.waits(&row.harness).is_some(),
            progress,
            ..Shown::default()
        };
        if progress.is_some() {
            if self.sessions.updates(&row.harness) {
                shown.notes.push(Note {
                    text: session_updates::COME_BACK.to_owned(),
                    alert: false,
                    detail: String::new(),
                });
            }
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
        if let Some(for_whom) = self.sessions.waits(&row.harness) {
            note(session_updates::waits_for(for_whom), false);
        } else if sessions.is_some() {
            note(session_updates::ends(&row.running), false);
        } else if newer.is_some() {
            match &row.manual {
                Some(manual) => {
                    note(sentence(&manual.reason), false);
                    shown.command.clone_from(&manual.command);
                }
                None if row.running.iter().any(|at| !at.comes_back()) => {
                    let text = match self.older {
                        Some(core) => session_updates::runs_in(&row.running, core.restart),
                        None => session_updates::stands_in_the_way(&row.running),
                    };
                    note(text, false)
                }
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

/// The titles of the terminals `at`, three at most.
pub fn titles<'a>(at: impl ExactSizeIterator<Item = &'a RunningIn>) -> String {
    let more = at.len().saturating_sub(NAMED);
    let named: Vec<String> = at.take(NAMED).map(|at| format!("“{}”", at.title)).collect();
    match (named.split_last(), more) {
        (Some((last, rest)), 0) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        (_, 0) => named.join(""),
        _ => format!("{} and {more} more", named.join(", ")),
    }
}

#[cfg(test)]
#[path = "harness_versions_tests.rs"]
mod tests;
