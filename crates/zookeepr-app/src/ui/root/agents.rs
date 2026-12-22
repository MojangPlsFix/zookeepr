//! The root's side of the Attention strip, the Agents list, their splitters and Go to session (M3.U1, M3.U2,
//! M3.U11, M3.U13): filling the lists from every environment the rail shows, laying the sections out each frame,
//! persisting the splitter caps, and jumping to a session.

use std::time::Duration;

use gpui::{AppContext as _, Context, Entity, MouseButton, MouseMoveEvent, Subscription, Task, Window};

use super::session::Focus;
use super::{RootView, UiZoom};
use crate::ui::agents::{AgentsView, AttentionView, PanelAgents, PanelEvent};
use crate::ui::projects::ProjectsView;
use crate::vm::agents::{EnvLists, Session, attention, by_recency, sessions};
use crate::vm::attention::mark_target;
use crate::vm::palette::{Mode, Palette};
use crate::vm::rail::{EnvState, env_label};
use crate::vm::sections::{self, Caps};
use crate::vm::session::{GoToSession, Jump, Target, listed};

/// `session.goto` (`Ctrl+Shift+O`, D30b).
pub(super) const SESSION_GOTO: &str = "session.goto";
/// `agent.next_blocked` (palette, unbound by default, M3.U7).
pub(super) const AGENT_NEXT_BLOCKED: &str = "agent.next_blocked";
/// `agent.mark_unread` (palette, unbound): on the focused Attention or Agents row, else the visible tab's agent.
pub(super) const AGENT_MARK_UNREAD: &str = zookeepr_proto::agent::AGENT_MARK_UNREAD;
/// `agents.focus` (`Ctrl+Shift+A`).
pub(super) const AGENTS_FOCUS: &str = "agents.focus";
/// `panel.reset_sections` (`copy.action_reset_panel_sections`, AC-PANEL-43).
pub(super) const PANEL_RESET_SECTIONS: &str = "panel.reset_sections";
/// `motion.agents_time_tick_s`: ages move on once a minute while the window is focused.
const TICK: Duration = Duration::from_secs(60);
/// `metrics.panel.filter_margin_top`, `filter_height`, `filter_margin_bottom`: the filter row above the sections.
const FILTER_BLOCK: (f32, f32, f32) = (4.0, 28.0, 8.0);

/// The filter row's height with its margins at UI zoom `zoom` (its height follows the zoom, its margins do not).
pub(super) fn filter_block(zoom: crate::vm::metrics::ZoomStep) -> f32 {
    let (top, filter, bottom) = FILTER_BLOCK;
    top + zoom.scaled(filter) + bottom
}

/// The panel lists and their views.
pub(super) struct Lists {
    model: Entity<PanelAgents>,
    pub(super) agents: Entity<AgentsView>,
    attention: Entity<AttentionView>,
    /// The tab of the Attention or Agents row the keyboard was on when the palette opened or the action ran.
    row: Option<String>,
    /// The rows of the open Go to session palette.
    go_to: Option<GoToSession>,
    /// A jump into an environment that is not connected yet, kept until its lists arrive.
    pub(super) jump: Jump,
    /// The minute tick, running while the window is focused.
    tick: Option<Task<()>>,
    /// The tab a notification click opens once the window it asked for is bound (tray-only, M3.U9).
    pub(super) toast_jump: Option<Target>,
    /// What an `app.activate` or `focus_requested` names, shown once the window it asked for is bound (tray-only).
    pub(super) focus_jump: Option<Focus>,
}

