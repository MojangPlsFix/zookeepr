//! Linux servers over SSH in the root (DECISIONS "Linux servers over SSH"): `[servers.<key>]` becomes environments, and the
//! user adds, connects, disconnects and removes them. The dialog's decisions are in `vm/server_dialog.rs`, the
//! entries' in `vm/config/servers.rs`; what `ssh` asks is `ui/root/ask.rs`.
//!
//! Only a click connects with questions allowed ([`RootView::connect_server`]); every other attempt is `BatchMode`.

use std::cell::RefCell;

use gpui::{AppContext as _, Context, Entity, FocusHandle, KeyDownEvent, Window};
use zookeepr_proto::model::{EnvId, ServerKey};

use super::RootView;
use crate::conn::Launch;
use crate::conn::env::Update;
use crate::ssh_remove::Removal;
use crate::ui::actions;
use crate::ui::server_dialog::{ServerDialogView, ServerEvent, dialog_key};
use crate::ui::window::AppConfig;
use crate::vm::config::ChangeError;
use crate::vm::config::servers::{Listed, Step, is_root};
use crate::vm::conn_state::Phase;
use crate::vm::keymap::{self, Focus, Route};
use crate::vm::rail::{EnvState, NATIVE_ID, RailAction, reordered};
use crate::vm::remove::{Notice, NoticeKind};
use crate::vm::server::{End, Server};
use crate::vm::server_dialog::ServerDialog;
use crate::vm::server_remove::{self, After, Runs, There};
use crate::vm::settings::ServerAct;
use crate::vm::{server_words, ssh_remove};

pub(super) const SERVER_ADD: &str = crate::vm::settings::catalog::SERVER_ADD;
pub(super) const ENV_EDIT: &str = "env.edit";
pub(super) const ENV_HIDE: &str = "env.hide";
pub(super) const SERVER_CONNECT: &str = "server.connect";
pub(super) const SERVER_DISCONNECT: &str = "server.disconnect";
pub(super) const SERVER_REMOVE: &str = "server.remove";
pub(super) const ENV_MOVE_UP: &str = "env.move_up";
pub(super) const ENV_MOVE_DOWN: &str = "env.move_down";

/// The palette's actions here.
pub(super) fn is_server(id: &str) -> bool {
    matches!(
        id,
        SERVER_ADD
            | ENV_EDIT
            | ENV_HIDE
            | SERVER_CONNECT
            | SERVER_DISCONNECT
            | SERVER_REMOVE
            | ENV_MOVE_UP
            | ENV_MOVE_DOWN
    )
}

/// The dialog and what it began.
#[derive(Default)]
pub(super) struct Servers {
    dialog: Option<Entity<ServerDialogView>>,
    /// Where the focus returns.
    invoker: Option<FocusHandle>,
    /// The entry that "Add" wrote, until its server is connected; closing the dialog before that takes it back.
    adding: Option<ServerKey>,
    /// The environment shown before.
    before: Option<String>,
    /// The dialog was opened by the settings page, which stays: no other environment is shown.
    on_page: bool,
    /// zookeepr is being taken off this server.
    removal: Option<(ServerKey, Removal)>,
}

impl Servers {
    /// Whether zookeepr is being taken off the server `key`.
    pub(super) fn removes(&self, key: &ServerKey) -> bool {
        self.removal.as_ref().is_some_and(|(removing, _)| removing == key)
    }

    /// Whether the open dialog is adding the server `key`.
    pub(super) fn adds(&self, key: &ServerKey) -> bool {
        self.adding.as_ref() == Some(key)
    }
}

/// The key in the environment id `ssh:<key>`.
pub(super) fn key_of(id: &str) -> Option<ServerKey> {
    match id.parse() {
        Ok(EnvId::Ssh(key)) => Some(key),
        Ok(EnvId::Native | EnvId::Wsl(_)) | Err(_) => None,
    }
}

pub(super) fn id_of(key: &ServerKey) -> String {
    EnvId::Ssh(key.clone()).to_string()
}

/// Why a change of the file was not made, as a sentence.
pub(super) fn why(error: ChangeError) -> String {
    match error {
        ChangeError::Refused(why) => why,
        ChangeError::NotSaved(why) => format!("Not saved: {why}."),
    }
}

