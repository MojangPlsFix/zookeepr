//! The root's connections (M1.U12, M1.U15, M1.U21): building the root, starting the session with one [`EnvConn`]
//! per environment, which of them connect at start (the D42 boot rule, M3.A13), adding discovered distros after a
//! config reload, link spawn and reconnect backoff, applying each environment's updates, and refreshing the phase
//! banner and the rail.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gpui::{AppContext as _, Context, Window};
use zookeepr_proto::msg::{Activate, FocusRequested, Settings};

use super::editing;
use super::envs::setting_up;
use super::layout;
use super::mirrors::Mirrors;
use super::tray_life;
use super::{DEFAULT_GRID, RootView, Session, TabUpdates, UiZoom, bind_text_keys, discovered, to_u16};
use crate::conn::env::{EnvConn, EnvSpec, TAB_UPDATE_IDS, Update};
use crate::conn::{Inbox, Incoming};
use crate::ui::projects::ProjectsView;
use crate::ui::rail::Rail;
use crate::ui::tabs::Tabs;
use crate::ui::window::AppConfig;
use crate::ui::{actions, theme, titlebar};
use crate::vm::keymap::Keymap;
use crate::vm::metrics::TerminalFont;
use crate::vm::rail::{Distro, NATIVE_ID, RailAction, RailInput, RailModel, wsl_env_id};
use crate::vm::session::focus_worktree;
use crate::vm::tabs::{Chrome, PendingTabs, StripInput};
use crate::vm::ui_state::{UiState, UiStore};
use crate::vm::{boot, env_chooser, panel as panel_vm};

/// What an `app.activate` or `focus_requested` from environment `env` (index into the session's) asks to show.
pub(super) struct Focus {
    env: usize,
    project: Option<String>,
    worktree: Option<String>,
    terminal: Option<String>,
}

impl Focus {
    pub(super) fn activate(env: usize, target: Activate) -> Focus {
        Focus {
            env,
            project: target.project.map(|p| p.as_str().to_owned()),
            worktree: target.worktree.map(|w| w.as_str().to_owned()),
            terminal: target.terminal.map(|t| t.as_str().to_owned()),
        }
    }

    /// Its `env` field is the core's own name for itself; the connection it came on is what the rail selects.
    pub(super) fn requested(env: usize, target: FocusRequested) -> Focus {
        let FocusRequested {
            project,
            worktree,
            terminal,
            ..
        } = target;
        Focus::activate(
            env,
            Activate {
                project,
                worktree,
                terminal,
            },
        )
    }
}

impl RootView {
    /// `ui` is the loaded `ui.json`; `store` is `None` where nothing may be persisted (fixtures, tests).
    pub fn new(ui: UiState, store: Option<UiStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut root = Self::detached(ui, store, cx);
        root.bind_window(window, cx);
        root
    }

