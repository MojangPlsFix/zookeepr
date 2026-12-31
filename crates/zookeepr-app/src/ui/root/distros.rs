//! WSL distros installed or unregistered while the app runs (D37): the registry watch's readings reach the root. A
//! new distro is only offered (`distro_add.rs`), a gone one leaves the rail with its lists. A distro the user added that is
//! listed again, as after a renaming, gets its environment as one a config reload shows again does (asked whether it runs,
//! connected only on a positive answer). With or without a window. And one that was stopped and runs again, started outside
//! the app, is found when the user comes back to it.

use gpui::{App, AppContext as _, Context, Entity, Window};

use super::RootView;
use super::front::ByItself as _;
use crate::conn;
use crate::ui::press::released;
use crate::ui::tray::Mailbox;
use crate::ui::window::AppConfig;
use crate::vm::distro_list::{Changes, Registered};
use crate::vm::env_chooser;
use crate::vm::rail::wsl_env_id;
use crate::vm::wsl_id;

/// Watches the WSL registrations for the life of the app and hands every reading to `root`.
pub fn follow_distros(root: &Entity<RootView>, cx: &mut App) {
    let readings: Mailbox<Vec<Registered>> = Mailbox::default();
    let watch = readings.clone();
    conn::watch_distros(move |now| watch.push(now));
    let root = root.downgrade();
    cx.spawn(async move |cx| {
        loop {
            let read = readings.next().await;
            released(cx).await;
            for now in read {
                if root.by_itself(cx, |root, cx| root.distros_registered(now, cx)).is_err() {
                    return;
                }
            }
        }
    })
    .detach();
}

impl RootView {
    /// The registrations as they are `now`. Before the session starts they wait for it.
    pub fn distros_registered(&mut self, now: Vec<Registered>, cx: &mut Context<Self>) {
        if self.session.is_none() {
            self.registrations = Some(now);
            return;
        }
        let Some(handle) = self.window else {
            self.apply_registrations(&now, None, cx);
            return;
        };
        // The window is updated once this update of the root is over.
        let root = cx.weak_entity();
        cx.defer(move |cx| {
            let shown = cx.update_window(handle, |_, window, cx| {
                root.by_itself(cx, |root, cx| root.apply_registrations(&now, Some(window), cx))
            });
            // Closed before its close handler ran.
            if shown.is_err() {
                let _ = root.by_itself(cx, |root, cx| root.apply_registrations(&now, None, cx));
            }
        });
    }

    fn apply_registrations(&mut self, now: &[Registered], mut window: Option<&mut Window>, cx: &mut Context<Self>) {
        if !cx.has_global::<AppConfig>() {
            return;
        }
        let secs = self.clock.unix_ms() / 1000;
        let store = self.store.as_ref().map(crate::vm::saver::Saver::store);
        let before = self.ui.distros.clone();
        let changes = cx
            .global_mut::<AppConfig>()
            .register_distros(now, &mut self.ui, store, secs);
        if self.ui.distros != before {
            self.changed(cx);
        }
        if changes == Changes::default() {
            return;
        }
        for name in &changes.left {
            let Some(env) = self.env_index(&wsl_env_id(name)) else {
                continue;
            };
            tracing::info!("{name} was unregistered");
            self.relaunch(env, None, window.as_deref_mut(), cx);
            if let Some(s) = self.session.as_mut() {
                s.envs[env].forget();
                s.envs[env].stale = false;
            }
        }
        self.add_distro_envs(cx);
        for name in &changes.new {
            tracing::info!("{name} is listed again");
            if let Some(env) = self.env_index(&wsl_env_id(name)) {
                self.open_snapshots(env..env + 1, cx);
            }
        }
        // A new one has no launch yet, like a hidden one that is shown again.
        self.reconcile_hidden(window, cx);
        for name in changes.set_up {
            let Some(env) = self.env_index(&wsl_env_id(&name)) else {
                continue;
            };
            if self
                .session
                .as_ref()
                .is_some_and(|s| !s.envs[env].linked && s.envs[env].spec.launch.is_some())
            {
                self.connect_shown(env, name, cx);
            }
        }
        self.refresh_rail(cx);
        cx.notify();
    }

    /// The window got the focus, or the user selected an environment: the stopped distros that run again are connected
    /// (AC-STATE-35). One `wsl.exe -l --running -q` tells of all of them, off the UI thread, and boots none (D37). Nothing is
    /// asked while there is none to find, or while an answer is still to come.
    pub(super) fn find_running(&mut self, cx: &mut Context<Self>) {
        if self.finding_distros.is_some() || self.stopped_distros(cx).is_empty() {
            return;
        }
        let Some(query) = cx.try_global::<AppConfig>().map(AppConfig::distro_query) else {
            return;
        };
        self.finding_distros = Some(cx.spawn(async move |this, cx| {
            let running = cx.background_executor().spawn(async move { query() }).await;
            released(cx).await;
            let _ = this.by_itself(cx, |this, cx| {
                // What was started, hidden or unregistered meanwhile is none of these any more.
                for (env, name) in this.stopped_distros(cx) {
                    if env_chooser::runs(running.as_deref(), &name) == Some(true) {
                        tracing::info!("{name} runs again");
                        this.distro_runs(env, &name, cx);
                    }
                }
                this.finding_distros = None;
            });
        }));
    }

    /// The stopped distros that are connected once they run, with their names. Not: a hidden one, one in its first-run setup,
    /// one whose core was stopped on purpose, and one that is being asked about.
    fn stopped_distros(&self, cx: &App) -> Vec<(usize, String)> {
        let Some(s) = self.session.as_ref() else {
            return Vec::new();
        };
        let waits = |(env, conn): (usize, &conn::env::EnvConn)| {
            let name = wsl_id::distro_of(&conn.spec.id)?;
            let stays = conn.spec.launch.is_none()
                || conn.state.is_stopped()
                || s.retry.contains_key(&env)
                || super::envs::setting_up(&conn.spec.id, cx);
            (!conn.linked && !stays).then(|| (env, name.to_owned()))
        };
        s.envs.iter().enumerate().filter_map(waits).collect()
    }

    pub(super) fn env_index(&self, id: &str) -> Option<usize> {
        self.session.as_ref()?.envs.iter().position(|e| e.spec.id == id)
    }
}
