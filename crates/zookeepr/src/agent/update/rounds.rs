//! Updating a harness together with its sessions (User decisions 2026-12-22, "Update before the restore"): the lost
//! sessions of an outdated harness wait at the core's start for the user's answer, and the idle ones of a running core
//! end, wait for the update and come back. This decides; `ipc::rounds` performs every [`Do`] and answers it.
//!
//! A round belongs to one harness and always leaves through [`Do::Resume`]: whatever is refused, fails, hangs or goes
//! away, its sessions come back on the version that is installed then. While [`Rounds::holds`] says so, nothing starts
//! them. Times are ms on the daemon's monotonic clock.

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::msg::UpdateBeforeResume;
use zookeepr_proto::update::{RunningIn, SessionPhase, SessionUpdate, SessionUpdateOp, UpdateOutcome, UpdateResult};

use crate::agent::harness::Harness;

/// How long a question waits for an app: one that starts the core attaches at once, one that restarts comes back.
pub const APP_MS: u64 = 15_000;

/// An update ends the sessions once all have been idle this long: an agent may go on by itself right after a turn, and the
/// user may be reading its answer.
pub const SETTLE_MS: u64 = 5_000;

/// An update waits this long for its agents: nobody expects their end much later than the click.
pub const WAIT_MS: u64 = 10 * 60 * 1000;

/// The installed version and the one its updater installs.
pub type Versions = (String, String);

/// What the shell does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    /// Bring back what waits ([`Rounds::holds`] is over).
    Resume(Harness),
    /// Read the installed version, then [`Rounds::looked`]. Nobody is asked for the published one.
    Look(Harness),
    /// Read its agents, then [`Rounds::seen`], and again whenever one changes while [`Rounds::waits`].
    Watch(Harness),
    /// End the sessions of it that run ([`Rounds::ended`]), then run its updater ([`Rounds::updated`]).
    Update(Harness),
}

/// The agents of a harness that run now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seen {
    /// Each has been idle or done for at least this long (ms), and comes back or has no session yet.
    Idle(u64),
    /// These work or are blocked.
    Busy(Vec<RunningIn>),
    /// These would not come back, or do not tell what they are doing: nothing ends them.
    Stuck(ErrorBody),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// The updater of the core before still runs.
    Left,
    /// The installed version is being read.
    Looking,
    Asking,
    /// `idle`: since when every agent has been idle. Entered, changed and left in [`Rounds::wait`] alone, but for a user
    /// who calls it off and an agent that cannot come back.
    Waiting {
        idle: Option<u64>,
    },
    Ending,
    Updating,
    Failed,
}

struct Round {
    harness: Harness,
    phase: Phase,
    /// What the user's word names ([`SessionUpdate::round`]).
    number: u64,
    /// Its sessions were lost before it began: none that runs is its to end.
    lost: bool,
    /// Tells the watcher of this wait from an earlier one's.
    watch: u64,
    /// When it stops waiting for its agents.
    until: u64,
    versions: Option<Versions>,
    waiting_for: Vec<RunningIn>,
    /// Its agents that nobody had written to at some look ([`Rounds::empty`]).
    empty: Vec<TerminalId>,
    error: Option<ErrorBody>,
    log: Vec<String>,
}

/// The rounds of one core, one per harness at most.
#[derive(Default)]
pub struct Rounds {
    rounds: Vec<Round>,
    policy: UpdateBeforeResume,
    /// Since when no app has been attached; `None` while one is.
    alone: Option<u64>,
    numbers: u64,
    /// The harnesses whose updater the core before left: that was this start's update of them, also once it has ended.
    left: Vec<Harness>,
}

impl Rounds {
    /// Rounds numbered from `first` on.
    pub fn numbered(first: u64) -> Rounds {
        Rounds {
            numbers: first,
            ..Rounds::default()
        }
    }

    fn at(&self, harness: Harness) -> Option<&Round> {
        self.rounds.iter().find(|round| round.harness == harness)
    }

