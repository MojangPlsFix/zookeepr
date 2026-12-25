//! `Quit and stop all terminals` on the root (D12; user, 2026-12-24): it asks while something runs and follows the lists
//! while it asks, then stops every connected core and exits. What it says is decided in `vm/quit_stop.rs`.

use gpui::{Context, Window};

use super::{RootEvent, RootView, Session};
use crate::ui::window::AppConfig;
use crate::vm::close::{Action, QuitProgress, QuitStop, SERVER_ANSWERS, StopResult};
use crate::vm::quit_stop::{self, Env, Stake};
use crate::vm::rail::{EnvButton, EnvState};
use crate::vm::trust::is_server;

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
        // The last stop still waits for his word.
        if self.asks_unstopped(cx) {
            return;
        }
        let stake = stake(s, cx);
        if stake.is_nothing() {
            self.quit_and_stop(cx);
        } else {
            self.open_dialog(quit_stop::dialog(&stake), window, cx);
        }
    }

    /// What the user calls environment `id`: a server's id is a key he never chose.
    fn env_name(&self, id: &str, cx: &gpui::App) -> String {
        let own = cx
            .try_global::<AppConfig>()
            .is_some_and(|c| c.config().look(id).name.is_some());
        let named = self.env_at(id).filter(|_| own || is_server(id));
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
                    let Some(s) = this.session.as_mut() else { return };
                    if s.quit.as_ref().is_some_and(waits) {
                        let result = s.envs[at].give_up_stop();
                        this.record_stop(at, result, cx);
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
        // A connection that ended before the answer says nothing about a server's core.
        let result = match result {
            StopResult::Unreachable if is_server(&id) => StopResult::Unconfirmed,
            result => result,
        };
        if let Some(progress) = s.quit.as_mut().map(|q| q.record(&id, result)) {
            self.settle_quit(progress, cx);
        }
    }

    /// Acts on where the quit-and-stop stands: exits, or asks about what did not stop once there is a window
    /// ([`RootView::follow_unstopped`]).
    fn settle_quit(&mut self, progress: QuitProgress, cx: &mut Context<Self>) {
        match progress {
            QuitProgress::Exit => cx.quit(),
            QuitProgress::Failed(failed) => {
                let shown = self.window.is_some();
                for (env, answer) in &failed {
                    let detail = match answer {
                        StopResult::Failed(why) => why,
                        _ => "no answer",
                    };
                    tracing::error!(shown, env, detail, "a core did not stop");
                }
                if !shown {
                    cx.emit(RootEvent::ShowWindow);
                }
                cx.notify();
            }
            QuitProgress::Waiting => {}
        }
    }

    /// Whether the open dialog is the question about what did not stop.
    pub(super) fn asks_unstopped(&self, cx: &gpui::App) -> bool {
        self.dialog(cx).is_some_and(|dialog| {
            let stay = dialog.decline.as_ref();
            stay.is_some_and(|stay| stay.action == Action::StayOpen)
        })
    }

    /// After every change of the root: asks once about what did not stop. The question closed in any other way than by
    /// `Quit` keeps the app open.
    pub(super) fn follow_unstopped(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(quit) = self.session.as_mut().and_then(|s| s.quit.as_mut()) else {
            return;
        };
        let QuitProgress::Failed(failed) = quit.progress() else {
            return;
        };
        if quit.ask() {
            if !self.asks_unstopped(cx) {
                self.stay_open(cx);
            }
            return;
        }
        let named: Vec<_> = failed
            .into_iter()
            .map(|(id, why)| (self.env_name(&id, cx), why))
            .collect();
        self.withdraw_question(window, cx);
        self.dismiss_overlays(cx);
        self.open_dialog(quit_stop::unstopped(&named), window, cx);
    }

    /// The stop is over and the app stays: what stopped, or was lost meanwhile, is connected again as after any loss.
    pub(super) fn stay_open(&mut self, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else { return };
        if s.quit.take().is_none() {
            return;
        }
        let lost: Vec<usize> = (0..s.envs.len())
            .filter(|&env| !s.retry.contains_key(&env) && s.envs[env].state.retry_at(now).is_some())
            .collect();
        for env in lost {
            self.after_loss(env, cx);
        }
        cx.notify();
    }
}
