//! Daemon start (PLAN §Autostart 3, §Persistence and auto-resume; D10, D41, RA-F5): classify the start from the
//! previous `core.json`, commit the unclean-start marker and crash window **synchronously**, reconcile the
//! persisted terminal states, and only then bind (and later spawn).
//!
//! Pure decisions ([`classify`], [`reconcile_state`], [`CoreRecord::next`]) plus [`start`], which sequences them
//! over a [`StartIo`] so the order is fixed in one place and testable with recording IO.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::mgmt::StartClass;
use zookeepr_proto::model::{TermState, TerminalRec};
use zookeepr_proto::statefile::StateFile;

use super::boot::BootFacts;

/// The `core.json` schema version this build reads and writes.
pub const CORE_VERSION: u32 = StateFile::Core.version();

/// The rolling crash window (PLAN start-classification table).
pub const CRASH_WINDOW_MS: u64 = 5 * 60 * 1000;

/// Unclean starts inside [`CRASH_WINDOW_MS`] that make a crash loop (safe mode).
pub const CRASH_LOOP_STARTS: usize = 3;

/// The `stopped` reason of a record whose resume retries were already exhausted.
pub const RESUME_FAILED: &str = "resume_failed";

/// `core.json`: the daemon's own state. Keys owned by other features (`settings`, `display`) pass through.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreRecord {
    pub version: u32,
    pub pid: u32,
    pub build: String,
    pub proto: u32,
    pub started_ms: u64,
    #[serde(default)]
    pub boot_id: Option<String>,
    #[serde(default)]
    pub boot_time_ms: Option<u64>,
    /// `false` from the start-up commit until a planned shutdown has flushed everything.
    pub clean_exit: bool,
    /// Wall-clock times of recent unclean starts, oldest first.
    #[serde(default)]
    pub unclean_starts_ms: Vec<u64>,
    /// The run dir of this start, where its PTY holders are: the next start looks there too.
    #[serde(default)]
    pub run_dir: Option<String>,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// What this process is, for its `core.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    pub pid: u32,
    pub build: String,
    pub proto: u32,
    /// Wall-clock now, Unix ms.
    pub now_ms: u64,
    pub boot: BootFacts,
    pub run_dir: String,
}

impl CoreRecord {
    /// The record this start commits: `clean_exit:false` and the updated crash window; other keys carry over.
    pub fn next(prev: Option<&CoreRecord>, facts: &Facts, unclean_starts_ms: Vec<u64>) -> CoreRecord {
        CoreRecord {
            version: CORE_VERSION,
            pid: facts.pid,
            build: facts.build.clone(),
            proto: facts.proto,
            started_ms: facts.now_ms,
            boot_id: facts.boot.id.clone(),
            boot_time_ms: facts.boot.time_ms,
            clean_exit: false,
            unclean_starts_ms,
            run_dir: Some(facts.run_dir.clone()),
            rest: prev.map(|p| p.rest.clone()).unwrap_or_default(),
        }
    }
}

/// Whether the machine started since `prev` did: both boot ids are known and differ.
pub fn rebooted(prev: &CoreRecord, boot_id: Option<&str>) -> bool {
    matches!((prev.boot_id.as_deref(), boot_id), (Some(was), Some(now)) if was != now)
}

/// One run of a terminal's program: the terminal, and the pid and start time of its first process.
pub type Run = (TerminalId, (u32, u64));

/// The runs in `records` that a boot since then ended: all but those of the terminals a PTY holder keeps (`kept`).
pub fn ended_by_boot(records: &[TerminalRec], kept: impl Fn(&str) -> bool) -> Vec<Run> {
    let ended = records.iter().filter(|rec| !kept(rec.id.as_str()));
    ended.filter_map(|rec| Some((rec.id.clone(), rec.pid_start?))).collect()
}

/// Classifies a start from the previous record and returns the crash window to commit.
///
/// - No previous record, or `clean_exit:true` → `clean` (nothing is added to the window).
/// - Otherwise the start is unclean: `now` joins the window; a changed boot id (both known) is `reboot` and drops
///   only entries older than the new boot; the same boot is `crash` whatever the clocks say.
/// - `CRASH_LOOP_STARTS` entries within the last `CRASH_WINDOW_MS` → `crash_loop`, whatever the boot ids say.
pub fn classify(prev: Option<&CoreRecord>, boot: &BootFacts, now_ms: u64) -> (StartClass, Vec<u64>) {
    let Some(prev) = prev else {
        return (StartClass::Clean, Vec::new());
    };
    let recent = |t: &u64| now_ms.saturating_sub(*t) <= CRASH_WINDOW_MS;
    let mut window: Vec<u64> = prev.unclean_starts_ms.iter().copied().filter(recent).collect();
    if prev.clean_exit {
        return (StartClass::Clean, window);
    }
    let rebooted = rebooted(prev, boot.id.as_deref());
    if rebooted && let Some(booted) = boot.time_ms {
        window.retain(|t| *t >= booted);
    }
    window.push(now_ms);
    // The newest entries decide; older ones can never matter again.
    let keep = window.len().saturating_sub(CRASH_LOOP_STARTS);
    window.drain(..keep);
    let class = if window.len() >= CRASH_LOOP_STARTS {
        StartClass::CrashLoop
    } else if rebooted {
        StartClass::Reboot
    } else {
        StartClass::Crash
    };
    (class, window)
}

