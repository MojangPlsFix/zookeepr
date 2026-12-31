//! `Quit zookeepr` on the root (D12; user, 2026-12-26): it reads which programs run, asks when something would be lost and
//! follows the lists while it asks, then stops the cores of this computer and exits. What it says is decided in
//! `vm/quit_stop.rs`. Everything else that ends the app leaves the cores and their terminals running.

use crate::vm::notice::could_not;
use gpui::{Context, Task, Window};

use super::front::ByItself as _;
use super::{RootEvent, RootView, Session};
use crate::conn::env::EnvConn;
use crate::vm::close::{Action, QUIT_READS, QuitProgress, QuitStop, STOP_ANSWERS, StopResult};
use crate::vm::quit_stop::{self, Env, Reads, Stake};
use crate::vm::rail::{EnvButton, EnvState};
use crate::vm::trust::is_server;

/// `Quit zookeepr` before it stops anything.
pub(super) enum Asking {
    /// Waits for the lists of running programs, until the task gives up on them.
    Reads(
        Reads,
        #[expect(dead_code, reason = "it runs as long as it is kept")] Task<()>,
    ),
    /// Something would be lost: the question opens in the window as soon as there is one.
    Window,
}

fn program_facts(conn: &EnvConn) -> Env<'_> {
    Env {
        programs: conn.programs(),
        resumes: conn.resumes_stopped(),
        tells_jobs: conn.tells_jobs(),
    }
}

/// What quitting would end now.
fn stake(s: &Session, cx: &gpui::App) -> Stake {
    let rail = &s.rail.read(cx).model().envs;
    let conn = |env: &EnvButton| s.envs.iter().find(|conn| conn.spec.id == env.id);
    let (servers, own): (Vec<_>, Vec<_>) = rail.iter().partition(|env| is_server(&env.id));
    let connected = own.iter().filter(|env| env.state == EnvState::Connected);
    let connected = connected.filter_map(|env| conn(env)).map(program_facts);
    // The rail has no entry before the first environment told anything.
    let starting = rail.is_empty() || own.iter().any(|env| env.state == EnvState::Starting);
    let busy = |env: &&EnvButton| conn(env).is_some_and(|conn| conn.terminals.iter().any(|t| t.running));
    Stake::of(connected, starting).beside(servers.iter().any(busy))
}

