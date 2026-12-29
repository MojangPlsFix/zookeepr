//! The setup of an agent (User decisions 2026-12-22, PLAN §Agent setup): the skill ([`crate::skill`]: the agent can run
//! zookeepr commands) and the session hook ([`super::hooks`]: an agent typed by hand comes back after a restart) of one
//! harness, with one status and one action. Nothing is written before the user agreed: what they chose is the
//! environment's [`Record`], and only what it says is set up follows the running build at the core's start. Harnesses
//! that read the same skill root (all but Claude Code) share its file: it goes with the last of them. Pure: [`sys`]
//! reads and writes.
//!
//! Of a harness zookeepr no longer supports ([`harness::retired`]) the start takes the hook out by itself: nothing listens
//! to it any more. The skill still works for whoever runs that program in a shell, so it stays until a Remove or the
//! uninstall. The record keeps what the user chose, so that the release before brings the hook back; a row
//! ([`left_rows`]) says all this until the user removes the rest.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zookeepr_proto::setup::{Answer, SetupAction, SetupOutcome, SetupRow, SetupState};
use zookeepr_proto::skill::{SkillState, SkillTarget};
use zookeepr_proto::statefile::{Schema, StateFile};

use super::harness::{self, Harness, Mark};
use crate::skill::Op as SkillOp;

pub mod sys;

/// The record's name in the state dir.
pub const FILE: &str = "setup.json";
pub const SCHEMA: Schema = Schema::new(StateFile::Setup.version());

const MISSING_SKILL: &str = "It cannot use zookeepr commands yet.";
const MISSING_HOOK: &str = "It does not come back after a restart yet.";
const EDITED: &str = "Your edited skill stays as it is.";
const KEPT: &str = "Another zookeepr on this system still uses it.";
/// Behind [`harness::no_longer`], on the row of such a harness: what is gone, and what a Remove still takes.
const TAKEN_OUT: &str = "It took its session hook out.";
const SKILL_LEFT: &str = "It took its session hook out; the skill is still there.";
const HOOK_LEFT: &str = "Its session hook is still there.";

/// How the user answered the first offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answered {
    /// Installed something, or looked at the page: a harness that appears later is offered, once.
    Decided,
    /// "Not now": nothing more is offered.
    NotNow,
}

/// `setup.json`: what the user chose in this environment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answered>,
    /// The keys of the harnesses that were here when the user answered an offer.
    #[serde(default)]
    pub offered: Vec<String>,
    /// Per harness key: set up (`true`) or removed (`false`). One that is not listed was never touched, whatever an
    /// earlier build wrote for it.
    #[serde(default)]
    pub harnesses: BTreeMap<String, bool>,
    /// Per skill root ([`skill_key`]): kept (`true`) or removed (`false`).
    #[serde(default)]
    pub skills: BTreeMap<String, bool>,
    /// The folders Claude Code's skill was kept in, those of earlier starts under another `CLAUDE_CONFIG_DIR`
    /// included, so a removal finds them. Empty for an instance with its own skill roots.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub claude_skills: Vec<PathBuf>,
}

impl Default for Record {
    fn default() -> Record {
        Record {
            version: SCHEMA.current,
            answer: None,
            offered: Vec::new(),
            harnesses: BTreeMap::new(),
            skills: BTreeMap::new(),
            claude_skills: Vec::new(),
        }
    }
}

/// A skill root's key in the record.
pub fn skill_key(target: SkillTarget) -> &'static str {
    match target {
        SkillTarget::Claude => "claude",
        SkillTarget::Agents => "agents",
        SkillTarget::Unknown => "unknown",
    }
}

impl Record {
    fn chosen(&self, key: &str) -> Option<bool> {
        self.harnesses.get(key).copied()
    }

    fn offered_to(&mut self, found: &[Harness]) {
        for harness in found {
            if !self.offered.iter().any(|key| key == harness.key()) {
                self.offered.push(harness.key().to_owned());
            }
        }
    }

