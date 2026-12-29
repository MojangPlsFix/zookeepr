//! The agents' setup as the app sees it (User decisions 2026-12-22; AC-PANEL-48 to AC-PANEL-52): the requests, when
//! the app asks `Set up your agents?` and when it only says so in a bar, and what a "Set up all" over every
//! environment did. The core of each environment owns the setup itself (`zookeepr_proto::setup`); a core of alpha 2
//! has only the skill, whose rows [`skill_rows`] shows in the same form.
//!
//! The question comes once: while no environment was ever answered for. After that, and for one that connects while the
//! app is in use, an offer is a bar above the terminal. Both cover every environment connected at that moment.

use zookeepr_proto::setup::{SetupAction, SetupOutcome, SetupRow, SetupState, SetupStatus};
use zookeepr_proto::skill::{SkillState, SkillStatus, SkillTarget};

use crate::vm::close::{Action, Alternate, Dialog};
use crate::vm::rail::EnvState;
use crate::vm::tabs::Harness;
use crate::vm::trust::is_server;

/// `copy.setup_title`, and `copy.setup_answers`.
pub const TITLE: &str = "Set up your agents?";
pub const SET_UP_ALL: &str = "Set up all";
pub const CHOOSE: &str = "Choose";
pub const NOT_NOW: &str = "Not now";
/// `copy.setup_running`: while a "Set up all" waits for its environments.
pub const RUNNING: &str = "Setting up your agents…";
/// `motion.setup_summary_ms`: how long the summary of a run that did everything shows ([`Run::all_done`]).
pub const SUMMARY_MS: u64 = 6000;
/// `copy.setup_bar`, and `copy.setup_bar_no_hooks` where `harness_hooks = false` leaves the restart out.
const BAR: &str = "Not set up yet: {agents}. Set up, they come back after a restart and can use zookeepr commands.";
const BAR_NO_HOOKS: &str = "Not set up yet: {agents}. Set up, they can use zookeepr commands.";
/// `copy.setup_body`, and `copy.setup_body_no_hooks` where `harness_hooks = false` leaves the second use out.
pub const BODY: &str = "Agents then come back after a restart, also those you type into a terminal, and can use zookeepr \
                        commands. zookeepr adds a session hook and a skill to each agent's own settings.";
pub const BODY_NO_HOOKS: &str =
    "Agents can then use zookeepr commands. zookeepr adds a skill to each agent's own settings.";

/// A request about the setup in one environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupCall {
    Status,
    /// These rows, or every one without a complete setup.
    Install(Option<Vec<String>>),
    Remove(String),
    /// The user saw the offer: they decide on the page (`true`), or not now.
    Answer {
        choose: bool,
    },
}

impl SetupCall {
    /// Whether it changes the row `key`.
    pub fn writes(&self, key: &str) -> bool {
        match self {
            SetupCall::Status | SetupCall::Answer { .. } => false,
            SetupCall::Install(None) => true,
            SetupCall::Install(Some(keys)) => keys.iter().any(|k| k == key),
            SetupCall::Remove(one) => one == key,
        }
    }
}

/// How the user took the offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    InstallAll,
    Choose,
    NotNow,
}

impl Reply {
    /// The bar's actions, in order.
    pub const ALL: [Reply; 3] = [Reply::InstallAll, Reply::Choose, Reply::NotNow];

    pub const fn label(self) -> &'static str {
        match self {
            Reply::InstallAll => SET_UP_ALL,
            Reply::Choose => CHOOSE,
            Reply::NotNow => NOT_NOW,
        }
    }
}

/// The skill roots of a core that knows only the skill, by the row's key.
const SKILL_ROOTS: [(SkillTarget, &str); 2] = [(SkillTarget::Claude, "claude"), (SkillTarget::Agents, "agents")];

/// `skill.*` of a core that knows only the skill, a row per skill root, named by the agents that read it.
pub fn skill_rows(status: &SkillStatus) -> SetupStatus {
    let row = |key: &str, name: String, state: SkillState, path: &str| {
        let (state, action) = match state {
            SkillState::NotInstalled => (SetupState::NotInstalled, Some(SetupAction::Install)),
            SkillState::Installed => (SetupState::Installed, Some(SetupAction::Remove)),
            SkillState::UpdateAvailable => (SetupState::UpdateAvailable, Some(SetupAction::Update)),
            SkillState::Modified => (SetupState::Modified, None),
            SkillState::Unknown => (SetupState::Unknown, None),
        };
        SetupRow {
            harness: key.to_owned(),
            name,
            state,
            action,
            note: None,
            paths: vec![path.to_owned()],
            outcome: None,
            offer: false,
        }
    };
    let rows = status.targets.iter().filter_map(|target| {
        let (root, key) = SKILL_ROOTS.into_iter().find(|(root, _)| *root == target.target)?;
        let readers: Vec<&str> = Harness::readers(root).into_iter().map(Harness::name).collect();
        Some(row(key, readers.join(", "), target.state, &target.path))
    });
    SetupStatus {
        harnesses: rows.collect(),
        answered: true,
        ..SetupStatus::default()
    }
}

