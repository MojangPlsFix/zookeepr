//! The environment snapshots' wiring (M2.D2, D9): at start every environment's `envs/*.json` fills its tree and
//! tabs before its core answers (the tree is stale, drawn muted, until the core lists its projects); the lists the
//! cores send are written back debounced, and on close. Nothing here connects or boots an environment; the start's
//! boot rule reads the live-agent flag they hold (`vm/boot.rs`).

use std::ops::Range;
use std::str::FromStr as _;
use std::time::Duration;

use gpui::Context;
use zookeepr_proto::model::EnvId;

use super::RootView;
use crate::ui::window::AppConfig;
use crate::vm::env_snapshot::{self, EnvKey};
use crate::vm::rail::wsl_env_id;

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
        for (conn, stale) in s.envs[envs.clone()].iter_mut().zip(&mut s.stale[envs]) {
            let guid = distros
                .iter()
                .find(|d| wsl_env_id(&d.name) == conn.spec.id)
                .and_then(|d| d.guid.clone());
            let key = EnvKey {
                id: conn.spec.id.clone(),
                name: conn.spec.name.clone(),
                guid,
            };
            let opened = snapshots.open(store, key, secs);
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
                *stale = true;
            }
        }
        for problem in snapshots.flush(now_ms) {
            tracing::error!(problem, "the project list was not kept for the next start");
        }
    }

    /// Environment `env`'s lists changed (`projects`: its core listed projects or worktrees, so its tree is the
    /// core's from now on): its snapshot follows, written by one debounced timer per burst.
    pub(super) fn lists_changed(&mut self, env: usize, projects: bool, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        self.refresh_lists(cx);
        self.sync_rail_search(cx);
        let Some(s) = self.session.as_mut() else { return };
        if projects {
            s.stale[env] = false;
        }
        let (Some(snapshots), conn) = (s.snapshots.as_mut(), &s.envs[env]) else {
            return;
        };
        let Some(delay) = snapshots.update(&conn.spec.id, conn.projects(), conn.worktrees(), &conn.terminals, now)
        else {
            return;
        };
        s.snapshot_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(delay)).await;
            // The root may be gone; it flushed on close.
            let _ = this.update(cx, |this, _| this.flush_snapshots());
        }));
    }

    /// Writes every snapshot that changed since its last write.
    pub(super) fn flush_snapshots(&mut self) {
        let now_ms = self.clock.unix_ms();
        let Some(s) = self.session.as_mut() else { return };
        s.snapshot_task = None;
        let Some(snapshots) = s.snapshots.as_mut() else { return };
        for problem in snapshots.flush(now_ms) {
            tracing::error!(problem, "the project list was not kept for the next start");
        }
    }
}
