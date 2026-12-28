//! Hold points (testing/E2E.md §2.10, `test-hooks` builds only): `ZOOKEEPR_TEST_HOLD=<point>[,<point>…]` holds
//! the named steps open until the wire method `test.release {point}` releases them.
//!
//! - `worktree.create` blocks a create before it touches git, so the CLI's deadline passes with the operation
//!   still pending (`timeout` with its `op_…` id, INT-04).
//! - `worktree.remove.wait_exit` makes the bounded exit wait of a removal count the worktree's terminals as
//!   still running, so the wait ends in `timeout` once the daemon clock passes its bound (E2E-07, AC-WTREE-21).
//! - `resume.spawn` blocks a resume launch after its plan, right before it starts the program (it already counts
//!   as starting), so a user stop, a close or `restart_if_idle` lands while the launch is under way.
//! - `agent.session_ready` blocks an update with open sessions once its versions were read, right before it ends the first
//!   one, so an agent begins to work or the app quits in between.
//! - `agent.session_update` blocks an update with open sessions once those were told to end, before it waits for them and
//!   runs the updater, so a kill of the core lands in between.
//! - `agent.wait` blocks an `agent wait` once it watches its agents and before it first looks at what changed, so
//!   changes that are over before it looks (a short blocked spell, an exit and a resume) land meanwhile.
//! - `usage.fetch` blocks the answer of the usage fixture transport (`usage::fixture_sys`) to a logged request, so
//!   a manual reload lands while an automatic fetch is in flight (E2E-10, AC-USE-33).
//! - `git.apply` blocks a finished git refresh before it is applied, so the app looks at another worktree meanwhile.
//! - `serve.signals` blocks `core serve` once it serves, before its stop takes SIGTERM, so a TERM lands in the
//!   window between the socket answering and the drain being reachable (AC-CORE-19).
//! - `serve.drain` blocks `core serve` once a stop is accepted, before it drains, so a kill or a second start lands
//!   while the old core still holds `core.lock` (AC-PERSIST-14, AC-UPG-13).
//! - `terminal.list`, `project.list`, `terminal.new`, `agent.spawn`, `project.add`, `worktree.hide` (a method's
//!   name), `op.done` (a `worktree.create`'s result) hold that reply once it is made, before it is queued, so a
//!   change published meanwhile has to reach the client's copy of the list or record (AC-PROTO-47).
//!
//! [`Holds`] itself names no point: the names, the variable and the wire method exist only with the feature, so
//! none reaches a release binary (`just no-test-hooks`); there every hold is off.

use std::collections::BTreeSet;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

/// The hook variable.
#[cfg(feature = "test-hooks")]
pub const HOLD_HOOK: &str = "ZOOKEEPR_TEST_HOLD";
/// The wire method that releases a point.
#[cfg(feature = "test-hooks")]
pub const TEST_RELEASE: &str = "test.release";
#[cfg(feature = "test-hooks")]
pub const WORKTREE_CREATE: &str = "worktree.create";
#[cfg(feature = "test-hooks")]
pub const REMOVE_WAIT_EXIT: &str = "worktree.remove.wait_exit";
#[cfg(feature = "test-hooks")]
pub const RESUME_SPAWN: &str = "resume.spawn";
#[cfg(feature = "test-hooks")]
pub const SESSION_READY: &str = "agent.session_ready";
#[cfg(feature = "test-hooks")]
pub const SESSION_UPDATE: &str = "agent.session_update";
#[cfg(feature = "test-hooks")]
pub const AGENT_WAIT: &str = "agent.wait";
#[cfg(feature = "test-hooks")]
pub const GIT_APPLY: &str = "git.apply";
#[cfg(feature = "test-hooks")]
pub const SERVE_SIGNALS: &str = "serve.signals";
#[cfg(feature = "test-hooks")]
pub const SERVE_DRAIN: &str = "serve.drain";

/// `test.release` params (the method itself is routed in `test-hooks` builds only).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ReleaseParams {
    pub point: String,
}

/// `test.release` result: whether the point was held.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ReleaseResult {
    pub released: bool,
}

/// The armed hold points of one daemon.
#[derive(Debug, Default)]
pub struct Holds {
    held: Mutex<BTreeSet<String>>,
    released: Condvar,
}

impl Holds {
    /// The points of a `ZOOKEEPR_TEST_HOLD` value: comma-separated, blanks ignored.
    pub fn parse(spec: &str) -> Holds {
        Holds {
            held: Mutex::new(
                spec.split(',')
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .map(str::to_owned)
                    .collect(),
            ),
            released: Condvar::new(),
        }
    }

    /// The daemon's holds: `ZOOKEEPR_TEST_HOLD` in `test-hooks` builds, none otherwise.
    pub fn from_env() -> Holds {
        #[cfg(feature = "test-hooks")]
        if let Ok(spec) = std::env::var(HOLD_HOOK) {
            return Holds::parse(&spec);
        }
        Holds::default()
    }