    /// The user installs the setup of `harnesses`, seeing all of `found`.
    pub fn install(&mut self, harnesses: &[Harness], found: &[Harness]) {
        self.answer = Some(Answered::Decided);
        self.offered_to(found);
        for harness in harnesses {
            self.harnesses.insert(harness.key().to_owned(), true);
            self.skills.insert(skill_key(harness.spec().skill).to_owned(), true);
        }
    }

    /// The user removes the setup of `harness`; `skill_goes`: no other harness still needs its skill root.
    pub fn remove(&mut self, harness: &Mark, skill_goes: bool) {
        self.harnesses.insert(harness.key.to_owned(), false);
        if skill_goes {
            self.skills.insert(skill_key(harness.skill).to_owned(), false);
        }
    }

    /// The user answered the offer of `found` without installing. A "Not now" to a harness that appeared after a
    /// first decision covers only what was offered.
    pub fn answer(&mut self, answer: Answer, found: &[Harness]) {
        self.offered_to(found);
        self.answer = match (answer, self.answer) {
            (Answer::NotNow | Answer::Unknown, Some(Answered::Decided)) | (Answer::Choose, _) => {
                Some(Answered::Decided)
            }
            (Answer::NotNow | Answer::Unknown, _) => Some(Answered::NotNow),
        };
    }

    /// `skill.install` and `skill.remove` move the skill files alone.
    pub fn skill(&mut self, op: SkillOp) {
        let keep = match op {
            SkillOp::Install(_) => true,
            SkillOp::Remove(_) => false,
            SkillOp::Status => return,
        };
        for target in op.targets() {
            self.skills.insert(skill_key(*target).to_owned(), keep);
        }
    }

    /// Claude Code's skill, while it is kept, goes to `dir` from now on.
    pub fn claude_skill_in(&mut self, dir: &Path) {
        if self.skill_roots().contains(&SkillTarget::Claude) && !self.claude_skills.iter().any(|known| known == dir) {
            self.claude_skills.push(dir.to_path_buf());
        }
    }

    /// The harnesses of `found` whose session hook follows the running build at the core's start.
    pub fn hooks(&self, found: &[Harness]) -> Vec<Harness> {
        found
            .iter()
            .copied()
            .filter(|harness| self.chosen(harness.key()) == Some(true))
            .collect()
    }

    /// The harnesses the user set up that zookeepr no longer supports: their hooks go at the core's start.
    pub fn retired(&self) -> Vec<Mark> {
        harness::retired()
            .filter(|mark| self.chosen(mark.key) == Some(true))
            .collect()
    }

    /// The skill roots that follow the running build at the core's start.
    pub fn skill_roots(&self) -> Vec<SkillTarget> {
        SkillTarget::ALL
            .into_iter()
            .filter(|target| self.skills.get(skill_key(*target)) == Some(&true))
            .collect()
    }

    /// Whether `harness`, whose setup can be brought on by `action`, is to be offered: the user neither chose for it nor
    /// saw it offered. After "Not now" nothing is.
    fn offers(&self, harness: Harness, action: Option<SetupAction>) -> bool {
        self.answer != Some(Answered::NotNow)
            && incomplete(action)
            && self.chosen(harness.key()).is_none()
            && !self.offered.iter().any(|key| key == harness.key())
    }

    /// Whether the start of a core has anything to bring up to date.
    pub fn follows(&self) -> bool {
        self.harnesses.values().chain(self.skills.values()).any(|kept| *kept)
    }
}

/// A harness's session hook as it is on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HookPart {
    /// As this build writes it.
    Current,
    /// Ours, of another build.
    Outdated,
    Missing,
    /// None belongs there: `harness_hooks = false`, or the harness needs none (omp in Pi's folder).
    Off,
    /// Its file cannot be read or changed (`why`); `ours`: it names our hook.
    Failed {
        why: String,
        ours: bool,
    },
}

impl HookPart {
    fn present(&self) -> bool {
        matches!(self, HookPart::Current | HookPart::Outdated)
    }
}

