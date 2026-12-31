//! The root without its window (M1.U23, D12): closing the window drops the window, its terminal views and every
//! window-bound subscription, and keeps the root, its connections and the event pump. Tray-only, events still
//! update the connections (terminals, projects, reconnects, the answers to a stop); `app.activate` and
//! `focus_requested` ask the app to show the window again ([`RootEvent::ShowWindow`]). A new window binds the same
//! root: no reconnect, no new `events.subscribe`, the previous selection.

use crate::ui::press::Composed;
use gpui::{AppContext as _, Context, Task, Window};

use zookeepr_proto::msg::FocusOutcome;

use super::batch::{Batch, Changes};
use super::focus::Focus;
use super::front::ByItself as _;
use super::{
    Chrome, Inbox, Incoming, Mirrors, ProjectsEvent, RailAction, RootEvent, RootView, TabsEvent, ViewInput, view_for,
};
use crate::ui::press::released;
use crate::ui::terminal_view::yield_now;
use crate::vm::trust::Asked;

/// The strip's chrome before any window exists; the first bound window replaces it.
pub(super) const DETACHED_CHROME: Chrome = if cfg!(windows) {
    Chrome::Windows
} else {
    Chrome::LinuxServer
};

/// The event pump: every batch goes to the window when one is bound, else to the tray-only handler. It lives as
/// long as the root's session, independent of any window.
pub(super) fn pump(inbox: Inbox, cx: &mut Context<RootView>) -> Task<()> {
    cx.spawn(async move |this, cx| {
        loop {
            let batch = inbox.next().await;
            released(cx).await;
            let Ok(window) = this.read_with(cx, |root, _| root.window) else {
                break;
            };
            let mut batch = Some(batch);
            if let Some(handle) = window {
                let _ = cx.update_window(handle, |_, window, cx| {
                    if let Some(batch) = batch.take() {
                        let _ = this.by_itself(cx, |root, cx| root.on_batch(batch, window, cx));
                    }
                });
            }
            // No window, or it closed before its close handler ran.
            if let Some(batch) = batch
                && this
                    .by_itself(cx, |root, cx| root.on_batch_headless(batch, cx))
                    .is_err()
            {
                break;
            }
            // Under a flood the next batch is there already: input and painting come first.
            yield_now().await;
        }
    })
}

impl RootView {
    /// Whether a window shows the root.
    pub fn has_window(&self) -> bool {
        self.window.is_some()
    }