/// The skill root of a row [`skill_rows`] made.
pub fn skill_target(key: &str) -> Option<SkillTarget> {
    let root = SKILL_ROOTS.into_iter().find(|(_, root)| *root == key)?;
    Some(root.0)
}

/// What the app knows of the setup in one environment of the rail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Known<'a> {
    /// Its core has not told yet.
    Nothing,
    /// Its core could not tell: it is not waited for.
    Failed,
    /// Its core knows only the skill.
    SkillOnly,
    Status(&'a SetupStatus),
}

/// One environment of the rail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Env<'a> {
    pub id: String,
    /// As a sentence names it (`Windows`, `Ubuntu`).
    pub name: String,
    pub state: EnvState,
    pub known: Known<'a>,
}

impl<'a> Env<'a> {
    fn status(&self) -> Option<&'a SetupStatus> {
        match self.known {
            Known::Status(status) if self.state == EnvState::Connected => Some(status),
            _ => None,
        }
    }
}

/// One environment's rows to offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offered {
    pub env: String,
    pub harnesses: Vec<String>,
}

/// What is offered now, by environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offer {
    /// The question, asked when nothing else is open; `hooks`: agents would come back after a restart.
    Question { hooks: bool },
    /// A bar with this text.
    Bar(String),
}

/// The rows to offer in every connected environment.
pub fn offered(envs: &[Env<'_>]) -> Vec<Offered> {
    envs.iter()
        .filter_map(|env| {
            let harnesses = env.status()?.offered();
            (!harnesses.is_empty()).then(|| Offered {
                env: env.id.clone(),
                harnesses,
            })
        })
        .collect()
}

/// How the app offers what [`offered`] lists. Nothing before the connected cores and `native` have told, servers aside, unless
/// one cannot: whether the user was ever asked is theirs to say.
pub fn offer(envs: &[Env<'_>], native: &str) -> Option<Offer> {
    let waits = |env: &Env<'_>| match env.state {
        EnvState::Connected => env.known == Known::Nothing && !is_server(&env.id),
        EnvState::Starting => env.id == native && env.known != Known::Failed,
        EnvState::Stopped | EnvState::Away => false,
    };
    let offered = offered(envs);
    if offered.is_empty() || envs.iter().any(waits) {
        return None;
    }
    if !envs.iter().filter_map(Env::status).any(|status| status.answered) {
        let hooks = envs.iter().filter_map(Env::status).any(|status| !status.hooks_off);
        return Some(Offer::Question { hooks });
    }
    let many = envs.len() > 1;
    let mut hooks = false;
    let mut names = Vec::new();
    for (env, status) in envs.iter().filter_map(|env| Some((env, env.status()?))) {
        for row in status.harnesses.iter().filter(|row| row.offer) {
            names.push(placed(&row.name, env, many));
            hooks |= !status.hooks_off;
        }
    }
    let text = if hooks { BAR } else { BAR_NO_HOOKS };
    Some(Offer::Bar(text.replace("{agents}", &names.join(", "))))
}

/// `Claude Code in Ubuntu`; the name alone while there is one environment.
fn placed(name: &str, env: &Env<'_>, many: bool) -> String {
    if many {
        format!("{name} in {}", env.name)
    } else {
        name.to_owned()
    }
}

/// The question's dialog. Its focus starts on `Choose`, which writes nothing and loses nothing: a key meant for the
/// terminal under it neither agrees nor refuses.
pub fn question(hooks: bool) -> Dialog {
    Dialog {
        title: TITLE.to_owned(),
        body: if hooks { BODY } else { BODY_NO_HOOKS }.to_owned(),
        confirm: SET_UP_ALL.to_owned(),
        action: Action::Agents(Reply::InstallAll),
        alternate: Some(Box::new(Alternate {
            label: CHOOSE.to_owned(),
            action: Action::Agents(Reply::Choose),
        })),
        decline: Some(Box::new(Alternate {
            label: NOT_NOW.to_owned(),
            action: Action::Agents(Reply::NotNow),
        })),
        option: None,
    }
}

/// The environments a "Not now" to `plan` is told: after the question every connected one, also where there was nothing
/// to offer or its core has not told yet, so none asks again.
pub fn declined(envs: &[Env<'_>], plan: &Plan) -> Vec<String> {
    match plan {
        Plan::All => {
            let connected = envs.iter().filter(|env| env.state == EnvState::Connected);
            let told = connected.filter(|env| env.known != Known::SkillOnly);
            told.map(|env| env.id.clone()).collect()
        }
        Plan::Offered(offered) => offered.iter().map(|one| one.env.clone()).collect(),
    }
}

/// What an answer or a "Set up all" covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Every environment, and there every harness without a complete setup: the question's and the page's.
    All,
    /// What a bar offered.
    Offered(Vec<Offered>),
}

/// How many harnesses the summary names; more are counted.
const NAMED: usize = 3;

/// A running "Set up all".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Run {
    /// The environments whose answer is still out.
    waiting: Vec<Waiting>,
    many: bool,
    /// Some environment has a harness at all.
    any: bool,
    done: Listed,
    skipped: Listed,
    failed: Listed,
}

