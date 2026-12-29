//! What an update of a core does ([`RootView::apply`]), with and without a window. Every kind stands there by name, so one
//! that is new does not compile until it is decided what it does in the tray.

use gpui::{ClipboardItem, Context, Window};

use super::batch::Changes;
use super::focus::Focus;
use super::{RootView, Update};
use crate::ui::pictures::Ask;
use crate::ui::window::AppConfig;
use crate::vm::close::restart_refused;
use crate::vm::trust::is_server;

impl RootView {
    /// Applies `update` of environment `env`; `window` is `None` while the app is in the tray only.
    pub(super) fn apply(&mut self, env: usize, update: Update, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else { return };
        let selected = env == s.selected;
        match update {
            Update::Setup { call, result, void } => self.setup_answered(env, &call, &result, void, cx),
            Update::QuitChecked => self.quit_checked(env, cx),
            Update::Stopped(result) => self.record_stop(env, result, cx),
            Update::Asked(asked) => self.app_asked(env, asked, window, cx),
            Update::Errors(errors) => self.env_errors(env, errors, cx),
            Update::ErrorsCleared => self.clear_app_errors(cx),
            // The tray tells how many sessions wait for the user's answer.
            Update::Versions => {
                self.versions_changed(env, cx);
                self.refresh_tray(&self.sessions_now(cx), cx);
            }
            // With no notice: a program that copies does so all the time.
            Update::Clipboard(text) => {
                if AppConfig::get(cx).config().terminal.takes_clipboard(&text) && !self.servers.holds_clipboard() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }
            // OS notifications (M3.U9); the attention badges follow the status records instead. Tray-only nothing is
            // watched: every toast the vm allows is raised (AC-NOTIF-08).
            update @ (Update::Notify(_) | Update::Attention(_) | Update::CommandEnded(_)) => {
                let focused = window.is_some_and(|window| window.is_window_active());
                self.raise_toast(env, &update, focused, cx);
            }
            Update::Output(terminal) => self.tab_output(&terminal, window, cx),
            Update::Subscribed => self.subscribed(env, window, cx),
            Update::Lost { freed } => self.link_lost(env, &freed, window, cx),
            Update::Picture { key, part } => {
                if let Some(s) = self.session.as_ref() {
                    s.mirrors.picture(env, key, part.as_ref(), cx);
                }
            }
            Update::Located { terminal, names, file } => self.located(&terminal, names, file, cx),
            Update::Comments(worktree) => self.comments_changed(env, &worktree, cx),
            // The sidebar asks with a window; it asks again when one is shown.
            Update::Files { ask, result } => self.files_answered(env, ask, result, cx),
            // An upload goes on and ends without a window too.
            Update::PartPut { terminal, result } => self.part_put(env, &terminal, result, cx),
            Update::Terminals | Update::Projects => {
                self.drop_orphan_sends(cx);
                let mut changes = Changes::default();
                changes.note(env, update);
                match window {
                    Some(window) => self.show_lists(&mut changes, window, cx),
                    None => self.keep_lists(&mut changes, cx),
                }
            }
            // Without a window nothing paints a glyph: the held status shows at once.
            Update::StatusDue(due) => match window {
                Some(_) => self.arm_status_release(env, due, cx),
                None => self.release_held_statuses(env, cx),
            },
            Update::Usage => match window {
                Some(window) => self.usage_changed(env, window, cx),
                // The tray menu shows the selected environment's limits, as the rail does.
                None if selected => self.refresh_rail(cx),
                None => {}
            },
            // What it names is shown once the window it asks for is bound.
            Update::Activate(target) => {
                let focus = Focus::activate(env, target);
                // The user started the app again; a server only says so.
                if self.session.as_ref().is_some_and(|s| is_server(&s.envs[env].spec.id)) {
                    self.focus_asked(focus, window, cx);
                } else {
                    self.started_again(focus, window, cx);
                }
            }
            Update::FocusRequested(target) => {
                self.focus_asked(Focus::requested(env, target), window, cx);
            }
            update @ (Update::WorktreeCreated { .. }
            | Update::WorktreeCreateFailed { .. }
            | Update::WorktreeRemoved { .. }
            | Update::WorktreeRemoveFailed { .. }
            | Update::ProjectRemoveFailed { .. }
            | Update::OffList { .. }
            | Update::UndoFailed { .. }
            | Update::RemovalChecked(_)
            | Update::WorktreeShown(_)
            | Update::WorktreeHideFailed { .. }) => self.flow_update(env, update, window, cx),
            Update::CloneFailed(failed) => self.clone_failed(env, failed, window, cx),
            // The bar follows from them; the root is drawn after every update.
            Update::Clones => {}
            // The phase, the strip, the streams and what a dialog or the palette asked for: they went with the window, and
            // a new one builds them again.
            update @ (Update::Phase
            | Update::Harnesses
            | Update::Relaunched(_)
            | Update::TerminalCreated { .. }
            | Update::TerminalNewFailed { .. }
            | Update::ProjectAdded(_)
            | Update::ProjectNotice(_)
            | Update::ProjectAddFailed { .. }
            | Update::Branches { .. }
            | Update::BranchesFailed { .. }
            | Update::ClonePlanned { .. }
            | Update::Completed { .. }
            | Update::Attached { .. }
            | Update::Stream { .. }
            | Update::Closed { .. }
            | Update::CloseChecked(_)
            | Update::OthersChecked(_)
            | Update::Peeked(_)
            | Update::CloseRefused(_)
            | Update::RestartRefused(..)
            | Update::Refused(_)
            | Update::ClosedTabs(_)
            | Update::FilePut { .. }) => {
                if let Some(window) = window {
                    self.apply_shown(env, update, window, cx);
                }
            }
        }
    }

