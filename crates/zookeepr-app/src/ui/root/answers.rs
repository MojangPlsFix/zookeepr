//! What an answer of a core comes to once the user may be elsewhere: at another environment, or without a window. One rule for
//! all of them. What he asked for happens where he asked for it, whatever shows now. What would need his word first does not
//! happen, and he reads why. Every end he waited for is told, with the name of its environment while another one shows. Only
//! what comes to the front comes where he is: elsewhere it is what shows when he goes there.

use gpui::{Context, Window};
use zookeepr_proto::model::Worktree;

use super::{RootEvent, RootView};
use crate::vm::close::{Action, Dialog, QuitStop, TabClose, close_refused, restart_refused, tab_close};
use crate::vm::close_others::{Beside, close_others};
use crate::vm::conn_state::not_connected;
use crate::vm::notice::{Notice, NoticeKind, could_not};
use crate::vm::projects::tab_worktree;
use crate::vm::tabs::PAGE;

const CLOSE_TAB: &str = "close the tab";
const CLOSE_OTHERS: &str = "close the other tabs";
const KEYS_LOST: &str = "What you typed into the new tab was not sent.";

impl RootView {
    /// Whether environment `env` is the selected one.
    pub(super) fn is_at(&self, env: usize) -> bool {
        self.session.as_ref().is_some_and(|s| s.selected == env)
    }

    /// `notice` about environment `env`; without a window the next one shows it.
    pub(super) fn tell_of(&mut self, env: usize, notice: Notice, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else { return };
        let here = s.selected == env;
        let name = &s.envs[env].spec.name;
        self.notice = Some(if here { notice } else { notice.from_elsewhere(name) });
        cx.notify();
    }

    /// What the user asked environment `env` for went out, or not: then he reads why.
    pub(super) fn tell_unsent(&mut self, env: usize, sent: bool, what: &str, cx: &mut Context<Self>) {
        if !sent && let Some(s) = &self.session {
            let why = not_connected(&s.envs[env].spec.name);
            self.tell_of(env, could_not(what, &why), cx);
        }
    }

    /// Asks `dialog` about something of environment `env`. Where the user cannot be asked, or has something open that he may
    /// type in, nothing happens, and the notice that
    /// `untold` makes of the reason says so.
    pub(super) fn ask_at(
        &mut self,
        env: usize,
        dialog: Dialog,
        untold: impl FnOnce(&str) -> Notice,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        match window {
            Some(window) if self.is_at(env) && !self.has_his(window, cx) => self.open_dialog(dialog, window, cx),
            _ => self.tell_of(env, untold(dialog.why()), cx),
        }
    }

    fn step_at(
        &mut self,
        env: usize,
        step: TabClose,
        what: &str,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        match step {
            TabClose::Now(action) => {
                let id = self.session.as_ref().map(|s| s.envs[env].spec.id.clone());
                if let Some(id) = id {
                    self.perform(action, &id, window.as_deref_mut(), cx);
                }
            }
            TabClose::Confirm(dialog) => self.ask_at(env, dialog, |why| could_not(what, why), window, cx),
        }
    }

    /// Closes tab `id` of environment `env` at once, or asks first when it runs something that closing would stop.
    pub(super) fn decide_close(&mut self, env: usize, id: &str, window: Option<&mut Window>, cx: &mut Context<Self>) {
        if let Some(step) = self.judge_close(env, id, tab_close) {
            self.step_at(env, step, CLOSE_TAB, window, cx);
        }
    }

    /// The core said what runs in the tabs: those of `beside` that are still there and not pinned by now close, or one question
    /// about them opens. Nothing does when the one that was to stay is gone.
    pub(super) fn decide_close_others(
        &mut self,
        env: usize,
        beside: &Beside,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let Some(conn) = self.session.as_ref().map(|s| &s.envs[env]) else {
            return;
        };
        let find = |id: &str| conn.terminals.iter().find(|t| t.id.as_str() == id);
        if beside.kept != PAGE && find(&beside.kept).is_none() {
            return;
        }
        let left = |id: &&String| find(id.as_str()).is_some_and(|t| !t.pinned);
        let ids: Vec<&String> = beside.tabs.iter().filter(left).collect();
        if let Some(step) = self.with_tab_facts(env, &ids, |facts| close_others(beside, facts)) {
            self.step_at(env, step, CLOSE_OTHERS, window, cx);
        }
    }

    /// The core kept tab `id` of environment `env` (its agent is busy): ask.
    pub(super) fn ask_refused_close(
        &mut self,
        env: usize,
        id: &str,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if let Some(dialog) = self.judge_close(env, id, close_refused) {
            self.ask_at(env, dialog, |why| could_not(CLOSE_TAB, why), window, cx);
        }
    }

    /// The core left the agent of tab `id` running, because `why`: ask.
    pub(super) fn ask_refused_restart(
        &mut self,
        env: usize,
        id: &str,
        why: &str,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if let Some(dialog) = self.judge_close(env, id, |tab| restart_refused(tab, why)) {
            self.ask_at(env, dialog, |why| could_not("restart the agent", why), window, cx);
        }
    }

