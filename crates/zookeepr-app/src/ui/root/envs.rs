//! Environment starts and the rail (M1.U16, M1.U17, D37): the start prompt and its commands, rail clicks, focus
//! back to the terminal, the reconnect banner's actions and `Open logs`.

use gpui::{AppContext as _, Context, Window};

use super::RootView;
use crate::conn::Launch;
use crate::conn::env::Update;
use crate::ui::window::AppConfig;
use crate::vm::conn_state::{OPEN_LOGS, Phase, RESUME_ALL};
use crate::vm::env_chooser::{self, Command, EnvOp};
use crate::vm::rail::{EnvState, NATIVE_ID, RailAction, wsl_env_id};
use crate::vm::remove::{Notice, NoticeKind};
use crate::vm::wsl_id;

impl RootView {
    /// The panel notice's `Start <distro>`: the palette confirmation, never the start itself (AC-STATE-06).
    pub(super) fn ask_to_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.session.as_ref().map(|s| s.env().spec.id.clone()) else {
            return;
        };
        self.ask_to_start_env(&id, window, cx);
    }

    /// The same confirmation for distro `id` (the Agents page's stopped line, M3.U12).
    pub(super) fn ask_to_start_env(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &self.session else { return };
        let envs = &s.rail.read(cx).model().envs;
        let Some((palette, prompt)) = env_chooser::start_confirmation(envs, id) else {
            return;
        };
        self.open_palette(palette, window, cx);
        self.start_prompt = Some(prompt);
    }

    /// What a chosen palette row of the chooser or the start confirmation stands for.
    pub(super) fn palette_command(&self, id: &str) -> Option<Command> {
        let chooser = self.chooser.as_ref().and_then(|c| c.resolve(id));
        chooser.or_else(|| self.start_prompt.as_ref().and_then(|p| p.resolve(id)))
    }

    pub(super) fn env_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Select(id) => self.rail_action(RailAction::SelectEnv(id), window, cx),
            Command::Start(id) => self.start_env(&id, window, cx),
        }
    }

    /// After a reload: a distro newly listed in `[environments] hidden` is disconnected, one no longer listed gets
    /// its launch and connects only if it runs now (AC-RAIL-22, D37). Deferred to the window, which showing
    /// another environment needs.
    pub(super) fn follow_hidden(&mut self, cx: &mut Context<Self>) {
        let Some(handle) = self.window else { return };
        let root = cx.weak_entity();
        cx.defer(move |cx| {
            // A window closed meanwhile takes the root's session with it or leaves nothing to show.
            let _ = cx.update_window(handle, |_, window, cx| {
                root.update(cx, |root, cx| root.reconcile_hidden(Some(window), cx))
            });
        });
    }

    /// Gives every shown distro without a launch its launch (asking whether it runs, unless it is still being set
    /// up), and takes the launch of every hidden one.
    pub(super) fn reconcile_hidden(&mut self, mut window: Option<&mut Window>, cx: &mut Context<Self>) {
        let Some(config) = cx.try_global::<AppConfig>() else {
            return;
        };
        let Some(s) = self.session.as_ref() else { return };
        // Every distro whose launch no longer matches the list: hidden with one, or shown without.
        let changed: Vec<_> = config
            .distros()
            .iter()
            .filter_map(|d| {
                let id = wsl_env_id(&d.name);
                let env = s.envs.iter().position(|e| e.spec.id == id)?;
                let hidden = config.config().environments.is_hidden(&id);
                (hidden == s.envs[env].spec.launch.is_some()).then(|| {
                    let launch = (!hidden).then(|| config.distro_launch(&d.name));
                    let ask = (!hidden && !config.setting_up(&d.name)).then(|| d.name.clone());
                    (env, launch, ask)
                })
            })
            .collect();
        for (env, launch, ask) in changed {
            self.relaunch(env, launch, window.as_deref_mut(), cx);
            if let Some(name) = ask {
                self.connect_shown(env, name, cx);
            }
        }
        self.refresh_rail(cx);
        cx.notify();
    }

    /// Environment `env` gets `launch`, not yet connected, or none: it leaves the rail, its link ends, and the
    /// native environment is shown in its place when it was the selected one.
    pub(super) fn relaunch(
        &mut self,
        env: usize,
        launch: Option<Launch>,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self.session.as_ref() else { return };
        if launch.is_none() && env == s.selected {
            match window.as_deref_mut() {
                Some(window) => self.rail_action(RailAction::SelectEnv(NATIVE_ID.to_owned()), window, cx),
                None => {
                    if let Some(native) = s.envs.iter().position(|e| e.spec.id == NATIVE_ID) {
                        self.switch_env(native, cx);
                    }
                }
            }
        }
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else { return };
        s.linked[env] = false;
        s.retry[env] = None;
        s.stale[env] = true;
        let updates: Vec<Update> = s.envs[env].set_launch(launch, now);
        for update in updates {
            match window.as_deref_mut() {
                Some(window) => self.apply(env, update, window, cx),
                None => self.apply_headless(env, update, cx),
            }
        }
    }

    /// Asks whether a distro shown again runs (off the UI thread, booting nothing) and connects it only if it does.
    /// Until the answer it is not connected; a confirmed start meanwhile drops the question.
    pub(super) fn connect_shown(&mut self, env: usize, name: String, cx: &mut Context<Self>) {
        let Some(query) = cx.try_global::<AppConfig>().map(AppConfig::distro_query) else {
            return;
        };
        let Some(s) = self.session.as_mut() else { return };
        s.retry[env] = Some(cx.spawn(async move |this, cx| {
            let distro = name.clone();
            let running = cx.background_executor().spawn(async move { query(&distro) }).await;
            crate::ui::press::released(cx).await;
            let _ = this.update(cx, |this, cx| {
                let state = env_chooser::shown_state(running);
                if !env_chooser::connects(state, false) {
                    this.distro_stopped(env, &name, cx);
                    return;
                }
                if cx.has_global::<AppConfig>() {
                    cx.global_mut::<AppConfig>().set_distro_state(&name, state);
                }
                if let Some(s) = this.session.as_mut() {
                    s.linked[env] = true;
                }
                this.spawn_link(env, cx);
                this.refresh_rail(cx);
                cx.notify();
            });
        }));
    }

    /// Distro `name` was found not running: it is drawn stopped and boots only when started from the app (D37).
    pub(super) fn distro_stopped(&mut self, env: usize, name: &str, cx: &mut Context<Self>) {
        tracing::info!("{name} stopped; it starts again only when started from the app");
        if cx.has_global::<AppConfig>() {
            cx.global_mut::<AppConfig>().set_distro_state(name, EnvState::Stopped);
        }
        if let Some(s) = self.session.as_mut() {
            s.linked[env] = false;
        }
        self.refresh_rail(cx);
        cx.notify();
    }

    /// The confirmed start of a stopped distro: its core connects from now on, which boots it (D37).
    fn start_env(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let Some(env) = s.envs.iter().position(|e| e.spec.id == id) else {
            return;
        };
        if !s
            .rail_state(id, cx)
            .is_some_and(|state| env_chooser::allows(state, EnvOp::Start, true))
        {
            return;
        }
        if s.envs[env].spec.launch.is_none() {
            tracing::warn!("cannot start {id}: its core is not deployed");
        }
        if setting_up(id, cx) {
            let name = &s.envs[env].spec.name;
            let text = format!("{name} is still being set up. It connects once that is finished.");
            self.notice = Some(Notice::new(NoticeKind::Info, text));
            cx.notify();
            return;
        }
        s.linked[env] = true;
        self.spawn_link(env, cx);
        self.refresh_phase(window, cx);
    }

    pub(super) fn rail_action(&mut self, action: RailAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            RailAction::SelectEnv(id) => {
                // An open palette may still name a distro that was unregistered meanwhile.
                if unregistered(&id, cx) {
                    return;
                }
                self.leave_settings(window, cx);
                self.lists.jump.moved_to(&id);
                let Some(s) = self.session.as_mut() else { return };
                if let Some(i) = s.envs.iter().position(|e| e.spec.id == id)
                    && i != s.selected
                {
                    // What the old environment had open goes with it: dialogs, the Edit modal and the palette
                    // close as Cancel, and its notice is cleared, so nothing confirms against the new one.
                    let dismissed = self.dismiss_overlays(cx);
                    self.switch_env(i, cx);
                    self.refresh_phase(window, cx);
                    self.refresh_tabs(window, cx);
                    self.push_views(window, cx);
                    if dismissed {
                        self.focus_terminal(window, cx);
                    }
                }
            }
            RailAction::OpenErrors => self.open_errors(window, cx),
            RailAction::OpenSettings => self.toggle_settings(window, cx),
            RailAction::Leave => self.focus_terminal(window, cx),
            RailAction::OpenSearch => self.open_search(window, cx),
            RailAction::OpenUsage(provider) => self.toggle_usage(provider, window, cx),
            RailAction::OpenUpdate => self.toggle_update(window, cx),
        }
    }

    /// Makes environment `i` the selected one, window or not; what shows it is refreshed by the caller.
    fn switch_env(&mut self, i: usize, cx: &mut Context<Self>) {
        self.notice = None;
        let Some(s) = self.session.as_mut() else { return };
        // The old environment's tabs are no longer shown: detached, their mirrors gone (D8). Back on it, the
        // visible tab attaches again and its paint brings its screen and scrollback.
        let freed = s.envs[s.selected].detach_all();
        s.mirrors.drop_ids(&freed);
        s.selected = i;
        s.active = None;
        *s.tab_wire.borrow_mut() = s.envs[i].wire().cloned();
        self.ui.selected_env = Some(s.envs[i].spec.id.clone());
        self.changed(cx);
        self.feed_tree(i, cx);
    }

    /// Focus back to the work column: the open settings page, else the visible terminal, else the root.
    pub(super) fn focus_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = self.settings().cloned() {
            page.update(cx, |page, cx| page.refocus(window, cx));
            return;
        }
        match self.session.as_ref().and_then(|s| s.active.clone()) {
            Some(id) => {
                if let Some(s) = self.session.as_ref() {
                    s.mirrors.focus(&id, window, cx);
                }
            }
            None => window.focus(&self.focus, cx),
        }
    }

    /// The banner's action `label`: "Restart core" retries at once (spawn-if-absent), "Open logs folder" opens
    /// the state dir, the update banner's action restarts the core: a refusing one, or (the user's confirmation,
    /// D11) a connected one of another build.
    pub(super) fn banner_action(&mut self, label: &str, cx: &mut Context<Self>) {
        if label == OPEN_LOGS {
            self.open_logs(cx);
            return;
        }
        if label == RESUME_ALL {
            if let Some(s) = self.session.as_mut() {
                s.envs[s.selected].resume_all();
            }
            return;
        }
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else { return };
        let env = s.selected;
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
            _ => {
                s.envs[env].state.restart();
                self.schedule_retry(env, cx);
            }
        }
    }

    pub(super) fn open_logs(&mut self, cx: &mut Context<Self>) {
        match crate::ui::window::state_dir() {
            Ok(dir) => cx.open_with_system(&dir),
            Err(why) => {
                tracing::error!(shown = true, error = why, "no logs folder");
                self.notice = Some(Notice::new(
                    NoticeKind::Error,
                    format!("Could not open the logs folder: {why}"),
                ));
                cx.notify();
            }
        }
    }
}

/// Whether environment `id` is a distro in its first-run setup: until that ends its default user is root, so nothing
/// connects it, at the app's start and when asked to start it either.
pub(super) fn setting_up(id: &str, cx: &gpui::App) -> bool {
    wsl_id::distro_of(id).is_some_and(|name| cx.try_global::<AppConfig>().is_some_and(|c| c.setting_up(name)))
}

/// Whether the rail lists environment `id`: the native one, or a registered distro that is not hidden.
pub(super) fn on_rail(id: &str, cx: &gpui::App) -> bool {
    let Some(name) = wsl_id::distro_of(id) else {
        return id == NATIVE_ID;
    };
    cx.try_global::<AppConfig>()
        .is_some_and(|c| !c.config().environments.is_hidden(id) && c.distros().iter().any(|d| d.name == name))
}

/// Whether `id` names a WSL distro that is no longer registered; false without an [`AppConfig`] (fixtures).
fn unregistered(id: &str, cx: &gpui::App) -> bool {
    wsl_id::distro_of(id).is_some()
        && cx
            .try_global::<AppConfig>()
            .is_some_and(|c| !c.distros().iter().any(|d| wsl_env_id(&d.name) == id))
}