impl RootView {
    /// The open dialog that adds or changes a server.
    pub fn server_dialog(&self) -> Option<&Entity<ServerDialogView>> {
        self.servers.dialog.as_ref()
    }

    /// Whether the dialog waits for the user, and not for the server it adds, whose questions show over it.
    pub(super) fn typing_server(&self) -> bool {
        self.servers.dialog.is_some() && self.servers.adding.is_none()
    }

    /// The server with the environment id `id`, as `config.toml` has it.
    pub(super) fn server(id: &str, cx: &gpui::App) -> Option<Server> {
        let key = key_of(id)?;
        let servers = cx.try_global::<AppConfig>()?.config().servers();
        servers.into_iter().find(|server| server.key == key)
    }

    fn target_server(&self, cx: &gpui::App) -> Option<Server> {
        Self::server(self.env_target()?, cx)
    }

    /// Whether action `id` has something to act on.
    pub(super) fn server_handles(&self, id: &str, cx: &gpui::App) -> bool {
        let state = || {
            let id = self.env_target()?;
            self.target_server(cx)?;
            self.session.as_ref()?.rail_state(id, cx)
        };
        match id {
            SERVER_ADD => self.session.is_some() && cx.has_global::<AppConfig>(),
            ENV_EDIT => self.env_target().is_some_and(|id| self.editable(id, cx)),
            ENV_HIDE => self
                .env_target()
                .is_some_and(|id| id != NATIVE_ID && self.editable(id, cx)),
            SERVER_REMOVE => self.target_server(cx).is_some(),
            SERVER_CONNECT => matches!(state(), Some(EnvState::Stopped | EnvState::Away)),
            SERVER_DISCONNECT => state().is_some_and(|state| state != EnvState::Stopped),
            ENV_MOVE_UP | ENV_MOVE_DOWN => self.moved_place(id == ENV_MOVE_DOWN, cx).is_some(),
            _ => false,
        }
    }

    pub(super) fn run_server(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.env_target().map(str::to_owned) else {
            return;
        };
        let what = match id {
            SERVER_ADD => return self.open_server_dialog(ServerDialog::add(), window, cx),
            ENV_MOVE_UP | ENV_MOVE_DOWN => {
                if let Some(to) = self.moved_place(id == ENV_MOVE_DOWN, cx) {
                    self.move_env(&target, to, cx);
                }
                return;
            }
            ENV_EDIT => return self.open_env_edit(&target, window, cx),
            ENV_HIDE => return self.hide_env(&target, window, cx),
            SERVER_CONNECT => ServerAct::Connect,
            SERVER_DISCONNECT => ServerAct::Disconnect,
            SERVER_REMOVE => ServerAct::Remove,
            _ => return,
        };
        self.server_act(&target, what, window, cx);
    }

    /// [`Self::server_act`] by the settings page: it stays, and tells what comes of it in the server's row (AC-SSH-91).
    pub(super) fn page_server_act(&mut self, id: &str, what: ServerAct, window: &mut Window, cx: &mut Context<Self>) {
        match (what, self.env_index(id)) {
            (ServerAct::Connect, Some(env)) => {
                self.connect_server(env, cx);
                self.refresh_phase(window, cx);
            }
            _ => self.server_act(id, what, window, cx),
        }
    }

    /// Does `what` to the server with the environment id `id`.
    pub(super) fn server_act(&mut self, id: &str, what: ServerAct, window: &mut Window, cx: &mut Context<Self>) {
        if what == ServerAct::Show {
            return self.rail_action(RailAction::SelectEnv(id.to_owned()), window, cx);
        }
        let (Some(server), Some(env)) = (Self::server(id, cx), self.env_index(id)) else {
            return;
        };
        match what {
            ServerAct::Show => {}
            ServerAct::Details => self.show_changed_host(env, cx),
            // Questions show over the server they are about.
            ServerAct::Connect => {
                self.rail_action(RailAction::SelectEnv(id.to_owned()), window, cx);
                self.connect_server(env, cx);
                self.refresh_phase(window, cx);
            }
            ServerAct::Disconnect => {
                self.disconnect_server(env, Some(window), cx);
                self.refresh_phase(window, cx);
            }
            ServerAct::Edit => self.open_env_edit(id, window, cx),
            ServerAct::Remove => {
                let degraded = |s: &super::Session| s.envs[env].state.degraded();
                let after = if self.session.as_ref().is_some_and(degraded) {
                    After::Ends
                } else {
                    After::GoesOn
                };
                let dialog = server_remove::dialog(&server, self.there(env), after);
                self.open_dialog(dialog, window, cx);
            }
        }
    }