    /// A root without a window (the tray-only login start, M1.U24); [`RootView::attach_window`] shows it.
    pub fn detached(ui: UiState, store: Option<UiStore>, cx: &mut Context<Self>) -> Self {
        bind_text_keys(cx);
        let focus = cx.focus_handle();
        let mut ui = ui;
        ui.panel.width = panel_vm::restore(ui.panel.width);
        cx.set_global(UiZoom(ui.zoom_state().ui));
        let projects = cx.new(ProjectsView::new);
        let config = cx.try_global::<AppConfig>();
        let keymap = layout::laid_out(
            config.map_or_else(Keymap::defaults, |c| c.keymap(actions::ids())),
            actions::platform_key_layout(cx),
        );
        let config_generation = config.map(AppConfig::generation);
        let font = config.map_or(TerminalFont::DEFAULT, |c| c.config().terminal_font());
        projects.update(cx, |p, cx| {
            p.set_keymap(keymap.clone(), cx);
            p.set_collapsed(&ui.collapsed_projects, cx);
        });
        let observer = config_generation
            .is_some()
            .then(|| cx.observe_global::<AppConfig>(Self::config_changed));
        let lists = super::agents::Lists::new(&projects, cx);
        let root = cx.weak_entity();
        let key_layout = cx.on_keyboard_layout_change(move |cx| {
            let layout = actions::platform_key_layout(cx);
            root.update(cx, |root, cx| root.set_key_layout(layout, cx)).ok();
        });
        Self {
            saved: ui.clone(),
            ui,
            resize: panel_vm::Resize::default(),
            projects,
            store,
            clock: crate::ui::clock::WallClock::of(cx),
            save_task: None,
            snapshot: false,
            keymap,
            focus,
            palette: None,
            dialog: None,
            skills: None,
            errors: super::errors::Errors::watch(cx),
            settings: None,
            setup_run: None,
            chooser: None,
            search: None,
            start_prompt: None,
            notice_focus: cx.focus_handle(),
            tool_focus: cx.focus_handle().tab_stop(true),
            search_focus: cx.focus_handle().tab_stop(true),
            invoker: None,
            config_generation,
            config_notice: Default::default(),
            _config: observer,
            _key_layout: key_layout,
            font,
            session: None,
            registrations: None,
            window: None,
            window_subs: Vec::new(),
            editing: editing::Editing::default(),
            notice: None,
            panel_slide: None,
            leaving: Vec::new(),
            panel_room: Some(crate::vm::panel::MAX_WIDTH),
            releases: Default::default(),
            lists,
            usage: None,
            updates: None,
            zoom_pill: None,
            image_paste: Default::default(),
        }
    }

    /// Connects to `envs` (the native environment first) and from then on fills the slots from them. `settings`
    /// is pushed to every core (`core.settings`); `None` leaves the cores theirs.
    pub fn connect(
        &mut self,
        envs: Vec<EnvSpec>,
        settings: impl Into<Option<Settings>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chrome = titlebar::chrome(window, cx);
        self.start_session(envs, settings.into(), chrome, cx);
        self.bind_window(window, cx);
        // A cached snapshot's tabs show before the core answers.
        self.refresh_tabs(window, cx);
    }

    /// [`RootView::connect`] without a window: the connections run tray-only until a window is attached.
    pub fn connect_detached(&mut self, envs: Vec<EnvSpec>, settings: Option<Settings>, cx: &mut Context<Self>) {
        self.start_session(envs, settings, tray_life::DETACHED_CHROME, cx);
    }

    /// Queues `item` as if environment `env`'s current link had delivered it: how the UI harness times the events a
    /// real core sends whenever it likes (AC-STAT-13).
    #[cfg(feature = "ui-test")]
    pub fn deliver(&self, env: usize, item: crate::conn::Item) {
        if let Some(s) = self.session.as_ref() {
            s.inbox.push(Incoming {
                env,
                link: s.envs[env].link_no(),
                item,
            });
        }
    }

    /// Whether items wait in the inbox for the event pump.
    #[cfg(feature = "ui-test")]
    pub fn inbox_pending(&self) -> bool {
        self.session.as_ref().is_some_and(|s| !s.inbox.is_empty())
    }

