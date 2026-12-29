//! The user adds a WSL distro, or takes one out again (DECISIONS "A distro is added by the user"). Only what stands here puts
//! a distro among the environments, and only a click or a key of his leads here. The words are `vm/distro_add.rs`'s.

use gpui::{Context, Window};

use super::RootView;
use super::servers::{SERVER_ADD, why};
use crate::ui::press::released;
use crate::ui::window::AppConfig;
use crate::vm::distro_add::{self, Offer};
use crate::vm::notice::{Notice, NoticeKind};
use crate::vm::palette::Mode;
use crate::vm::rail::{RailAction, wsl_env_id};
use crate::vm::server_remove::After;
use crate::vm::wsl_id;

pub(super) const DISTRO_ADD: &str = "distro.add";
pub(super) const DISTRO_REMOVE: &str = "distro.remove";

impl RootView {
    /// The distros the rail does not have.
    pub(super) fn offers(cx: &gpui::App) -> Vec<Offer> {
        let Some(config) = cx.try_global::<AppConfig>() else {
            return Vec::new();
        };
        let offer = |(distro, hidden): (&crate::vm::rail::Distro, bool)| {
            let id = wsl_env_id(&distro.name);
            Offer {
                name: config.config().name_of(&id, &distro.name),
                distro: distro.name.clone(),
                hidden,
                id,
            }
        };
        config.addable().map(offer).collect()
    }

    /// The rail's `+`: what can be added, or at once the dialog for a server when that is all there is.
    pub(super) fn add_environment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if Self::offers(cx).is_empty() {
            self.run_action(SERVER_ADD, window, cx);
        } else {
            self.open_add_distro(window, cx);
        }
    }

    /// The step that lists them. Whether each runs is asked once, off the UI thread, which boots none (AC-WSL-25).
    pub(super) fn open_add_distro(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(distro_add::palette(&Self::offers(cx), None), window, cx);
        let Some(view) = self.palette.as_ref().map(gpui::Entity::downgrade) else {
            return;
        };
        let query = AppConfig::get(cx).distro_query();
        cx.spawn(async move |_, cx| {
            let running = cx.background_executor().spawn(async move { query() }).await;
            released(cx).await;
            // The step may be closed by now.
            let _ = view.update(cx, |view, cx| {
                let items = distro_add::items(&Self::offers(cx), running.as_deref());
                view.replace_chooser(&Mode::Pick(distro_add::ADD_ENV), items, cx);
            });
        })
        .detach();
    }

    /// The distro with the environment id `id`, to which the user said yes ([`Self::choose_distro`]): it is an environment from now on, and its core is put there
    /// and connected, which starts a stopped one. `on_page`: the settings page stays, and what is shown under it.
    pub(super) fn add_distro(&mut self, id: &str, on_page: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = wsl_id::distro_of(id).filter(|_| cx.has_global::<AppConfig>()) else {
            return;
        };
        // One that is hidden too would be connected and seen nowhere.
        let hidden = AppConfig::get(cx).config().environments.is_hidden(id);
        if hidden && let Err(error) = self.set_shown(id, true, cx).1 {
            self.notice = Some(Notice::new(NoticeKind::Error, why(error)));
            return cx.notify();
        }
        let config = cx.global_mut::<AppConfig>();
        let added = config.add_distro(name, &mut self.ui);
        // Unregistered, or added, since it was offered.
        if !added && !(hidden && config.distros().iter().any(|d| wsl_id::same_name(&d.name, name))) {
            return;
        }
        let launch = config.distro_launch(name);
        self.changed(cx);
        self.add_distro_envs(cx);
        let Some(env) = self.env_index(id) else { return };
        if added {
            tracing::info!("{name} was added");
            self.open_snapshots(env..env + 1, cx);
        }
        self.relaunch(env, Some(launch), Some(window), cx);
        self.refresh_rail(cx);
        if !on_page {
            self.rail_action(RailAction::SelectEnv(id.to_owned()), window, cx);
        }
        self.start_env(id, window, cx);
        if !on_page {
            self.focus_shown(window, cx);
        }
        cx.notify();
    }

    /// The question before the distro `id` leaves the list.
    pub(super) fn ask_remove_distro(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(env), Some(name)) = (self.env_index(id), wsl_id::distro_of(id)) else {
            return;
        };
        let degraded = |s: &super::Session| s.envs[env].state.degraded();
        let after = if self.session.as_ref().is_some_and(degraded) {
            After::Ends
        } else {
            After::GoesOn
        };
        let name = AppConfig::get(cx).config().name_of(id, name);
        let dialog = distro_add::remove_dialog(id, &name, self.there(env), after);
        self.open_dialog(dialog, window, cx);
    }

    /// The distro `id` is no environment any more: its link ends, and nothing the app keeps of it stays but its name and icon
    /// in `config.toml`. Nothing in the distro changes.
    pub(super) fn remove_distro(&mut self, id: &str, mut window: Option<&mut Window>, cx: &mut Context<Self>) {
        let (Some(env), Some(name)) = (self.env_index(id), wsl_id::distro_of(id)) else {
            return;
        };
        if !cx.global_mut::<AppConfig>().remove_distro(name, &mut self.ui) {
            return;
        }
        tracing::info!("{name} was removed from the list");
        self.relaunch(env, None, window.as_deref_mut(), cx);
        if let Some(s) = self.session.as_mut() {
            s.envs[env].forget();
            s.envs[env].stale = false;
        }
        self.forget_env(id, cx);
        self.sync_settings(cx);
        match window {
            Some(window) => self.refresh_phase(window, cx),
            None => self.refresh_rail(cx),
        }
        cx.notify();
    }
}
