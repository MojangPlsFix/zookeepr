//! The daemon side of the agents' setup ([`crate::agent::setup`], User decisions 2026-12-22): `core serve` brings what
//! the user set up in its environment to the running build at its start and follows `[resume] harness_hooks`, and
//! performs the `setup.*` and `skill.*` requests. All of it runs on one thread, in the order it was asked for: a
//! request waits for the start's update, a switch a later one replaced is skipped, and an opt-out made while the start
//! still waits for the login shell's environment always ends removed.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::setup::SetupStatus;
use zookeepr_proto::skill::SkillStatus;
use zookeepr_proto::variables::Named;

use crate::agent::hooks::Roots;
use crate::agent::setup::sys::{self, Place};
use crate::agent::sys::Agents;
use crate::core::dispatch::SetupOp;
use crate::env::Probe;
use crate::skill::Op as SkillOp;

/// Work for the thread.
enum Job {
    /// `[resume] harness_hooks` as it is now.
    Switch(bool),
    /// Gets the switch as this thread last applied it: what the asker knew may be over by the time it runs.
    Request(Box<dyn FnOnce(bool) + Send>),
}

/// The setup of one daemon's environment.
pub(crate) struct Setup {
    /// `None` for a server that sets nothing up (it has no terminals).
    place: Option<Arc<Place>>,
    agents: Arc<Agents>,
    worker: Option<Sender<Job>>,
}

/// The thread's loop: performs each request, and applies each switch except one a later switch already replaced or
/// one equal to the last applied; returns when every sender is gone. The first switch comes before any request
/// (`Server::resume_start`); without one the hooks are off.
fn work(jobs: &Receiver<Job>, mut apply: impl FnMut(bool)) {
    let mut applied = None;
    let mut next = None;
    while let Some(job) = next.take().or_else(|| jobs.recv().ok()) {
        let mut on = match job {
            Job::Request(perform) => {
                perform(applied.unwrap_or(false));
                continue;
            }
            Job::Switch(on) => on,
        };
        for later in jobs.try_iter() {
            match later {
                Job::Switch(later) => on = later,
                request => {
                    next = Some(request);
                    break;
                }
            }
        }
        if applied != Some(on) {
            applied = Some(on);
            apply(on);
        }
    }
}

impl Setup {
    /// The setup of the environment whose user home is `home`; without `probe` there is none.
    pub(super) fn new(home: PathBuf, probe: Option<Arc<Probe>>, agents: &Arc<Agents>) -> Setup {
        let place = probe
            .as_ref()
            .and_then(|_| crate::layout::resolve_current().ok())
            .map(|layout| Arc::new(Place::new(layout, home, probe)));
        let worker = place.clone().and_then(|place| {
            let (tx, rx) = mpsc::channel();
            let agents = Arc::clone(agents);
            thread::Builder::new()
                .name("zk-setup".to_owned())
                .spawn(move || work(&rx, |on| sys::follow(&place, || place.site(), || agents.found(), on)))
                .inspect_err(|err| tracing::error!(%err, "cannot start the agents' setup"))
                .is_ok()
                .then_some(tx)
        });
        Setup {
            place,
            agents: Arc::clone(agents),
            worker,
        }
    }

    /// The harness config dirs that an agent started in `cwd` finds in a terminal with `folders` of the user's own variables
    /// ([`folders`](crate::agent::harness::folders)): what is looked up for one terminal is looked up here. It may wait for the login shell's
    /// environment; `None` for a server that sets nothing up.
    pub(crate) fn terminal_roots(&self, folders: &Named, cwd: &str) -> Option<Roots> {
        Some(self.place.as_ref()?.terminal_roots(folders, Path::new(cwd)))
    }

    /// Those of the login environment, for what belongs to no terminal: the setup and the updates. As above.
    pub(crate) fn login_roots(&self) -> Option<Roots> {
        Some(self.place.as_ref()?.roots())
    }

    /// `[resume] harness_hooks` is `on`: applied after everything asked before, unless it was the last thing done.
    pub(crate) fn sync(&self, on: bool) {
        if let Some(worker) = &self.worker {
            let _ = worker.send(Job::Switch(on));
        }
    }

    /// Runs `perform` on the thread, after everything asked before, with `[resume] harness_hooks` as it is then, and
    /// waits for its answer.
    fn run<T: Send + 'static>(
        &self,
        perform: impl FnOnce(&Place, bool) -> Result<T, ErrorBody> + Send + 'static,
    ) -> Result<T, ErrorBody> {
        let gone = || ErrorBody::new(ErrorCode::Internal, "this core sets up no agents");
        let (place, worker) = self.place.clone().zip(self.worker.as_ref()).ok_or_else(gone)?;
        let (tx, rx) = mpsc::channel();
        let job = Job::Request(Box::new(move |on| {
            let _ = tx.send(perform(&place, on));
        }));
        worker.send(job).map_err(|_| gone())?;
        rx.recv().unwrap_or_else(|_| Err(gone()))
    }

    /// Performs a `setup.*` request.
    pub(crate) fn perform(&self, op: SetupOp) -> Result<SetupStatus, ErrorBody> {
        let agents = Arc::clone(&self.agents);
        self.run(move |place, on| {
            let (site, found) = (place.site(), agents.found());
            match op {
                SetupOp::Status => Ok(sys::status(&site, &found, on)),
                SetupOp::Install(only) => sys::install(&site, &found, on, only.as_deref()),
                SetupOp::Remove(harness) => sys::remove(&site, &found, on, &harness),
                SetupOp::Answer(answer) => sys::answer(&site, &found, on, answer),
            }
        })
    }

    /// Performs a `skill.*` request.
    pub(crate) fn skill(&self, op: SkillOp) -> Result<SkillStatus, ErrorBody> {
        self.run(move |place, _| sys::skill_op(&place.site(), op))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An opt-out set while the startup update runs (waiting on the login probe) is applied after it, never before; a
    /// request asked for meanwhile runs in its turn, under the switch set before it; switches a later one replaced and
    /// repeats are skipped.
    #[test]
    fn jobs_run_in_order_and_the_last_switch_wins() {
        let (tx, rx) = mpsc::channel();
        let (done, seen) = mpsc::channel();
        tx.send(Job::Switch(true)).unwrap();
        let mut during = Some(tx);
        work(&rx, |on| {
            done.send(on.to_string()).unwrap();
            if let Some(tx) = during.take() {
                for later in [false, true, false] {
                    tx.send(Job::Switch(later)).unwrap();
                }
                let request = done.clone();
                let perform = move |on| request.send(format!("request {on}")).unwrap();
                tx.send(Job::Request(Box::new(perform))).unwrap();
                tx.send(Job::Switch(false)).unwrap();
                tx.send(Job::Switch(true)).unwrap();
            }
        });
        let seen: Vec<String> = seen.try_iter().collect();
        assert_eq!(seen, ["true", "false", "request false", "true"]);

        let (tx, rx) = mpsc::channel();
        for on in [true, true] {
            tx.send(Job::Switch(on)).unwrap();
        }
        drop(tx);
        let mut applied = Vec::new();
        work(&rx, |on| applied.push(on));
        assert_eq!(applied, [true]);
    }
}