    /// Whether a request sent on any environment's link is still unanswered.
    #[cfg(feature = "ui-test")]
    pub fn requests_pending(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.envs.iter().any(EnvConn::requests_pending))
    }

    /// A read on the link of the environment shown ([`EnvConn::sync`]): once [`Self::requests_pending`] is false
    /// again, the app has read everything its core queued for it before, and what its git refreshes in flight
    /// published. Only that core hears of the window's focus and selection (`app.view`); the others keep the
    /// default view, which refreshes nothing.
    #[cfg(feature = "ui-test")]
    pub fn sync_shown_link(&mut self) {
        if let Some(s) = self.session.as_mut() {
            let shown = s.selected;
            s.envs[shown].sync();
        }
    }

    /// After a config reload: `core.settings` from `config` once to every connected core; the others get it
    /// with their next connect (AC-PROTO-41, AC-PROTO-46).
    pub fn push_settings(&mut self, config: &AppConfig) {
        let Some(s) = self.session.as_mut() else { return };
        for conn in &mut s.envs {
            if let Some(settings) = config.settings_for(&conn.spec.id) {
                conn.push_settings(settings);
            }
        }
    }

    fn start_session(
        &mut self,
        envs: Vec<EnvSpec>,
        settings: Option<Settings>,
        chrome: Chrome,
        cx: &mut Context<Self>,
    ) {
        let inbox = Inbox::default();
        let cell = self.terminal_cell().map_or((8, 17), |(w, h)| (to_u16(w), to_u16(h)));
        let conns: Vec<EnvConn> = envs
            .into_iter()
            .enumerate()
            .map(|(i, spec)| EnvConn::new(i, spec, settings.clone(), theme::display(cell, DEFAULT_GRID)))
            .collect();
        let tab_wire = Rc::new(RefCell::new(None));
        let requests = TabUpdates {
            wire: tab_wire.clone(),
            next: Rc::new(Cell::new(TAB_UPDATE_IDS)),
        };
        let strip = StripInput::new(chrome);
        let tabs = cx.new(|cx| Tabs::new(strip.clone(), Box::new(requests), cx));
        let zoom = self.ui.zoom_state().terminal;
        tabs.update(cx, |tabs, cx| tabs.set_zoom(zoom, cx));
        let rail = cx.new(|cx| Rail::new(RailModel::build(&RailInput::default()), cx));
        let pump = tray_life::pump(inbox.clone(), cx);
        let retry = conns.iter().map(|_| None).collect();
        let count = conns.len();
        // Decided below by the boot rule, once the snapshots and the selection are known.
        let linked = vec![false; count];
        self.session = Some(Session {
            inbox,
            envs: conns,
            selected: 0,
            epoch: cx.background_executor().now(),
            area: Rc::new(Cell::new(None)),
            mirrors: Mirrors::default(),
            tabs,
            rail,
            tab_wire,
            strip,
            active: None,
            retry,
            fallback: None,
            activations: 0,
            quit: None,
            linked,
            pending: PendingTabs::default(),
            snapshots: None,
            stale: vec![false; count],
            snapshot_task: None,
            strip_worktree: None,
            _pump: pump,
        });
        self.add_distro_envs(cx);
        let count = self.session.as_ref().map_or(0, |s| s.envs.len());
        self.open_snapshots(0..count, cx);
        let Some(s) = self.session.as_mut() else { return };
        // The environment selected when the app last ran, while it is listed (AC-RAIL-19).
        s.selected = self.ui.start_env(s.envs.iter().map(|e| e.spec.id.as_str()));
        let (selected, count) = (s.selected, s.envs.len());
        // D42: running environments, distros whose snapshot had live agents, and the selected one.
        for (env, conn) in s.envs.iter().enumerate() {
            let id = conn.spec.id.as_str();
            let live = s.snapshots.as_ref().is_some_and(|snaps| snaps.had_live_agents(id));
            s.linked[env] = boot::connects_at_start(discovered(id, cx), live, env == selected) && !setting_up(id, cx);
        }
        self.feed_tree(selected, cx);
        for env in 0..count {
            self.spawn_link(env, cx);
        }
        self.show_layout(cx);
        if let Some(now) = self.registrations.take() {
            self.distros_registered(now, cx);
        }
    }

    /// Every discovered distro gets a connection, hidden ones included, so a reload that shows one again can
    /// select it; one without a deployed core (M1.W2) never connects.
    pub(super) fn add_distro_envs(&mut self, cx: &mut Context<Self>) {
        let cell = self.terminal_cell().map_or((8, 17), |(w, h)| (to_u16(w), to_u16(h)));
        let Some(config) = cx.try_global::<AppConfig>() else {
            return;
        };
        let Some(s) = self.session.as_mut() else { return };
        for distro in config.distros() {
            let id = wsl_env_id(&distro.name);
            if s.envs.iter().any(|e| e.spec.id == id) {
                continue;
            }
            let settings = config.settings_for(&id);
            let spec = EnvSpec {
                id,
                name: distro.name.clone(),
                launch: None,
            };
            s.envs.push(EnvConn::new(
                s.envs.len(),
                spec,
                settings,
                theme::display(cell, DEFAULT_GRID),
            ));
            s.retry.push(None);
            s.linked.push(env_chooser::connects(distro.state, false));
            s.stale.push(false);
        }
    }

    /// A reload put new settings in force: the keymap follows `[keys]` (AC-PAL-07, AC-STATE-26) and the rail
    /// `[environments] hidden`. Reload checks that changed nothing leave both alone.
    fn config_changed(&mut self, cx: &mut Context<Self>) {
        let Some(config) = cx.try_global::<AppConfig>() else {
            return;
        };
        let generation = config.generation();
        self.config_notice.read_again(config.problems());
        if self.config_generation == Some(generation) {
            // The file may have gone wrong, or right again without a new setting.
            self.sync_settings(cx);
            cx.notify();
            return;
        }
        self.config_generation = Some(generation);
        let keymap = layout::laid_out(config.keymap(actions::ids()), self.keymap.layout().clone());
        let font = config.config().terminal_font();
        self.set_keymap(keymap, cx);
        if font != self.font {
            self.font = font;
            let zoom = self.ui.zoom_state().terminal;
            if let Some(s) = self.session.as_mut() {
                s.mirrors.set_font(font, zoom, cx);
            }
        }
        let known = self.session.as_ref().map_or(0, |s| s.envs.len());
        self.add_distro_envs(cx);
        let count = self.session.as_ref().map_or(0, |s| s.envs.len());
        self.open_snapshots(known..count, cx);
        self.follow_hidden(cx);
        self.updates_config_changed(cx);
        self.refresh_rail(cx);
        self.sync_settings(cx);
        cx.notify();
    }

    pub(super) fn now_ms(&self, cx: &Context<Self>) -> u64 {
        self.session.as_ref().map_or(0, |s| {
            let elapsed = cx.background_executor().now().saturating_duration_since(s.epoch);
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
    }

    /// One `core connect` attempt for environment `env`; a failed spawn schedules the next.
    pub(super) fn spawn_link(&mut self, env: usize, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else { return };
        s.retry[env] = None;
        if s.envs[env].spec.launch.is_none() || !s.linked[env] {
            return;
        }
        if let Err(e) = s.envs[env].connect(&s.inbox, now) {
            tracing::error!(error = e, "a connection did not start");
            self.schedule_retry(env, cx);
        }
    }

    /// `env`'s link ended: a real distro's running state is asked first (one `wsl.exe -l --running -q`, off the UI
    /// thread); a distro that stopped is drawn stopped and not booted again until a confirmed start, anything else
    /// reconnects at its backoff time.
    fn after_loss(&mut self, env: usize, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let Some(launch) = s.envs[env].spec.launch.clone().filter(|l| l.deploy.is_some()) else {
            self.schedule_retry(env, cx);
            return;
        };
        let name = s.envs[env].spec.name.clone();
        s.retry[env] = Some(cx.spawn(async move |this, cx| {
            let running = cx
                .background_executor()
                .spawn(async move { launch.distro_running() })
                .await;
            let _ = this.update(cx, |this, cx| {
                if env_chooser::reconnects_after_loss(running) {
                    this.schedule_retry(env, cx);
                    return;
                }
                this.distro_stopped(env, &name, cx);
            });
        }));
    }

    /// Arms the reconnect of `env` at its backoff time; it runs with or without a window (tray-only).
    pub(super) fn schedule_retry(&mut self, env: usize, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else { return };
        let Some(at) = s.envs[env].state.retry_at(now) else {
            return;
        };
        if at <= now {
            self.spawn_link(env, cx);
            return;
        }
        let wait = Duration::from_millis(at - now);
        s.retry[env] = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            // The root may be gone; nothing is left to reconnect then.
            let _ = this.update(cx, |this, cx| this.spawn_link(env, cx));
        }));
    }

    pub(super) fn on_batch(&mut self, batch: Vec<Incoming>, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        for incoming in batch {
            let Some(s) = self.session.as_mut() else { return };
            let Some(conn) = s.envs.get_mut(incoming.env) else {
                continue;
            };
            let updates = conn.on_item(incoming.link, incoming.item, now);
            for update in updates {
                self.apply(incoming.env, update, window, cx);
            }
        }
        self.refresh_paste_targets();
        self.flush_deferred_toasts(window.is_window_active(), cx);
        self.open_waiting(window, cx);
        cx.notify();
    }

    pub(super) fn apply(&mut self, env: usize, update: Update, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let selected = env == s.selected;
        match update {
            Update::Phase => {
                if selected && !s.envs[env].state.accepts_input() {
                    self.dismiss_unreachable_dialog(window, cx);
                }
                self.refresh_phase(window, cx);
            }
            Update::Subscribed => {
                self.send_app_errors(Some(env));
                let Some(s) = self.session.as_mut() else { return };
                if selected {
                    *s.tab_wire.borrow_mut() = s.envs[env].wire().cloned();
                }
                let grid = s.attach_grid(self.font, self.ui.zoom_state().terminal);
                let freed = s.envs[env].resync(grid);
                s.mirrors.drop_ids(&freed);
                // The visible tab's stream may have ended with the old core (a `core restart` closes it before the
                // link goes): its plan forgot it, so the resync attached nothing. It attaches again here; waiting for
                // its `Relaunched` misses it when that arrives before the new link.
                let lost = s
                    .active
                    .clone()
                    .filter(|a| selected && !s.pending.contains(a) && !s.envs[env].plan.is_attached(a));
                if lost.is_some() {
                    self.show_tab(lost, window, cx);
                }
                self.push_views(window, cx);
                self.read_setup(env);
            }
            Update::Usage => self.usage_changed(env, window, cx),
            Update::Versions => self.versions_changed(env, cx),
            Update::Harnesses => {
                if selected {
                    self.refresh_tabs(window, cx);
                    self.refresh_chooser(cx);
                }
            }
            Update::StatusDue(due) => self.arm_status_release(env, due, cx),
            Update::Terminals => {
                s.envs[env].close_exited();
                self.lists_changed(env, false, cx);
                self.reread_versions(env, cx);
                // Status events arrive as terminal changes: the rail badges and the window title follow
                // (AC-RAIL-07, AC-TRAY-23).
                self.refresh_rail(cx);
                self.refresh_title(window, cx);
                if selected {
                    self.refresh_tabs(window, cx);
                    self.dismiss_moot_dialog(window, cx);
                    self.finish_jump(env, window, cx);
                }
            }
            Update::Relaunched(terminal) => {
                // The visible tab's program started again (an early-exit retry, a resume): its stream ended with
                // the old one, so it attaches again (a hidden one attaches when it is next shown).
                if selected
                    && s.active.as_deref() == Some(terminal.as_str())
                    && !s.envs[env].plan.is_attached(&terminal)
                {
                    self.show_tab(Some(terminal), window, cx);
                }
            }
            Update::Projects => {
                self.lists_changed(env, true, cx);
                if selected {
                    self.feed_tree(env, cx);
                    self.refresh_tabs(window, cx);
                    self.dismiss_moot_dialog(window, cx);
                    self.finish_jump(env, window, cx);
                }
            }
            Update::TerminalCreated { request, terminal } => {
                // The pending tab becomes the terminal's: its view, focus and held keys stay.
                if let Some(pending) = s.pending.take(env, request) {
                    // Start fresh: the failed tab it replaces goes now that the new agent exists.
                    if let Some(old) = pending.replaces.as_deref()
                        && s.envs[env].terminals.iter().any(|t| t.id.as_str() == old && !t.running)
                    {
                        s.envs[env].close_terminal(old);
                    }
                    s.mirrors.rename(&pending.key, &terminal);
                    if s.active.as_deref() == Some(pending.key.as_str()) {
                        s.active = Some(terminal.clone());
                    }
                }
                if selected {
                    self.show_tab(Some(terminal), window, cx);
                    self.refresh_tabs(window, cx);
                }
            }
            Update::TerminalNewFailed { request, message } => {
                if let Some(pending) = s.pending.take(env, request) {
                    // The notice belongs to the selected environment (cleared when another is selected).
                    if selected {
                        self.notice = Some(crate::vm::remove::spawn_failed(pending.agent, &message));
                    }
                    self.drop_pending(vec![pending], window, cx);
                }
            }
            Update::ProjectAdded(id) => {
                if selected {
                    self.feed_tree(env, cx);
                    self.projects.update(cx, |p, cx| p.select_project(&id, cx));
                }
            }
            Update::ProjectNotice(notice) => {
                if selected {
                    self.notice = Some(notice);
                    cx.notify();
                }
            }
            Update::ProjectAddFailed { path, message } => self.add_project_failed(&path, &message, window, cx),
            Update::Branches { project, branches } => self.branches_arrived(env, &project, &branches, window, cx),
            Update::BranchesFailed { project, message } => {
                if let Some(view) = &self.palette {
                    view.update(cx, |view, cx| view.branches_failed(&project, &message, cx));
                }
            }
            // Keyed by the typed text, whichever environment answered (P3-2): a stale answer is dropped there.
            Update::Completed { prefix, paths } => {
                if let Some(view) = &self.palette {
                    view.update(cx, |view, cx| view.complete(&prefix, &paths, cx));
                }
            }
            Update::Attached { terminal, stream } => {
                let open = s.envs[env].state.accepts_input();
                if let Some(wire) = s.envs[env].wire().cloned() {
                    s.mirrors.attached(&terminal, wire, stream, open);
                }
                let plan = s.envs[env].plan.clone();
                s.mirrors.show(&plan, cx);
            }
            Update::Stream { terminal, frame } => s.mirrors.frame(&terminal, frame, cx),
            Update::Closed { terminal, .. } => s.mirrors.detached(&terminal),
            Update::Lost { freed } => {
                s.mirrors.drop_ids(&freed);
                // The mirrors are the selected environment's tabs.
                if selected {
                    s.mirrors.lost_all(cx);
                    *s.tab_wire.borrow_mut() = None;
                }
                // No answer comes for the lost link's `terminal.new`: its pending tabs and their keys go.
                let lost = s.pending.take_env(env);
                // A stopped core is not restarted while the app quits.
                if s.quit.is_none() {
                    self.after_loss(env, cx);
                }
                if !lost.is_empty() {
                    self.drop_pending(lost, window, cx);
                }
                self.flows_lost();
            }
            Update::Stopped(result) => self.record_stop(env, result, cx),
            Update::Activate(target) => self.activate(Focus::activate(env, target), window, cx),
            Update::FocusRequested(target) => self.activate(Focus::requested(env, target), window, cx),
            Update::CloseChecked(id) => {
                if selected {
                    self.decide_close(&id, window, cx);
                }
            }
            Update::CloseRefused(id) => {
                if selected {
                    self.ask_refused_close(&id, window, cx);
                }
            }
            Update::Setup { call, result } => self.setup_answered(env, &call, &result, cx),
            Update::Refused(notice) => {
                if selected {
                    self.notice = Some(notice);
                    cx.notify();
                }
            }
            Update::Errors(errors) => self.env_errors(env, errors, cx),
            Update::ErrorsCleared => self.clear_app_errors(cx),
            Update::FilePut { terminal, result } => self.file_put(&terminal, result, cx),
            // OS notifications (M3.U9); the attention badges follow the status records instead.
            update @ (Update::Notify(_) | Update::Attention(_)) => {
                let focused = window.is_window_active();
                self.raise_toast(env, &update, focused, cx);
            }
            update @ (Update::WorktreeCreated { .. }
            | Update::WorktreeCreateFailed { .. }
            | Update::WorktreeRemoved { .. }
            | Update::WorktreeRemoveFailed { .. }
            | Update::ProjectRemoveFailed { .. }
            | Update::RemovalChecked(_)
            | Update::WorktreeShown(_)
            | Update::WorktreeHideFailed { .. }) => self.flow_update(env, update, window, cx),
        }
    }

    /// Raises and focuses the window (`app.activate`, `focus_requested`), showing what `focus` names.
    fn activate(&mut self, focus: Focus, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.session.as_mut() {
            s.activations += 1;
        }
        window.activate_window();
        self.show_focus(focus, window, cx);
        self.push_views(window, cx);
    }

    /// Shows what `focus` names: its environment (the one that asked), then its worktree (else its project's first)
    /// and its terminal. A bare `app.activate` (a second launch) names nothing and changes nothing.
    pub(super) fn show_focus(&mut self, focus: Focus, window: &mut Window, cx: &mut Context<Self>) {
        let Focus {
            env,
            project,
            worktree,
            terminal,
        } = focus;
        if project.is_none() && worktree.is_none() && terminal.is_none() {
            return;
        }
        let Some(id) = self
            .session
            .as_ref()
            .and_then(|s| s.envs.get(env))
            .map(|c| c.spec.id.clone())
        else {
            return;
        };
        let worktree = focus_worktree(worktree, terminal.as_deref(), &id, &self.sessions_now(cx));
        self.rail_action(RailAction::SelectEnv(id), window, cx);
        match (worktree, project) {
            // As a tree click: remembered at once, so the worktree the switch restored does not come back when the
            // tree's `Selected` events are delivered.
            (Some(worktree), _) => self.open_worktree(&worktree, window, cx),
            (None, Some(project)) => self.projects.update(cx, |p, cx| p.select_project(&project, cx)),
            (None, None) => {}
        }
        if let Some(id) = terminal {
            self.select_tab(Some(id), window, cx);
            self.refresh_tabs(window, cx);
        }
    }

    /// Title, rail, banner timer and input gating after a phase change.
    pub(super) fn refresh_phase(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        self.refresh_rail(cx);
        self.refresh_title(window, cx);
        let Some(s) = self.session.as_mut() else { return };
        let conn = &s.envs[s.selected];
        s.mirrors.set_open(conn.state.accepts_input(), cx);
        s.fallback = conn.state.banner_changes_at(now).map(|at| {
            let wait = Duration::from_millis(at - now);
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update_in(cx, |this, window, cx| this.refresh_phase(window, cx));
            })
        });
        cx.notify();
    }

    /// The rail from the environments' connections and discovery (M1.U16): native, then the discovered distros
    /// minus `[environments] hidden`, each with the state its connection and discovery give
    /// ([`env_chooser::env_state`]); degraded ones carry their note.
    pub(super) fn refresh_rail(&mut self, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_ref() else { return };
        let state = |id: &str| {
            let i = s.envs.iter().position(|e| e.spec.id == id)?;
            Some(env_chooser::env_state(s.envs[i].state.phase(), s.linked[i]))
        };
        let config = cx.try_global::<AppConfig>();
        let input = RailInput {
            native: state(NATIVE_ID),
            distros: config.map_or_else(Vec::new, |c| {
                c.distros()
                    .iter()
                    .map(|d| Distro {
                        name: d.name.clone(),
                        state: state(&wsl_env_id(&d.name)).unwrap_or(d.state),
                        guid: d.guid.clone(),
                    })
                    .collect()
            }),
            hidden: config.map_or_else(Vec::new, |c| c.hidden().to_vec()),
            order: self.ui.env_order.clone(),
            selected: Some(s.env().spec.id.clone()),
            notes: s
                .envs
                .iter()
                .filter_map(|e| Some((e.spec.id.clone(), e.state.note(now, &e.spec.name)?)))
                .collect(),
            blocked: self.blocked_per_env(),
            done: self.done_per_env(),
            usage: self.usage_inputs(cx),
            host: super::native_host(cx),
            search: self.rail_search(cx),
            update: self.rail_update(),
            errors: self.errors.unseen(),
        };
        let mut model = RailModel::build(&input);
        model.settings_open = self.settings.is_some();
        s.rail.update(cx, |rail, cx| rail.set_model(model, cx));
        self.refresh_lists(cx);
        self.sync_skills(cx);
    }
}
