//! The environment snapshots' wiring (M2.D2, D9): at start every environment's `envs/*.json` fills its tree and
//! tabs before its core answers (the tree is stale, drawn muted, until the core lists its projects); the lists the
//! cores send are written back debounced. Nothing here connects or boots an environment; the start's boot rule reads
//! the live-agent flag they hold (`vm/boot.rs`).
//!
//! The writes of them and of `ui.json` run off the UI thread, each of which syncs the disk several times; only the last
//! ones, before the process ends, run on it ([`RootView::flush`]).

use std::ops::Range;
use std::str::FromStr as _;
use std::time::Duration;

use gpui::{AppContext as _, Context};
use zookeepr_proto::model::EnvId;

use super::RootView;
use super::batch::ListChange;
use super::front::ByItself as _;
use crate::ui::window::AppConfig;
use crate::vm::env_snapshot::{self, EnvKey, Snapshots, Writes};
use crate::vm::rail::wsl_env_id;
use crate::vm::saver::Saver;
use crate::vm::ui_state::UiState;
use crate::vm::wsl_id;

impl RootView {
    /// Opens the snapshots of the environments at `envs` (those added or registered anew) and seeds their
    /// connections from them; a missing or outdated file is written at once (`envs/native.json` after the first
    /// start, AC-PERSIST-24). Without a store (fixtures, tests) there are no snapshots.
    pub(super) fn open_snapshots(&mut self, envs: Range<usize>, cx: &mut Context<Self>) {
        let now_ms = self.clock.unix_ms();
        let (Some(store), Some(s)) = (&self.store, self.session.as_mut()) else {
            return;
        };
        let distros = cx.try_global::<AppConfig>().map_or(&[][..], AppConfig::distros);
        let snapshots = s.snapshots.get_or_insert_with(Default::default);
        let secs = now_ms / 1000;
        for conn in &mut s.envs[envs] {
            let guid = distros
                .iter()
                .find(|d| wsl_env_id(&d.name) == conn.spec.id)
                .and_then(|d| d.guid.clone());
            let key = EnvKey {
                id: conn.spec.id.clone(),
                // Not the name the user gave it.
                name: wsl_id::distro_of(&conn.spec.id).unwrap_or(&conn.spec.name).to_owned(),
                guid,
            };
            let opened = snapshots.open(store.store(), key, secs);
            for problem in &opened.problems {
                tracing::error!(problem, "the project list kept for the next start was not loaded whole");
            }
            // It names distros, which a kept error does not.
            if let Some(why) = &opened.misfit {
                tracing::error!(
                    detail = why,
                    "the project list kept for the next start does not fit its environment"
                );
            }
            if let (Some(cached), Ok(env)) = (opened.cached, EnvId::from_str(&conn.spec.id)) {
                let (projects, worktrees) = env_snapshot::tree(&cached, &env);
                conn.seed(projects, worktrees, env_snapshot::tabs(&cached, &env));
                conn.stale = true;
            }
        }
        self.save_due(self.now_ms(cx), cx);
    }

    /// Lists of environment `env` changed (`projects`: its core listed them, so its tree is the core's from now on): the
    /// rail and the panel show it, and its snapshot follows.
    pub(super) fn lists_changed(&mut self, env: usize, change: ListChange, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        if change.projects {
            s.envs[env].stale = false;
        }
        if change.terminals {
            s.envs[env].close_exited();
            // Statuses arrive as terminal changes: the badges count them (AC-RAIL-07).
            self.refresh_rail(cx);
        } else {
            self.refresh_lists(cx);
            self.sync_rail_search(cx);
        }
        self.load_icon_pictures(env, cx);
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else { return };
        let (Some(snapshots), conn) = (s.snapshots.as_mut(), &s.envs[env]) else {
            return;
        };
        let armed = if change.projects {
            snapshots.update(&conn.spec.id, conn.projects(), conn.worktrees(), &conn.terminals, now)
        } else {
            snapshots.update_tabs(&conn.spec.id, &conn.terminals, now)
        };
        if armed.is_some() {
            self.arm_snapshots(cx);
        }
    }

    /// One timer for the next snapshot that is due.
    fn arm_snapshots(&mut self, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else { return };
        let due = s.snapshots.as_ref().and_then(Snapshots::due);
        s.snapshot_task = due.map(|due| {
            cx.spawn(async move |this, cx| {
                let wait = Duration::from_millis(due.saturating_sub(now));
                cx.background_executor().timer(wait).await;
                // The root may be gone; it saved everything when the app quit.
                let _ = this.by_itself(cx, |this, cx| this.save_due(due, cx));
            })
        });
    }

    /// Writes `ui.json` when it changed since its last write, and the environment snapshots whose time has come at `now`,
    /// off the UI thread.
    pub(super) fn save_due(&mut self, now: u64, cx: &mut Context<Self>) {
        let (ui, unix_ms) = (self.give_ui(), self.clock.unix_ms());
        let snapshots = self.session.as_mut().and_then(|s| s.snapshots.as_mut());
        let snapshots = snapshots.map(|all| all.take_due(now, unix_ms)).unwrap_or_default();
        write_behind(ui, snapshots, cx);
        self.arm_snapshots(cx);
    }

    /// Writes `ui.json` and every environment snapshot that changed since its last write, off the UI thread.
    pub(crate) fn save(&mut self, cx: &mut Context<Self>) {
        write_behind(self.give_ui(), self.give_snapshots(), cx);
    }

    /// [`RootView::save`] of a state that `ui.json` does not hold yet, though nothing changed since the start.
    pub(crate) fn save_first(&mut self, cx: &mut Context<Self>) {
        if let Some(store) = &self.store {
            store.put(self.ui.clone(), self.clock.unix_ms() / 1000);
        }
        write_behind(self.store.clone(), self.give_snapshots(), cx);
    }

    /// [`RootView::save`] on this thread, before the process ends: also what is being written is then on disk.
    pub fn flush(&mut self, cx: &mut Context<Self>) {
        self.release_every_status(cx);
        self.give_ui();
        self.give_snapshots();
        let snapshots = self.session.as_ref().and_then(|s| s.snapshots.as_ref());
        write(self.store.clone(), snapshots.map(Snapshots::writes).unwrap_or_default());
    }

    /// Gives `ui.json` to its saver, which has to write it.
    fn give_ui(&mut self) -> Option<Saver<UiState>> {
        let store = self.store.as_ref();
        let store = store.filter(|store| self.ui != self.saved || store.failed())?;
        store.put(self.ui.clone(), self.clock.unix_ms() / 1000);
        self.saved = self.ui.clone();
        Some(store.clone())
    }

    /// Gives every snapshot that changed to its saver; nothing waits for its time then.
    fn give_snapshots(&mut self) -> Writes {
        let unix_ms = self.clock.unix_ms();
        let Some(s) = self.session.as_mut() else {
            return Writes::default();
        };
        s.snapshot_task = None;
        s.snapshots.as_mut().map(|all| all.changed(unix_ms)).unwrap_or_default()
    }
}

fn write_behind(ui: Option<Saver<UiState>>, snapshots: Writes, cx: &mut Context<RootView>) {
    if ui.is_some() || !snapshots.is_empty() {
        cx.background_spawn(async move { write(ui, snapshots) }).detach();
    }
}

fn write(ui: Option<Saver<UiState>>, snapshots: Writes) {
    if let Some(Err(error)) = ui.map(|ui| ui.write()) {
        tracing::error!(%error, "the window state was not saved");
    }
    for problem in snapshots.run() {
        tracing::error!(problem, "the project list was not kept for the next start");
    }
}