    /// Binds the root to `window`: focus, bounds, and the window-scoped subscriptions of the panel, strip and
    /// rail. Replaces any earlier binding.
    pub(super) fn bind_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window = Some(window.window_handle());
        self.os_title = None;
        self.focus_opened(&self.focus, window, cx);
        let mut subs = vec![
            cx.observe_window_bounds(window, |this, window, cx| this.record_bounds(window, cx)),
            cx.on_focus_lost(window, Self::focus_shown),
            cx.observe_global_in::<Composed>(window, |this, window, cx| this.note_composed(window, cx)),
            cx.subscribe_in(&self.projects, window, |this, _, event: &ProjectsEvent, window, cx| {
                this.tree_event(event, window, cx)
            }),
            cx.observe_in(&cx.entity(), window, |this, _, window, cx| {
                this.follow_cover(window, cx)
            }),
        ];
        if let Some(s) = &self.session {
            subs.push(
                cx.subscribe_in(&s.tabs, window, |this, _, event: &TabsEvent, window, cx| {
                    this.tabs_event(event.clone(), window, cx)
                }),
            );
            subs.push(
                cx.subscribe_in(&s.rail, window, |this, _, action: &RailAction, window, cx| {
                    this.rail_action(action.clone(), window, cx)
                }),
            );
            subs.push(cx.observe_window_activation(window, |this, window, cx| {
                // The focus trace `just perf-budget` reads: the unfocused-window idle rows (AC-BUD-03) hold only
                // while the last record says `active=false`.
                tracing::info!(target: "zookeepr::perf", active = window.is_window_active(), "window activation");
                if window.is_window_active() {
                    this.came(cx);
                    this.hurry_servers(cx);
                    this.find_running(cx);
                }
                this.push_views(window, cx)
            }));
            // Minimized or hidden: the working glyph stops turning (AC-PERF-02).
            subs.push(cx.observe_window_visibility(window, |this, _, window, cx| {
                this.sync_spinner(window, cx);
                this.sync_files(window, cx);
            }));
            subs.push(self.files_subscription(window, cx));
        }
        subs.extend(self.lists_subscriptions(window, cx));
        self.window_subs = subs;
        if self.session.is_some() {
            self.refresh_phase(window, cx);
        }
    }

    /// Shows the root in a new `window` (tray Open, `app.activate`, the first window of a tray-only start): the
    /// previous tab is attached again and painted by its new mirror.
    pub fn attach_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.record_bounds(window, cx);
        self.bind_window(window, cx);
        let Some(s) = self.session.as_ref() else { return };
        let active = s.active.clone();
        self.select_tab(active, window, cx);
        self.refresh_tabs(window, cx);
        if let Some(focus) = self.lists.focus_jump.take() {
            self.show_focus(focus, window, cx);
        }
        self.push_views(window, cx);
        self.finish_errand(window, cx);
        self.open_waiting(window, cx);
        if let Some((env, told)) = self.files.hub.update(cx, |hub, _| hub.open()) {
            self.files_refused(&env, &told, cx);
        }
    }

    /// The window is gone (AC-TRAY-01): its views, terminal mirrors and attach streams are released, `ui.json` is
    /// written, and every connection is told `app.view{visible:false,focused:false}`. The connections stay.
    pub fn detach_window(&mut self, cx: &mut Context<Self>) {
        self.release_every_status(cx);
        self.save(cx);
        self.window = None;
        self.os_title = None;
        self.refresh_taskbar(None, cx);
        self.window_subs.clear();
        self.palette = None;
        self.drop_menu(cx);
        self.chooser = None;
        self.start_prompt = None;
        self.search = None;
        self.lists.jump.cancel();
        // With the window its question about a stop closes, so the app stays.
        if self.asks_unstopped(cx) {
            self.stay_open(cx);
        }
        self.dialog = None;
        self.take_settings(cx);
        self.hide_files(cx);
        self.skills = None;
        self.passing = None;
        self.errors.close();
        self.drop_usage(cx);
        self.drop_edit_modal();
        self.drop_server_dialog();
        self.drop_question();
        self.drop_update_card();
        self.leaving.clear();
        self.tell_keys_lost(None, cx);
        if let Some(s) = self.session.as_mut() {
            s.mirrors = Mirrors::default();
            // Their views went with the window: keys held there are dropped, and the terminals they wait for
            // show as plain new tabs.
            if s.active.as_deref().is_some_and(|a| s.pending.contains(a)) {
                s.active = None;
            }
            s.pending.clear();
            for conn in &mut s.envs {
                conn.detach_all(|_| false);
            }
        }
        self.look(None, None, cx);
        self.push_hidden_views();
        cx.notify();
    }

    /// `app.view{visible:false,focused:false}` on every connection.
    pub(super) fn push_hidden_views(&mut self) {
        let Some(s) = self.session.as_mut() else { return };
        let input = ViewInput {
            shown: false,
            ..ViewInput::default()
        };
        for conn in &mut s.envs {
            let view = view_for(&conn.spec.id, &input);
            conn.push_view(view);
        }
    }

    fn on_batch_headless(&mut self, batch: Vec<Incoming>, cx: &mut Context<Self>) {
        let now = (self.now_ms(cx), self.clock.unix_ms());
        let mut changes = Changes::default();
        let mut batch = Batch::new(batch);
        loop {
            let Some(s) = self.session.as_mut() else { return };
            let Some((env, updates)) = batch.next(s, now, &mut changes) else {
                break;
            };
            for update in updates {
                if let Some(update) = changes.note(env, update) {
                    self.keep_lists(&mut changes, cx);
                    self.apply(env, update, None, cx);
                }
            }
        }
        self.keep_lists(&mut changes, cx);
        self.settle_questions(cx);
        self.settle_app_asks(cx);
        self.tell_who_asks(false, cx);
        self.withdraw_toasts(false, cx);
    }

    /// The window shows `focus`. Without one it is asked for, unless only the tab gets a mark ([`RootView::heed`]).
    pub(super) fn focus_asked(
        &mut self,
        focus: Focus,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> FocusOutcome {
        if let Some(window) = window {
            let conn = self.session.as_ref().and_then(|s| s.envs.get(focus.env()));
            let Some(id) = conn.map(|conn| conn.spec.id.clone()) else {
                return FocusOutcome::Marked;
            };
            let focus_env = focus.env();
            let come = move |this: &mut Self, front: bool, window: &mut Window, cx: &mut Context<Self>| {
                // The others may have moved up meanwhile.
                let Some(focus) = this.env_index(&id).map(|env| focus.at(env)) else {
                    return;
                };
                if front {
                    this.activate(focus, window, cx);
                } else {
                    this.sign(&focus, cx);
                    this.refresh_tabs(window, cx);
                }
            };
            self.front.came_as = None;
            if self.may_bring(focus_env, window, cx) {
                self.bring(Box::new(come), window, cx);
            } else {
                come(self, false, window, cx);
            }
            return match self.front.came_as {
                _ if self.front.is_waiting() => FocusOutcome::Waits,
                Some(Asked::Show) => FocusOutcome::Shown,
                _ => FocusOutcome::Marked,
            };
        }
        if self.heed(&focus, false, cx) != Asked::Show {
            return FocusOutcome::Marked;
        }
        self.lists.focus_jump = Some(focus);
        cx.emit(RootEvent::ShowWindow);
        FocusOutcome::Shown
    }

    /// The changed lists without a window: the rail, which the toasts and the title count read, the tree and the
    /// snapshots follow.
    pub(super) fn keep_lists(&mut self, changes: &mut Changes, cx: &mut Context<Self>) {
        for (env, change) in changes.take_lists() {
            self.lists_changed(env, change, cx);
            if change.projects && self.session.as_ref().is_some_and(|s| s.selected == env) {
                self.feed_tree(env, cx);
            }
        }
    }

    /// Every status environment `env` holds shows now: no window paints the glyphs (tray-only, or it is about to go), so
    /// none is paced.
    pub(super) fn release_held_statuses(&mut self, env: usize, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        let released = self
            .session
            .as_mut()
            .and_then(|s| s.envs.get_mut(env))
            .map(|conn| conn.release_all_statuses(now));
        for update in released.into_iter().flatten() {
            self.apply(env, update, None, cx);
        }
    }

    /// [`RootView::release_held_statuses`] of every environment, before a save that is to hold the newest ones.
    pub(super) fn release_every_status(&mut self, cx: &mut Context<Self>) {
        for env in 0..self.session.as_ref().map_or(0, |s| s.envs.len()) {
            self.release_held_statuses(env, cx);
        }
    }
}
