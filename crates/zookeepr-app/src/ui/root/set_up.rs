//! Asks before zookeepr is put anywhere for the first time (DECISIONS "A distro is added by the user"). The words and where
//! the focus starts are `vm/set_up.rs`'s.

use crate::ui::root::front::Wants;
use gpui::{Context, Window};

use super::RootView;
use super::front::ByItself as _;
use super::servers::key_of;
use crate::conn::Before;
use crate::ssh_errand::met;
use crate::ui::press::released;
use crate::ui::window::AppConfig;
use crate::vm::close::Action;
use crate::vm::set_up::{From, Place, question};
use crate::vm::ssh_windows::System;
use crate::vm::wsl_id;

impl RootView {
    /// The user chose the distro with the environment id `id`. Where zookeepr is already, or was asked about before, it is
    /// connected at once; else he is asked. `on_page`: on the settings page.
    pub(super) fn choose_distro(&mut self, id: &str, on_page: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(distro) = wsl_id::distro_of(id).map(str::to_owned) else {
            return;
        };
        self.note_asked(Wants::Front, window, cx);
        let config = AppConfig::get(cx);
        if config.distros().iter().any(|d| wsl_id::same_name(&d.name, &distro)) {
            return self.add_distro(id, on_page, window, cx);
        }
        let (query, launch) = (config.distro_query(), config.distro_launch(&distro));
        let id = id.to_owned();
        // Only one that runs is looked into: looking would start it.
        let look = cx.background_executor().spawn(async move {
            let runs = query().map(|running| running.iter().any(|name| wsl_id::same_name(name, &distro)));
            let there = match launch.deploy {
                Some(Before::Distro(deploy)) if runs == Some(true) => deploy.is_there(),
                _ => None,
            };
            (runs, there)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (runs, there) = look.await;
            released(cx).await;
            let _ = this.by_itself_in(cx, |this, window, cx| {
                if there == Some(true) {
                    return this.add_distro(&id, on_page, window, cx);
                }
                // He did something else meanwhile.
                if this.covered_for_question() {
                    return;
                }
                let name = Self::offers(cx).into_iter().find(|offer| offer.id == id);
                let Some(name) = name.map(|offer| offer.name) else {
                    return;
                };
                let place = Place {
                    id: &id,
                    name: &name,
                    windows: false,
                    stopped: runs == Some(false),
                };
                this.open_dialog(question(place, From::Distro { on_page }, None), window, cx);
            });
        })
        .detach();
    }

    /// After every change: a connection that waits for the user's yes, or a command that wants one, gets its question once
    /// nothing covers the window, and an open question that nobody waits for any more goes.
    pub(super) fn follow_set_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.dialog(cx).and_then(|dialog| match &dialog.action {
            Action::SetUp { id, from, .. } => Some((id.clone(), *from)),
            _ => None,
        });
        if let Some((id, from)) = open {
            let waited = match from {
                From::Distro { .. } => true,
                From::Server { .. } => self.waits_for_set_up().as_deref() == Some(id.as_str()),
                From::Agent => self.command_wants_set_up(cx).is_some_and(|(wanted, _)| wanted == id),
            };
            if !waited {
                self.close_dialog(cx);
                self.restore_invoker(window, cx);
            }
            return;
        }
        if self.covered_for_question() || self.ask_view().is_some() {
            return;
        }
        let (id, from, who) = if let Some(id) = self.waits_for_set_up() {
            let adding = key_of(&id).is_some_and(|key| self.servers.adds(&key));
            (id, From::Server { adding }, None)
        } else if let Some((id, who)) = self.command_wants_set_up(cx) {
            (id, From::Agent, Some(who))
        } else {
            return;
        };
        let conn = self
            .session
            .as_ref()
            .zip(self.env_index(&id))
            .map(|(s, env)| &s.envs[env]);
        let Some(name) = conn.map(|conn| conn.spec.name.clone()) else {
            return;
        };
        let place = Place {
            id: &id,
            name: &name,
            windows: Self::server(&id, cx).is_some_and(|server| met(&server.destination) == System::Windows),
            stopped: false,
        };
        let question = question(place, from, who.as_deref());
        if !self.may_question(window, cx) {
            return;
        }
        if from == From::Agent {
            self.open_dialog(question, window, cx);
        } else {
            // his-hand: he connects, and this is a step of it; whether something else is open was looked at above.
            self.as_his(|this| this.open_dialog(question, window, cx));
        }
    }

    /// The server whose connection waits for the user's yes.
    pub(super) fn waits_for_set_up(&self) -> Option<String> {
        let mut envs = self.session.as_ref()?.envs.iter();
        envs.find(|conn| conn.asks_set_up()).map(|conn| conn.spec.id.clone())
    }

    /// The user answered [`question`].
    pub(super) fn set_up_answered(
        &mut self,
        id: &str,
        yes: bool,
        from: From,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match from {
            From::Distro { on_page } if yes => self.add_distro(id, on_page, window, cx),
            From::Distro { .. } => {}
            From::Server { adding: true } if !yes => self.cancel_server(window, cx),
            From::Server { .. } => {
                if let (Some(env), Some(s)) = (self.env_index(id), self.session.as_mut()) {
                    s.envs[env].answer_set_up(yes);
                }
            }
            From::Agent if yes => {
                let Some(env) = self.env_index(id) else { return };
                self.end_server_link(env, true, Some(window), cx);
                if let Some(s) = self.session.as_mut() {
                    s.envs[env].answer_set_up(true);
                }
                self.spawn_link(env, cx);
                self.refresh_phase(window, cx);
            }
            From::Agent => self.refuse_command(id, window, cx),
        }
    }
}
