//! The root's side of the Attention strip, the Agents list and their splitters (M3.U1, M3.U2, M3.U13): filling the lists
//! from every environment the rail shows, laying the sections out each frame, persisting the splitter caps, and going to
//! a place (M3.U11).

use crate::ui::root::front::Wants;
use crate::vm::notice::{Notice, NoticeKind};
use std::time::Duration;

use gpui::{AppContext as _, Context, Entity, MouseButton, MouseMoveEvent, Subscription, Task, Window};

use super::focus::Focus;
use super::{Errand, RootView, UiZoom};
use crate::ui::agents::{AgentsView, AttentionView, PanelAgents, PanelEvent, PinnedView};
use crate::ui::projects::ProjectsView;
use crate::ui::{panel_filter, panel_search};
use crate::vm::agents::{EnvLists, Session, sessions, unread};
use crate::vm::attention::mark_target;
use crate::vm::conn_state::Phase;
use crate::vm::rail::{EnvState, env_label};
use crate::vm::sections::{self, Caps};
use crate::vm::session::{Jump, Target, listed};
use crate::vm::trust::is_server;

/// `agent.next_blocked` (`Ctrl+Shift+J`, M3.U7, AC-KEY-18): the next agent that needs the user.
pub(super) const AGENT_NEXT_BLOCKED: &str = "agent.next_blocked";
/// `agent.mark_unread` (palette, unbound): on the focused Attention or Agents row, else the visible tab's agent.
pub(super) const AGENT_MARK_UNREAD: &str = zookeepr_proto::agent::AGENT_MARK_UNREAD;
/// `agents.mark_read` (palette, and the button of the Attention header, AC-PANEL-61).
pub(super) const AGENTS_MARK_READ: &str = "agents.mark_read";
/// `agents.focus` (`Ctrl+Shift+A`).
pub(super) const AGENTS_FOCUS: &str = "agents.focus";
/// `panel.reset_sections` (`copy.action_reset_panel_sections`, AC-PANEL-43).
pub(super) const PANEL_RESET_SECTIONS: &str = "panel.reset_sections";
/// `motion.agents_time_tick_s`: ages move on once a minute while the window is focused.
const TICK: Duration = Duration::from_secs(60);

/// The panel lists and their views.
pub(super) struct Lists {
    pub(super) model: Entity<PanelAgents>,
    pub(super) pinned: Entity<PinnedView>,
    pub(super) agents: Entity<AgentsView>,
    attention: Entity<AttentionView>,
    /// The tab of the Pinned, Attention or Agents row the keyboard was on when the palette opened or the action ran.
    pub(super) row: Option<String>,
    /// A jump into an environment that is not connected yet, kept until its lists arrive.
    pub(super) jump: Jump,
    /// The minute tick, running while the window is focused.
    tick: Option<Task<()>>,
    /// What a click on a notification or the tray menu shows once the window it asked for is bound (tray-only).
    pub(super) errand: Option<Errand>,
    /// What an `app.activate` or `focus_requested` names, shown once the window it asked for is bound (tray-only).
    pub(super) focus_jump: Option<Focus>,
}

impl Lists {
    /// The lists, with the Attention strip placed in `projects` above its header.
    pub(super) fn new(projects: &Entity<ProjectsView>, cx: &mut Context<RootView>) -> Lists {
        let model = cx.new(|_| PanelAgents::default());
        let attention = cx.new(|cx| AttentionView::new(model.clone(), cx));
        let pinned = cx.new(|cx| PinnedView::new(model.clone(), cx));
        let agents = cx.new(|cx| AgentsView::new(model.clone(), cx));
        let strip = attention.clone();
        projects.update(cx, |p, cx| p.set_attention(strip.into(), cx));
        Lists {
            model,
            pinned,
            agents,
            attention,
            row: None,
            jump: Jump::default(),
            tick: None,
            errand: None,
            focus_jump: None,
        }
    }
}

/// The jump of a search ends where he is at something else by the time its place is there.
const NOT_GONE_TO: &str = "What you chose is there now. It was not opened, because you are at something else.";

impl RootView {
    /// The window-bound subscriptions: the lists' events, and the minute tick following window focus.
    pub(super) fn lists_subscriptions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<Subscription> {
        self.follow_focus(window.is_window_active(), cx);
        vec![
            cx.subscribe_in(&self.lists.model, window, |this, _, event: &PanelEvent, window, cx| {
                this.panel_event(event.clone(), window, cx)
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                this.follow_focus(window.is_window_active(), cx)
            }),
        ]
    }

