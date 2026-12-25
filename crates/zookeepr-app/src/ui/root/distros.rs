//! WSL distros installed or unregistered while the app runs (D37): the registry watch's readings reach the root. A
//! new distro gets its environment as one a config reload shows again does (asked whether it runs, connected only on
//! a positive answer), a gone one leaves the rail with its lists. With or without a window.

use gpui::{App, AppContext as _, Context, Entity, Window};

use super::RootView;
use crate::conn;
use crate::ui::tray::Mailbox;
use crate::ui::window::AppConfig;
use crate::vm::distro_list::{Changes, Registered};
use crate::vm::rail::wsl_env_id;

/// Watches the WSL registrations for the life of the app and hands every reading to `root`.
pub fn follow_distros(root: &Entity<RootView>, cx: &mut App) {
    let readings: Mailbox<Vec<Registered>> = Mailbox::default();
    let watch = readings.clone();
    conn::watch_distros(move |now| watch.push(now));
    let root = root.downgrade();
    cx.spawn(async move |cx| {
        loop {
            let read = readings.next().await;
            crate::ui::press::released(cx).await;
            for now in read {
                if root.update(cx, |root, cx| root.distros_registered(now, cx)).is_err() {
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
                root.update(cx, |root, cx| root.apply_registrations(&now, Some(window), cx))
            });
            // Closed before its close handler ran.
            if shown.is_err() {
                let _ = root.update(cx, |root, cx| root.apply_registrations(&now, None, cx));
            }
        });
    }

    fn apply_registrations(&mut self, now: &[Registered], mut window: Option<&mut Window>, cx: &mut Context<Self>) {
        if !cx.has_global::<AppConfig>() {
            return;
        }
        let changes = cx.global_mut::<AppConfig>().register_distros(now);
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
            tracing::info!("{name} was registered");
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

    pub(super) fn env_index(&self, id: &str) -> Option<usize> {
        self.session.as_ref()?.envs.iter().position(|e| e.spec.id == id)
    }
}