/// An environment of a [`Run`]: its place among them, and what it was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Waiting {
    place: usize,
    id: String,
    name: String,
    call: SetupCall,
}

/// Entries in the order of their environments, whichever answers first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Listed(Vec<(usize, String)>);

impl Listed {
    fn add(&mut self, place: usize, entry: String) {
        let at = self.0.partition_point(|(other, _)| *other <= place);
        self.0.insert(at, (place, entry));
    }

    fn line(&self) -> String {
        let entries: Vec<&str> = self.0.iter().map(|(_, entry)| entry.as_str()).collect();
        entries.join(", ")
    }
}

impl Run {
    /// Starts one over `envs`, and the requests it takes. Nothing is asked of a distro that does not run, so none is
    /// started.
    pub fn start(envs: &[Env<'_>], plan: &Plan) -> (Run, Vec<(String, SetupCall)>) {
        let mut run = Run {
            many: envs.len() > 1,
            ..Run::default()
        };
        for (place, env) in envs.iter().enumerate() {
            let only = match plan {
                Plan::All => None,
                Plan::Offered(offered) => match offered.iter().find(|one| one.env == env.id) {
                    Some(one) => Some(one.harnesses.clone()),
                    None => continue,
                },
            };
            let name = &env.name;
            match (env.state, env.known) {
                (EnvState::Stopped, _) => run.skipped.add(place, format!("{name} (stopped)")),
                (EnvState::Away, _) => run.skipped.add(place, format!("{name} (does not answer)")),
                (EnvState::Starting, _) => run.skipped.add(place, format!("{name} (still starting)")),
                (EnvState::Connected, Known::SkillOnly) => {
                    run.skipped.add(place, format!("{name} (older core, restart it first)"));
                }
                (EnvState::Connected, _) => {
                    run.waiting.push(Waiting {
                        place,
                        id: env.id.clone(),
                        name: name.clone(),
                        call: SetupCall::Install(only),
                    });
                }
            }
        }
        let calls = run.waiting.iter().map(|w| (w.id.clone(), w.call.clone()));
        let calls = calls.collect();
        (run, calls)
    }

    /// Whether every environment has answered.
    pub fn ended(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Environment `env` answered `call`, or will not (`Err`: why). False when this run did not ask it.
    pub fn answered(&mut self, env: &str, call: &SetupCall, result: Result<&SetupStatus, &str>) -> bool {
        let Some(at) = self.waiting.iter().position(|w| w.id == env && w.call == *call) else {
            return false;
        };
        let Waiting { place, name, .. } = self.waiting.remove(at);
        let status = match result {
            Ok(status) => status,
            Err(why) => {
                self.failed.add(place, format!("{name} ({why})"));
                return true;
            }
        };
        self.any |= !status.harnesses.is_empty();
        for row in &status.harnesses {
            let what = if self.many {
                format!("{} in {name}", row.name)
            } else {
                row.name.clone()
            };
            match row.outcome {
                None => {}
                Some(SetupOutcome::Done) => self.done.add(place, what),
                Some(SetupOutcome::Modified) => self.skipped.add(place, format!("{what} (you edited its skill)")),
                Some(SetupOutcome::Failed | SetupOutcome::Unknown) => {
                    let why = row.note.as_deref().unwrap_or("not set up");
                    self.failed.add(place, format!("{what} ({why})"));
                }
            }
        }
        true
    }

    /// Whether something could not be set up.
    pub fn has_failed(&self) -> bool {
        !self.failed.0.is_empty()
    }

    /// Whether nothing failed and nothing was skipped: its summary asks nothing of the user and goes by itself.
    pub fn all_done(&self) -> bool {
        self.failed.0.is_empty() && self.skipped.0.is_empty()
    }

    /// What was done, what was skipped and what failed, with why, on one line.
    pub fn summary(&self) -> String {
        let mut line = match self.done.0.len() {
            0 if !self.any && self.failed.0.is_empty() => "No agents found.".to_owned(),
            0 if self.failed.0.is_empty() => "Nothing left to set up.".to_owned(),
            0 => String::new(),
            1..=NAMED => format!("Set up {}.", self.done.line()),
            count => format!("Set up {count} agents."),
        };
        for (what, list) in [("Skipped", &self.skipped), ("Failed", &self.failed)] {
            if !list.0.is_empty() {
                let gap = if line.is_empty() { "" } else { " " };
                line.push_str(&format!("{gap}{what}: {}.", list.line()));
            }
        }
        line
    }
}

#[cfg(test)]
#[path = "setup_tests.rs"]
mod tests;
