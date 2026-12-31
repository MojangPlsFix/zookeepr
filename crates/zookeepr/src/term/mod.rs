//! Terminal sessions in the daemon: PTY + VT, reader/writer threads, input admission (M1.T7), VT reports as
//! coalesced events (M1.T8), the spawn plan: default shell and terminal env (M1.T11), attach streams with ordered
//! repaint (M1.T9) and size ownership (M1.T10).
//!
//! Deciding code: `queue`, `coalesce`, `spawn`, `flow` (one stream's paint phases, credit window and backlog),
//! `owner` (who sets the size), `control` (`terminal.send|close` refusals and bytes), `line` (the user's unfinished
//! line), `keys` (`send-key` names) and `waiting` (`terminal wait`). IO: `signals`, `session` (one
//! terminal), `attach` (its streams' frames) and `registry` (the daemon's terminals, `terminal.*` and the attach
//! frames of every connection).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU32;
use std::time::Instant;

use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::model::{AgentStatus, EnvId, EnvPath, Retry, TermId, TermState, TerminalRec};
use zookeepr_proto::msg::EventBody;
use zookeepr_proto::variables::Place;

use crate::core::keeper::Durability;
use crate::env::Probe;

pub mod attach;
pub mod coalesce;
pub mod control;
pub mod files;
pub mod flow;
pub mod keys;
pub mod line;
pub mod look;
pub mod own_marks;
pub mod owner;
pub mod pictures;
pub mod program;
pub mod queue;
pub mod ran;
pub mod registry;
pub mod session;
pub mod signals;
pub mod spawn;
pub mod uploads;
pub mod waiting;

pub use session::{Clock, Drawer, Mark, Session, Sink, SystemClock, VtEvent};

/// What the daemon's terminals need from the server: events for subscribers, the live count for `core.status`
/// and idle exit, and the timer for coalesced VT reports.
pub trait Host: Send + Sync {
    /// Publishes `body` to every subscriber.
    fn publish(&self, body: &EventBody);
    /// Sends the app-only event `body` to every attached app; dropped when none is attached. Returns whether one got it.
    fn to_apps(&self, body: &EventBody) -> bool;
    /// Sends the app-only event `body` to the current app ([`crate::core::app::current`]); dropped when none is
    /// attached.
    fn to_current_app(&self, body: &EventBody);
    /// The live-terminal count `running` changed: the host records it read under its own lock, so of concurrent
    /// changes (a start and an exit) the last to record it records the final count, never a stale one.
    fn set_live(&self, running: &AtomicU32);
    /// Calls [`registry::Terminals::flush`] for `key` at or after `at`.
    fn flush_at(&self, key: u64, at: Instant);
    /// Wall-clock Unix ms on the daemon clock (virtual in tests).
    fn wall_ms(&self) -> u64;
    /// Whether an app shows `terminal` in a focused window now (its results are seen as they come, D39).
    fn watched(&self, terminal: &TermId) -> bool;
    /// Whether `terminal` is an app's visible tab, focused or not.
    fn on_screen(&self, terminal: &TermId) -> bool {
        self.watched(terminal)
    }
    /// A terminal's line or output changed in a way a wait may care about.
    fn wake(&self) {}
    /// Connection `conn` shows `terminal` no more: another app has it.
    fn taken_from(&self, _conn: u64, _terminal: &TermId) {}
}

/// The terminals' records in `workspace.json` (the workspace model; nothing persists without one). Changes that
/// decide resume eligibility are durable when the call returns; cosmetic ones are debounced.
pub trait Records: Send + Sync {
    /// The persisted records in list order.
    fn terminals(&self) -> Vec<TerminalRec>;
    /// Records a new terminal; durable. Returns the worktree it joined: the deepest project worktree at or above
    /// its start cwd, else that cwd.
    fn add(&self, rec: TerminalRec) -> Result<EnvPath, ErrorBody>;
    /// The project and the worktree that hold `folder`.
    fn place(&self, folder: &str) -> Place;
    /// Forgets a closed terminal; durable.
    fn remove(&self, id: &TermId) -> Result<(), ErrorBody>;
    /// [`Records::remove`] of a tab that is closed at `now_ms`, a note of which is kept ([`crate::model::closed`]);
    /// durable.
    fn close(&self, id: &TermId, now_ms: u64) -> Result<(), ErrorBody>;
    /// A running terminal ended (exit, kill) and its record takes `state`; durable. A record that is no longer
    /// running keeps its state.
    fn end(&self, id: &TermId, state: TermState) -> Result<(), ErrorBody>;
    /// A resume-relevant change to one record (state, retry, argv, process), or its pin, which moves the tab; durable.
    fn update(&self, id: &TermId, change: &mut dyn FnMut(&mut TerminalRec)) -> Result<(), ErrorBody>;
    /// The same to every record that `change` says it changed, in one durable write.
    fn update_all(&self, change: &mut dyn FnMut(&mut TerminalRec) -> bool) -> Result<(), ErrorBody>;
    /// The shell reported a new working directory (OSC 7); debounced.
    fn set_cwd(&self, id: &TermId, cwd: &str);
    /// The shell reported a finished command (OSC 133 D).
    fn command_finished(&self, id: &TermId);
    /// The user's title (`None` clears it); debounced.
    fn set_title(&self, id: &TermId, title: Option<&str>) -> Result<(), ErrorBody>;
    /// Moves the tab to `order` among its worktree's tabs, the pinned ones before the others; debounced.
    fn move_to(&self, id: &TermId, order: usize) -> Result<(), ErrorBody>;
    /// Moves the tab behind the tabs of `worktree`, a pinned one behind the pinned; durable: a removed worktree takes its tabs with it.
    fn move_to_worktree(&self, id: &TermId, worktree: &EnvPath) -> Result<(), ErrorBody>;
    /// The agent status changed (M3.A1); debounced.
    fn set_status(&self, id: &TermId, status: &AgentStatus);
    /// An agent pane reported its session id (Codex, M3.A7); durable. An id another record holds is not bound twice.
    fn set_session(&self, id: &TermId, session: &str);
}