    /// A decided (or confirmed) destructive action on environment `env`'s core.
    pub(super) fn perform(&mut self, action: Action, env: &str, window: Option<&mut Window>, cx: &mut Context<Self>) {
        if matches!(
            action,
            Action::RemoveWorktree(_) | Action::RemoveProject { .. } | Action::HideWorktree(_)
        ) {
            self.send_removal(action, env, cx);
            return;
        }
        if let Action::CloseOthers(all) = action {
            self.close_all_but(all, env, window, cx);
            return;
        }
        let Some(s) = self.session.as_mut() else { return };
        match action {
            Action::CloseTab { id, force } => {
                if let Some(at) = s.envs.iter().position(|e| e.spec.id == env) {
                    let conn = &mut s.envs[at];
                    let sent = if force {
                        conn.close_terminal(&id)
                    } else {
                        conn.try_close(&id)
                    };
                    self.tell_unsent(at, sent, CLOSE_TAB, cx);
                }
            }
            Action::RestartAgent { id } => {
                if let Some(at) = s.envs.iter().position(|e| e.spec.id == env) {
                    let sent = s.envs[at].restart_agent(&id, true);
                    self.tell_unsent(at, sent, "restart the agent", cx);
                }
            }
            Action::Quit => self.stop_and_exit(cx),
            Action::RestartHere => {
                if let Some(conn) = s.envs.iter_mut().find(|e| e.spec.id == env) {
                    conn.restart_here();
                }
            }
            Action::Leave => {
                // What did not stop is left alone, and nothing that did is started again.
                s.quit = Some(QuitStop::start(&[], |_| true));
                cx.emit(RootEvent::Exit);
            }
            Action::StayOpen => self.stay_open(cx),
            Action::Paste { terminal, text } => {
                if let Some(view) = s.mirrors.view(&terminal) {
                    view.update(cx, |v, cx| v.paste_confirmed(text, cx));
                }
            }
            Action::RemoveWorktree(_)
            | Action::RemoveProject { .. }
            | Action::HideWorktree(_)
            | Action::CloseOthers(_)
            | Action::RemoveServer { .. }
            | Action::RemoveDistro { .. }
            | Action::SetUp { .. }
            | Action::Agents(_)
            | Action::UpdateFirst { .. } => {}
        }
    }

    /// `worktree` is what shows of environment `env` once the user goes there.
    pub(super) fn shows_next(&mut self, env: usize, worktree: &Worktree, cx: &mut Context<Self>) {
        let Some(s) = &self.session else { return };
        let id = s.envs[env].spec.id.clone();
        self.ui
            .record_worktree(&id, worktree.project.as_str(), worktree.id.as_str());
        self.changed(cx);
    }

    /// Tab `tab`, which he opened in environment `env`, is the one that shows of its worktree once he goes there.
    pub(super) fn tab_shows_next(&mut self, env: usize, tab: &str, cx: &mut Context<Self>) {
        let Some(conn) = self.session.as_ref().map(|s| &s.envs[env]) else {
            return;
        };
        let Some(info) = conn.terminals.iter().find(|t| t.id.as_str() == tab) else {
            return;
        };
        let path = tab_worktree(&info.worktree, &info.cwd);
        if let Some(worktree) = conn.worktrees().iter().find(|w| w.path.as_str() == path) {
            self.ui.record_tab(&conn.spec.id, worktree.id.as_str(), tab);
            self.changed(cx);
        }
    }

    /// The keys that wait to go into a tab of environment `env`, or of any, go nowhere: he reads that they were not used.
    pub(super) fn tell_keys_lost(&mut self, env: Option<usize>, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else { return };
        // A program that ended takes no keys: what he presses there was for nobody.
        let ended = |of: usize, tab: &str| s.envs[of].terminals.iter().any(|t| t.id.as_str() == tab && !t.running);
        let lost = s
            .mirrors
            .all_waiting(cx)
            .find(|(of, tab)| env.is_none_or(|env| env == *of) && !ended(*of, tab))
            .map(|(of, _)| of);
        if let Some(of) = lost {
            self.tell_of(of, Notice::new(NoticeKind::Info, KEYS_LOST.to_owned()), cx);
        }
    }

    /// The core added project `id` to environment `env`: it is opened there, else he reads that it is.
    pub(super) fn project_added(&mut self, env: usize, id: &str, window: Option<&Window>, cx: &mut Context<Self>) {
        if self.is_at(env) && window.is_some_and(|window| !self.has_his(window, cx)) {
            self.feed_tree(env, cx);
            self.projects.update(cx, |p, cx| p.select_project(id, cx));
            return;
        }
        let projects = self.session.as_ref().map_or(&[][..], |s| s.envs[env].projects());
        if let Some(view) = projects.iter().find(|p| p.project.id.as_str() == id) {
            let name = view.project.alias.as_ref().unwrap_or(&view.project.name);
            let notice = Notice::new(NoticeKind::Done, format!("{name} was added"));
            self.tell_of(env, notice, cx);
        }
    }

    /// Whether a step opens again that a core refused: not over what is his, nor while he writes in a terminal or reads a page.
    pub(super) fn may_step(&self, window: &Window, cx: &gpui::App) -> bool {
        !self.typed_since && !self.has_his(window, cx) && self.overlay_focus(cx).is_none()
    }

    /// Environment `env` refused to add `path`: the step opens again with why under its field, where the user is still at it.
    /// Else a notice says so.
    pub(super) fn add_refused(
        &mut self,
        env: usize,
        path: &str,
        message: &str,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        match window {
            Some(window) if self.is_at(env) && self.may_step(window, cx) => {
                self.add_project_failed(path, message, window, cx);
            }
            _ => self.tell_of(env, could_not(&format!("add {path}"), message), cx),
        }
    }
}
