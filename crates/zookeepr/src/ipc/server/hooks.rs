//! The daemon side of the session hooks ([`crate::agent::hooks`], D41, User decisions 2026-12-19): `core serve`
//! keeps them installed in its environment's harness config dirs while `[resume] harness_hooks` is on, removes
//! its own entries when it is turned off, and shows the one-time notice to the first app that views it once they
//! are in place. The file work runs on a thread of its own (it may wait for the login shell's environment).

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use zookeepr_proto::msg::EventBody;
use zookeepr_proto::notify::Notify;

use crate::agent::harness::Harness;
use crate::agent::hooks::{self, Roots, sys};
use crate::env::Probe;
use crate::ipc::hub::Hub;
use crate::term::spawn::Os;

/// Where an instance's hooks go and where it keeps the notice's state.
struct Place {
    /// The isolated `ZOOKEEPR_HOME` when the instance may not touch the real home, the user's home, the state dir.
    isolated: Option<PathBuf>,
    home: PathBuf,
    state: PathBuf,
    probe: Option<Arc<Probe>>,
}

#[derive(Default)]
struct State {
    /// The last switch applied.
    applied: Option<bool>,
    /// The harnesses whose hooks are in place, and whether the notice still waits for an app.
    installed: Vec<Harness>,
    notice_due: bool,
}

/// The session hooks of one daemon.
pub(crate) struct Hooks {
    place: Option<Place>,
    hub: Arc<Hub>,
    state: Arc<Mutex<State>>,
}

impl Hooks {
    /// The hooks of `core serve` (`probe` set) in the current instance; any other server keeps none.
    pub(crate) fn new(hub: Arc<Hub>, home: PathBuf, probe: Option<Arc<Probe>>) -> Hooks {
        let place = probe
            .as_ref()
            .and_then(|_| crate::layout::resolve_current().ok())
            .map(|layout| Place {
                isolated: layout.home.clone().filter(|_| !layout.real_home),
                home,
                state: layout.state,
                probe,
            });
        Hooks {
            place,
            hub,
            state: Arc::default(),
        }
    }

    /// Installs (`on`) or removes the hooks, unless that was the last thing done.
    pub(crate) fn sync(&self, on: bool) {
        let Some(place) = &self.place else {
            return;
        };
        {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if state.applied == Some(on) {
                return;
            }
            state.applied = Some(on);
        }
        let (state, hub) = (Arc::clone(&self.state), Arc::clone(&self.hub));
        let (isolated, home, dir, probe) = (
            place.isolated.clone(),
            place.home.clone(),
            place.state.clone(),
            place.probe.clone(),
        );
        let spawned = thread::Builder::new().name("zk-hooks".to_owned()).spawn(move || {
            let var = |name: &str| {
                probe
                    .as_deref()
                    .and_then(|p| p.login_var(name))
                    .map(str::to_owned)
                    .or_else(|| {
                        crate::pty::base_env()
                            .into_iter()
                            .find(|(k, _)| k.to_str().is_some_and(|k| Os::HOST.is(k, name)))
                            .and_then(|(_, v)| v.into_string().ok())
                    })
            };
            let roots: Roots = hooks::roots(isolated.as_deref(), &home, &var);
            let done = sys::sync(&roots, Os::HOST, on);
            tracing::info!(on, ?done, "session hooks synced");
            let installed: Vec<Harness> = done
                .iter()
                .filter(|(_, done)| matches!(done, sys::Done::Installed | sys::Done::Kept))
                .map(|(harness, _)| *harness)
                .collect();
            let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
            state.notice_due = on && !installed.is_empty() && !sys::noticed(&dir);
            state.installed = installed;
            show(&hub, &mut state, &dir);
        });
        if let Err(err) = spawned {
            tracing::error!(%err, "cannot start the session hook sync");
        }
    }

    /// An app viewed this environment: the one-time notice goes to it if it is due.
    pub(crate) fn app_viewed(&self) {
        if let Some(place) = &self.place {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            show(&self.hub, &mut state, &place.state);
        }
    }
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