    /// The round of `harness` when it is in `phase`.
    fn within(&mut self, harness: Harness, phase: Phase) -> Option<&mut Round> {
        let mut rounds = self.rounds.iter_mut();
        rounds.find(|round| round.harness == harness && round.phase == phase)
    }

    fn drop(&mut self, harness: Harness) {
        self.rounds.retain(|round| round.harness != harness);
    }

    fn begin(&mut self, harness: Harness, phase: Phase, versions: Option<Versions>, lost: bool) {
        self.drop(harness);
        self.numbers += 1;
        self.rounds.push(Round {
            harness,
            phase,
            number: self.numbers,
            lost,
            watch: self.numbers,
            until: 0,
            versions,
            waiting_for: Vec::new(),
            empty: Vec::new(),
            error: None,
            log: Vec::new(),
        });
    }

    /// `harness` was not updated: its sessions come back, and `error` is told until the user has read it.
    fn fail(&mut self, harness: Harness, error: ErrorBody, log: Vec<String>) -> Do {
        if let Some(round) = self.rounds.iter_mut().find(|round| round.harness == harness) {
            round.phase = Phase::Failed;
            round.waiting_for.clear();
            (round.error, round.log) = (Some(error), log);
        }
        Do::Resume(harness)
    }

    /// The updater of `harness` that the core before left still runs ([`Rounds::left_ended`] says when it no longer
    /// does): nothing of it starts.
    pub fn left(&mut self, harness: Harness) {
        self.left.push(harness);
        self.begin(harness, Phase::Left, None, true);
    }

    /// The core starts at `now` with no app attached yet. `outdated`: the harnesses with sessions to bring back that were
    /// outdated when they were last read.
    pub fn start(&mut self, outdated: Vec<(Harness, Versions)>, policy: UpdateBeforeResume, now: u64) -> Vec<Do> {
        self.policy = policy;
        self.alone = self.alone.or(Some(now));
        if policy == UpdateBeforeResume::Never {
            return Vec::new();
        }
        let mut looks = Vec::new();
        for (harness, versions) in outdated {
            if self.at(harness).is_none() && !self.left.contains(&harness) {
                self.begin(harness, Phase::Looking, Some(versions), true);
                looks.push(Do::Look(harness));
            }
        }
        looks
    }

    /// The updater of the core before ended. It was this start's update, whatever it did: nobody is asked for another.
    pub fn left_ended(&mut self, harness: Harness) -> Option<Do> {
        self.within(harness, Phase::Left)?;
        self.drop(harness);
        Some(Do::Resume(harness))
    }

    /// The versions of `harness` as they are now; `None` when there is nothing to update, or nothing may be updated.
    pub fn looked(&mut self, harness: Harness, found: Option<Versions>) -> Option<Do> {
        let policy = self.policy;
        let round = self.within(harness, Phase::Looking)?;
        match (policy, found) {
            (UpdateBeforeResume::Ask, Some(versions)) => {
                (round.phase, round.versions) = (Phase::Asking, Some(versions));
                None
            }
            (UpdateBeforeResume::Always, Some(versions)) => {
                (round.phase, round.versions) = (Phase::Ending, Some(versions));
                Some(Do::Update(harness))
            }
            _ => {
                self.drop(harness);
                Some(Do::Resume(harness))
            }
        }
    }

    /// Whether an app is attached at `now`. A wait for open sessions ends with it: whoever asked for it is gone.
    pub fn app(&mut self, attached: bool, now: u64) {
        self.alone = if attached { None } else { self.alone.or(Some(now)) };
        self.give_up(now);
    }

    /// The waits that are over at `now` are told as not done. Nothing of them has ended.
    fn give_up(&mut self, now: u64) {
        let waits = self
            .rounds
            .iter()
            .filter(|round| matches!(round.phase, Phase::Waiting { .. }));
        for harness in waits.map(|round| round.harness).collect::<Vec<_>>() {
            if let Err(why) = self.may_end(harness, now) {
                self.fail(harness, why, Vec::new());
            }
        }
    }

