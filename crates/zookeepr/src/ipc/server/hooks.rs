//! The daemon side of the session hooks ([`crate::agent::hooks`], D41, User decisions 2026-12-19): `core serve`
//! keeps them installed in its environment's harness config dirs while `[resume] harness_hooks` is on, removes
//! its own entries when it is turned off, and shows the one-time notice to the first app that views it once they
//! are in place. The file work runs on one thread of its own (it may wait for the login shell's environment),
//! which applies the switches in the order they were set, skipping those a later one replaced, so an opt-out made
//! while the startup install still waits always ends removed. An instance using the real home shares the entry with
//! every other one there and records that it keeps it; its opt-out leaves what another one keeps
//! ([`hooks::owners`]).

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use zookeepr_proto::msg::EventBody;
use zookeepr_proto::notify::Notify;

use crate::agent::harness::{self, Harness};
use crate::agent::hooks::{self, Roots, sys};
use crate::env::Probe;
use crate::ipc::hub::Hub;
use crate::term::spawn::Os;

/// Where an instance's hooks go and where it keeps the notice's state.
#[derive(Clone)]
struct Place {
    /// The isolated `ZOOKEEPR_HOME` when the instance may not touch the real home, the user's home, the state dir.
    isolated: Option<PathBuf>,
    home: PathBuf,
    state: PathBuf,
    /// The instance's identity: its `ZOOKEEPR_HOME`, else its state dir, and the hash8 of that.
    instance: PathBuf,
    instance8: String,
    probe: Option<Arc<Probe>>,
}

#[derive(Default)]
struct State {
    /// The harnesses whose hooks are in place, and whether the notice still waits for an app.
    installed: Vec<Harness>,
    notice_due: bool,
}

/// The session hooks of one daemon.
pub(crate) struct Hooks {
    /// The notice's state dir; `None` for a server that keeps no hooks.
    dir: Option<PathBuf>,
    hub: Arc<Hub>,
    state: Arc<Mutex<State>>,
    /// The switches for the worker.
    worker: Option<Sender<bool>>,
    /// Where the hooks go, for the harness config dirs; `None` for a server that keeps no hooks.
    place: Option<Place>,
}

/// The worker's loop: applies each switch received through `apply`, except one a later switch already replaced
/// or one equal to the last applied; returns when every sender is gone.
fn reconcile(switches: &Receiver<bool>, mut apply: impl FnMut(bool)) {
    let mut applied = None;
    while let Ok(mut on) = switches.recv() {
        while let Ok(later) = switches.try_recv() {
            on = later;
        }
        if applied != Some(on) {
            applied = Some(on);
            apply(on);
        }
    }
}

impl Hooks {
    /// The hooks of `core serve` (`probe` set) in the current instance, with their worker; any other server keeps
    /// none.
    pub(crate) fn new(hub: Arc<Hub>, home: PathBuf, probe: Option<Arc<Probe>>) -> Hooks {
        let place = probe
            .as_ref()
            .and_then(|_| crate::layout::resolve_current().ok())
            .map(|layout| Place {
                isolated: layout.home.clone().filter(|_| !layout.real_home),
                home,
                instance: layout.home.clone().unwrap_or_else(|| layout.state.clone()),
                state: layout.state,
                instance8: layout.instance8,
                probe,
            });
        let state = Arc::<Mutex<State>>::default();
        let dir = place.as_ref().map(|place| place.state.clone());
        let kept = place.clone();
        let worker = place.and_then(|place| {
            let (tx, rx) = mpsc::channel();
            let (state, hub) = (Arc::clone(&state), Arc::clone(&hub));
            let spawned = thread::Builder::new()
                .name("zk-hooks".to_owned())
                .spawn(move || reconcile(&rx, |on| apply(&place, &state, &hub, on)));
            match spawned {
                Ok(_) => Some(tx),
                Err(err) => {
                    tracing::error!(%err, "cannot start the session hook sync");
                    None
                }
            }
        });
        Hooks {
            dir,
            hub,
            state,
            worker,
            place: kept,
        }
    }