impl Lists {
    /// The lists, with the Attention strip placed in `projects` above its header.
    pub(super) fn new(projects: &Entity<ProjectsView>, cx: &mut Context<RootView>) -> Lists {
        let model = cx.new(|_| PanelAgents::default());
        let attention = cx.new(|cx| AttentionView::new(model.clone(), cx));
        let agents = cx.new(|cx| AgentsView::new(model.clone(), cx));
        let strip = attention.clone();
        projects.update(cx, |p, cx| p.set_attention(strip.into(), cx));
        Lists {
            model,
            agents,
            attention,
            row: None,
            go_to: None,
            jump: Jump::default(),
            tick: None,
            toast_jump: None,
            focus_jump: None,
        }
    }
}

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

    /// Every environment the rail shows, in rail order, with its lists.
    pub(crate) fn sessions_now(&self, cx: &gpui::App) -> Vec<Session> {
        let Some(s) = &self.session else { return Vec::new() };
        let rail = &s.rail.read(cx).model().envs;
        let labels: Vec<(usize, String, bool)> = rail
            .iter()
            .filter_map(|b| {
                let i = s.envs.iter().position(|e| e.spec.id == b.id)?;
                let stale = s.stale[i] || b.state != EnvState::Connected;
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
                    projects: e.projects(),
                    worktrees: e.worktrees(),
                    terminals: &e.terminals,
                }
            })
            .collect();
        sessions(&lists)
    }

    /// The lists follow the environments' records (status events, upserts, snapshots, rail changes).
    pub(super) fn refresh_lists(&mut self, cx: &mut Context<Self>) {
        let all = self.sessions_now(cx);
        let selected = self
            .session
            .as_ref()
            .map(|s| s.env().spec.id.clone())
            .unwrap_or_default();
        let now = self.clock.unix_ms();
        self.lists.model.update(cx, |m, cx| m.set(all, &selected, now, cx));
    }

    /// Lays the sections out for this frame: the panel below the head and the filter in a window `height` px tall.
    pub(super) fn layout_sections(&mut self, height: f32, cx: &mut Context<Self>) -> sections::Layout {
        let zoom = UiZoom::get(cx);
        let panel = height - zoom.scaled(super::HEAD_HEIGHT);
        let body = panel - filter_block(zoom);
        let caps = self.caps();
        self.lists.model.update(cx, |m, _| m.compute(zoom, body, panel, caps))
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
            PanelEvent::MoreAttention => {
                let all = self.sessions_now(cx);
                let shown = self.lists.model.read(cx).layout().attention_rows;
                let rest: Vec<&Session> = attention(&all).into_iter().skip(shown).collect();
                self.open_sessions(&rest, window, cx);
            }
            PanelEvent::Leave => self.focus_terminal(window, cx),
            PanelEvent::Reset(split) => self.set_caps(sections::reset(self.caps(), split), cx),
        }
    }

    /// Keeps the row the keyboard is on, before the palette takes the focus or an action runs.
    pub(super) fn note_row(&mut self, window: &Window, cx: &gpui::App) {
        let attention = self.lists.attention.read(cx).focused_tab(window);
        let row = attention.or_else(|| self.lists.agents.read(cx).focused_tab(window));
        self.lists.row = row.map(str::to_owned);
    }

    /// The environment (index) and tab `agent.mark_unread` acts on now: the noted row, else the visible tab, when
    /// its agent has a seen result and its connected core takes the request.
    pub(super) fn mark_target(&self, cx: &gpui::App) -> Option<(usize, String)> {
        let s = self.session.as_ref()?;
        let env = s.env().spec.id.as_str();
        let visible = s.active.as_deref().map(|tab| (env, tab));
        let listed = self.lists.model.read(cx).sessions();
        let found = mark_target(listed, self.lists.row.as_deref(), visible)?;
        let at = s.envs.iter().position(|e| e.spec.id == found.env)?;
        s.envs[at].marks_unread().then(|| (at, found.tab.clone()))
    }

    pub(super) fn mark_unread(&mut self, cx: &gpui::App) {
        if let Some((env, tab)) = self.mark_target(cx)
            && let Some(s) = self.session.as_mut()
        {
            s.envs[env].mark_unread(&tab);
        }
    }

    /// `session.goto`: every terminal of every environment the rail shows, by recency (AC-PAL-15).
    pub(super) fn open_go_to_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let all = self.sessions_now(cx);
        self.open_sessions(&by_recency(&all), window, cx);
    }

    fn open_sessions(&mut self, rows: &[&Session], window: &mut Window, cx: &mut Context<Self>) {
        let go_to = GoToSession::new(rows, self.clock.unix_ms());
        self.open_palette(Palette::open(Mode::GoToSession, go_to.items()), window, cx);
        self.lists.go_to = Some(go_to);
    }

    /// The session a Go to session row stands for, taken as the palette closes.
    pub(super) fn take_session(&mut self, key: &str) -> Option<Target> {
        let target = self.lists.go_to.as_ref()?.resolve(key).cloned();
        self.lists.go_to = None;
        target
    }

    /// Shows `target`: its environment (a stopped distro asks to start first, AC-PAL-18, and the jump is made once
    /// the started environment's lists arrive), worktree and tab, with the terminal focused (AC-PANEL-22).
    pub(super) fn open_session(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        self.rail_action(crate::vm::rail::RailAction::SelectEnv(target.env.clone()), window, cx);
        let state = self.session.as_ref().and_then(|s| s.rail_state(&target.env, cx));
        match state {
            Some(EnvState::Stopped) => {
                self.ask_to_start(window, cx);
                self.lists.jump.ask(target);
            }
            Some(EnvState::Starting) => self.lists.jump.wait(target),
            Some(EnvState::Connected) | None => self.show_session(&target, window, cx),
        }
    }

    /// The jump waiting for `env` is made once its tab and worktree are listed.
    pub(super) fn finish_jump(&mut self, env: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else { return };
        // The snapshot's lists are not the core's: only the connected environment's lists count.
        if env != s.selected || s.stale[env] {
            return;
        }
        let conn = s.env();
        let target = self
            .lists
            .jump
            .due(&conn.spec.id, |t| listed(t, &conn.terminals, conn.worktrees()));
        if let Some(target) = target {
            self.show_session(&target, window, cx);
        }
    }

    fn show_session(&mut self, target: &Target, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(worktree) = &target.worktree {
            self.open_worktree(worktree, window, cx);
        }
        self.select_tab(Some(target.tab.clone()), window, cx);
        self.refresh_tabs(window, cx);
        self.focus_terminal(window, cx);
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

pub(super) fn target_of(s: &Session) -> Target {
    Target {
        env: s.env.clone(),
        project: s.project.clone(),
        worktree: s.worktree.clone(),
        tab: s.tab.clone(),
    }
}
