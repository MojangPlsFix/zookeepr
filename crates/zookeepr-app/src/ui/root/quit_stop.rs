//! `Quit and stop all terminals` on the root (D12; user, 2026-12-24): it asks while something runs and follows the lists
//! while it asks, then stops every connected core and exits. What it says is decided in `vm/quit_stop.rs`.

use std::time::Duration;

use gpui::{Context, Window};

use super::{RootView, Session};
use crate::vm::close::{self, Action, QuitProgress, QuitStop, StopResult};
use crate::vm::quit_stop::{self, Env, Stake};
use crate::vm::rail::{EnvButton, EnvState};
use crate::vm::server::is_server;

/// How long the app waits for a server's answer to the stop.
const SERVER_ANSWERS: Duration = Duration::from_secs(5);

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
    let starting = |env: &EnvButton| env.state == EnvState::Starting && !is_server(&env.id);
    let starting = rail.is_empty() || rail.iter().any(starting);
    let away = rail
        .iter()
        .filter(|env| is_server(&env.id) && env.state != EnvState::Connected);
    let away = away.filter(|env| {
        let conn = s.envs.iter().find(|conn| conn.spec.id == env.id);
        conn.is_some_and(|conn| conn.terminals.iter().any(|t| t.running))
    });
    let away = away.map(|env| env.name.clone()).collect();
    Stake::of(connected, starting).keeping(away)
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

    /// What the user calls environment `id`: a server's id is a key he never chose.
    fn env_name(&self, id: &str) -> String {
        let named = self.env_at(id).filter(|_| is_server(id));
        let name = named.and_then(|at| Some(self.session.as_ref()?.envs[at].spec.name.clone()));
        name.unwrap_or_else(|| id.to_owned())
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
        self.time_quit(cx);
    }

    /// A server whose network went away answers no more, which its connection notices late: it holds up the stop of the
    /// others only this long.
    fn time_quit(&mut self, cx: &mut Context<Self>) {
        let waits = self.session.as_ref().and_then(|s| s.quit.as_ref());
        let waits = waits.map(|quit| {
            quit.waiting()
                .filter(|env| is_server(env))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        });
        let Some(servers) = waits.filter(|servers| !servers.is_empty()) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SERVER_ANSWERS).await;
            // The app may be gone by then.
            let _ = this.update(cx, |this, cx| {
                for env in servers {
                    let waits = |quit: &QuitStop| quit.waiting().any(|id| id == env);
                    let Some(at) = this.env_at(&env) else { continue };
                    if this.session.as_ref().and_then(|s| s.quit.as_ref()).is_some_and(waits) {
                        this.record_stop(at, StopResult::Failed(close::NO_ANSWER.to_owned()), cx);
                    }
                }
            });
        })
        .detach();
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
                let named = failed
                    .into_iter()
                    .map(|(env, why)| (self.env_name(&env), why))
                    .collect::<Vec<_>>();
                self.notice = Some(crate::vm::remove::not_stopped(&named));
                cx.notify();
            }
            QuitProgress::Waiting => {}
        }
    }
}
