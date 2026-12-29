//! What the user does to an environment beside selecting it: its menu, its name, icon and colour, and hiding it
//! (DECISIONS "An environment can be edited like a project"). The changes work without a window too.

use gpui::{Context, Window};
use zookeepr_proto::model::EnvId;

use super::RootView;
use super::distro_add::DISTRO_REMOVE;
use super::servers::{
    ENV_EDIT, ENV_HIDE, ENV_MOVE_DOWN, ENV_MOVE_UP, SERVER_CONNECT, SERVER_DISCONNECT, SERVER_REMOVE, why,
};
use crate::ui::window::AppConfig;
use crate::ui::{actions, theme};
use crate::vm::config::ChangeError;
use crate::vm::edit::Edit;
use crate::vm::env_look::EnvEdit;
use crate::vm::notice::{Notice, NoticeKind};
use crate::vm::palette::{Mode, Palette};
use crate::vm::rail::{EnvIcon, NATIVE_ID, WSL_LABEL};
use crate::vm::settings::HIDDEN;
use crate::vm::wsl_id;

/// What the menu of an environment lists, as far as it applies.
const MENU: [&str; 8] = [
    ENV_EDIT,
    SERVER_CONNECT,
    SERVER_DISCONNECT,
    ENV_HIDE,
    ENV_MOVE_UP,
    ENV_MOVE_DOWN,
    SERVER_REMOVE,
    DISTRO_REMOVE,
];

impl RootView {
    /// The environment the palette's actions are about: the one whose menu is open, else the selected one.
    pub(super) fn env_target(&self) -> Option<&str> {
        self.menu_env.as_deref().or_else(|| self.selected_env())
    }

    /// The menu of environment `id`: the palette of the actions that run on it now, as a project's `⋯`.
    pub(super) fn open_env_menu(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.menu_env.replace(id.to_owned());
        let items = actions::listed_items(&MENU, &self.keymap, &|action| self.handles(action, cx));
        self.menu_env = before;
        if !items.is_empty() {
            self.open_palette(Palette::open(Mode::Commands, items), window, cx);
            self.menu_env = Some(id.to_owned());
        }
    }

    /// What environment `id` is called when the user gave it no name.
    pub(super) fn own_name(id: &str, cx: &gpui::App) -> String {
        match id.parse() {
            Ok(EnvId::Native) => super::native_host(cx).name().to_owned(),
            Ok(EnvId::Wsl(distro)) => distro,
            Ok(EnvId::Ssh(key)) => key.as_str().to_owned(),
            Err(_) => id.to_owned(),
        }
    }

    /// Whether environment `id` can be changed: it is this computer, a distro or a server the app knows.
    pub(super) fn editable(&self, id: &str, cx: &gpui::App) -> bool {
        cx.has_global::<AppConfig>() && self.env_index(id).is_some() && !super::envs::gone(id, cx)
    }

    /// The Edit modal of environment `id`.
    pub(super) fn open_env_edit(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable(id, cx) {
            return;
        }
        let own = Self::own_name(id, cx);
        let config = AppConfig::get(cx).config();
        let look = config.look(id);
        let shown = look.name.clone().unwrap_or_else(|| own.clone());
        let server = Self::server(id, cx);
        let (icon, info) = match (&server, wsl_id::distro_of(id)) {
            (Some(server), _) => {
                // Its letters as the rail has them; hidden, those of its name alone.
                let drawn = self.rail_envs(cx).into_iter().find(|env| env.id == id);
                (
                    drawn.map_or_else(|| EnvIcon::of_server(server.name()), |env| env.icon),
                    None,
                )
            }
            (None, Some(distro)) => (EnvIcon::of_distro(distro), Some(format!("{WSL_LABEL}{distro}"))),
            (None, None) => (super::native_host(cx).icon(), Some("This computer".to_owned())),
        };
        let edit = Edit::environment(
            id,
            &own,
            &shown,
            icon,
            &look,
            server.as_ref().map(|server| server.destination.as_str()),
            info,
            &theme::ICONS_WITH_DEFAULT,
            &theme::SWATCHES,
        );
        self.show_edit(edit, window, cx);
    }

    /// The Edit modal saved environment `id`: it closes, or says why nothing was written.
    pub(super) fn save_env_edit(&mut self, id: &str, change: EnvEdit, window: &mut Window, cx: &mut Context<Self>) {
        let moved = change.address.is_some();
        if let Err(why) = self.edit_env(id, change, Some(window), cx) {
            if let Some(modal) = self.edit_modal().cloned() {
                modal.update(cx, |modal, cx| modal.refuse(why, window, cx));
            }
            return;
        }
        self.end_edit(window, cx);
        // The user's click: `ssh` may ask about the new address.
        if moved
            && let Some(env) = self.env_index(id)
            && self.session.as_ref().is_some_and(|s| s.envs[env].spec.launch.is_some())
        {
            self.connect_server(env, cx);
            self.refresh_phase(window, cx);
        }
    }

    /// Changes the name, icon, colour or address of environment `id` in `config.toml`, in one write, and lets the window
    /// follow; an error is a sentence for the user. A server with another address is connected without questions.
    pub fn edit_env(
        &mut self,
        id: &str,
        change: EnvEdit,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.editable(id, cx) {
            return Err(format!("There is no environment {id}."));
        }
        let made = self.change_servers(|listed| listed.change(id, &change), false, window, cx);
        self.sync_settings(cx);
        made.map(|_| ()).map_err(why)
    }

    /// Shows environment `id` in the rail, or hides it; an error is a sentence for the user.
    pub fn show_env_in_rail(&mut self, id: &str, shown: bool, cx: &mut Context<Self>) -> Result<(), String> {
        if !self.editable(id, cx) {
            return Err(format!("There is no environment {id}."));
        }
        if id == NATIVE_ID && !shown {
            return Err("This computer is always shown.".to_owned());
        }
        self.set_shown(id, shown, cx).1.map_err(why)
    }

    /// [`RootView::show_env_in_rail`] as the settings page asks for it, whose rows also name distros that are gone.
    pub(super) fn set_shown(
        &mut self,
        id: &str,
        shown: bool,
        cx: &mut Context<Self>,
    ) -> (bool, Result<(), ChangeError>) {
        let change = AppConfig::change(cx, HIDDEN, |now| Ok(now.environments.show(id, shown)));
        if change.0 {
            self.push_settings(cx);
        }
        change
    }

    /// The menu's Hide: the environment leaves the rail, and a line says where it can be shown again.
    pub(super) fn hide_env(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = AppConfig::get(cx).config().name_of(id, &Self::own_name(id, cx));
        let notice = match self.show_env_in_rail(id, false, cx) {
            Ok(()) => {
                self.reconcile_hidden(Some(window), cx);
                Notice::new(
                    NoticeKind::Info,
                    format!("{name} is hidden. Settings can show it again."),
                )
            }
            Err(why) => Notice::new(NoticeKind::Error, why),
        };
        self.notice = Some(notice);
        self.focus_shown(window, cx);
        cx.notify();
    }
}
