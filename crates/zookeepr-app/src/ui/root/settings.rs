//! The settings page in the root (AC-CONFIG-07..16): opening it from the rail's gear or `settings.open`, what closes
//! it, the changes it asks for and the keys while it records a shortcut.
//!
//! The page takes the terminal's place in the work column and is not modal: the global chords and the palette work
//! over it. Showing a tab, a worktree or an environment closes it.

use gpui::{AppContext as _, Context, Entity, FocusHandle, KeyDownEvent, Window};
use toml::Value;

use super::RootView;
use super::servers::SERVER_ADD;
use crate::conn::env::EnvConn;
use crate::ui::settings::{SettingsEvent, SettingsView};
use crate::ui::window::{AppConfig, dev_mark};
use crate::ui::{about, actions, notices};
use crate::vm::about::{About, Core, Place};
use crate::vm::config::{ChangeError, Config, Edit, keys_path};
use crate::vm::keymap::{Chord, Key};
use crate::vm::notice::{Notice, NoticeKind};
use crate::vm::panel;
use crate::vm::programs;
use crate::vm::rail::{Distro, EnvState, NATIVE_ID, NativeOs, wsl_env_id};
use crate::vm::settings::shortcuts::Shortcuts;
use crate::vm::settings::{HIDDEN, Input, Page, ServerRow};
use crate::vm::sounds::{self, Moment};
use crate::vm::upgrade::Upgrade;
use crate::vm::wsl_id;

/// The open page.
pub(super) struct OpenSettings {
    pub(super) view: Entity<SettingsView>,
    /// Where the focus returns.
    invoker: Option<FocusHandle>,
}

/// Every action a shortcut can be set for, with its title; those of the programs of `config` last.
fn action_titles(config: &Config) -> Vec<(&'static str, &'static str)> {
    let own = config
        .programs
        .iter()
        .map(|p| (programs::action(p), programs::title(p)));
    // Only Windows has distros.
    let here = actions::ACTIONS
        .iter()
        .filter(|a| cfg!(windows) || !a.id.starts_with("distro."));
    here.map(|a| (a.id, a.title)).chain(own).collect()
}

impl RootView {
    /// The open settings page.
    pub fn settings(&self) -> Option<&Entity<SettingsView>> {
        self.settings.as_ref().map(|open| &open.view)
    }