    /// Runs the minute tick while the window is focused, and catches up on focus (M3.U1).
    fn follow_focus(&mut self, focused: bool, cx: &mut Context<Self>) {
        if !focused {
            self.lists.tick = None;
            return;
        }
        let (model, clock) = (self.lists.model.clone(), self.clock.clone());
        model.update(cx, |m, cx| m.tick(clock.unix_ms(), cx));
        let model = model.downgrade();
        self.lists.tick = Some(cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if model.update(cx, |m, cx| m.tick(clock.unix_ms(), cx)).is_err() {
                    break;
                }
            }
        }));
    }

    /// Every terminal of every environment the rail shows, in rail order.
    pub(crate) fn sessions_now(&self, cx: &gpui::App) -> Vec<Session> {
        self.with_lists(cx, sessions)
    }

    /// `read` over the lists of every environment the rail shows, in rail order; over none without a connection.
    pub(super) fn with_lists<T>(&self, cx: &gpui::App, read: impl FnOnce(&[EnvLists<'_>]) -> T) -> T {
        let Some(s) = &self.session else { return read(&[]) };
        let rail = &s.rail.read(cx).model().envs;
        let labels: Vec<(usize, String, bool)> = rail
            .iter()
            .filter_map(|b| {
                let i = s.envs.iter().position(|e| e.spec.id == b.id)?;
                let stale = !s.envs[i].terminals_live() || b.state != EnvState::Connected;
                Some((i, env_label(&b.id, &s.envs[i].spec.name), stale))
            })
            .collect();
        let lists: Vec<EnvLists<'_>> = labels
            .iter()
            .map(|(i, label, stale)| {
                let e = &s.envs[*i];
                EnvLists {
                    id: &e.spec.id,
                    label,
                    stale: *stale,
                    known_ms: e.known_ms(),
                    projects: e.projects(),
                    worktrees: e.worktrees(),
                    terminals: &e.terminals,
                }
            })
            .collect();
        read(&lists)
    }

    /// The lists follow the environments' records (status events, upserts, snapshots, rail changes).
    pub(super) fn refresh_lists(&mut self, cx: &mut Context<Self>) {
        let all = self.sessions_now(cx);
        self.refresh_tray(&all, cx);
        self.follow_quit(cx);
        let selected = self
            .session
            .as_ref()
            .map(|s| s.env().spec.id.clone())
            .unwrap_or_default();
        let now = self.clock.unix_ms();
        let order = &self.ui.pinned_order;
        self.lists.model.update(cx, |m, cx| {
            m.set_pinned_order(order, cx);
            m.set(all, &selected, now, cx);
        });
    }

    /// Lays the sections out for this frame: the panel below the head, the search row and the filter while it is open.
    pub(super) fn layout_sections(&mut self, window: &Window, cx: &mut Context<Self>) -> sections::Layout {
        let zoom = UiZoom::get(cx);
        let panel = f32::from(window.viewport_size().height) - zoom.scaled(super::HEAD_HEIGHT);
        let body = panel - panel_search::block(zoom) - self.filter_height(window, cx);
        let caps = self.caps();
        self.lists.model.update(cx, |m, _| m.compute(zoom, body, panel, caps))
    }

    /// What the open filter line takes of the Projects section; 0 while it is closed.
    pub(super) fn filter_height(&self, window: &Window, cx: &gpui::App) -> f32 {
        if self.projects.read(cx).filter_shown(window, cx) {
            panel_filter::block(UiZoom::get(cx))
        } else {
            0.0
        }
    }

    pub(super) fn caps(&self) -> Caps {
        Caps {
            attention: self.ui.panel.attention_height,
            agents: self.ui.panel.agents_height,
        }
    }

    fn set_caps(&mut self, caps: Caps, cx: &mut Context<Self>) {
        if caps != self.caps() {
            self.ui.panel.attention_height = caps.attention;
            self.ui.panel.agents_height = caps.agents;
            self.changed(cx);
        }
        cx.notify();
    }

    /// `panel.reset_sections`: both caps back to their defaults (AC-PANEL-43).
    pub fn reset_sections(&mut self, cx: &mut Context<Self>) {
        self.lists.model.update(cx, |m, _| m.cancel_drag());
        self.set_caps(Caps::default(), cx);
    }

    /// A section splitter drag runs.
    pub(super) fn section_dragging(&self, cx: &gpui::App) -> bool {
        self.lists.model.read(cx).dragging()
    }

    /// A pointer move while a splitter drag runs; a move without the button ends it.
    pub(super) fn section_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.section_dragging(cx) {
            return;
        }
        if event.pressed_button == Some(MouseButton::Left) {
            let y = f32::from(event.position.y);
            self.lists.model.update(cx, |m, cx| m.drag_to(y, cx));
        } else {
            self.section_release(cx);
        }
    }

    /// The splitter drag ended: its cap is stored and written once (debounced).
    pub(super) fn section_release(&mut self, cx: &mut Context<Self>) {
        if !self.section_dragging(cx) {
            return;
        }
        if let Some((split, height)) = self.lists.model.update(cx, |m, cx| m.release(cx)) {
            self.set_caps(sections::store(self.caps(), split, height), cx);
        }
    }

    fn panel_event(&mut self, event: PanelEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            PanelEvent::Open { env, tab } => {
                let target = self.sessions_now(cx).into_iter().find(|s| s.env == env && s.tab == tab);
                if let Some(s) = target {
                    self.open_session(Target::of(&s), window, cx);
                }
            }
            PanelEvent::Menu { env, tab } => self.open_tab_menu(&env, &tab, window, cx),
            PanelEvent::MoreAttention => {
                let shown = self.lists.model.read(cx).layout().attention_rows;
                self.open_more_attention(shown, window, cx);
            }
            PanelEvent::Arranged(order) => {
                self.lists.model.update(cx, |m, cx| m.set_pinned_order(&order, cx));
                self.ui.pinned_order = order;
                self.changed(cx);
            }
            PanelEvent::MarkRead => self.mark_all_read(cx),
            PanelEvent::Leave => self.focus_shown(window, cx),
            PanelEvent::Reset(split) => self.set_caps(sections::reset(self.caps(), split), cx),
        }
    }

    /// Keeps the row the keyboard is on, of the lists, the tree or the files, before the palette takes the focus or an action runs.
    pub(super) fn note_row(&mut self, window: &Window, cx: &gpui::App) {
        let pinned = self.lists.pinned.read(cx).focused_tab(window);
        let row = pinned.or_else(|| self.lists.attention.read(cx).focused_tab(window));
        let row = row.or_else(|| self.lists.agents.read(cx).focused_tab(window));
        self.lists.row = row.map(str::to_owned);
        let projects = self.projects.read(cx);
        let row = projects.tree().cursor().filter(|_| projects.is_focused(window));
        self.tree_row = row.cloned();
        self.files.on_rows = self.files.list.read(cx).on_rows(window);
    }

    /// The environment (index) and tab `agent.mark_unread` acts on now: the noted row, else the visible tab
    /// unless a page covers it, when its agent has a seen result and its connected core takes the request.
    pub(super) fn mark_target(&self, cx: &gpui::App) -> Option<(usize, String)> {
        let s = self.session.as_ref()?;
        let visible = self.seen_terminal();
        let visible = visible.map(|(at, tab)| (s.envs[at].spec.id.as_str(), tab));
        let listed = self.lists.model.read(cx).sessions();
        let found = mark_target(listed, self.row_tab(), visible)?;
        let at = s.envs.iter().position(|e| e.spec.id == found.env)?;
        s.envs[at].marks_unread().then(|| (at, found.tab.clone()))
    }

    /// Where tab `tab` of environment `env` is.
    pub(super) fn place_of(&self, env: &str, tab: &str, cx: &gpui::App) -> Option<Target> {
        let sessions = self.lists.model.read(cx).sessions();
        let session = sessions.iter().find(|s| s.env == env && s.tab == tab);
        session.map(Target::of)
    }

    /// The project or worktree that tab `tab` of `env` is in, as its row names it.
    pub(super) fn label_of(&self, env: &str, tab: &str, cx: &gpui::App) -> Option<String> {
        let sessions = self.lists.model.read(cx).sessions();
        let session = sessions.iter().find(|s| s.env == env && s.tab == tab)?;
        Some(session.label.clone())
    }

    pub(super) fn mark_unread(&mut self, cx: &mut Context<Self>) {
        if let Some((env, tab)) = self.mark_target(cx)
            && let Some(s) = self.session.as_mut()
        {
            let sent = s.envs[env].mark_unread(&tab);
            self.tell_unsent(env, sent, "mark the agent as unread", cx);
        }
    }

    /// Whether any connected environment has a result nobody looked at.
    pub(super) fn anything_unread(&self, cx: &gpui::App) -> bool {
        !unread(self.lists.model.read(cx).sessions()).is_empty()
    }

    /// `agents.mark_read`: every result counts as seen, in each environment; the cores' `status` events take the marks away.
    pub(super) fn mark_all_read(&mut self, cx: &gpui::App) {
        let Some(s) = self.session.as_mut() else { return };
        for result in unread(self.lists.model.read(cx).sessions()) {
            if let Some(conn) = s.envs.iter_mut().find(|conn| conn.spec.id == result.env) {
                conn.mark_read(&result.tab);
            }
        }
    }

    /// Shows `target`: its environment (a stopped distro asks to start first, AC-PAL-18, and the jump is made once
    /// the started environment's lists arrive), its worktree, or a project's first one, and its tab, with the terminal
    /// focused (AC-PANEL-22). Nothing when its environment left the rail since `target` was listed: an open search still
    /// names the places of a distro that was unregistered or hidden meanwhile.
    pub(super) fn open_session(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.session.as_ref().and_then(|s| s.rail_state(&target.env, cx)) else {
            return;
        };
        self.rail_action(crate::vm::rail::RailAction::SelectEnv(target.env.clone()), window, cx);
        match state {
            EnvState::Stopped | EnvState::Away => {
                self.note_asked(Wants::Front, window, cx);
                self.ask_to_start(&target.env, window, cx);
                if is_server(&target.env) {
                    // It is being connected already.
                    self.lists.jump.wait(target);
                } else {
                    self.lists.jump.ask(target);
                }
            }
            EnvState::Starting => {
                self.note_asked(Wants::Front, window, cx);
                self.lists.jump.wait(target);
            }
            EnvState::Connected => self.show_session(&target, window, cx),
        }
    }

    /// The jump waiting for `env` is made once its place is listed.
    pub(super) fn finish_jump(&mut self, env: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else { return };
        // The snapshot's lists are not the core's: only the connected environment's lists count, each once it came.
        if env != s.selected || s.envs[env].stale {
            return;
        }
        let conn = s.env();
        let target = self.lists.jump.due(&conn.spec.id, |t| {
            (t.tab.is_none() || conn.terminals_live()) && listed(t, &conn.terminals, conn.projects(), conn.worktrees())
        });
        if let Some(target) = target {
            if self.may_come(window, cx) {
                self.show_session(&target, window, cx);
            } else {
                self.notice = Some(Notice::new(NoticeKind::Info, NOT_GONE_TO.to_owned()));
                cx.notify();
            }
        }
    }

    /// After every change of the root: a jump whose environment will not come is over, and what says why stands there.
    pub(super) fn follow_jump(&mut self, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        let Some(conn) = self.session.as_ref().map(|s| s.env()) else {
            return;
        };
        let id = &conn.spec.id;
        let over = if is_server(id) {
            // While `ssh` asks, or before it runs, it may come yet.
            let ended = matches!(conn.rail_state(), EnvState::Stopped | EnvState::Away) && !self.signing_in(id);
            ended || matches!(conn.state.phase(), Phase::Refused { .. })
        } else {
            matches!(conn.state.phase(), Phase::Refused { .. } | Phase::Disconnected { .. }) && conn.state.given_up(now)
        };
        if over {
            self.lists.jump.given_up(id);
        }
    }

    fn show_session(&mut self, target: &Target, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(window, cx);
        if let Some(worktree) = &target.worktree {
            self.open_worktree(worktree, window, cx);
        } else if let Some(project) = &target.project {
            self.open_project(project, window, cx);
        }
        if let Some(tab) = &target.tab {
            self.select_tab(Some(tab.clone()), window, cx);
        }
        self.refresh_tabs(window, cx);
        self.focus_shown(window, cx);
        self.push_views(window, cx);
    }

    /// `agents.focus` (AC-PANEL-27): shows the panel when hidden and focuses the list's first row.
    pub(super) fn focus_agents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.squeezed() {
            return;
        }
        if !self.ui.panel.visible {
            self.toggle_panel(cx);
        }
        let agents = self.lists.agents.clone();
        agents.update(cx, |a, cx| a.focus_list(window, cx));
    }

    /// Drops a running splitter drag (the panel collapsed under it).
    pub(super) fn cancel_section_drag(&mut self, cx: &mut Context<Self>) {
        self.lists.model.update(cx, |m, _| m.cancel_drag());
    }
}