/// One harness found in the environment, as it is on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    pub harness: Harness,
    pub hook: HookPart,
    pub skill: SkillState,
    /// Another live instance keeps the hook in the same folder ([`super::hooks::owners`]).
    pub kept: bool,
    pub paths: Vec<String>,
}

/// Whether `facts`'s harness is set up, so it needs its skill root: the user set it up, or an earlier build did.
fn set_up(record: &Record, facts: &Facts) -> bool {
    match record.chosen(facts.harness.key()) {
        Some(chosen) => chosen,
        None => {
            facts.hook.present()
                || facts.hook == HookPart::Off && !matches!(facts.skill, SkillState::NotInstalled | SkillState::Unknown)
        }
    }
}

/// Whether another harness that is set up reads `harness`'s skill root: one of `all`, the harnesses found, or one the
/// user set up that is not on the `PATH` right now, or no longer supported.
pub fn skill_shared(record: &Record, all: &[Facts], harness: &Mark) -> bool {
    harness::marks()
        .filter(|other| other != harness && other.skill == harness.skill)
        .any(
            |other| match all.iter().find(|facts| facts.harness.key() == other.key) {
                Some(facts) => set_up(record, facts),
                None => record.chosen(other.key) == Some(true),
            },
        )
}

/// The status, action and note of `facts`, one of `all` the harnesses found.
fn view(record: &Record, all: &[Facts], facts: &Facts) -> (SetupState, Option<SetupAction>, Option<&'static str>) {
    use SetupAction::{Install, Remove, Update};
    let chosen = record.chosen(facts.harness.key());
    let shared = skill_shared(record, all, &facts.harness.mark());
    let left = chosen == Some(false) && facts.kept && facts.hook.present();
    let hook = if left { &HookPart::Missing } else { &facts.hook };
    if let HookPart::Failed { ours, .. } = hook {
        // A failed removal is tried again; anything else is an install that did not get through.
        let action = if *ours && chosen == Some(false) {
            Remove
        } else {
            Install
        };
        return (SetupState::Failed, Some(action), None);
    }
    if matches!(facts.skill, SkillState::Modified | SkillState::Unknown) {
        let action = match hook {
            HookPart::Current => Some(Remove),
            HookPart::Outdated => Some(Update),
            HookPart::Missing => Some(Install),
            HookPart::Off | HookPart::Failed { .. } => None,
        };
        return (SetupState::Modified, action, Some(if left { KEPT } else { EDITED }));
    }
    // A skill another harness brought is no part of a setup this one does not have.
    let theirs = shared && chosen != Some(true) && (*hook != HookPart::Off || chosen == Some(false));
    match (hook, facts.skill) {
        (HookPart::Missing | HookPart::Off, SkillState::NotInstalled) => {
            (SetupState::NotInstalled, Some(Install), left.then_some(KEPT))
        }
        (HookPart::Missing | HookPart::Off, _) if theirs || left => {
            (SetupState::NotInstalled, Some(Install), left.then_some(KEPT))
        }
        (HookPart::Missing, _) => (SetupState::UpdateAvailable, Some(Update), Some(MISSING_HOOK)),
        (HookPart::Current | HookPart::Off, SkillState::Installed) => (SetupState::Installed, Some(Remove), None),
        (_, SkillState::NotInstalled) => (SetupState::UpdateAvailable, Some(Update), Some(MISSING_SKILL)),
        _ => (SetupState::UpdateAvailable, Some(Update), None),
    }
}

/// What a harness that zookeepr no longer supports still has on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Left {
    pub harness: Mark,
    /// The file our hook is still in.
    pub hook: Option<PathBuf>,
    /// Another live instance keeps the hook there.
    pub kept: bool,
    /// Its skill is there, and no harness that is set up reads it.
    pub skill: bool,
}