    /// Environment `env` is subscribed on a new link.
    fn subscribed(&mut self, env: usize, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.send_app_errors(Some(env));
        let Some(s) = self.session.as_mut() else { return };
        let selected = env == s.selected;
        if selected {
            *s.tab_wire.borrow_mut() = s.envs[env].wire().cloned();
        }
        let grid = s.attach_grid(self.font, self.ui.zoom_state().terminal);
        let freed = s.envs[env].resync(grid);
        s.mirrors.drop_ids(&freed);
        let Some(window) = window else {
            self.push_hidden_views();
            self.read_setup(env);
            self.refresh_rail(cx);
            return;
        };
        // The visible tab's stream may have ended with the old core (a `core restart` closes it before the
        // link goes): its plan forgot it, so the resync attached nothing. It attaches again here; waiting for
        // its `Relaunched` misses it when that arrives before the new link.
        let lost = s
            .active
            .clone()
            .filter(|a| selected && !s.pending.contains(a) && !s.envs[env].plan.is_attached(a))
            .filter(|a| !s.envs[env].is_taken(a));
        if lost.is_some() {
            self.show_tab(lost, window, cx);
        }
        self.push_views(window, cx);
        self.read_setup(env);
        self.follow_adding(env, false, window, cx);
    }

    /// Environment `env`'s link ended; the mirrors of the hidden tabs `freed` go.
    fn link_lost(&mut self, env: usize, freed: &[String], mut window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.sending_lost(env, cx);
        let Some(s) = self.session.as_mut() else { return };
        let id = s.envs[env].spec.id.clone();
        self.files.hub.update(cx, |hub, cx| hub.lost(&id, cx));
        let Some(s) = self.session.as_mut() else { return };
        s.mirrors.drop_ids(freed);
        s.mirrors.pictures_lost(env, cx);
        // The mirrors are the selected environment's tabs.
        if env == s.selected {
            s.mirrors.lost_all(cx);
            *s.tab_wire.borrow_mut() = None;
        }
        // Stored are the newest statuses, not those the glyphs were still to change from.
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else { return };
        for update in s.envs[env].release_all_statuses(now) {
            self.apply(env, update, window.as_deref_mut(), cx);
        }
        self.save(cx);
        let Some(s) = self.session.as_mut() else { return };
        // No answer comes for the lost link's `terminal.new`: its pending tabs and their keys go.
        let lost = s.pending.take_env(env);
        // Before another attempt takes the reason away.
        if let Some(window) = window.as_deref_mut() {
            self.follow_adding(env, true, window, cx);
        }
        let Some(s) = self.session.as_mut() else { return };
        // A stopped core is not restarted while the app quits.
        if s.quit.is_none() {
            self.after_loss(env, cx);
        }
        match window {
            Some(window) if !lost.is_empty() => self.drop_pending(lost, window, cx),
            Some(_) => {}
            // With a window the phase brings it.
            None => self.refresh_rail(cx),
        }
        self.flows_lost();
    }

    /// A terminal shows a picture that is not here yet.
    pub(super) fn ask_picture(&mut self, ask: &Ask, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let conn = s.envs.get_mut(ask.env);
        if !conn.is_some_and(|conn| conn.ask_picture(&ask.terminal, ask.key, ask.from)) {
            s.mirrors.picture(ask.env, ask.key, None, cx);
        }
    }

