//! Environment starts and the rail (M1.U16, M1.U17, D37): the start, its prompt and its commands, rail clicks, focus
//! back to the terminal, and `Open logs`.

use gpui::{AppContext as _, Context, Window};
use zookeepr_proto::model::EnvId;

use super::RootView;
use super::front::ByItself as _;
use crate::conn::Launch;
use crate::conn::env::Update;
use crate::ui::window::AppConfig;
use crate::vm::command_notice;
use crate::vm::env_chooser::{self, Command, EnvOp};
use crate::vm::notice::{Notice, NoticeKind};
use crate::vm::rail::{EnvState, NATIVE_ID, RailAction, wsl_env_id};
use crate::vm::settings::ServerAct;
use crate::vm::wsl_id;

impl RootView {
    /// The user pressed `Start <distro>` or a server's `Connect`, in the banner, the panel or on the Agents page: the press is
    /// his word (AC-STATE-34).
    pub(super) fn start_asked(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(id.parse(), Ok(EnvId::Ssh(_))) {
            return self.server_act(id, ServerAct::Connect, window, cx);
        }
        self.start_env(id, window, cx);
    }

    /// The user chose something in environment `id`, which is not connected, but did not ask for a start: a server is
    /// connected, a stopped distro is asked about in the palette (AC-PAL-18).
    pub(super) fn ask_to_start(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(id.parse(), Ok(EnvId::Ssh(_))) {
            return self.server_act(id, ServerAct::Connect, window, cx);
        }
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
        let Some(handle) = self.window else {
            return self.reconcile_hidden(None, cx);
        };
        let root = cx.weak_entity();
        cx.defer(move |cx| {
            // A window closed meanwhile takes the root's session with it or leaves nothing to show.
            let _ = cx.update_window(handle, |_, window, cx| {
                root.by_itself(cx, |root, cx| root.reconcile_hidden(Some(window), cx))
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
        self.reconcile_servers(window, cx);
        self.refresh_rail(cx);
        // What is hidden is no place to go back to.
        self.refresh_nav(cx);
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
                // The settings page stays: it is where the environment was hidden or removed.
                Some(window) => self.go_to_env(NATIVE_ID, window, cx),
                None => {
                    if let Some(native) = s.envs.iter().position(|e| e.spec.id == NATIVE_ID) {
                        self.switch_env(native, cx);
                    }
                }
            }
        }
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else { return };
        s.envs[env].linked = false;
        s.retry.remove(&env);
        s.envs[env].stale = true;
        let updates: Vec<Update> = s.envs[env].set_launch(launch, now);
        for update in updates {
            self.apply(env, update, window.as_deref_mut(), cx);
        }
    }

    /// Asks whether a distro shown again runs (off the UI thread, booting nothing) and connects it only if it does.
    /// Until the answer it is not connected; a confirmed start meanwhile drops the question.
    pub(super) fn connect_shown(&mut self, env: usize, name: String, cx: &mut Context<Self>) {
        let Some(query) = cx.try_global::<AppConfig>().map(AppConfig::distro_query) else {
            return;
        };
        let Some(s) = self.session.as_mut() else { return };
        let task = cx.spawn(async move |this, cx| {
            let running = cx.background_executor().spawn(async move { query() }).await;
            crate::ui::press::released(cx).await;
            let _ = this.by_itself(cx, |this, cx| {
                let state = env_chooser::shown_state(env_chooser::runs(running.as_deref(), &name));
                if env_chooser::connects(state, false) {
                    this.distro_runs(env, &name, cx);
                } else {
                    this.distro_stopped(env, &name, cx);
                }
            });
        });
        s.retry.insert(env, task);
    }

    /// Distro `name` was found not running: it is drawn stopped and boots only when started from the app (D37).
    pub(super) fn distro_stopped(&mut self, env: usize, name: &str, cx: &mut Context<Self>) {
        tracing::info!("{name} stopped; it starts again only when started from the app");
        if cx.has_global::<AppConfig>() {
            cx.global_mut::<AppConfig>().set_distro_state(name, EnvState::Stopped);
        }
        if let Some(s) = self.session.as_mut() {
            s.envs[env].linked = false;
            // The question that told it is over, and no attempt waits.
            s.retry.remove(&env);
        }
        self.phase_changed(cx);
    }

    /// Distro `name` was found running: its core is connected, which boots nothing.
    pub(super) fn distro_runs(&mut self, env: usize, name: &str, cx: &mut Context<Self>) {
        if cx.has_global::<AppConfig>() {
            cx.global_mut::<AppConfig>().set_distro_state(name, EnvState::Connected);
        }
        self.link_distro(env, cx);
        self.phase_changed(cx);
    }

    /// The core of the distro `env` is connected from now on.
    fn link_distro(&mut self, env: usize, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        if let Some(s) = self.session.as_mut() {
            s.envs[env].linked = true;
            s.envs[env].state.start(now);
        }
        self.spawn_link(env, cx);
    }

    /// The rail, and with a window its title too, follow a connection that changed without the window at hand.
    fn phase_changed(&mut self, cx: &mut Context<Self>) {
        self.refresh_rail(cx);
        cx.notify();
        let Some(handle) = self.window else { return };
        let root = cx.weak_entity();
        cx.defer(move |cx| {
            // A window closed meanwhile has no title.
            let _ = cx.update_window(handle, |_, window, cx| {
                root.by_itself(cx, |root, cx| root.refresh_phase(window, cx))
            });
        });
    }

    /// The user's start of a stopped distro: its core connects from now on, which boots it (D37).
    pub(super) fn start_env(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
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
        if setting_up(id, cx) {
            let name = &s.envs[env].spec.name;
            let text = format!("{name} is still being set up. It connects once that is finished.");
            self.notice = Some(Notice::new(NoticeKind::Info, text));
            cx.notify();
            return;
        }
        self.link_distro(env, cx);
        self.refresh_phase(window, cx);
    }

    /// Tells once for each distro and server that the other terminals there do not find `zookeepr`, where nothing else is told.
    pub(super) fn tell_command(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else { return };
        let conn = &s.envs[s.selected];
        let (id, open) = (&conn.spec.id, self.notice.is_none() && self.settings.is_none());
        if open
            && id != NATIVE_ID
            && conn.state.accepts_input()
            && conn.state.warned(command_notice::CODE)
            && !self.ui.command_told.contains(id)
        {
            self.notice = Some(command_notice::notice(&conn.spec.name));
            self.ui.command_told.push(id.clone());
            self.changed(cx);
        }
    }

    pub(super) fn rail_action(&mut self, action: RailAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            RailAction::SelectEnv(id) => {
                // An open palette may still name a distro that was unregistered meanwhile.
                if gone(&id, cx) || !self.may_come(window, cx) {
                    return;
                }
                self.leave_settings(window, cx);
                self.go_to_env(&id, window, cx);
            }
            RailAction::Add => self.add_environment(window, cx),
            RailAction::Menu(id) => self.open_env_menu(&id, window, cx),
            RailAction::Move { id, to } => self.move_env(&id, to, cx),
            RailAction::OpenErrors => self.open_errors(window, cx),
            RailAction::OpenSettings => self.toggle_settings(window, cx),
            RailAction::Leave => self.focus_shown(window, cx),
            RailAction::OpenSearch => self.open_search(window, cx),
            RailAction::OpenUsage(provider) => self.toggle_usage(provider, window, cx),
            RailAction::OpenUpdate => self.toggle_update(window, cx),
        }
    }

    /// Selects environment `id`, unless it is selected. What the old one had open goes with it: dialogs, the Edit modal and
    /// the palette close as Cancel, and its notice is cleared, so nothing confirms against the new one.
    fn go_to_env(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.lists.jump.moved_to(id);
        let Some(s) = self.session.as_ref() else { return };
        if let Some(i) = s.envs.iter().position(|e| e.spec.id == id)
            && i != s.selected
        {
            let dismissed = self.dismiss_overlays(cx);
            self.show_env_at(i, window, cx);
            if dismissed {
                self.focus_shown(window, cx);
            }
            self.hurry_servers(cx);
        }
        self.find_running(cx);
    }

    /// Makes environment `i` the selected one in the window; what is open over it stays.
    pub(super) fn show_env_at(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_env(i, cx);
        self.refresh_phase(window, cx);
        self.refresh_tabs(window, cx);
        self.push_views(window, cx);
    }

    /// Makes environment `i` the selected one, window or not; what shows it is refreshed by the caller.
    fn switch_env(&mut self, i: usize, cx: &mut Context<Self>) {
        self.notice = None;
        let Some(s) = self.session.as_mut() else { return };
        // The old environment's tabs are no longer shown: detached, their mirrors gone (D8). Back on it, the
        // visible tab attaches again and its paint brings its screen and scrollback. One that typed keys wait for goes once it
        // has them ([`Self::let_go`]).
        let mirrors = &s.mirrors;
        let freed = s.envs[s.selected].detach_all(|id| mirrors.waits(id, cx));
        s.mirrors.drop_ids(&freed);
        s.selected = i;
        s.active = None;
        *s.tab_wire.borrow_mut() = s.envs[i].wire().cloned();
        self.ui.selected_env = Some(s.envs[i].spec.id.clone());
        self.changed(cx);
        self.feed_tree(i, cx);
        self.tell_failed_clone(i, cx);
    }

    /// Tab `tab` of environment `env` takes the keys that wait for it, behind what shows.
    pub(super) fn keys_behind(&mut self, env: usize, tab: &str, cx: &gpui::App) {
        let (font, zoom) = (self.font, self.ui.zoom_state().terminal);
        if let Some(s) = self.session.as_mut().filter(|s| s.mirrors.waits(tab, cx)) {
            let grid = s.attach_grid(font, zoom);
            s.envs[env].show_behind(tab, grid);
        }
    }

    /// The tabs of environment `env`, which does not show, that no typed key waits for any more are detached.
    pub(super) fn let_go(&mut self, env: usize, cx: &gpui::App) {
        if let Some(s) = self.session.as_mut().filter(|s| s.selected != env) {
            let mirrors = &s.mirrors;
            let freed = s.envs[env].detach_all(|id| mirrors.waits(id, cx));
            s.mirrors.drop_ids(&freed);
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

/// Whether the rail lists environment `id`: the native one, or a registered distro or a server that is not hidden.
pub(super) fn on_rail(id: &str, cx: &gpui::App) -> bool {
    let Ok(env) = id.parse() else { return false };
    let shown = |known: &dyn Fn(&AppConfig) -> bool| {
        cx.try_global::<AppConfig>()
            .is_some_and(|c| !c.config().environments.is_hidden(id) && known(c))
    };
    match env {
        EnvId::Native => true,
        EnvId::Wsl(name) => shown(&|c| c.distros().iter().any(|d| d.name == name)),
        EnvId::Ssh(key) => shown(&|c| c.config().servers.contains_key(key.as_str())),
    }
}

/// Whether `id` names a WSL distro that is no longer registered or a server that `config.toml` has no more; false without
/// an [`AppConfig`] (fixtures).
pub(super) fn gone(id: &str, cx: &gpui::App) -> bool {
    let Some(config) = cx.try_global::<AppConfig>() else {
        return false;
    };
    match id.parse() {
        Ok(EnvId::Native) | Err(_) => false,
        Ok(EnvId::Wsl(name)) => !config.distros().iter().any(|d| d.name == name),
        Ok(EnvId::Ssh(key)) => !config.config().servers.contains_key(key.as_str()),
    }
}