/// The rows of `left`: of each harness the user set up, whose hook is still there or whose removal just failed. Its one
/// action is Remove, which takes the rest out and ends the row.
pub fn left_rows(record: &Record, left: &[Left], failed: &[(&'static str, String)]) -> Vec<SetupRow> {
    left.iter()
        .filter_map(|left| {
            let key = left.harness.key;
            let why = failed
                .iter()
                .find(|(failed, _)| *failed == key)
                .map(|(_, why)| why.as_str());
            let mine = left.hook.is_some() && !left.kept;
            if !mine && why.is_none() && record.chosen(key) != Some(true) {
                return None;
            }
            let (state, rest) = match why {
                Some(why) => (SetupState::Failed, why),
                None if mine => (SetupState::Installed, HOOK_LEFT),
                None if left.kept => (SetupState::NotInstalled, KEPT),
                None if left.skill => (SetupState::Installed, SKILL_LEFT),
                None => (SetupState::NotInstalled, TAKEN_OUT),
            };
            Some(SetupRow {
                harness: key.to_owned(),
                name: left.harness.name.to_owned(),
                state,
                action: Some(SetupAction::Remove),
                note: Some(format!("{}. {rest}", harness::no_longer(key))),
                paths: left
                    .hook
                    .iter()
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect(),
                outcome: None,
                offer: false,
            })
        })
        .collect()
}

/// The rows of `all`; `failed` is what an install or removal just could not do, by the harness's key, and why.
pub fn rows(record: &Record, all: &[Facts], failed: &[(&'static str, String)]) -> Vec<SetupRow> {
    all.iter()
        .map(|facts| {
            let (mut state, action, note) = view(record, all, facts);
            let mut note = note.map(str::to_owned);
            if let HookPart::Failed { why, .. } = &facts.hook {
                note = Some(why.clone());
            }
            if let Some((_, why)) = failed.iter().find(|(key, _)| *key == facts.harness.key()) {
                (state, note) = (SetupState::Failed, Some(why.clone()));
            }
            SetupRow {
                harness: facts.harness.key().to_owned(),
                name: facts.harness.name().to_owned(),
                state,
                action,
                note,
                paths: facts.paths.clone(),
                outcome: None,
                offer: record.offers(facts.harness, action),
            }
        })
        .collect()
}

/// Whether a setup offering `action` can be brought further without the user's own hand.
fn incomplete(action: Option<SetupAction>) -> bool {
    matches!(action, Some(SetupAction::Install | SetupAction::Update))
}

fn harness_of(row: &SetupRow) -> Option<Harness> {
    Harness::from_key(&row.harness)
}

/// The harnesses an install writes: `only`, or every one of `rows` without a complete setup.
pub fn to_install(rows: &[SetupRow], only: Option<&[Harness]>) -> Vec<Harness> {
    rows.iter()
        .filter(|row| incomplete(row.action))
        .filter_map(harness_of)
        .filter(|harness| only.is_none_or(|only| only.contains(harness)))
        .collect()
}

/// The harnesses an install of `only` sets up on the record: those it writes, and those that are complete already (an
/// earlier build's, which kept no record), so that they follow the running build from now on too.
pub fn to_record(rows: &[SetupRow], only: Option<&[Harness]>) -> Vec<Harness> {
    rows.iter()
        .filter(|row| incomplete(row.action) || matches!(row.state, SetupState::Installed | SetupState::Modified))
        .filter_map(harness_of)
        .filter(|harness| only.is_none_or(|only| only.contains(harness)))
        .collect()
}

/// `after`, the rows an install of `only` left, each with what it did for the harness if its row in `before` was not
/// complete.
pub fn with_outcomes(mut after: Vec<SetupRow>, before: &[SetupRow], only: Option<&[Harness]>) -> Vec<SetupRow> {
    for row in &mut after {
        let asked = only.is_none_or(|only| only.iter().any(|only| only.key() == row.harness));
        let incomplete = before
            .iter()
            .any(|old| old.harness == row.harness && old.state != SetupState::Installed);
        if asked && incomplete {
            row.outcome = Some(match row.state {
                SetupState::Installed => SetupOutcome::Done,
                SetupState::Modified => SetupOutcome::Modified,
                _ => SetupOutcome::Failed,
            });
        }
    }
    after
}

#[cfg(test)]
#[path = "setup_tests.rs"]
mod tests;
