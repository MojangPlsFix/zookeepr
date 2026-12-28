//! The apps among the hub's clients (`core::app`): their views, and the events only they get. What asks for one window
//! goes to the current app; what tells something goes to every app, whichever computer it runs on.

use std::sync::Arc;
use std::time::Duration;

use zookeepr_proto::app_ask::AppOp;
use zookeepr_proto::clone::CloneState;
use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::handshake::Role;
use zookeepr_proto::ids::{ProjectId, TerminalId, WorktreeId};
use zookeepr_proto::msg::{Activate, AppView, Display, EventBody, FocusOutcome};

use super::super::conn::encode;
use super::{ClientId, EventRef, Hub, Registry};
use crate::core::app::{self, AppConn, Place};
use crate::core::settings::{Prefs, Push};

impl Registry {
    /// The app connections. One that is silent shows nothing: its last view is from before it went to sleep.
    fn apps(&self) -> impl Iterator<Item = AppConn<'_>> {
        let conns = self.clients.iter().map(|(&id, e)| {
            let silent = e.queue.silent();
            AppConn {
                id,
                role: e.role,
                subscribed: e.subscribed,
                view: e.view.as_ref().filter(|_| !silent),
                focused: if silent { 0 } else { e.focused },
                place: e.place,
            }
        });
        conns.filter(|conn| conn.role == Some(Role::App))
    }

    /// The current app connection.
    pub(super) fn app(&self) -> Option<AppConn<'_>> {
        app::current(self.apps())
    }
}

/// How long the app has to say what became of a `--focus`.
const SHOW_ANSWERS: Duration = Duration::from_secs(2);

/// What became of a `--focus`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Focused {
    pub focused: bool,
    pub outcome: Option<FocusOutcome>,
}

impl Focused {
    /// Writes it into a result.
    pub fn write(self, value: &mut serde_json::Value) {
        value["focused"] = self.focused.into();
        if let Some(outcome) = self.outcome.and_then(|outcome| serde_json::to_value(outcome).ok()) {
            value["focus"] = outcome;
        }
    }
}

impl Hub {
    /// The clones the `core` banner tells of from now on.
    pub(crate) fn set_clones(&self, clones: Vec<CloneState>) {
        self.lock().waiting.clones = clones;
    }

    /// The apps whose window is visible and focused, each with the project it shows.
    pub(crate) fn focused(&self) -> Vec<(ClientId, Option<ProjectId>)> {
        let reg = self.lock();
        let views = reg.apps().filter_map(|app| Some((app.id, app.view?)));
        let focused = views.filter(|(_, view)| view.visible && view.focused);
        focused.map(|(id, view)| (id, view.selected_project.clone())).collect()
    }

    /// The worktrees selected in the windows that are visible and focused.
    pub(crate) fn focused_worktrees(&self) -> Vec<WorktreeId> {
        let reg = self.lock();
        let views = reg.apps().filter_map(|app| app.view);
        let focused = views.filter(|view| view.visible && view.focused);
        focused.filter_map(|view| view.selected_worktree.clone()).collect()
    }

    /// The worktrees selected in the windows that are visible, focused or not.
    pub(crate) fn visible_worktrees(&self) -> Vec<WorktreeId> {
        let reg = self.lock();
        let views = reg.apps().filter_map(|app| app.view);
        let visible = views.filter(|view| view.visible);
        visible.filter_map(|view| view.selected_worktree.clone()).collect()
    }

    /// Whether `shows` holds for the view of any app.
    pub(crate) fn any_view(&self, shows: impl Fn(&AppView) -> bool) -> bool {
        self.lock().apps().any(|app| app.view.is_some_and(&shows))
    }

    /// Keeps `view` as client `id`'s `app.view` until it sends another or disconnects; returns the one before.
    pub(crate) fn set_view(&self, id: ClientId, view: AppView) -> Option<AppView> {
        let mut reg = self.lock();
        reg.views += 1;
        let order = reg.views;
        let entry = reg.clients.get_mut(&id)?;
        if view.focused {
            entry.focused = order;
        }
        entry.view.replace(view)
    }

    /// Keeps `push` as what client `id` pushed; returns what it had pushed before.
    pub(crate) fn keep_prefs(&self, id: ClientId, push: Push) -> Prefs {
        let mut reg = self.lock();
        let Some(entry) = reg.clients.get_mut(&id) else {
            return Prefs::default();
        };
        let before = entry.prefs.clone();
        entry.prefs.apply(push);
        before
    }

    /// Client `id`, an app, runs at `place`.
    pub(crate) fn set_place(&self, id: ClientId, place: Place) {
        if let Some(entry) = self.lock().clients.get_mut(&id) {
            entry.place = place;
        }
    }