/// The auto-resume engine's view of the terminals (M3.A8): output releases an agent's start slot, an early failed
/// exit of a resume launch is retried once its record says so, and a closed or user-stopped terminal is never
/// retried again.
pub trait Watch: Send + Sync {
    /// `id` printed output.
    fn output(&self, id: &TermId);
    /// `id`'s program ended with `exit` while its record carried `retry`: when this was a failed resume attempt,
    /// the new retry state (the record takes [`crate::resume::retry::state`] of it) and the launch that failed,
    /// else `None` (`exited`). Nothing is scheduled until [`Watch::settle`].
    fn exited(&self, id: &TermId, exit: (Option<i32>, Option<i32>), retry: Option<&Retry>) -> Option<(Retry, u64)>;
    /// The failure of `id`'s `launch` from [`Watch::exited`] was durably recorded with `retry` (its next attempt,
    /// if any, is scheduled) or was not (`None`, nothing is retried). It never affects a later launch of `id`.
    fn settle(&self, id: &TermId, launch: u64, retry: Option<&Retry>);
    /// `id` was closed, removed or stopped by the user.
    fn cancel(&self, id: &TermId);
    /// `id`'s record was made a `pending` shell (a spawned agent the user quit): it starts as soon as it can.
    fn requeue(&self, id: &TermId);
}

/// The daemon facts every new terminal needs.
#[derive(Clone, Debug)]
pub struct Facts {
    pub env: EnvId,
    /// The user's home: the working directory of a terminal created without one.
    pub home: PathBuf,
    /// The daemon's socket (`ZOOKEEPR_SOCKET`).
    pub socket: PathBuf,
    /// The directory of the `zookeepr` the terminal's CLI calls, first in `PATH`.
    pub bin_dir: PathBuf,
    /// The versioned shell-integration dir (M1.T12); `None` runs shells without integration.
    pub shell_dir: Option<PathBuf>,
    /// The environment probe `core serve` ran once at its start: terminals get the user's login-shell `PATH`
    /// from it instead of the daemon's own. `None` for servers that are not `core serve`.
    pub probe: Option<Arc<Probe>>,
    /// What the records report now (a WSL daemon is `durable` only while its keeper is connected).
    pub persistence: Durability,
    /// Where a resumed shell's hand-typed agent comes back from (D41); `None` (not `core serve`) resumes shells
    /// without their agents.
    pub resume: Option<Relaunch>,
    /// `<state>/files`: the per-terminal files dirs of `terminal.put_file` ([`files`]); `None` keeps none and
    /// refuses the request.
    pub files: Option<PathBuf>,
}

/// The launch files' dir and the `zookeepr` whose `__resume` runs them ([`crate::agent::relaunch`]).
#[derive(Clone, Debug)]
pub struct Relaunch {
    pub dir: PathBuf,
    pub helper: PathBuf,
}

impl Relaunch {
    /// The instance whose state dir is `state` resumes through `helper`. The launch files a previous daemon left are
    /// swept once the held terminals were adopted ([`registry::Terminals::sweep_launches`]).
    pub fn at(state: &std::path::Path, helper: PathBuf) -> Self {
        Self {
            dir: crate::agent::relaunch_sys::dir(state),
            helper,
        }
    }
}

/// How long [`registry::Terminals::discard`] waits for the killed programs.
#[derive(Clone, Copy)]
pub struct ExitWait<'a> {
    pub within: std::time::Duration,
    /// The clock `within` is measured on (monotonic ms): the daemon clock, virtual under the test clock. `None`
    /// measures real time.
    pub clock: Option<&'a dyn Fn() -> u64>,
    /// A test hold (`worktree.remove.wait_exit`): while it answers true, the programs count as running.
    pub held: Option<&'a dyn Fn() -> bool>,
}

impl ExitWait<'_> {
    /// Up to `within` of real time.
    pub fn real(within: std::time::Duration) -> Self {
        ExitWait {
            within,
            clock: None,
            held: None,
        }
    }
}