    /// The rail's gear: opens the page, or closes the open one.
    pub(super) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_some() {
            self.close_settings(window, cx);
        } else {
            self.open_settings(window, cx);
        }
    }

    /// `settings.open`: opens the page, or puts the focus back on the open one.
    pub(super) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.settings().cloned() {
            view.update(cx, |view, cx| view.refocus(window, cx));
            return;
        }
        self.look_for_editor(cx);
        self.settle_variables(cx);
        let Some(page) = self.build_settings(cx) else { return };
        let invoker = self.chrome_focus(window, cx);
        let last = self.settings_category;
        let drafts = std::mem::take(&mut self.variables.drafts);
        let view = cx.new(|cx| SettingsView::new(page, last, drafts, cx));
        cx.subscribe_in(
            &view,
            window,
            |this, _, event: &SettingsEvent, window, cx| match event {
                SettingsEvent::Close => this.close_settings(window, cx),
                SettingsEvent::Run(action) if *action == SERVER_ADD => this.add_server_here(window, cx),
                SettingsEvent::Run(action) => {
                    this.run_action(action, window, cx);
                }
                SettingsEvent::Set { path, value } => {
                    this.change_setting(path, value.as_ref(), cx);
                    if path == sounds::VOLUME {
                        Self::try_sound(Moment::Done, cx);
                    }
                }
                SettingsEvent::Reset(paths) => {
                    for path in paths {
                        this.change_setting(path, None, cx);
                    }
                }
                SettingsEvent::Sound(ask) => this.sound_asked(ask, cx),
                SettingsEvent::Place(id) => this.show_variables_of(id, cx),
                SettingsEvent::Write(write) => this.write_sheet(write, cx),
                SettingsEvent::Update(action) => this.run_update(*action, cx),
                SettingsEvent::Server { id, what } => this.page_server_act(id, *what, window, cx),
                SettingsEvent::Distro { id, add: true } => this.choose_distro(id, true, window, cx),
                SettingsEvent::Pc(pc) => this.prepare_pc(*pc, cx),
                SettingsEvent::Distro { id, add: false } => this.ask_remove_distro(id, window, cx),
                SettingsEvent::Show { id, shown } => {
                    let (_, result) = this.set_shown(id, *shown, cx);
                    this.setting_changed(HIDDEN, (false, result), cx);
                }
            },
        )
        .detach();
        // Whatever takes the page away (a chord, another tab, the window's end) leaves the field being typed in.
        cx.observe_release(&view, |this, view, cx| {
            if let Some((path, value)) = view.typed(cx) {
                this.change_setting(&path, value.as_ref(), cx);
            }
            this.keep_sheets(view, cx);
        })
        .detach();
        view.update(cx, |view, cx| view.focus_first(window, cx));
        self.settings = Some(OpenSettings { view, invoker });
        self.settings_shown(window, cx);
    }

    /// The app quits, with the window open or not: what is being typed is saved like when the page goes, then the state
    /// files are written.
    pub fn quitting(&mut self, cx: &mut Context<Self>) {
        let typed = self.settings.as_ref().and_then(|open| open.view.read(cx).typed(cx));
        if let Some((path, value)) = typed {
            self.change_setting(&path, value.as_ref(), cx);
        }
        let view = self.settings.as_ref().map(|open| open.view.clone());
        let writes = view.map(|view| view.update(cx, |view, _| view.unwritten()));
        for write in writes.into_iter().flatten() {
            self.write_sheet(&write, cx);
        }
        self.flush(cx);
        Self::withdraw_every_toast(cx);
    }

    /// Escape, the close button or the gear again: the focus returns to where the page was opened from.
    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.take_settings(cx) else { return };
        self.settings_shown(window, cx);
        self.refocus(open.invoker, window, cx);
    }

    /// A terminal is shown in the page's place, and in that of the files under it; the focus is the caller's. What comes by
    /// itself leaves them where they are his.
    pub(super) fn leave_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_come(window, cx) {
            return;
        }
        self.leave_files_page(window, cx);
        if self.take_settings(cx).is_some() {
            self.settings_shown(window, cx);
        }
    }

    /// Takes the open page away; the next one starts at its category.
    pub(super) fn take_settings(&mut self, cx: &gpui::App) -> Option<OpenSettings> {
        let open = self.settings.take()?;
        self.servers.pc_told = Default::default();
        self.settings_category = Some(open.view.read(cx).shown().category());
        Some(open)
    }

    /// Before each frame: the open page follows the width of the work column, which the files may share.
    pub(super) fn fit_settings(&self, window: &Window, cx: &mut Context<Self>) {
        let Some(view) = self.settings() else { return };
        let sides = self.panes.sides;
        let width = panel::work_width(f32::from(window.viewport_size().width), sides.both());
        view.update(cx, |view, cx| view.fit(sides.panel, width, sides.hold, cx));
    }

    /// The gear's fill and what the cores hear is visible follow the page.
    fn settings_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_rail(cx);
        self.push_views(window, cx);
        cx.notify();
    }

    /// This zookeepr and the cores that answer.
    fn about(&self, cx: &gpui::App) -> About {
        let envs = self.session.as_ref().map_or(&[][..], |s| &s.envs);
        let native = envs.iter().find(|env| env.spec.id == NATIVE_ID);
        let cores = envs.iter().filter_map(|env| {
            Some(Core {
                env: env.spec.id.clone(),
                place: match &env.spec.id {
                    id if id == NATIVE_ID => Place::Native,
                    id if wsl_id::distro_of(id).is_some() => Place::Wsl,
                    _ => Place::Server,
                },
                build: about::core_build(cx, env.core_build()?),
                restart: matches!(env.upgrade(), Upgrade::Pending(_) | Upgrade::Mismatch),
            })
        });
        About {
            own: about::own(cx, native.and_then(|env| env.link_build())),
            dev: dev_mark(cx).0,
            cores: cores.collect(),
        }
    }

    fn build_settings(&self, cx: &gpui::App) -> Option<Page> {
        let config = cx.try_global::<AppConfig>()?;
        let rail = self.rail_envs(cx);
        let servers: Vec<ServerRow> = config
            .config()
            .servers()
            .into_iter()
            .map(|server| {
                let id = server.env_id().to_string();
                let conn = self
                    .env_index(&id)
                    .zip(self.session.as_ref())
                    .map(|(env, s)| &s.envs[env]);
                ServerRow {
                    installing: conn.and_then(|conn| conn.installing),
                    banner: conn.and_then(EnvConn::why_away),
                    name: server.name().to_owned(),
                    address: server.destination.as_str().to_owned(),
                    state: rail
                        .iter()
                        .find(|env| env.id == id)
                        .map_or(EnvState::Stopped, |env| env.state),
                    id,
                }
            })
            .collect();
        let places = self.variable_places(cx);
        let ids = |distros: &[Distro]| -> Vec<String> { distros.iter().map(|d| wsl_env_id(&d.name)).collect() };
        Some(Page::build(&Input {
            config: config.config(),
            is_set: &|path| config.loader().is_set(path),
            problems: config.problems(),
            broken: config.loader().broken(),
            distros: &ids(config.distros()),
            offered: &ids(config.offered()),
            servers: &servers,
            pc: (super::native_host(cx) == NativeOs::Windows).then_some(&self.servers.pc_told),
            actions: &action_titles(config.config()),
            keymap: &self.keymap,
            version: &self.version_line(cx),
            about: &self.about(cx),
            editor: self
                .editor()
                .filter(|editor| editor.automatic)
                .map(|editor| editor.name.as_str()),
            os: super::native_host(cx),
            own_notices: notices::possible(cx),
            places: &places,
            place: &self.variables.at,
            variables: self.variables_shown(&places, cx),
        }))
    }

    /// After a config reload: `core.settings` once to every connected core; the others get it with their next connect
    /// (AC-PROTO-41, AC-PROTO-46). What was offered under an older preference goes from the window at once.
    pub fn push_settings(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let config = AppConfig::get(cx);
        let mut void = false;
        for conn in &mut s.envs {
            if let Some(settings) = config.settings_for(&conn.spec.id) {
                void |= conn.push_settings(settings);
            }
        }
        let envs = s.envs.len();
        if void {
            self.void_setup(cx);
        }
        if self.skills.is_some() {
            for env in 0..envs {
                self.reread_versions(env, cx);
                self.show_versions(env, cx);
            }
        }
    }

    /// The file was read again, or the environments changed: the open page shows them.
    pub(super) fn sync_settings(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.settings().cloned() else { return };
        self.settle_variables(cx);
        if let Some(page) = self.build_settings(cx) {
            view.update(cx, |view, cx| view.set_page(page, cx));
        }
    }

    /// Sets the key at `path` to `value`, or resets it.
    pub(super) fn change_setting(&mut self, path: &str, value: Option<&Value>, cx: &mut Context<Self>) {
        let change = AppConfig::change(cx, path, |now| self.set_key(path, value, now));
        self.setting_changed(path, change, cx);
    }

    /// The key at `path` set to `value`, or reset, in the settings `now`.
    pub(super) fn set_key(&self, path: &str, value: Option<&Value>, now: &Config) -> Result<Edit, String> {
        if let Some(value) = value {
            return Ok(Edit::Set(value.clone()));
        }
        let action = path.strip_prefix(&keys_path(""));
        match action.and_then(|action| self.shortcuts(now, |s| s.reset_clash(action))) {
            Some(clash) => Err(clash),
            None => Ok(Edit::Reset),
        }
    }

    /// After a change of the key at `path`: the cores follow the settings now in force, which an edit from outside may
    /// have changed though the page's was not made; the row says why it was not, or a notice once the page is gone.
    fn setting_changed(&mut self, path: &str, change: (bool, Result<(), ChangeError>), cx: &mut Context<Self>) {
        let (applied, result) = change;
        if applied {
            self.push_settings(cx);
        }
        let why = match result {
            Ok(()) => return,
            Err(ChangeError::Refused(why)) => format!("{why}."),
            Err(ChangeError::NotSaved(why)) => format!("Not saved: {why}."),
        };
        self.refuse_setting(path, why, cx);
    }

    /// Says at the row of the key at `path` why it is as it was, or in a notice once the page is gone.
    pub(super) fn refuse_setting(&mut self, path: &str, why: String, cx: &mut Context<Self>) {
        if let Some(view) = self.settings().cloned() {
            view.update(cx, |view, cx| view.refuse(path, why, cx));
        } else {
            self.notice = Some(Notice::new(NoticeKind::Error, format!("{path}: {why}")));
            cx.notify();
        }
    }

    pub(super) fn shortcuts<R>(&self, config: &Config, ask: impl FnOnce(&Shortcuts<'_>) -> R) -> R {
        ask(&Shortcuts {
            keys: &config.keys,
            layout: self.keymap.layout(),
            actions: &action_titles(config),
        })
    }

    /// While the page records a shortcut every key is its: Escape cancels, a chord is checked and saved, and no action
    /// runs. True when the key was taken.
    pub(super) fn recording_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(view) = self.settings().cloned() else {
            return false;
        };
        let Some(action) = view.read(cx).recording() else {
            return false;
        };
        cx.stop_propagation();
        // The key that started it may still be down; a modifier alone is no chord yet.
        let Some(chord) = actions::chord_from_keystroke(&event.keystroke).filter(|_| !event.is_held) else {
            return true;
        };
        if chord == Chord::bare(Key::Escape) {
            view.update(cx, |view, cx| view.stop_recording(cx));
            return true;
        }
        let path = keys_path(action);
        let change = AppConfig::change(cx, &path, |now| {
            let text = self.shortcuts(now, |s| s.pressed(action, chord))?;
            Ok(text.map_or(Edit::Keep, |text| Edit::Set(Value::String(text))))
        });
        // A chord that cannot be this shortcut leaves the page waiting for another.
        if !matches!(change.1, Err(ChangeError::Refused(_))) {
            view.update(cx, |view, cx| view.stop_recording(cx));
        }
        self.setting_changed(&path, change, cx);
        true
    }
}