    /// What the app pushed whose settings are to be in force ([`app::leading`]).
    pub(crate) fn leading_prefs(&self) -> Option<Prefs> {
        let reg = self.lock();
        let id = app::leading(reg.apps())?.id;
        reg.clients.get(&id).map(|entry| entry.prefs.clone())
    }

    /// The display client `id` pushed.
    pub(crate) fn display_of(&self, id: ClientId) -> Option<Display> {
        self.lock()
            .clients
            .get(&id)
            .and_then(|entry| entry.prefs.display.clone())
    }

    /// Client `id`'s last `app.view`.
    pub(crate) fn view_of(&self, id: ClientId) -> Option<AppView> {
        self.lock().clients.get(&id).and_then(|entry| entry.view.clone())
    }

    /// Another app has `terminal` now: client `id` shows it no more, also when it sleeps and cannot say so.
    pub(crate) fn unshow(&self, id: ClientId, terminal: &TerminalId) {
        let mut reg = self.lock();
        let view = reg.clients.get_mut(&id).and_then(|entry| entry.view.as_mut());
        if let Some(view) = view.filter(|view| view.visible_terminal.as_ref() == Some(terminal)) {
            view.visible_terminal = None;
        }
    }

    /// Sends an app-only event to the current app ([`app::target`]) under the next `seq`. Returns whether it was
    /// queued; otherwise it is dropped, never kept for a later app.
    pub(crate) fn to_app(&self, body: &EventBody) -> bool {
        let mut reg = self.lock();
        let Some(id) = app::target(reg.app().as_ref()) else {
            return false;
        };
        reg.send_event(&[id], body)
    }

    /// [`Hub::to_app`] for a `focus_requested`. Returns whether a window was asked: an app that never said what it shows is
    /// sent it, as one before its first `app.view` may open its window, but nothing is promised for it.
    pub(crate) fn ask_focus(&self, body: &EventBody) -> bool {
        let shows = self.lock().app().is_some_and(|app| app.view.is_some());
        self.to_app(body) && shows
    }

    /// Brings `target` of this environment before the user for client `from`, as `--focus` asks. The app says what
    /// became of it; one that cannot is sent the event, and `focused` says that it was. The app's own requests are never
    /// asked back: its connection's reader waits for this answer.
    pub(crate) fn focus(&self, from: ClientId, env: &str, target: Activate) -> Focused {
        let asks = (self.lock().clients.get(&from)).is_some_and(|client| client.role != Some(Role::App));
        let op = AppOp::Show(target.clone());
        match asks.then(|| self.ask_app(from, None, &op, SHOW_ANSWERS)) {
            Some(Ok(value)) if value.get("focus").is_some() => {
                let outcome = serde_json::from_value::<FocusOutcome>(value["focus"].clone()).ok();
                Focused {
                    focused: outcome == Some(FocusOutcome::Shown),
                    outcome,
                }
            }
            // It has the question and acts on it later, or does not say what it does: asked, and no more is known.
            Some(Ok(_)) => self.asked(),
            Some(Err(err)) if err.code == ErrorCode::Timeout => self.asked(),
            _ => {
                let Activate {
                    project,
                    worktree,
                    terminal,
                } = target;
                Focused {
                    focused: self.ask_focus(&app::focus_requested(env, project, worktree, terminal)),
                    outcome: None,
                }
            }
        }
    }

    /// An app that was asked and did not say what became of it.
    fn asked(&self) -> Focused {
        Focused {
            focused: self.lock().app().is_some_and(|app| app.view.is_some()),
            outcome: None,
        }
    }

    /// Sends an app-only event to every subscribed app but `but`, under one `seq`. Returns whether any was sent it.
    pub(crate) fn to_apps_but(&self, but: Option<ClientId>, body: &EventBody) -> bool {
        let mut reg = self.lock();
        let ids = reg.apps().filter(|app| app.subscribed && Some(app.id) != but);
        let ids: Vec<ClientId> = ids.map(|app| app.id).collect();
        reg.send_event(&ids, body)
    }
}

impl Registry {
    /// Queues `body` under the next `seq` for the clients `ids`, encoded once; unsubscribes one whose queue refuses.
    /// Returns whether any took it.
    pub(super) fn send_event(&mut self, ids: &[ClientId], body: &EventBody) -> bool {
        let seq = self.seq + 1;
        if ids.is_empty() {
            return false;
        }
        let Some(frame) = encode(&EventRef { seq, body }) else {
            return false;
        };
        self.seq = seq;
        let mut taken = false;
        for id in ids {
            if let Some(entry) = self.clients.get_mut(id) {
                entry.subscribed = entry.queue.push(Arc::clone(&frame));
                taken |= entry.subscribed;
            }
        }
        taken
    }
}