    /// What is known of the server of environment `env`, which is to be removed.
    pub(super) fn there(&self, env: usize) -> There<'_> {
        let Some(s) = self.session.as_ref() else {
            return There::Away;
        };
        let conn = &s.envs[env];
        if let Some((id, name)) = conn.twin() {
            return There::Same(id, name);
        }
        match conn.state.phase() {
            Phase::Connected if conn.terminals_live() => There::Told(Runs::of(&conn.terminals, conn.unlisted())),
            // One of another protocol lists nothing.
            Phase::Connected | Phase::Refused { .. } => There::Untold,
            Phase::NotDeployed | Phase::Starting | Phase::Disconnected { .. } => There::Away,
        }
    }

    // The environments.

    /// Every server of `config.toml` gets its environment, hidden ones included.
    pub(super) fn add_server_envs(&mut self, cx: &mut Context<Self>) {
        let Some(config) = cx.try_global::<AppConfig>() else {
            return;
        };
        let new: Vec<_> = config
            .config()
            .servers()
            .into_iter()
            .map(|server| (server.env_id().to_string(), server.name().to_owned()))
            .collect();
        for (id, name) in new {
            self.add_env(id, name, true, cx);
        }
    }

    /// Makes every server's environment follow `config.toml`: a new or shown one is connected, one that is gone or
    /// hidden loses its connection, and one with another address gets a new one.
    pub(super) fn reconcile_servers(&mut self, mut window: Option<&mut Window>, cx: &mut Context<Self>) {
        let (Some(config), Some(s)) = (cx.try_global::<AppConfig>(), self.session.as_ref()) else {
            return;
        };
        let servers = config.config().servers();
        let mut changed = Vec::new();
        let names: Vec<_> = s
            .envs
            .iter()
            .map(|conn| {
                config
                    .config()
                    .name_of(&conn.spec.id, &Self::own_name(&conn.spec.id, cx))
            })
            .collect();
        for (env, conn) in s.envs.iter().enumerate() {
            let Some(key) = key_of(&conn.spec.id) else { continue };
            let server = servers.iter().find(|server| server.key == key);
            let shown = server.filter(|_| !config.config().environments.is_hidden(&conn.spec.id));
            let launch = shown.map(|server| config.server_launch(server, false));
            if launch != conn.spec.launch {
                let waits = self.servers.adding.as_ref() == Some(&key);
                changed.push((env, launch, server.is_none(), waits));
            }
        }
        if let Some(s) = self.session.as_mut() {
            for (conn, name) in s.envs.iter_mut().zip(names) {
                conn.spec.name = name;
            }
        }
        for (env, launch, gone, waits) in changed {
            let connects = launch.is_some() && !waits;
            // Another address in the dialog that adds a server: the dialog stays.
            if launch.is_none()
                && self.server_dialog().is_some()
                && let Some(window) = window.as_deref_mut()
                && self.session.as_ref().is_some_and(|s| s.selected == env)
            {
                self.show_before(window, cx);
            }
            if launch.is_none() {
                self.end_questions(env, cx);
            }
            self.relaunch(env, launch, window.as_deref_mut(), cx);
            if !connects {
                self.wake_twins(env, cx);
            }
            if let Some(s) = self.session.as_mut() {
                if gone {
                    s.envs[env].forget();
                    s.envs[env].stale = false;
                }
                s.envs[env].linked = connects;
            }
            // One that was removed and is there again.
            let kept = |s: &super::Session| s.snapshots.as_ref().is_none_or(|all| all.keeps(&s.envs[env].spec.id));
            if !gone && !self.session.as_ref().is_none_or(kept) {
                self.open_snapshots(env..env + 1, cx);
            }
            self.spawn_link(env, cx);
        }
    }

    /// The user's click: connects the server of environment `env`, and `ssh` may ask.
    pub(super) fn connect_server(&mut self, env: usize, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else { return };
        let Some(server) = Self::server(&s.envs[env].spec.id, cx) else {
            return;
        };
        self.end_server_link(env, true, None, cx);
        let launch = AppConfig::get(cx).server_launch(&server, true);
        self.connect_asking(env, launch, cx);
        self.refresh_rail(cx);
        cx.notify();
    }

    /// The server of environment `env` stays in the list without a connection until the user connects it or the app
    /// starts again. What runs there goes on.
    pub(super) fn disconnect_server(&mut self, env: usize, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.end_server_link(env, false, window, cx);
        self.wake_twins(env, cx);
        self.refresh_rail(cx);
        cx.notify();
    }

    /// The entries that lead to the core of environment `env`.
    fn twins(&self, env: usize) -> Vec<usize> {
        let Some(s) = self.session.as_ref() else {
            return Vec::new();
        };
        let id = s.envs[env].spec.id.as_str();
        let twins = s.envs.iter().filter(|conn| conn.twin().is_some_and(|(of, _)| of == id));
        twins.map(|conn| conn.index).collect()
    }

    /// Environment `env` has its core no more: another entry that leads there may reach it.
    pub(super) fn wake_twins(&mut self, env: usize, cx: &mut Context<Self>) {
        for twin in self.twins(env) {
            if let Some(s) = self.session.as_mut() {
                s.envs[twin].state.forget_end();
            }
            self.spawn_link(twin, cx);
        }
    }

    /// Ends the link of environment `env` and what waits to make another; `linked`: another follows.
    pub(super) fn end_server_link(
        &mut self,
        env: usize,
        linked: bool,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else { return };
        // Not linked while the updates are applied: a lost link would make the next one.
        s.envs[env].linked = false;
        let launch = s.envs[env].spec.launch.clone();
        let updates: Vec<Update> = s.envs[env].set_launch(launch, now);
        for update in updates {
            self.apply(env, update, window.as_deref_mut(), cx);
        }
        if let Some(s) = self.session.as_mut() {
            s.retry.remove(&env);
            s.envs[env].linked = linked;
            s.envs[env].stale = true;
        }
        self.end_questions(env, cx);
    }

    // The dialog.

    /// `Add` on the settings page.
    pub(super) fn add_server_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.server_handles(SERVER_ADD, cx) {
            self.open_server_dialog(ServerDialog::add(), window, cx);
            self.servers.on_page = true;
        }
    }

    pub(super) fn open_server_dialog(&mut self, dialog: ServerDialog, window: &mut Window, cx: &mut Context<Self>) {
        self.close_server_dialog(cx);
        self.servers.invoker = self.chrome_focus(window, cx);
        self.servers.before = self.selected_env().map(str::to_owned);
        let view = cx.new(|cx| ServerDialogView::new(dialog, window, cx));
        cx.subscribe_in(&view, window, |this, _, event: &ServerEvent, window, cx| match event {
            ServerEvent::Submit => this.submit_server(window, cx),
            ServerEvent::Done => this.finish_server(window, cx),
            ServerEvent::Cancel => this.cancel_server(window, cx),
        })
        .detach();
        let hosts = AppConfig::get(cx).ssh_hosts();
        let read = cx.background_executor().spawn(async move { hosts() });
        let weak = view.downgrade();
        cx.spawn(async move |_, cx| {
            let hosts = read.await;
            // The dialog may be closed by now.
            let _ = weak.update(cx, |view, cx| view.set_hosts(hosts, cx));
        })
        .detach();
        self.replace_leaving();
        self.servers.dialog = Some(view);
        cx.notify();
    }

    /// The dialog goes, sliding out; what it began stays, and the focus is the caller's.
    pub(super) fn close_server_dialog(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.servers.dialog.take() {
            self.leave(view, cx);
        }
        self.servers.on_page = false;
        self.servers.adding = None;
        self.servers.before = None;
        self.servers.invoker = None;
    }

    /// The window went with the dialog. A server on its way stays in the list.
    pub(super) fn drop_server_dialog(&mut self) {
        self.servers.dialog = None;
        self.servers.on_page = false;
        self.servers.adding = None;
        self.servers.before = None;
        self.servers.invoker = None;
    }

    /// The dialog's keys, before every other; typing goes to its fields. False when it is not open.
    pub(super) fn server_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(view) = self.servers.dialog.clone() else {
            return false;
        };
        let Some(chord) = actions::chord_from_keystroke(&event.keystroke) else {
            return true;
        };
        if let Some(key) = dialog_key(chord).filter(|key| view.read(cx).takes(*key)) {
            view.update(cx, |view, cx| view.handle_key(key, window, cx));
            cx.stop_propagation();
        } else if let Route::Global(_) = keymap::dispatch(&self.keymap, false, Focus::Field, chord) {
            cx.stop_propagation();
        }
        true
    }

    /// Writes `[servers]` and lets the environments follow, with a window or not; the server that the last step put there.
    /// `adding`: the open dialog adds it, and connects it itself.
    pub(super) fn change_servers(
        &mut self,
        edit: impl Fn(&Listed) -> Result<Vec<Step>, String>,
        adding: bool,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Result<Option<Server>, ChangeError> {
        let known = cx.try_global::<AppConfig>().map(|config| config.config().servers());
        let known = known.unwrap_or_default();
        let steps = RefCell::new(Vec::new());
        let (applied, result) = AppConfig::change_servers(cx, |listed| {
            let made = edit(listed)?;
            steps.borrow_mut().clone_from(&made);
            Ok(made)
        });
        let steps = steps.into_inner();
        if result.is_ok() {
            for step in &steps {
                match step {
                    Step::Remove(key) => self.forget_server(key, cx),
                    // What an entry of this key that was removed by hand left.
                    Step::Put(server) if known.iter().all(|k| k.key != server.key) => {
                        self.forget_server(&server.key, cx);
                    }
                    Step::Put(_) | Step::Look(..) => {}
                }
            }
            if let Some(Step::Put(server)) = steps.last()
                && adding
            {
                self.servers.adding = Some(server.key.clone());
            }
        }
        if applied {
            self.push_settings(cx);
        }
        self.follow_servers(window, cx);
        result?;
        Ok(steps.into_iter().find_map(|step| match step {
            Step::Put(server) => Some(server),
            Step::Look(..) | Step::Remove(_) => None,
        }))
    }

    /// The environments follow the file now, not with the next turn of the event loop.
    fn follow_servers(&mut self, mut window: Option<&mut Window>, cx: &mut Context<Self>) {
        let known = self.session.as_ref().map_or(0, |s| s.envs.len());
        self.add_server_envs(cx);
        let count = self.session.as_ref().map_or(0, |s| s.envs.len());
        self.open_snapshots(known..count, cx);
        self.reconcile_servers(window.as_deref_mut(), cx);
        match window {
            Some(window) => self.refresh_phase(window, cx),
            None => self.refresh_rail(cx),
        }
    }

    /// Nothing the app keeps of the server `key` stays: its place in the rail, what was selected in it, its lists.
    fn forget_server(&mut self, key: &ServerKey, cx: &mut Context<Self>) {
        let id = id_of(key);
        self.ui.forget_env(&id);
        self.changed(cx);
        let snapshots = self.session.as_mut().and_then(|s| s.snapshots.as_mut());
        if let (Some(snapshots), Some(store)) = (snapshots, &self.store) {
            for problem in snapshots.remove(store.store(), &id) {
                tracing::error!(problem, "the list kept of a removed server is still there");
            }
        }
    }

    /// "Add", "Save" and "Try again".
    fn submit_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.servers.dialog.clone() else {
            return;
        };
        let dialog = view.read(cx).dialog();
        let (address, name) = (dialog.address().to_owned(), dialog.name().to_owned());
        let instead = self.servers.adding.clone();
        let made = self.change_servers(
            |listed| listed.add(&address, &name, instead.as_ref()),
            true,
            Some(window),
            cx,
        );
        let server = match made {
            Ok(Some(server)) => server,
            Ok(None) => return,
            Err(error) => {
                view.update(cx, |view, cx| {
                    view.update_dialog(|d| d.refuse(why(error), false), window, cx)
                });
                return;
            }
        };
        let Some(env) = self.env_index(&server.env_id().to_string()) else {
            return;
        };
        view.update(cx, |view, cx| {
            view.update_dialog(|d| d.progress(server_words::progress(server.name(), None)), window, cx);
        });
        // A question shows over the server it is about, or over the settings page.
        if !self.servers.on_page {
            self.leave_settings(window, cx);
            self.show_env_at(env, window, cx);
        }
        view.update(cx, |view, cx| view.sync_focus(window, cx));
        self.connect_server(env, cx);
        self.follow_adding(env, false, window, cx);
    }

    /// The dialog closes and what it did stays.
    fn finish_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let invoker = self.servers.invoker.take();
        let shown = self.servers.adding.is_some() && !self.servers.on_page;
        self.close_server_dialog(cx);
        if shown {
            self.focus_shown(window, cx);
        } else {
            self.refocus(invoker, window, cx);
        }
        cx.notify();
    }

    /// Shows the environment that was shown when the dialog opened, else the first.
    fn show_before(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.servers.before.as_deref().and_then(|id| self.env_index(id));
        self.show_env_at(before.unwrap_or(0), window, cx);
    }

    /// The dialog closes; a server it added and could not connect goes again.
    fn cancel_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let invoker = self.servers.invoker.take();
        if let Some(key) = self.servers.adding.take() {
            if !self.servers.on_page {
                self.show_before(window, cx);
            }
            self.drop_server(&key, Some(window), cx);
        }
        self.close_server_dialog(cx);
        self.refocus(invoker, window, cx);
        cx.notify();
    }

    /// The connection of environment `env` moved on (`lost`: it ended): the dialog that waits for it says so.
    pub(super) fn follow_adding(&mut self, env: usize, lost: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(view), Some(key)) = (self.servers.dialog.clone(), self.servers.adding.clone()) else {
            return;
        };
        if !view.read(cx).dialog().connecting() {
            return;
        }
        let Some(s) = self.session.as_ref() else { return };
        let conn = &s.envs[env];
        let id = id_of(&key);
        if conn.spec.id != id {
            return;
        }
        let Some(server) = Self::server(&id, cx) else { return };
        match (conn.state.phase(), conn.state.end().cloned()) {
            (Phase::Connected | Phase::Refused { .. }, _) => {
                let root = conn.welcome.as_ref().and_then(|w| w.env.uid) == Some(0) || is_root(&server.destination);
                if root {
                    let told = |d: &mut ServerDialog| d.tell(server_words::ROOT.to_owned());
                    view.update(cx, |view, cx| view.update_dialog(told, window, cx));
                } else {
                    self.finish_server(window, cx);
                }
            }
            (_, end) if lost || end.is_some() => {
                let why = server_words::failure(&server, &end.unwrap_or(End::Lost));
                // The next attempt is the user's.
                self.disconnect_server(env, None, cx);
                view.update(cx, |view, cx| view.update_dialog(|d| d.refuse(why, true), window, cx));
            }
            _ => {
                let text = server_words::progress(server.name(), conn.installing);
                view.update(cx, |view, cx| view.update_dialog(|d| d.progress(text), window, cx));
            }
        }
    }

    /// After every change of the root: a sign-in given up before its `ssh` ran ends no link that would tell the dialog.
    pub(super) fn follow_given_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let env = self.servers.adding.as_ref().and_then(|key| self.env_index(&id_of(key)));
        let ended = |env: &usize| {
            self.session
                .as_ref()
                .is_some_and(|s| s.envs[*env].state.end().is_some())
        };
        if let Some(env) = env.filter(ended) {
            self.follow_adding(env, false, window, cx);
        }
    }

    // Removing.

    /// The confirmed removal of the server `key`; `uninstall`: zookeepr is taken off it first, and the entry stays when
    /// that fails.
    pub(super) fn remove_server(
        &mut self,
        key: &ServerKey,
        uninstall: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = id_of(key);
        if !uninstall {
            return self.drop_server(key, Some(window), cx);
        }
        let Some(server) = Self::server(&id, cx) else { return };
        self.uninstall_server(&server, true, Some(window), cx);
    }

    /// Takes zookeepr off `server`, then `server` out of the list. `asking`: the user did it, so `ssh` may ask
    /// him, over the settings page or over that server, which he then sees.
    pub(super) fn uninstall_server(
        &mut self,
        server: &Server,
        asking: bool,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let key = &server.key;
        let Some(env) = self.env_index(&id_of(key)) else {
            return;
        };
        // Left alone a link would put zookeepr back as soon as its core ends, also one of another entry for this server.
        for twin in self.twins(env) {
            if let Some(s) = self.session.as_mut() {
                s.envs[twin].state.forget_end();
                s.envs[twin].linked = false;
            }
        }
        self.disconnect_server(env, window.as_deref_mut(), cx);
        if let Some(window) = window.filter(|_| asking && self.settings.is_none()) {
            self.show_env_at(env, window, cx);
        }
        self.notice = Some(Notice::new(NoticeKind::Progress, server_remove::removing(server)));
        let removal = Removal::default();
        if let Some((_, other)) = self.servers.removal.replace((key.clone(), removal.clone())) {
            other.cancel();
        }
        let launch = AppConfig::get(cx).server_launch(server, asking);
        let cancelled = removal.clone();
        let key = key.clone();
        let run = move |_: &mut Self, launch: Launch, cx: &mut Context<Self>| {
            let run = cx.background_executor().spawn(async move { removal.run(&launch) });
            cx.spawn(async move |this, cx| {
                let result = run.await;
                crate::ui::press::released(cx).await;
                let _ = this.update(cx, |this, cx| this.uninstalled(&key, result, cx));
            })
            .detach();
        };
        if asking {
            self.with_questions(env, launch, move |_, _| cancelled.cancel(), run, cx);
        } else {
            run(self, launch, cx);
        }
        cx.notify();
    }

    fn uninstalled(&mut self, key: &ServerKey, result: Result<(), ssh_remove::Kept>, cx: &mut Context<Self>) {
        // Another removal took its place.
        if self
            .servers
            .removal
            .as_ref()
            .is_none_or(|(removing, _)| removing != key)
        {
            return;
        }
        self.servers.removal = None;
        let id = id_of(key);
        if let Some(env) = self.env_index(&id) {
            self.end_questions(env, cx);
        }
        let Some(server) = Self::server(&id, cx) else { return };
        self.notice = Some(match &result {
            Ok(()) => Notice::new(NoticeKind::Done, server_remove::removed(&server)),
            Err(kept) => {
                let text = ssh_remove::failure(&server, kept);
                tracing::warn!("{text}");
                self.removal_failed(&server, kept);
                Notice::new(NoticeKind::Error, text)
            }
        });
        if result.is_ok() {
            let (notice, key) = (self.notice.clone(), key.clone());
            let root = cx.weak_entity();
            let Some(handle) = self.window else {
                self.drop_server(&key, None, cx);
                return self.settle_app_asks(cx);
            };
            cx.defer(move |cx| {
                // Closed meanwhile, the file's change is followed without the window.
                let _ = cx.update_window(handle, |_, window, cx| {
                    root.update(cx, |root, cx| {
                        root.drop_server(&key, Some(window), cx);
                        // Showing another environment clears the notice, and this one is about no environment any more.
                        if root.notice.is_none() {
                            root.notice = notice;
                        }
                    })
                });
            });
        }
        cx.notify();
    }

    /// Takes the server `key` out of `config.toml`, the rail and everything the app keeps. Nothing on the server changes.
    fn drop_server(&mut self, key: &ServerKey, window: Option<&mut Window>, cx: &mut Context<Self>) {
        if let Err(error) = self.change_servers(|_| Ok(vec![Step::Remove(key.clone())]), false, window, cx) {
            self.notice = Some(Notice::new(NoticeKind::Error, why(error)));
            cx.notify();
        }
    }

    // The order in the rail.

    /// The place the environment the actions are about gets one step up, or `down`.
    fn moved_place(&self, down: bool, cx: &gpui::App) -> Option<usize> {
        let envs = self.rail_envs(cx);
        let at = envs.iter().position(|env| Some(env.id.as_str()) == self.env_target())?;
        let to = if down { at + 1 } else { at.checked_sub(1)? };
        (to < envs.len()).then_some(to)
    }

    /// Environment `id` goes to place `to` among those the rail shows.
    pub(super) fn move_env(&mut self, id: &str, to: usize, cx: &mut Context<Self>) {
        let shown: Vec<String> = self.rail_envs(cx).into_iter().map(|env| env.id).collect();
        self.ui.env_order = reordered(&self.ui.env_order, &shown, id, to);
        self.changed(cx);
        self.refresh_rail(cx);
        cx.notify();
    }
}