    /// [`RootView::apply`] of what only a window shows.
    fn apply_shown(&mut self, env: usize, update: Update, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let selected = env == s.selected;
        match update {
            Update::Phase => {
                if selected && !s.envs[env].state.accepts_input() {
                    self.dismiss_unreachable_dialog(window, cx);
                }
                self.refresh_phase(window, cx);
                self.follow_adding(env, false, window, cx);
            }
            Update::Harnesses => {
                if selected {
                    self.refresh_tabs(window, cx);
                    self.refresh_chooser(cx);
                }
            }
            Update::Relaunched(terminal) => {
                let now = self.now_ms(cx);
                if let Some(s) = self.session.as_mut() {
                    s.unseen.started(&terminal, now);
                }
                let Some(s) = self.session.as_mut() else { return };
                // The visible tab's program started again (an early-exit retry, a resume): its stream ended with
                // the old one, so it attaches again (a hidden one attaches when it is next shown).
                if selected
                    && s.active.as_deref() == Some(terminal.as_str())
                    && !s.envs[env].plan.is_attached(&terminal)
                    && !s.envs[env].is_taken(&terminal)
                {
                    self.show_tab(Some(terminal), window, cx);
                }
            }
            Update::TerminalCreated { request, terminal } => {
                // The pending tab becomes the terminal's: its view, focus and held keys stay.
                let mut reopened = None;
                if let Some(pending) = s.pending.take(env, request) {
                    // Start fresh: the failed tab it replaces goes now that the new agent exists.
                    if let Some(old) = pending.replaces.as_deref()
                        && s.envs[env].terminals.iter().any(|t| t.id.as_str() == old && !t.running)
                    {
                        s.envs[env].close_terminal(old);
                    }
                    s.mirrors.rename(&pending.key, &terminal);
                    self.files.spots.borrow_mut().became(&pending.key, &terminal);
                    if let Some(beside) = s.pending.became(&pending.key, &terminal, pending.beside) {
                        s.envs[env].place_beside(&terminal, &beside);
                    }
                    let looking = s.active.as_deref() == Some(pending.key.as_str());
                    if looking {
                        s.active = Some(terminal.clone());
                    }
                    reopened = pending.reopen.then_some(looking);
                }
                // A reopened tab may belong to another worktree: that one shows, unless the user has moved on.
                if let Some(looking) = reopened {
                    if looking
                        && selected
                        && let Ok(id) = terminal.parse()
                    {
                        self.show_focus(Focus::tab(env, id), window, cx);
                    }
                    self.refresh_tabs(window, cx);
                } else if selected {
                    self.show_tab(Some(terminal), window, cx);
                    self.refresh_tabs(window, cx);
                }
            }
            Update::TerminalNewFailed { request, message } => {
                if let Some(pending) = s.pending.take(env, request) {
                    // The notice belongs to the selected environment (cleared when another is selected).
                    if selected {
                        self.notice = Some(match pending.reopen {
                            true => crate::vm::closed_tabs::refused(&message),
                            false => crate::vm::remove::spawn_failed(pending.agent, &message),
                        });
                    }
                    self.drop_pending(vec![pending], window, cx);
                }
            }
            Update::ClosedTabs(tabs) => {
                if selected {
                    self.show_closed(&tabs, window, cx);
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
            Update::ClonePlanned { question, answer } => self.clone_planned(&question, answer, window, cx),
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
            Update::Closed { terminal, .. } => {
                s.mirrors.detached(&terminal);
                if s.envs[env].is_taken(&terminal) {
                    // The user sees it no more.
                    self.push_views(window, cx);
                }
            }
            Update::CloseChecked(id) => {
                if selected {
                    self.decide_close(&id, window, cx);
                }
            }
            Update::OthersChecked(kept) => {
                if selected {
                    self.decide_close_others(&kept, window, cx);
                }
            }
            Update::Peeked(peek) => {
                if let Some(s) = &self.session {
                    s.tabs.update(cx, |tabs, cx| tabs.set_peek(peek, cx));
                }
            }
            Update::CloseRefused(id) => {
                if selected {
                    self.ask_refused_close(&id, window, cx);
                }
            }
            Update::RestartRefused(id, why) => {
                if selected && let Some(dialog) = self.judge_close(&id, |tab| restart_refused(tab, &why), cx) {
                    self.open_dialog(dialog, window, cx);
                }
            }
            Update::Refused(notice) => {
                if selected {
                    self.notice = Some(notice);
                    cx.notify();
                }
            }
            Update::FilePut { terminal, result } => self.file_put(&terminal, result, cx),
            _ => {}
        }
    }
}