    /// Whether the update of `harness` may still end open sessions at `now`: the app of the user who was told what is lost
    /// is there, and the time since the click is not over. One about lost sessions ends none and may go on.
    pub fn may_end(&self, harness: Harness, now: u64) -> Result<(), ErrorBody> {
        let Some(round) = self.at(harness).filter(|round| !round.lost) else {
            return Ok(());
        };
        let why = if self.alone.is_some() {
            "the app was closed while the update waited"
        } else if now >= round.until {
            "not all its agents were done within 10 minutes"
        } else {
            return Ok(());
        };
        Err(ErrorBody::new(ErrorCode::Timeout, why))
    }

    /// The round of `harness` waits for its agents, which have all been idle for `rested` ms (`None`: not all are, or
    /// nobody has looked yet): it goes on waiting, ends their sessions, or is over.
    fn wait(&mut self, harness: Harness, rested: Option<u64>, now: u64) -> Option<Do> {
        if let Err(why) = self.may_end(harness, now) {
            return Some(self.fail(harness, why, Vec::new()));
        }
        let round = self.rounds.iter_mut().find(|round| round.harness == harness)?;
        if rested.is_some_and(|rested| rested >= SETTLE_MS) {
            round.phase = Phase::Ending;
            return Some(Do::Update(harness));
        }
        let idle = rested.map(|rested| now.saturating_sub(rested));
        round.phase = Phase::Waiting { idle };
        None
    }

    /// The setting is `policy` now: an open question is answered by it.
    pub fn follow(&mut self, policy: UpdateBeforeResume) -> Vec<Do> {
        self.policy = policy;
        match policy {
            UpdateBeforeResume::Ask => Vec::new(),
            UpdateBeforeResume::Always => self.answer_all(true),
            UpdateBeforeResume::Never => self.answer_all(false),
        }
    }

    fn answer_all(&mut self, update: bool) -> Vec<Do> {
        let asked = self.rounds.iter().filter(|round| round.phase == Phase::Asking);
        let asked: Vec<Harness> = asked.map(|round| round.harness).collect();
        asked
            .into_iter()
            .filter_map(|harness| self.answer(harness, update))
            .collect()
    }

    /// The open question about `harness` is answered.
    fn answer(&mut self, harness: Harness, update: bool) -> Option<Do> {
        let round = self.within(harness, Phase::Asking)?;
        if update {
            round.phase = Phase::Ending;
            return Some(Do::Update(harness));
        }
        self.drop(harness);
        Some(Do::Resume(harness))
    }

    /// The user's word about `harness` (`agent.session_update`), `number` being the round it was given for. One that came
    /// too late changes nothing: a yes to a question that is over never ends a session that runs since.
    pub fn word(&mut self, harness: Harness, op: SessionUpdateOp, number: u64, now: u64) -> Option<Do> {
        let round = self.at(harness);
        if op == SessionUpdateOp::Start {
            if round.is_some_and(|round| round.phase != Phase::Failed) {
                return None;
            }
            self.begin(harness, Phase::Waiting { idle: None }, None, false);
            if let Some(round) = self.rounds.last_mut() {
                round.until = now.saturating_add(WAIT_MS);
            }
            return self.wait(harness, None, now).or(Some(Do::Watch(harness)));
        }
        let phase = round.filter(|round| round.number == number)?.phase;
        match (op, phase) {
            (SessionUpdateOp::Update, _) => self.answer(harness, true),
            (SessionUpdateOp::Resume, _) => self.answer(harness, false),
            (SessionUpdateOp::Cancel, Phase::Waiting { .. }) | (SessionUpdateOp::Read, Phase::Failed) => {
                self.drop(harness);
                None
            }
            _ => None,
        }
    }