impl RootView {
    /// `Quit zookeepr` was chosen and its question is not up yet: it reads which programs run.
    pub fn quit_reading(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.asking.is_some())
    }

    /// The palette's `core.stop` and the tray's item, with or without a window: quits, after the question about what would
    /// be lost when something is.
    pub fn quit(&mut self, cx: &mut Context<Self>) {
        let asks = self.asks_quit(cx) || self.asks_unstopped(cx);
        let Some(s) = self.session.as_mut() else {
            // No core was ever connected.
            cx.emit(RootEvent::Exit);
            return;
        };
        if asks || matches!(s.asking, Some(Asking::Window)) {
            // It is there already, perhaps in a window that is covered.
            cx.emit(RootEvent::ShowWindow);
            return;
        }
        if s.asking.is_some() || s.quit.is_some() {
            return;
        }
        let envs = s.rail.read(cx).model().envs.clone();
        let reads = Reads::start(&envs, |id| {
            let conn = s.envs.iter_mut().find(|conn| conn.spec.id == id);
            conn.is_some_and(|conn| conn.check_quit())
        });
        if reads.is_done() {
            self.judge_quit(cx);
            return;
        }
        let late = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(QUIT_READS).await;
            // The app may be gone by then.
            let _ = this.by_itself(cx, |this, cx| this.judge_quit(cx));
        });
        s.asking = Some(Asking::Reads(reads, late));
    }

    /// Environment `env` told which programs run, or cannot.
    pub(super) fn quit_checked(&mut self, env: usize, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let id = s.envs[env].spec.id.clone();
        if let Some((_, told)) = s.restarting.as_mut().filter(|(asked, _)| *asked == id) {
            *told = true;
            cx.notify();
        }
        if let Some(Asking::Reads(reads, _)) = &mut s.asking {
            reads.done(&id);
            if reads.is_done() {
                self.judge_quit(cx);
            }
        }
    }

    /// Quits when nothing would be lost, else asks.
    fn judge_quit(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        if stake(s, cx).is_nothing() {
            s.asking = None;
            self.stop_and_exit(cx);
        } else {
            s.asking = Some(Asking::Window);
            cx.emit(RootEvent::ShowWindow);
            cx.notify();
        }
    }

    /// After every change of the root: opens the question that waits for a window.
    pub(super) fn follow_asking(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        if let Some((id, _)) = s.restarting.take_if(|(_, told)| *told) {
            return self.judge_restart(&id, window, cx);
        }
        if !matches!(s.asking, Some(Asking::Window)) {
            return;
        }
        s.asking = None;
        let dialog = quit_stop::dialog(&stake(s, cx));
        self.withdraw_question(window, cx);
        // his-hand: he quits, and this is what that comes to.
        self.as_his(|this| {
            this.dismiss_overlays(cx);
            this.open_dialog(dialog, window, cx);
        });
    }

    /// What the user calls environment `id`.
    fn env_name(&self, id: &str) -> String {
        let named = self
            .env_at(id)
            .and_then(|at| Some(self.session.as_ref()?.envs[at].spec.name.clone()));
        named.unwrap_or_else(|| id.to_owned())
    }

    /// The banner's "Restart it here" (`vm/network_login.rs`): the core tells first which programs run.
    pub(super) fn ask_restart_here(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let conn = &mut s.envs[s.selected];
        if s.asking.is_none() && conn.check_quit() {
            s.restarting = Some((conn.spec.id.clone(), false));
        }
        cx.notify();
    }

    /// The core told what runs: it starts again at once when all of it comes back as it was, else after the question.
    fn judge_restart(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let Some(at) = s.envs.iter().position(|conn| conn.spec.id == id) else {
            return;
        };
        let stake = Stake::of([program_facts(&s.envs[at])], false);
        if stake.is_nothing() {
            s.envs[at].restart_here();
        } else if at == s.selected {
            let dialog = quit_stop::restart_dialog(&stake);
            self.ask_at(at, dialog, |why| could_not("restart the core", why), Some(window), cx);
        }
    }

    /// Whether the open dialog is the question of `Quit zookeepr`.
    fn asks_quit(&self, cx: &gpui::App) -> bool {
        self.dialog(cx).is_some_and(|dialog| dialog.action == Action::Quit)
    }

    /// The lists changed: the open question counts again.
    pub(super) fn follow_quit(&mut self, cx: &mut Context<Self>) {
        if !self.asks_quit(cx) {
            return;
        }
        let (Some(view), Some(s)) = (&self.dialog, &self.session) else {
            return;
        };
        let now = quit_stop::dialog(&stake(s, cx));
        if *view.read(cx).dialog() != now {
            view.clone().update(cx, |view, cx| view.update_dialog(now, cx));
        }
    }

    /// `core.stop` to every connected core of this computer; the app exits once each answered.
    pub(super) fn stop_and_exit(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let envs = s.rail.read(cx).model().envs.clone();
        let quit = QuitStop::start(&envs, |target| {
            let conn = s.envs.iter_mut().find(|e| e.spec.id == target);
            conn.is_some_and(|conn| conn.stop_core())
        });
        let progress = quit.progress();
        s.quit = Some(quit);
        self.time_quit(cx);
        self.settle_quit(progress, cx);
    }

    /// A core that does not answer (a distro that hangs) holds up the quit only this long.
    fn time_quit(&mut self, cx: &mut Context<Self>) {
        let waits = self.session.as_ref().and_then(|s| s.quit.as_ref());
        let Some(asked) = waits.map(|quit| quit.waiting().map(str::to_owned).collect::<Vec<_>>()) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(STOP_ANSWERS).await;
            // The app may be gone by then.
            let _ = this.by_itself(cx, |this, cx| {
                for env in asked {
                    let quit = this.session.as_ref().and_then(|s| s.quit.as_ref());
                    if quit.is_some_and(|quit| quit.waiting().any(|id| id == env))
                        && let Some(at) = this.env_at(&env)
                    {
                        // What it answers while the user is asked is no answer to him.
                        if let Some(s) = this.session.as_mut() {
                            s.envs[at].withdraw_stop();
                        }
                        this.record_stop(at, StopResult::Unconfirmed, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Where the stop of `Quit zookeepr` stands; `None` when none runs.
    pub fn quit_progress(&self) -> Option<QuitProgress> {
        self.session.as_ref()?.quit.as_ref().map(QuitStop::progress)
    }

    /// One core's answer to the `core.stop`: the app exits once every core answered.
    pub(super) fn record_stop(&mut self, env: usize, result: StopResult, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let id = s.envs[env].spec.id.clone();
        if let Some(progress) = s.quit.as_mut().map(|q| q.record(&id, result)) {
            self.settle_quit(progress, cx);
        }
    }

    /// Acts on where the stop stands: exits, or asks about what did not stop once there is a window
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
                    // No kept error: the user is asked about it (`follow_unstopped`).
                    tracing::warn!(shown, env, detail, "a core did not stop");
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
        let named: Vec<_> = failed.into_iter().map(|(id, why)| (self.env_name(&id), why)).collect();
        self.withdraw_question(window, cx);
        // his-hand: he quits, and this is what that comes to.
        self.as_his(|this| {
            this.dismiss_overlays(cx);
            this.open_dialog(quit_stop::unstopped(&named), window, cx);
        });
    }

    /// The stop is over and the app stays: what stopped, or was lost meanwhile, is connected again as after any loss.
    pub(super) fn stay_open(&mut self, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else { return };
        if s.quit.take().is_none() {
            return;
        }
        s.envs.iter_mut().for_each(EnvConn::withdraw_stop);
        let lost: Vec<usize> = (0..s.envs.len())
            .filter(|&env| !s.retry.contains_key(&env) && s.envs[env].state.retry_at(now).is_some())
            .collect();
        for env in lost {
            self.after_loss(env, cx);
        }
        cx.notify();
    }
}
