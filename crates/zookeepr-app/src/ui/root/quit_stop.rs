//! `Quit and stop all terminals` on the root (D12; user, 2026-12-24): it asks while something runs and follows the lists
//! while it asks, then stops every connected core and exits. What it says is decided in `vm/quit_stop.rs`.

use gpui::{Context, Window};

use super::{RootView, Session};
use crate::vm::close::{Action, QuitProgress, QuitStop, StopResult};
use crate::vm::quit_stop::{self, Env, Stake};
use crate::vm::rail::EnvState;

/// What the stop would end now.
fn stake(s: &Session, cx: &gpui::App) -> Stake {
    let rail = &s.rail.read(cx).model().envs;
    let connected = rail.iter().filter(|env| env.state == EnvState::Connected);
    let connected = connected.filter_map(|env| {
        let conn = s.envs.iter().find(|conn| conn.spec.id == env.id)?;
        Some(Env {
            terminals: conn.terminals_live().then_some(conn.terminals.as_slice()),
            resumes: conn.resumes_stopped(),
        })
    });
    // The rail has no entry before the first environment told anything.
    let starting = rail.is_empty() || rail.iter().any(|env| env.state == EnvState::Starting);
    Stake::of(connected, starting)
}

impl RootView {
    /// The palette's `core.stop` and the tray's item: asks, or stops at once when nothing runs.
    pub(super) fn ask_quit_and_stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &self.session else { return };
        let stake = stake(s, cx);
        if stake.is_nothing() {
            self.quit_and_stop(cx);
        } else {
            self.open_dialog(quit_stop::dialog(&stake), window, cx);
        }
    }

    /// Whether `Quit and stop all terminals` ends nothing, so that it needs no window to ask in.
    pub fn stops_nothing(&self, cx: &gpui::App) -> bool {
        self.session.as_ref().is_some_and(|s| stake(s, cx).is_nothing())
    }

    /// The lists changed: the open question counts again.
    pub(super) fn follow_quit_stop(&mut self, cx: &mut Context<Self>) {
        let (Some(view), Some(s)) = (&self.dialog, &self.session) else {
            return;
        };
        let shown = view.read(cx).dialog();
        if shown.action != Action::QuitAndStop {
            return;
        }
        let now = quit_stop::dialog(&stake(s, cx));
        if *shown != now {
            view.clone().update(cx, |view, cx| view.update_dialog(now, cx));
        }
    }

    /// `core.stop` to every connected core; the app exits once each answered.
    pub fn quit_and_stop(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let envs = s.rail.read(cx).model().envs.clone();
        let quit = QuitStop::start(&envs, |target| {
            let conn = s.envs.iter_mut().find(|e| e.spec.id == target);
            conn.is_some_and(|conn| conn.stop_core())
        });
        let progress = quit.progress();
        s.quit = Some(quit);
        self.settle_quit(progress, cx);
    }

    /// Where a running "Quit and stop all terminals" stands; `None` when none runs.
    pub fn quit_progress(&self) -> Option<QuitProgress> {
        self.session.as_ref()?.quit.as_ref().map(QuitStop::progress)
    }

    /// One core's answer to the quit-and-stop's `core.stop`: the app exits once every core answered.
    pub(super) fn record_stop(&mut self, env: usize, result: StopResult, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let id = s.envs[env].spec.id.clone();
        if let Some(progress) = s.quit.as_mut().map(|q| q.record(&id, result)) {
            self.settle_quit(progress, cx);
        }
    }

    /// Acts on where the quit-and-stop stands: exits, or ends it and stays open, saying which core did not stop.
    fn settle_quit(&mut self, progress: QuitProgress, cx: &mut Context<Self>) {
        match progress {
            QuitProgress::Exit => cx.quit(),
            QuitProgress::Failed(failed) => {
                if let Some(s) = self.session.as_mut() {
                    s.quit = None;
                }
                let shown = self.window.is_some();
                for (env, why) in &failed {
                    tracing::error!(shown, env, detail = why, "a core did not stop");
                }
                self.notice = Some(crate::vm::remove::not_stopped(&failed));
                cx.notify();
            }
            QuitProgress::Waiting => {}
        }
    }
}