    /// Whether the round of `harness` is about sessions lost before it, so that it ends none.
    pub fn ends_none(&self, harness: Harness) -> bool {
        self.at(harness).is_some_and(|round| round.lost)
    }

    /// Which wait of `harness` for its agents this is, while it waits.
    pub fn waits(&self, harness: Harness) -> Option<u64> {
        let round = self.at(harness)?;
        matches!(round.phase, Phase::Waiting { .. }).then_some(round.watch)
    }

    /// `running`, the agents of `harness` now, are looked at: which of them nobody had written to, now or at an earlier look
    /// of this round.
    pub fn empty(&mut self, harness: Harness, running: &[RunningIn]) -> Vec<TerminalId> {
        let Some(round) = self.rounds.iter_mut().find(|round| round.harness == harness) else {
            return Vec::new();
        };
        for at in running.iter().filter(|at| at.empty) {
            if !round.empty.contains(&at.terminal) {
                round.empty.push(at.terminal.clone());
            }
        }
        round.empty.clone()
    }

    /// Its agents at `now`.
    pub fn seen(&mut self, harness: Harness, seen: Seen, now: u64) -> Option<Do> {
        self.waits(harness)?;
        let (busy, rested) = match seen {
            Seen::Stuck(error) => return Some(self.fail(harness, error, Vec::new())),
            Seen::Busy(busy) => (busy, None),
            Seen::Idle(rested) => (Vec::new(), Some(rested)),
        };
        if let Some(round) = self.rounds.iter_mut().find(|round| round.harness == harness) {
            round.waiting_for = busy;
        }
        self.wait(harness, rested, now)
    }

    /// `harness` is current by now, so its sessions need not end.
    pub fn moot(&mut self, harness: Harness) -> Option<Do> {
        self.within(harness, Phase::Ending)?;
        self.drop(harness);
        Some(Do::Resume(harness))
    }

    /// Whether the sessions of `harness` have all ended, so that its updater runs. One that began to work, or a start or
    /// another update under way (`busy`), keeps the update waiting, watched anew; those that had ended already come back
    /// first. A round that ends no session waits for none: it is over.
    pub fn ended(&mut self, harness: Harness, ended: Result<(), ErrorBody>, now: u64) -> Vec<Do> {
        self.numbers += 1;
        let watch = self.numbers;
        let Some(round) = self.within(harness, Phase::Ending) else {
            return Vec::new();
        };
        match ended {
            Ok(()) => {
                round.phase = Phase::Updating;
                Vec::new()
            }
            Err(error) if error.code == ErrorCode::Busy && !round.lost => {
                round.watch = watch;
                match self.wait(harness, None, now) {
                    Some(over) => vec![over],
                    None => vec![Do::Resume(harness), Do::Watch(harness)],
                }
            }
            Err(error) => vec![self.fail(harness, error, Vec::new())],
        }
    }

    /// The updater of `harness` ended, or was not run.
    pub fn updated(&mut self, harness: Harness, result: UpdateResult) -> Option<Do> {
        let round = self.within(harness, Phase::Updating)?;
        if result.from.is_some()
            && let Some((from, _)) = &mut round.versions
        {
            *from = result.from.unwrap_or_default();
        }
        let error = match (result.outcome, result.error, result.manual) {
            (UpdateOutcome::Updated | UpdateOutcome::Current, ..) => {
                self.drop(harness);
                return Some(Do::Resume(harness));
            }
            (_, Some(error), _) => error,
            (_, None, Some(manual)) => ErrorBody::new(ErrorCode::UpdateFailed, manual.reason),
            (_, None, None) => ErrorBody::new(ErrorCode::UpdateFailed, "the updater told no result"),
        };
        Some(self.fail(harness, error, result.log))
    }

