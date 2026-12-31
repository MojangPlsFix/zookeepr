//! The root's connections (M1.U12, M1.U15, M1.U21): building the root, starting the session with one [`EnvConn`]
//! per environment, which of them connect at start (the D42 boot rule, M3.A13), adding discovered distros after a
//! config reload, applying each environment's updates, and refreshing the phase
//! banner and the rail.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{AppContext as _, Context, Window};
use zookeepr_proto::msg::Settings;

use super::editing;
use super::envs::setting_up;
use super::front::ByItself as _;
use super::layout;
use super::mirrors::Mirrors;
use super::tray_life;
use super::{DEFAULT_GRID, RootView, Session, TabUpdates, UiZoom, bind_text_keys, discovered};
use crate::conn::Inbox;
use crate::conn::env::{EnvConn, EnvSpec, TAB_UPDATE_IDS};
use crate::ui::press::{self, released};
use crate::ui::projects::ProjectsView;
use crate::ui::rail::Rail;
use crate::ui::tabs::Tabs;
use crate::ui::window::AppConfig;
use crate::ui::{actions, theme, titlebar};
use crate::vm::keymap::Keymap;
use crate::vm::metrics::TerminalFont;
use crate::vm::rail::{Distro, EnvState, NATIVE_ID, RailInput, RailModel, ServerEntry, wsl_env_id};
use crate::vm::saver::Saver;
use crate::vm::tabs::{Chrome, PendingTabs, StripInput};
use crate::vm::trail::Trail;
use crate::vm::ui_state::{UiState, UiStore};
use crate::vm::{boot, distro_add, env_chooser, panel as panel_vm};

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
        ui.files.width = crate::vm::files::bar::restore(ui.files.width);
        let files = super::files::FilesUi::new(&ui, &keymap, cx);
        let root = cx.weak_entity();
        let key_layout = cx.on_keyboard_layout_change(move |cx| {
            let layout = actions::platform_key_layout(cx);
            root.by_itself(cx, |root, cx| root.set_key_layout(layout, cx)).ok();
        });
        Self {
            front: super::front::Front::default(),
            saved: ui.clone(),
            resize: panel_vm::Resize::default(),
            projects,
            store: store.map(Saver::new),
            clock: crate::ui::clock::WallClock::of(cx),
            save_task: None,
            snapshot: false,
            keymap,
            focus,
            palette: None,
            dialog: None,
            skills: None,
            errors: super::errors::Errors::watch(cx),
            servers: Default::default(),
            app_asks: Default::default(),
            files,
            trail: Trail::default(),
            icon_pictures: Default::default(),
            held: Cell::new(None),
            settings: None,
            settings_category: None,
            setup_run: None,
            asking: Default::default(),
            update_first: None,
            chooser: None,
            menu: None,
            menu_env: None,
            menu_entry: None,
            menu_row: None,
            tree_row: None,
            menu_tab: None,
            search: None,
            start_prompt: None,
            notice_focus: cx.focus_handle(),
            finding_distros: None,
            tool_focus: cx.focus_handle().tab_stop(true),
            menu_focus: cx.focus_handle().tab_stop(true),
            panel_focus: cx.focus_handle(),
            search_focus: cx.focus_handle().tab_stop(true),
            invoker: None,
            config_generation,
            config_notice: Default::default(),
            config_told: super::config::told(cx),
            _config: observer,
            _key_layout: key_layout,
            font,
            measured: (font, ui.zoom_state().terminal, 1.0),
            ui,
            session: None,
            registrations: None,
            window: None,
            window_subs: Vec::new(),
            editing: editing::Editing::default(),
            variables: Default::default(),
            notice: None,
            removed: None,
            typed_since: false,
            jumped: None,
            agent_notices: Vec::new(),
            passing: None,
            full_screen: false,
            panes: Default::default(),
            leaving: Vec::new(),
            panel_room: Some(crate::vm::panel::MAX_WIDTH),
            releases: Default::default(),
            lists,
            usage: None,
            updates: None,
            pill: None,
            image_paste: Default::default(),
            sends: super::send::Sends::new(cx),
            drawn: Default::default(),
            was_covered: false,
            os_title: None,
            taskbar_count: 0,
            tray: Default::default(),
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
            s.inbox.push_here(crate::conn::Incoming {
                env,
                link: s.envs[env].link_no(),
                item,
            });
        }
    }

    /// Whether a command runs in the selected environment whose arc does not show yet, for the UI harness.
    #[cfg(feature = "ui-test")]
    pub fn arc_waits(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.env().commands.next_due().is_some())
    }

    /// The stream that feeds `terminal`'s mirror, while the shown environment has it attached.
    #[cfg(feature = "ui-test")]
    pub fn stream_of(&self, terminal: &str) -> Option<u32> {
        self.session.as_ref()?.env().stream_of(terminal)
    }

    /// The bytes of output of environment `env` that no mirror has parsed yet.
    #[cfg(feature = "ui-test")]
    pub fn output_waiting(&self, env: usize) -> usize {
        self.session.as_ref().map_or(0, |s| s.mirrors.waiting(env))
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

    /// From here on no core gets anything; what they would have been asked since the last call ([`crate::conn::Wire::keep`]).
    #[cfg(feature = "ui-test")]
    pub fn keep_requests(&self) -> Vec<String> {
        let envs = self.session.iter().flat_map(|s| &s.envs);
        envs.filter_map(|env| Some(env.wire()?.keep())).flatten().collect()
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

    fn start_session(
        &mut self,
        envs: Vec<EnvSpec>,
        settings: Option<Settings>,
        chrome: Chrome,
        cx: &mut Context<Self>,
    ) {
        let inbox = Inbox::default();
        let cell = self.device_cell().into();
        let conns: Vec<EnvConn> = envs
            .into_iter()
            .enumerate()
            .map(|(i, spec)| EnvConn::new(i, spec, settings.clone(), theme::display(cell, DEFAULT_GRID)))
            .collect();
        let tab_wire = Rc::new(RefCell::new(None));
        let tab_request = Rc::new(Cell::new(TAB_UPDATE_IDS));
        let requests = TabUpdates {
            wire: tab_wire.clone(),
            next: tab_request.clone(),
        };
        let strip = StripInput::new(chrome);
        let tabs = cx.new(|cx| Tabs::new(strip.clone(), Box::new(requests), cx));
        let zoom = self.ui.zoom_state().terminal;
        tabs.update(cx, |tabs, cx| tabs.set_zoom(zoom, cx));
        let rail = cx.new(|cx| Rail::new(RailModel::build(&RailInput::default()), cx));
        let pump = tray_life::pump(inbox.clone(), cx);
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
            tab_request,
            strip,
            active: None,
            retry: BTreeMap::new(),
            fallback: None,
            activations: 0,
            asking: None,
            restarting: None,
            quit: None,
            pending: PendingTabs::default(),
            snapshots: None,
            snapshot_task: None,
            strip_worktree: None,
            strip_place: None,
            _pump: pump,
        });
        self.add_distro_envs(cx);
        self.add_server_envs(cx);
        let count = self.session.as_ref().map_or(0, |s| s.envs.len());
        self.open_snapshots(0..count, cx);
        let Some(s) = self.session.as_mut() else { return };
        // The environment selected when the app last ran, while it is listed (AC-RAIL-19).
        s.selected = self.ui.start_env(s.envs.iter().map(|e| e.spec.id.as_str()));
        let (selected, count) = (s.selected, s.envs.len());
        // D42: running environments, distros whose snapshot had live agents, and the selected one.
        for (env, conn) in s.envs.iter_mut().enumerate() {
            let id = conn.spec.id.as_str();
            let live = s.snapshots.as_ref().is_some_and(|snaps| snaps.had_live_agents(id));
            conn.linked = boot::connects_at_start(discovered(id, cx), live, env == selected) && !setting_up(id, cx);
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

    /// Every distro the user added gets a connection, hidden ones included, so a reload that shows one again can
    /// select it; one without a deployed core (M1.W2) never connects.
    pub(super) fn add_distro_envs(&mut self, cx: &mut Context<Self>) {
        let Some(config) = cx.try_global::<AppConfig>() else {
            return;
        };
        for distro in config.distros().to_vec() {
            let linked = env_chooser::connects(distro.state, false);
            let id = wsl_env_id(&distro.name);
            let name = AppConfig::get(cx).config().name_of(&id, &distro.name);
            self.add_env(id, name, linked, cx);
        }
    }

    /// The environment `id`, without a launch, unless it is there already.
    pub(super) fn add_env(&mut self, id: String, name: String, linked: bool, cx: &mut Context<Self>) {
        let cell = self.device_cell().into();
        let settings = AppConfig::get(cx).settings_for(&id);
        let Some(s) = self
            .session
            .as_mut()
            .filter(|s| !s.envs.iter().any(|e| e.spec.id == id))
        else {
            return;
        };
        let spec = EnvSpec { id, name, launch: None };
        let mut conn = EnvConn::new(s.envs.len(), spec, settings, theme::display(cell, DEFAULT_GRID));
        conn.linked = linked;
        s.envs.push(conn);
    }

    /// A reload put new settings in force: the keymap follows `[keys]` (AC-PAL-07, AC-STATE-26) and the rail
    /// `[environments] hidden`. Reload checks that changed nothing leave both alone.
    fn config_changed(&mut self, cx: &mut Context<Self>) {
        // Its banner moves all below it.
        if !press::postponed(cx, Self::take_config) {
            self.take_config(cx);
        }
    }

    /// The window follows the file as it was read last.
    pub(super) fn take_config(&mut self, cx: &mut Context<Self>) {
        let Some(config) = cx.try_global::<AppConfig>() else {
            return;
        };
        let generation = config.generation();
        self.config_notice.read_again(config.problems());
        self.config_told = super::config::told(cx);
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
        self.add_server_envs(cx);
        let count = self.session.as_ref().map_or(0, |s| s.envs.len());
        self.open_snapshots(known..count, cx);
        self.follow_hidden(cx);
        self.refresh_chooser(cx);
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

    /// Title, rail, banner timer and input gating after a phase change.
    pub(super) fn refresh_phase(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        self.refresh_rail(cx);
        self.sync_settings(cx);
        self.refresh_title(window, cx);
        let Some(s) = self.session.as_mut() else { return };
        let conn = &s.envs[s.selected];
        let frozen = conn.state.frozen();
        self.projects.update(cx, |view, cx| view.set_frozen(frozen, cx));
        s.mirrors.set_open(s.selected, conn.state.accepts_input(), cx);
        s.fallback = conn.state.banner_changes_at(now).map(|at| {
            let wait = Duration::from_millis(at - now);
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(wait).await;
                released(cx).await;
                let _ = this.by_itself_in(cx, |this, window, cx| this.refresh_phase(window, cx));
            })
        });
        self.tell_command(cx);
        cx.notify();
    }

    /// The rail from the environments' connections and discovery (M1.U16): native, then the discovered distros
    /// minus `[environments] hidden`, each with the state its connection and discovery give
    /// ([`env_chooser::env_state`]); degraded ones carry their note.
    pub(super) fn refresh_rail(&mut self, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_ref() else { return };
        let state = |id: &str| {
            let conn = s.envs.iter().find(|e| e.spec.id == id)?;
            Some(conn.rail_state())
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
            servers: config.map_or_else(Vec::new, |c| {
                let servers = c.config().servers().into_iter();
                servers
                    .map(|server| {
                        let id = server.env_id().to_string();
                        ServerEntry {
                            name: server.name().to_owned(),
                            state: state(&id).unwrap_or(EnvState::Stopped),
                            id,
                        }
                    })
                    .collect()
            }),
            add: config.map(|config| distro_add::tooltip(config.addable().next().is_some())),
            hidden: config.map_or_else(Vec::new, |c| c.hidden().to_vec()),
            looks: config.map_or_else(BTreeMap::new, |c| {
                let ids = s.envs.iter().map(|e| &e.spec.id);
                ids.map(|id| (id.clone(), c.config().look(id).draw(&theme::SWATCHES)))
                    .collect()
            }),
            order: self.ui.env_order.clone(),
            selected: Some(s.env().spec.id.clone()),
            notes: s
                .envs
                .iter()
                .filter_map(|e| Some((e.spec.id.clone(), e.note(now)?)))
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