    /// The transcript file of session `id` of `harness` started in `cwd`, in this environment's config dirs (it may
    /// wait for the login shell's environment); `None` when zookeepr cannot tell, as for a server that keeps no hooks.
    pub(crate) fn transcript(&self, harness: Harness, cwd: &str, id: &str) -> Option<PathBuf> {
        let dir = harness.spec().transcript?.dir;
        harness::session_file(harness, dir(&self.roots()?), cwd, id)
    }

    /// The harness config dirs of this environment (it may wait for the login shell's environment); `None` for a
    /// server that keeps no hooks.
    pub(crate) fn roots(&self) -> Option<Roots> {
        let place = self.place.as_ref()?;
        Some(sys::login_roots(
            place.isolated.as_deref(),
            &place.home,
            place.probe.as_deref(),
        ))
    }

    /// Installs (`on`) or removes the hooks, after any switch set before, unless that was the last thing done.
    pub(crate) fn sync(&self, on: bool) {
        if let Some(worker) = &self.worker {
            let _ = worker.send(on);
        }
    }

    /// An app viewed this environment: the one-time notice goes to it if it is due.
    pub(crate) fn app_viewed(&self) {
        if let Some(dir) = &self.dir {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            show(&self.hub, &mut state, dir);
        }
    }
}

/// Installs (`on`) or removes the hooks of `place` and records what is in place, on the worker.
fn apply(place: &Place, state: &Mutex<State>, hub: &Hub, on: bool) {
    let roots = sys::login_roots(place.isolated.as_deref(), &place.home, place.probe.as_deref());
    // An isolated instance's hooks are its own; the real harness dirs are shared with every other instance there.
    let real = place
        .isolated
        .is_none()
        .then(|| sys::real_home(&place.home, place.probe.as_deref()));
    let done = sys::sync_instance(&roots, real.as_ref(), (&place.instance, &place.instance8), Os::HOST, on);
    tracing::info!(on, ?done, "session hooks synced");
    let installed: Vec<Harness> = done
        .iter()
        .filter(|(_, _, done)| matches!(done, sys::Done::Installed | sys::Done::Kept))
        .map(|(harness, _, _)| *harness)
        .collect();
    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
    state.notice_due = on && !installed.is_empty() && !sys::noticed(&place.state);
    state.installed = installed;
    show(hub, &mut state, &place.state);
}

/// Shows the due notice to the attached app; once shown it is recorded and never shown again.
fn show(hub: &Hub, state: &mut State, dir: &std::path::Path) {
    if !state.notice_due {
        return;
    }
    let Some((title, body)) = hooks::notice(&state.installed) else {
        return;
    };
    let shown = hub.to_app(&EventBody::Notify(Notify {
        terminal: None,
        title: Some(title),
        body,
    }));
    if shown {
        state.notice_due = false;
        sys::set_noticed(dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An opt-out set while the startup install runs (waiting on the login probe) is applied after it, never
    /// before; switches a later one replaced and repeats are skipped.
    #[test]
    fn switches_apply_in_order_and_the_last_one_wins() {
        let (tx, rx) = mpsc::channel();
        tx.send(true).unwrap();
        let mut during = Some(tx);
        let mut applied = Vec::new();
        reconcile(&rx, |on| {
            applied.push(on);
            if let Some(tx) = during.take() {
                for later in [false, true, false] {
                    tx.send(later).unwrap();
                }
            }
        });
        assert_eq!(applied, [true, false]);

        let (tx, rx) = mpsc::channel();
        for on in [true, true] {
            tx.send(on).unwrap();
        }
        drop(tx);
        let mut applied = Vec::new();
        reconcile(&rx, |on| applied.push(on));
        assert_eq!(applied, [true]);
    }
}