    /// The step under way for `harness` ended without a word.
    pub fn broke(&mut self, harness: Harness, error: ErrorBody) -> Option<Do> {
        let phase = self.at(harness)?.phase;
        matches!(phase, Phase::Waiting { .. } | Phase::Ending | Phase::Updating)
            .then(|| self.fail(harness, error, Vec::new()))
    }

    /// Whether the sessions of `harness` stay ended.
    pub fn holds(&self, harness: Harness) -> bool {
        self.at(harness).is_some_and(|round| {
            matches!(
                round.phase,
                Phase::Left | Phase::Looking | Phase::Asking | Phase::Ending | Phase::Updating
            )
        })
    }

    /// Whether there is nothing to tell or to follow.
    pub fn is_empty(&self) -> bool {
        self.rounds.is_empty()
    }

    /// The user wants everything back now: every question is answered with no, also one that was still to come. What an
    /// updater still replaces comes back after its end.
    pub fn resume_all(&mut self) -> Vec<Do> {
        let mut back = self.answer_all(false);
        self.rounds.retain(|round| {
            let looks = round.phase == Phase::Looking;
            back.extend(looks.then_some(Do::Resume(round.harness)));
            !looks
        });
        back
    }

    /// Drops the questions about harnesses of which nothing waits any more (`waiting` counts it): the tabs were closed,
    /// or resumed one by one.
    pub fn keep(&mut self, waiting: impl Fn(Harness) -> usize) {
        self.rounds
            .retain(|round| round.phase != Phase::Asking || waiting(round.harness) > 0);
    }

    /// When the question ends because nobody can be asked.
    fn unasked(&self) -> Option<u64> {
        let asks = self.rounds.iter().any(|round| round.phase == Phase::Asking);
        self.alone.filter(|_| asks).map(|alone| alone.saturating_add(APP_MS))
    }

    /// When [`Rounds::tick`] has something to do.
    pub fn wake(&self) -> Option<u64> {
        let settled = self.rounds.iter().filter_map(|round| match round.phase {
            Phase::Waiting { idle } => {
                let settled = idle.map_or(u64::MAX, |since| since.saturating_add(SETTLE_MS));
                Some(settled.min(round.until))
            }
            _ => None,
        });
        settled.chain(self.unasked()).min()
    }

    /// The time is `now`. Nobody can be asked any more: the sessions come back without an update. Its agents have been
    /// idle for long enough: the next look at them ([`Do::Watch`] goes on) ends them.
    pub fn tick(&mut self, now: u64) -> Vec<Do> {
        for round in &mut self.rounds {
            if let Phase::Waiting { idle } = &mut round.phase
                && idle.is_some_and(|since| now >= since.saturating_add(SETTLE_MS))
            {
                *idle = None;
            }
        }
        self.give_up(now);
        match self.unasked() {
            Some(at) if now >= at => self.answer_all(false),
            _ => Vec::new(),
        }
    }

    /// The rounds as the `core` event tells them; `waiting` counts the sessions that wait to come back.
    pub fn shown(&self, waiting: impl Fn(Harness) -> usize) -> Vec<SessionUpdate> {
        let shown = self.rounds.iter().map(|round| {
            let phase = match round.phase {
                Phase::Looking => SessionPhase::Checking,
                Phase::Asking => SessionPhase::Asking,
                Phase::Waiting { .. } => SessionPhase::Waiting,
                Phase::Left | Phase::Ending | Phase::Updating => SessionPhase::Updating,
                Phase::Failed => SessionPhase::Failed,
            };
            let (from, to) = round.versions.clone().unzip();
            SessionUpdate {
                harness: round.harness.key().to_owned(),
                round: round.number,
                name: round.harness.name().to_owned(),
                phase,
                from,
                to,
                sessions: u32::try_from(waiting(round.harness)).unwrap_or(u32::MAX),
                waiting_for: round.waiting_for.clone(),
                error: round.error.clone(),
                log: round.log.clone(),
            }
        });
        shown.collect()
    }
}

#[cfg(test)]
#[path = "rounds_tests.rs"]
mod tests;
