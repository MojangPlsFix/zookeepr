//! The root without its window (M1.U23, D12): closing the window drops the window, its terminal views and every
//! window-bound subscription, and keeps the root, its connections and the event pump. Tray-only, events still
//! update the connections (terminals, projects, reconnects, quit-and-stop answers); `app.activate` and
//! `focus_requested` ask the app to show the window again ([`RootEvent::ShowWindow`]). A new window binds the same
//! root: no reconnect, no new `events.subscribe`, the previous selection.

use gpui::{AppContext as _, Context, Task, Window};

use super::batch::{Batch, Changes};
use super::focus::Focus;
use super::{
    CORE_STOP, Chrome, Inbox, Incoming, Mirrors, ProjectsEvent, RailAction, RootEvent, RootView, TabsEvent, Update,
    ViewInput, view_for,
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
                        let _ = this.update(cx, |root, cx| root.on_batch(batch, window, cx));
                    }
                });
            }
            // No window, or it closed before its close handler ran.
            if let Some(batch) = batch
                && this.update(cx, |root, cx| root.on_batch_headless(batch, cx)).is_err()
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
        window.focus(&self.focus, cx);
        let mut subs = vec![
            cx.observe_window_bounds(window, |this, window, cx| this.record_bounds(window, cx)),
            cx.on_focus_lost(window, Self::focus_shown),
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
                    this.hurry_servers(cx);
                }
                this.push_views(window, cx)
            }));
            // Minimized or hidden: the working glyph stops turning (AC-PERF-02).
            subs.push(cx.observe_window_visibility(window, |this, _, window, cx| this.sync_spinner(window, cx)));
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
    }

    /// The window is gone (AC-TRAY-01): its views, terminal mirrors and attach streams are released, `ui.json` is
    /// written, and every connection is told `app.view{visible:false,focused:false}`. The connections stay.
    pub fn detach_window(&mut self, cx: &mut Context<Self>) {
        self.release_every_status(cx);
        self.save(cx);
        self.window = None;
        self.os_title = None;
        self.window_subs.clear();
        self.palette = None;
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
        self.skills = None;
        self.passing = None;
        self.errors.close();
        self.drop_edit_modal();
        self.drop_server_dialog();
        self.drop_question();
        self.drop_update_card();
        self.leaving.clear();
        if let Some(s) = self.session.as_mut() {
            s.mirrors = Mirrors::default();
            // Their views went with the window: keys held there are dropped, and the terminals they wait for
            // show as plain new tabs.
            if s.active.as_deref().is_some_and(|a| s.pending.contains(a)) {
                s.active = None;
            }
            s.pending.clear();
            for conn in &mut s.envs {
                conn.detach_all();
            }
        }
        self.push_hidden_views();
        cx.notify();
    }

    /// The tray's "Quit and stop all terminals": the same confirmation as the palette's `core.stop`.
    pub fn confirm_quit_and_stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_action(CORE_STOP, window, cx);
    }

    /// `app.view{visible:false,focused:false}` on every connection.
    fn push_hidden_views(&mut self) {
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
                    self.apply_headless(env, update, cx);
                }
            }
        }
        self.keep_lists(&mut changes, cx);
        self.settle_questions(cx);
        self.settle_app_asks(cx);
        self.flush_deferred_toasts(false, cx);
    }

    /// Asks for the window, which is to show `focus`, unless only its tab gets a mark ([`RootView::heed`]).
    fn ask_window(&mut self, focus: Focus, cx: &mut Context<Self>) {
        if self.heed(&focus, false, cx) == Asked::Show {
            self.lists.focus_jump = Some(focus);
            cx.emit(RootEvent::ShowWindow);
        }
    }

    /// The changed lists without a window: the rail, which the toasts and the title count read, the tree and the
    /// snapshots follow.
    fn keep_lists(&mut self, changes: &mut Changes, cx: &mut Context<Self>) {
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
            self.apply_headless(env, update, cx);
        }
    }

    /// [`RootView::release_held_statuses`] of every environment, before a save that is to hold the newest ones.
    pub(super) fn release_every_status(&mut self, cx: &mut Context<Self>) {
        for env in 0..self.session.as_ref().map_or(0, |s| s.envs.len()) {
            self.release_held_statuses(env, cx);
        }
    }

    /// One update while tray-only. What only a window shows (phase, tabs, streams) is rebuilt when one is bound.
    pub(super) fn apply_headless(&mut self, env: usize, update: Update, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let selected = env == s.selected;
        match update {
            Update::Subscribed => {
                if selected {
                    *s.tab_wire.borrow_mut() = s.envs[env].wire().cloned();
                }
                let grid = s.attach_grid(self.font, self.ui.zoom_state().terminal);
                s.envs[env].resync(grid);
                self.push_hidden_views();
                self.send_app_errors(Some(env));
                self.read_setup(env);
                self.refresh_rail(cx);
            }
            Update::Setup { call, result, void } => self.setup_answered(env, &call, &result, void, cx),
            // A login start has shown no window yet (AC-NOTIF-08).
            Update::Terminals | Update::Projects => {
                let mut changes = Changes::default();
                changes.note(env, update);
                self.keep_lists(&mut changes, cx);
            }
            // Nothing paints a glyph: the held status shows at once.
            Update::StatusDue(_) => self.release_held_statuses(env, cx),
            Update::Lost { .. } => {
                if selected {
                    *s.tab_wire.borrow_mut() = None;
                }
                // A distro that stopped is not booted again here either (D37).
                if s.quit.is_none() {
                    self.after_loss(env, cx);
                }
                self.save(cx);
                self.refresh_rail(cx);
            }
            // The tray menu shows the selected environment's limits, as the rail does.
            Update::Usage if selected => self.refresh_rail(cx),
            // It tells how many sessions wait for the user's answer.
            Update::Versions => self.refresh_tray(&self.sessions_now(cx), cx),
            Update::Stopped(result) => self.record_stop(env, result, cx),
            // What it names is shown once the window it asks for is bound.
            Update::Activate(target) => self.ask_window(Focus::activate(env, target), cx),
            Update::FocusRequested(target) => self.ask_window(Focus::requested(env, target), cx),
            Update::Asked(asked) => self.app_asked(env, asked, None, cx),
            Update::Errors(errors) => self.env_errors(env, errors, cx),
            Update::ErrorsCleared => self.clear_app_errors(cx),
            // Tray-only nothing is watched: every toast the vm allows is raised (AC-NOTIF-08).
            update @ (Update::Notify(_) | Update::Attention(_)) => self.raise_toast(env, &update, false, cx),
            _ => {}
        }
    }
}