    fn lock(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether `point` is held now.
    pub fn held(&self, point: &str) -> bool {
        self.lock().contains(point)
    }

    /// Releases `point`; whether it was held. Every step waiting on it goes on.
    pub fn release(&self, point: &str) -> bool {
        let was = self.lock().remove(point);
        self.released.notify_all();
        was
    }

    /// Blocks while `point` is held; logs that it waits (tests read `core.log` to know the step reached it).
    pub fn wait(&self, point: &str) {
        let mut held = self.lock();
        if held.contains(point) {
            tracing::info!("test hold: {point} waits for its release");
        }
        while held.contains(point) {
            held = self.released.wait(held).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// `worktree.create` waits here before it touches git.
    pub fn before_create(&self) {
        #[cfg(feature = "test-hooks")]
        self.wait(WORKTREE_CREATE);
    }

    /// A resume launch waits here before it starts its program.
    pub fn before_resume_launch(&self) {
        #[cfg(feature = "test-hooks")]
        self.wait(RESUME_SPAWN);
    }

    /// An update with open sessions waits here before it ends any.
    pub fn before_session_end(&self) {
        #[cfg(feature = "test-hooks")]
        self.wait(SESSION_READY);
    }

    /// An update with open sessions waits here once they were told to end.
    pub fn before_session_update(&self) {
        #[cfg(feature = "test-hooks")]
        self.wait(SESSION_UPDATE);
    }

    /// An `agent wait` waits here once it watches its agents.
    pub fn before_agent_wait(&self) {
        #[cfg(feature = "test-hooks")]
        self.wait(AGENT_WAIT);
    }

    /// A list or record reply named `method` waits here once it is made, before it is queued.
    pub fn listed(&self, method: &str) {
        #[cfg(feature = "test-hooks")]
        self.wait(method);
        #[cfg(not(feature = "test-hooks"))]
        let _ = method;
    }

    /// A finished git refresh waits here before it is applied.
    pub fn before_git_apply(&self) {
        #[cfg(feature = "test-hooks")]
        self.wait(GIT_APPLY);
    }

    /// `core serve` waits here once it serves, before its stop takes SIGTERM.
    pub fn before_signals(&self) {
        #[cfg(feature = "test-hooks")]
        self.wait(SERVE_SIGNALS);
    }

    /// `core serve` waits here once a stop is accepted, before it drains.
    pub fn before_drain(&self) {
        #[cfg(feature = "test-hooks")]
        self.wait(SERVE_DRAIN);
    }

    /// Whether a removal's exit wait counts the terminals as running (`worktree.remove.wait_exit`).
    pub fn exit_wait_held(&self) -> bool {
        #[cfg(feature = "test-hooks")]
        return self.held(REMOVE_WAIT_EXIT);
        #[cfg(not(feature = "test-hooks"))]
        false
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    #[test]
    fn parse_keeps_named_points_only() {
        let holds = Holds::parse(" a.b , ,c,");
        assert!(holds.held("a.b"));
        assert!(holds.held("c"));
        assert!(!holds.held(""));
        assert!(!holds.held("a"));
        assert!(!Holds::parse("").held(""));
        assert!(!Holds::default().held("a.b"));
    }

    #[test]
    fn release_reports_whether_held_and_only_once() {
        let holds = Holds::parse("x,y");
        assert!(holds.release("x"));
        assert!(!holds.held("x"));
        assert!(holds.held("y"), "other points stay held");
        assert!(!holds.release("x"), "a second release finds nothing");
        assert!(!holds.release("z"));
    }

    #[test]
    fn wait_blocks_until_released() {
        let holds = Arc::new(Holds::parse("p"));
        let (tx, rx) = mpsc::channel();
        let waiter = {
            let holds = Arc::clone(&holds);
            std::thread::spawn(move || {
                holds.wait("p");
                let _ = tx.send(());
            })
        };
        assert!(
            rx.recv_timeout(Duration::from_millis(50)).is_err(),
            "held: still waiting"
        );
        assert!(holds.release("p"));
        assert!(
            rx.recv_timeout(Duration::from_secs(5)).is_ok(),
            "released: the wait ends"
        );
        assert!(waiter.join().is_ok());
    }

    #[test]
    fn wait_on_a_free_point_returns_at_once() {
        Holds::parse("other").wait("p");
        Holds::default().before_create();
    }

    #[test]
    fn named_points_follow_the_feature() {
        let all = "worktree.create,worktree.remove.wait_exit";
        let holds = Holds::parse(all);
        assert_eq!(holds.exit_wait_held(), cfg!(feature = "test-hooks"));
        assert!(!Holds::parse("worktree.create").exit_wait_held());
        assert_eq!(
            crate::core::dispatch::Method::route("test.release").is_some(),
            cfg!(feature = "test-hooks")
        );
    }

    #[cfg(feature = "test-hooks")]
    #[test]
    fn create_waits_for_its_release() {
        let holds = Arc::new(Holds::parse(WORKTREE_CREATE));
        let (tx, rx) = mpsc::channel();
        let waiter = {
            let holds = Arc::clone(&holds);
            std::thread::spawn(move || {
                holds.before_create();
                let _ = tx.send(());
            })
        };
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
        assert!(holds.release(WORKTREE_CREATE));
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
        assert!(waiter.join().is_ok());
        assert!(!holds.exit_wait_held());
        assert!(Holds::parse(REMOVE_WAIT_EXIT).exit_wait_held());
    }
}
