//! The environments' links as the root runs them: an attempt, what follows a loss, the reconnect at its backoff time, and
//! the actions of the banner that tells about it.

use crate::ui::root::front::Wants;
use std::time::Duration;

use gpui::{Context, Window};

use super::RootView;
use super::front::ByItself as _;
use crate::conn::{Before, Launch};
use crate::ui::press::released;
use crate::ui::window::AppConfig;
use crate::vm::conn_state::{Banner, OPEN_LOGS, Phase, RESUME_ALL, SHOW_HERE};
use crate::vm::env_chooser;
use crate::vm::rail::RailAction;
use crate::vm::server::End;
use crate::vm::server_state::Act;
use crate::vm::settings::ServerAct;
use crate::vm::wsl_id;

impl RootView {
    /// One `core connect` attempt for environment `env`; a failed spawn schedules the next.
    pub(super) fn spawn_link(&mut self, env: usize, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else { return };
        s.retry.remove(&env);
        if s.envs[env].spec.launch.is_none() || !s.envs[env].linked {
            return;
        }
        if let Err(e) = s.envs[env].connect(&s.inbox, now) {
            tracing::error!(error = e, "a connection did not start");
            self.schedule_retry(env, cx);
            self.refresh_rail(cx);
            cx.notify();
        }
    }

    /// `env`'s link ended: a real distro's running state is asked first (one `wsl.exe -l --running -q`, off the UI
    /// thread); a distro that stopped is drawn stopped and not booted again until the user starts it, anything else
    /// reconnects at its backoff time.
    pub(super) fn after_loss(&mut self, env: usize, cx: &mut Context<Self>) {
        // It was not reached again; another address of the same server may be.
        let end = self.session.as_ref().and_then(|s| s.envs[env].state.end());
        if end.is_some_and(|end| !matches!(end, End::Lost)) {
            self.wake_twins(env, cx);
        }
        let query = cx.try_global::<AppConfig>().map(AppConfig::distro_query);
        let Some(s) = self.session.as_mut() else { return };
        let distro = |l: &Launch| matches!(l.deploy, Some(Before::Distro(_)));
        let Some(query) = query.filter(|_| s.envs[env].spec.launch.as_ref().is_some_and(distro)) else {
            self.schedule_retry(env, cx);
            return;
        };
        let id = &s.envs[env].spec.id;
        let name = wsl_id::distro_of(id).unwrap_or(id).to_owned();
        let task = cx.spawn(async move |this, cx| {
            let running = cx.background_executor().spawn(async move { query() }).await;
            released(cx).await;
            let _ = this.by_itself(cx, |this, cx| {
                if env_chooser::reconnects_after_loss(env_chooser::runs(running.as_deref(), &name)) {
                    this.schedule_retry(env, cx);
                    return;
                }
                this.distro_stopped(env, &name, cx);
            });
        });
        s.retry.insert(env, task);
    }

    /// Arms the reconnect of `env` at its backoff time; it runs with or without a window (tray-only).
    pub(super) fn schedule_retry(&mut self, env: usize, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else { return };
        let Some(at) = s.envs[env].state.retry_at(now) else {
            s.retry.remove(&env);
            return;
        };
        if at <= now {
            self.spawn_link(env, cx);
            return;
        }
        let wait = Duration::from_millis(at - now);
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            // The root may be gone; nothing is left to reconnect then.
            let _ = this.by_itself(cx, |this, cx| this.spawn_link(env, cx));
        });
        s.retry.insert(env, task);
    }

    /// The user is back (the window has the focus, or he selected another environment), or the computer woke up or got
    /// a network address: servers that are away are tried now, once, not when their wait is over; after that attempt the
    /// backoff's steps follow from the start.
    pub fn hurry_servers(&mut self, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else { return };
        let away: Vec<usize> = (0..s.envs.len())
            .filter(|&env| s.retry.contains_key(&env) && s.envs[env].state.hurry(now))
            .collect();
        for env in away {
            self.spawn_link(env, cx);
        }
    }

    /// A button on the banner of the selected server.
    pub(super) fn server_banner_act(&mut self, act: &Act, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected_env().map(str::to_owned) else {
            return;
        };
        match act {
            Act::Connect => self.server_act(&id, ServerAct::Connect, window, cx),
            Act::Details => {
                if let Some(env) = self.env_at(&id) {
                    self.show_changed_host(env, cx);
                }
            }
            Act::Remove => self.server_act(&id, ServerAct::Remove, window, cx),
            Act::Show(id) => self.rail_action(RailAction::SelectEnv(id.clone()), window, cx),
            Act::Disconnect => self.server_act(&id, ServerAct::Disconnect, window, cx),
            Act::KeepRunning => {
                if let Some(s) = self.session.as_mut() {
                    s.envs[s.selected].keep_running();
                }
                cx.notify();
            }
            Act::Copy(command) => self.copy_text(command.clone(), cx),
            Act::RestartHere => {
                self.note_asked(Wants::Deed, window, cx);
                self.ask_restart_here(cx);
            }
            Act::Read => {
                if let Some(s) = self.session.as_mut() {
                    s.envs[s.selected].read_network();
                }
                cx.notify();
            }
        }
        // The press took the keys from the terminal.
        self.focus_shown(window, cx);
    }

    /// The visible tab, which another app shows, is shown here again, with the keys.
    pub(super) fn take_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let taken = self.session.as_ref().and_then(|s| s.taken()).map(str::to_owned);
        if taken.is_some() {
            self.show_tab(taken, window, cx);
            self.push_views(window, cx);
            cx.notify();
        }
    }

    /// The banner's action `label`: `Start <distro>` starts a stopped one, "Restart core" and "Start again" connect at once
    /// (spawn-if-absent; a click does not wait for the backoff), "Open logs folder" opens the state dir, the update banner's action restarts the core: a refusing one, or (the user's confirmation,
    /// D11) a connected one of another build.
    pub(super) fn banner_action(&mut self, label: &str, window: &mut Window, cx: &mut Context<Self>) {
        // The press took the keys from the terminal.
        self.focus_shown(window, cx);
        if label == SHOW_HERE {
            self.take_back(window, cx);
            return;
        }
        if label == OPEN_LOGS {
            self.open_logs(cx);
            return;
        }
        if label == RESUME_ALL {
            if let Some(s) = self.session.as_mut() {
                let env = s.selected;
                let sent = s.envs[env].resume_all();
                self.tell_unsent(env, sent, "resume the terminals", cx);
            }
            return;
        }
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else { return };
        let env = s.selected;
        if let Some(Banner::DistroStopped { .. }) = s.banner(now) {
            let id = s.envs[env].spec.id.clone();
            self.start_asked(&id, window, cx);
            return;
        }
        match s.envs[env].state.phase() {
            Phase::Refused { .. } => {
                // The refusing core drains and exits; its link's end reconnects (AC-UPG-11). Already gone: now.
                s.envs[env].state.restart();
                if !s.envs[env].restart_core() {
                    s.envs[env].state.lost(now);
                    self.schedule_retry(env, cx);
                }
            }
            Phase::Connected => {
                // The update banner (AC-STATE-12): the core drains and exits, and the link's end reconnects to the
                // app's own build.
                s.envs[env].restart_core();
                cx.notify();
            }
            Phase::NotDeployed | Phase::Starting | Phase::Disconnected { .. } => {
                s.envs[env].state.again(now);
                self.spawn_link(env, cx);
                self.refresh_phase(window, cx);
            }
        }
    }
}