/// The state a persisted record takes at start (PLAN §Autostart 3.iv): what was running or about to run in the
/// previous process is `lost`, unless its resume retries were already exhausted (`stopped{resume_failed}`).
/// `exited`, `stopped` and `lost` stay as they are. A running record whose program a PTY holder still runs (`held`)
/// stays running: the new core adopts it.
pub fn reconcile_state(rec: &TerminalRec, held: bool) -> Option<TermState> {
    match rec.state {
        TermState::Running if held => None,
        TermState::Running | TermState::Pending | TermState::Backoff => {
            Some(if rec.retry.as_ref().is_some_and(|retry| !retry.eligible) {
                TermState::Stopped {
                    reason: RESUME_FAILED.to_owned(),
                }
            } else {
                TermState::Lost
            })
        }
        TermState::Exited { .. } | TermState::Lost | TermState::Stopped { .. } | TermState::Unknown => None,
    }
}

/// A start step, for errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    ReadCore,
    ReadRecords,
    TakeOver,
    CommitCore,
    Reconcile,
    Bind,
    Resume,
    Serve,
}

/// A start that cannot go on; the daemon exits non-zero.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartError {
    pub step: Step,
    pub message: String,
}

/// The IO of a start. Every method is synchronous: when it returns, its effect is durable.
pub trait StartIo {
    type Bound;
    /// The previous `core.json` (with `.bak` recovery); `None` on a first start.
    fn read_core(&mut self) -> Result<Option<CoreRecord>, String>;
    /// Loads `workspace.json` (with `.bak` recovery).
    fn read_records(&mut self) -> Result<(), String>;
    /// Takes over every PTY holder still running (`previous` is the last start's record); fails when one that lives
    /// cannot be taken over.
    fn take_over(&mut self, previous: Option<&CoreRecord>) -> Result<(), String>;
    /// Publishes `core.json`, directory fsync included.
    fn commit_core(&mut self, record: &CoreRecord) -> Result<(), String>;
    /// Applies [`reconcile_state`] to every record and publishes the result.
    fn reconcile(&mut self) -> Result<(), String>;
    /// Binds the socket for a daemon that started as `class` with the committed `core`; nothing is served yet.
    fn bind(&mut self, core: &CoreRecord, class: StartClass) -> Result<Self::Bound, String>;
    /// Adopts the held terminals, then plans the auto-resume of the lost ones (nothing in `safe_mode`) and commits
    /// the plan; fails when a held program cannot be adopted.
    fn plan_resume(&mut self, bound: &Self::Bound, safe_mode: bool) -> Result<(), String>;
    /// Starts serving requests.
    fn serve(&mut self, bound: &mut Self::Bound) -> Result<(), String>;
}

/// A committed, bound start.
#[derive(Debug)]
pub struct Started<B> {
    pub class: StartClass,
    /// Nothing may be resumed (`crash_loop`).
    pub safe_mode: bool,
    pub core: CoreRecord,
    pub bound: B,
}

/// Runs a start in the one safe order: read both files → take over the PTY holders → classify → commit `core.json` →
/// reconcile → bind → plan the resume → serve. A holder that cannot be taken over stops the start before anything is
/// written. Nothing is bound (so nothing can be spawned) before the marker commit returned, and the resume plan is
/// committed before any request is served, so none can interleave with it.
pub fn start<I: StartIo>(io: &mut I, facts: &Facts) -> Result<Started<I::Bound>, StartError> {
    let at = |step| move |message| StartError { step, message };
    let prev = io.read_core().map_err(at(Step::ReadCore))?;
    io.read_records().map_err(at(Step::ReadRecords))?;
    io.take_over(prev.as_ref()).map_err(at(Step::TakeOver))?;
    let (class, window) = classify(prev.as_ref(), &facts.boot, facts.now_ms);
    let core = CoreRecord::next(prev.as_ref(), facts, window);
    io.commit_core(&core).map_err(at(Step::CommitCore))?;
    io.reconcile().map_err(at(Step::Reconcile))?;
    let mut bound = io.bind(&core, class).map_err(at(Step::Bind))?;
    let safe_mode = class == StartClass::CrashLoop;
    io.plan_resume(&bound, safe_mode).map_err(at(Step::Resume))?;
    io.serve(&mut bound).map_err(at(Step::Serve))?;
    Ok(Started {
        class,
        safe_mode,
        core,
        bound,
    })
}

#[cfg(test)]
#[path = "startup_tests.rs"]
mod tests;
