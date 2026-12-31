//! The worktree and project flows (M2.U3; D35; PLAN §Create flow, §Remove flow): the end of a `worktree.create`
//! (the new worktree becomes current with one focused shell tab), `Remove worktree…` / `Remove project…` (palette,
//! tree `Delete`) behind their confirmation dialogs, the core's guards and results in the notice bar
//! (`term.notice`), and `worktree.reveal`. The decisions are `vm/remove.rs`'s.

use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, Window, div};
use zookeepr_proto::model::Worktree;
use zookeepr_proto::workspace::TakenOff;

use super::bar::{bar, bar_action, bar_text, sign};
use super::status::{tab_close_status, tab_harness};
use super::{PROJECT_REMOVE, RootView, WORKTREE_REMOVE, paste};
use crate::conn::env::Update;
use crate::vm::conn_state::not_connected;

use crate::ui::{test_ids::ui_id, theme};
use crate::vm::app_asks;
use crate::vm::close::{Action, Dialog, Subject, running_program};
use crate::vm::notice::{self, Notice, NoticeKind, OffList};
use crate::vm::projects::tab_worktree;
use crate::vm::remove::{
    self, DISMISS, HideWorktree, HostOs, Refusal, RemoveProject, RemoveWorktree, RunningTab, WorktreeFacts,
    delete_step, hide_step, on_hide_error, on_remove_error, on_removed, project_step,
};
use crate::vm::tray::menu::MORE;
use crate::vm::tree::RowKey;
use crate::vm::trust::is_server;

/// "Open in Explorer" on the worktree that is meant.
/// So many notices with an `Undo` for what a command took off the list wait at most.
const UNDOS: usize = 10;
pub(super) const WORKTREE_REVEAL: &str = "worktree.reveal";
/// Its path, as its own environment writes it, and its branch to the clipboard (AC-TREE-29).
const WORKTREE_COPY_PATH: &str = "worktree.copy_path";
const WORKTREE_COPY_BRANCH: &str = "worktree.copy_branch";

/// Whether `id` is one of the actions here.
pub(super) fn is_flow(id: &str) -> bool {
    matches!(
        id,
        WORKTREE_REMOVE | PROJECT_REMOVE | WORKTREE_REVEAL | WORKTREE_COPY_PATH | WORKTREE_COPY_BRANCH
    )
}

/// The OS this app runs on.
fn host() -> HostOs {
    HostOs::from_os(std::env::consts::OS)
}

impl RootView {
    /// The row remove, reveal or copy action `id` acts on now ([`Self::meant_row`]).
    fn flow_target(&self, id: &str, cx: &gpui::App) -> Option<RowKey> {
        match id {
            WORKTREE_REMOVE | WORKTREE_REVEAL | WORKTREE_COPY_PATH | WORKTREE_COPY_BRANCH => self.meant_worktree(cx),
            PROJECT_REMOVE => self.meant_project(cx),
            _ => None,
        }
    }

    /// Whether a folder of the selected environment can be opened here.
    fn reveals(&self) -> bool {
        let env = self.session.as_ref().map(|s| s.env().spec.id.as_str());
        env.is_some_and(crate::reveal_plan::offered)
    }

    /// Whether flow action `id` runs now (connected, with a row to act on).
    pub(super) fn flow_handles(&self, id: &str, cx: &gpui::App) -> bool {
        let Some(target) = self.flow_target(id, cx).filter(|_| self.session.is_some()) else {
            return false;
        };
        match id {
            WORKTREE_REVEAL => self.reveals(),
            WORKTREE_COPY_PATH | WORKTREE_COPY_BRANCH => self.copied(id, &target, cx).is_some(),
            _ => is_flow(id),
        }
    }

    /// What `id` copies of worktree row `target`; `None` for the branch of one that is on none.
    fn copied(&self, id: &str, target: &RowKey, cx: &gpui::App) -> Option<String> {
        let RowKey::Worktree(of) = target else { return None };
        let worktrees = self.projects.read(cx).tree().worktrees();
        let worktree = worktrees.iter().find(|w| w.id.as_str() == of)?;
        match id {
            WORKTREE_COPY_PATH => Some(worktree.path.as_str().to_owned()),
            _ => worktree.branch.clone(),
        }
    }

    /// Runs flow action `id` on its target row; false without one.
    pub(super) fn run_flow(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(target) = self.flow_target(id, cx) else {
            return false;
        };
        match (id, &target) {
            (WORKTREE_REVEAL, RowKey::Worktree(w)) => self.reveal_worktree(w, cx),
            (WORKTREE_COPY_PATH | WORKTREE_COPY_BRANCH, _) => {
                let text = self.copied(id, &target, cx);
                let copied = text.is_some();
                if let Some(text) = text {
                    self.copy_text(text, cx);
                }
                copied
            }
            _ => self.ask_remove(id, &target, window, cx),
        }
    }

    /// The confirmation of `worktree.remove` or `project.remove` on row `target` (palette, tree `Delete`); false
    /// when the row does not fit the action or is gone.
    pub fn ask_remove(&mut self, action: &str, target: &RowKey, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(dialog) = self.remove_dialog(action, target, cx) else {
            return false;
        };
        self.open_dialog(dialog, window, cx);
        true
    }

    fn remove_dialog(&self, action: &str, target: &RowKey, cx: &gpui::App) -> Option<Dialog> {
        let tree = self.projects.read(cx).tree();
        let terminals = self.session.as_ref().map_or(&[][..], |s| &s.env().terminals[..]);
        let tabs_in = |path: &str| {
            terminals
                .iter()
                .filter(|t| tab_worktree(&t.worktree, &t.cwd) == path)
                .count()
        };
        match (action, target) {
            (WORKTREE_REMOVE, RowKey::Worktree(id)) => {
                let w = tree.worktrees().iter().find(|w| w.id.as_str() == id)?;
                let project = tree.projects().iter().find(|p| p.project.id == w.project);
                Some(remove::worktree_dialog(&WorktreeFacts {
                    id,
                    name: w.display_name(),
                    branch: w.branch.as_deref(),
                    default_branch: project.and_then(|p| p.project.default_branch.as_deref()),
                    tabs: tabs_in(w.path.as_str()),
                }))
            }
            (PROJECT_REMOVE, RowKey::Project(id)) => {
                let p = tree.projects().iter().find(|p| p.project.id.as_str() == id)?;
                let tabs = tree
                    .worktrees()
                    .iter()
                    .filter(|w| w.project == p.project.id)
                    .map(|w| tabs_in(w.path.as_str()))
                    .sum();
                let name = p.project.alias.as_deref().unwrap_or(&p.project.name);
                Some(remove::project_dialog(id, name, tabs))
            }
            _ => None,
        }
    }

    /// What `step` asks before removing worktree `id` of environment `env` stops its running tabs (as the
    /// connection lists them); `Err` when the worktree is gone.
    fn stop_step(
        &self,
        env: usize,
        of: Subject<'_>,
        step: impl FnOnce(&[RunningTab<'_>]) -> Option<Dialog>,
    ) -> Result<Option<Dialog>, ()> {
        let conn = self.session.as_ref().map(|s| &s.envs[env]).ok_or(())?;
        if conn.lacks(of) {
            return Err(());
        }
        let worktrees = conn.worktrees().iter().filter(|w| match of {
            Subject::Worktree(id) => w.id.as_str() == id,
            Subject::Project(id) => w.project.as_str() == id,
            _ => false,
        });
        let paths: Vec<&str> = worktrees.map(|w| w.path.as_str()).collect();
        let tabs: Vec<RunningTab<'_>> = conn
            .terminals
            .iter()
            .filter(|t| t.running && paths.contains(&tab_worktree(&t.worktree, &t.cwd)))
            .map(|t| RunningTab {
                harness: tab_harness(t),
                status: tab_close_status(t),
                foreground_child: running_program(t, tab_harness(t)),
            })
            .collect();
        Ok(step(&tabs))
    }

    /// A confirmed removal: the request goes to environment `env`'s core (the one its dialog was opened for); the
    /// notice shows it running while that environment is the selected one. A hide or delete first reads the
    /// worktree's tabs again (`Update::RemovalChecked`): one that runs something asks first ([`hide_step`],
    /// [`delete_step`]).
    pub(super) fn send_removal(&mut self, action: Action, env: &str, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let Some(at) = s.envs.iter().position(|e| e.spec.id == env) else {
            return;
        };
        let selected = s.selected == at;
        let conn = &mut s.envs[at];
        let notice = match action {
            // Unconfirmed, the programs and agents in its tabs are read first (`Update::RemovalChecked`).
            Action::RemoveWorktree(RemoveWorktree { checked: false, .. })
            | Action::HideWorktree(HideWorktree { checked: false, .. })
            | Action::RemoveProject(RemoveProject { checked: false, .. })
                if conn.check_removal(&action) =>
            {
                return;
            }
            Action::RemoveWorktree(request) if request.checked && conn.remove_worktree(&request) => {
                remove::removing(&request.name)
            }
            Action::RemoveWorktree(request) => remove::delete_failed(&request.name, &not_connected(&conn.spec.name)),
            Action::RemoveProject(p) if p.checked && conn.remove_project(&p.id, &p.name, p.force) => return,
            Action::RemoveProject(p) => remove::remove_failed(&p.name, &not_connected(&conn.spec.name)),
            Action::HideWorktree(request)
                if request.checked && conn.hide_worktree(&request.id, &request.name, true, request.force) =>
            {
                return;
            }
            Action::HideWorktree(request) => remove::remove_failed(&request.name, &not_connected(&conn.spec.name)),
            Action::CloseTab { .. }
            | Action::CloseOthers(_)
            | Action::RestartAgent { .. }
            | Action::Quit
            | Action::RestartHere
            | Action::Leave
            | Action::StayOpen
            | Action::Paste { .. }
            | Action::RemoveServer { .. }
            | Action::RemoveDistro { .. }
            | Action::SetUp { .. }
            | Action::Agents(_)
            | Action::UpdateFirst { .. } => return,
        };
        if selected || notice.kind != NoticeKind::Progress {
            self.tell_of(at, notice, cx);
        }
    }

    /// A create was sent (`Some(branch)`), or could not be: the notice says so.
    pub(super) fn creating(&mut self, branch: &str, sent: bool, cx: &mut Context<Self>) {
        let env = self
            .session
            .as_ref()
            .map(|s| s.env().spec.name.clone())
            .unwrap_or_default();
        self.notice = Some(if sent {
            remove::creating(branch)
        } else {
            remove::create_failed(branch, &not_connected(&env))
        });
        cx.notify();
    }

    /// The end of a create or remove from environment `env`, by the rule of `answers.rs`.
    pub(super) fn flow_update(
        &mut self,
        env: usize,
        update: Update,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let selected = self.is_at(env);
        // Its progress is over.
        let ends = matches!(
            update,
            Update::WorktreeCreated { .. } | Update::WorktreeRemoved { .. } | Update::WorktreeRemoveFailed { .. }
        );
        if selected && ends {
            self.notice = None;
        }
        match update {
            Update::WorktreeCreated { worktree, created } => self.worktree_came(env, &worktree, created, window, cx),
            Update::WorktreeCreateFailed { branch, message } => {
                self.tell_of(env, remove::create_failed(&branch, &message), cx);
            }
            Update::WorktreeRemoved { request, result } => {
                let reveals = self.reveals();
                if let Some(notice) = on_removed(&request, &result) {
                    let reveal = notice.reveal.clone().filter(|_| reveals);
                    self.tell_of(env, Notice { reveal, ..notice }, cx);
                }
            }
            Update::WorktreeRemoveFailed { request, code, message } => {
                match on_remove_error(&request, code, &message) {
                    Refusal::Confirm(dialog) => {
                        let untold = |why: &str| remove::delete_failed(&request.name, why);
                        self.ask_at(env, dialog, untold, window, cx);
                    }
                    Refusal::Notice(notice) => self.tell_of(env, notice, cx),
                }
            }
            Update::ProjectRemoveFailed { name, message } => {
                self.tell_of(env, remove::remove_failed(&name, &message), cx)
            }
            Update::OffList { id, name } => {
                let Some(of) = self.session.as_ref().map(|s| s.envs[env].spec.id.clone()) else {
                    return;
                };
                let removed = OffList { env: of, id, name };
                self.removed = Some(removed.clone());
                self.tell_of(env, notice::off_list(removed), cx);
            }
            Update::TakenOff { taken, by } => self.taken_off(env, taken, by.as_deref()),
            Update::UndoFailed { name, message } => self.tell_of(env, notice::undo_failed(&name, &message), cx),
            Update::RemovalChecked(removal) => self.removal_checked(env, removal, window, cx),
            Update::WorktreeShown(id) => {
                let worktrees = self.session.as_ref().map_or(&[][..], |s| s.envs[env].worktrees());
                if let Some(worktree) = worktrees.iter().find(|w| w.id.as_str() == id).cloned() {
                    self.worktree_came(env, &worktree, false, window, cx);
                }
            }
            Update::WorktreeHideFailed { name, code, message } => {
                self.tell_of(env, on_hide_error(&name, code, &message), cx);
            }
            _ => {}
        }
        cx.notify();
    }

    /// A command, in the terminal called `by`, took something off the list of environment `env`. The notice stays until he
    /// dismisses it, with the `Undo` of his own removals; it takes no focus.
    fn taken_off(&mut self, env: usize, taken: TakenOff, by: Option<&str>) {
        let Some(s) = self.session.as_ref() else { return };
        let (here, spec) = (s.selected == env, &s.envs[env].spec);
        let text = app_asks::taken_off(&app_asks::who(by), &taken);
        let removed = OffList {
            env: spec.id.clone(),
            id: taken.id,
            name: taken.name,
        };
        let notice = Notice {
            undo: Some(removed.clone()),
            ..Notice::new(NoticeKind::Info, text)
        };
        let notice = if here {
            notice
        } else {
            notice.from_elsewhere(&spec.name)
        };
        let of = is_server(&spec.id).then(|| spec.id.clone());
        self.removed = Some(removed);
        self.agent_notices.push((notice, of));
        // The core puts back no more than the last ten, so an older one has nothing to offer.
        let undos = self.agent_notices.iter().filter(|(notice, _)| notice.undo.is_some());
        if undos.count() > UNDOS
            && let Some(oldest) = self.agent_notices.iter().position(|(notice, _)| notice.undo.is_some())
        {
            self.agent_notices.remove(oldest);
        }
    }

    /// `worktree` of environment `env`, which the user made (`created`) or listed again, is there: it opens where he is, one
    /// that was made with one focused shell tab (user 2026-12-14). Elsewhere it is what shows when he goes there;
    /// while he has something open or writes, that stays, and it is ready in the tree.
    fn worktree_came(
        &mut self,
        env: usize,
        worktree: &Worktree,
        created: bool,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let (selected, path) = (self.is_at(env), worktree.path.as_str());
        let his = window.as_deref().is_some_and(|window| !self.may_come(window, cx));
        if selected
            && !his
            && let Some(window) = window
        {
            self.feed_tree(env, cx);
            self.open_worktree(worktree.id.as_str(), window, cx);
            if created {
                self.open_tab(Some(path), &[], window, cx);
            } else {
                self.focus_shown(window, cx);
            }
            return;
        }
        // Under what he has open it does not become the current one.
        if !(selected && his) {
            self.shows_next(env, worktree, cx);
        }
        if created && let Some(s) = self.session.as_mut() {
            s.envs[env].new_terminal(Some(path), &[], None);
        }
        if selected {
            self.feed_tree(env, cx);
        }
        // Without a window the next one shows it.
        if !selected || his {
            self.tell_of(env, remove::ready(worktree.display_name()), cx);
        }
    }

    /// The terminals were read again before "Remove from list", "Delete worktree" or "Remove project" (`removal`): a busy
    /// agent or a program running in one of the tabs asks first, else the removal is sent now.
    fn removal_checked(&mut self, env: usize, removal: Action, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let Some(id) = self.session.as_ref().map(|s| s.envs[env].spec.id.clone()) else {
            return;
        };
        let (step, checked, (name, failed)) = match removal {
            Action::HideWorktree(request) => (
                self.stop_step(env, Subject::Worktree(&request.id), |tabs| hide_step(&request, tabs)),
                Action::HideWorktree(HideWorktree {
                    checked: true,
                    ..request.clone()
                }),
                (request.name, remove::remove_failed as fn(&str, &str) -> Notice),
            ),
            Action::RemoveWorktree(request) => (
                self.stop_step(env, Subject::Worktree(&request.id), |tabs| delete_step(&request, tabs)),
                Action::RemoveWorktree(RemoveWorktree {
                    checked: true,
                    ..request.clone()
                }),
                (request.name, remove::delete_failed as fn(&str, &str) -> Notice),
            ),
            Action::RemoveProject(request) => (
                self.stop_step(env, Subject::Project(&request.id), |tabs| project_step(&request, tabs)),
                Action::RemoveProject(RemoveProject {
                    checked: true,
                    ..request.clone()
                }),
                (request.name, remove::remove_failed as fn(&str, &str) -> Notice),
            ),
            _ => return,
        };
        match step {
            Ok(Some(dialog)) => self.ask_at(env, dialog, |why| failed(&name, why), window, cx),
            Err(()) => {}
            Ok(None) => self.send_removal(checked, &id, cx),
        }
    }

    /// The new-worktree step's existing checkout: opened, or first listed again when it was removed from the list
    /// (user 2026-12-15; [`Update::WorktreeShown`] opens it).
    pub(super) fn open_checkout(&mut self, worktree: &str, window: &mut Window, cx: &mut Context<Self>) {
        let hidden = self.session.as_mut().and_then(|s| {
            let conn = &mut s.envs[s.selected];
            let w = conn
                .worktrees()
                .iter()
                .find(|w| w.id.as_str() == worktree && w.hidden)?;
            let name = w.display_name().to_owned();
            Some((
                conn.hide_worktree(worktree, &name, false, false),
                name,
                conn.spec.name.clone(),
            ))
        });
        match hidden {
            None => {
                self.open_worktree(worktree, window, cx);
            }
            Some((true, ..)) => {}
            Some((false, name, env)) => {
                self.notice = Some(remove::remove_failed(&name, &not_connected(&env)));
                cx.notify();
            }
        }
    }

    /// The notice for tests and the e2e control channel.
    pub fn notice(&self) -> Option<&Notice> {
        self.notice
            .as_ref()
            .or(self.agent_notices.first().map(|(notice, _)| notice))
    }

    /// How many more notices wait behind the one that shows.
    pub fn notices_behind(&self) -> usize {
        self.agent_notices.len() - usize::from(self.notice.is_none() && !self.agent_notices.is_empty())
    }

    /// The open confirmation dialog.
    pub fn dialog<'a>(&self, cx: &'a gpui::App) -> Option<&'a Dialog> {
        self.dialog.as_ref().map(|view| view.read(cx).dialog())
    }

    /// Its sentence, as its checkbox has it.
    pub fn dialog_body<'a>(&self, cx: &'a gpui::App) -> Option<&'a str> {
        let view = self.dialog.as_ref()?.read(cx);
        Some(view.dialog().body(view.state().checked()))
    }

    fn reveal_worktree(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.session.as_ref() else { return false };
        let Some(path) = s
            .env()
            .worktrees()
            .iter()
            .find(|w| w.id.as_str() == id)
            .map(|w| w.path.clone())
        else {
            return false;
        };
        let env = s.env().spec.id.clone();
        self.reveal(&env, path.as_str(), cx);
        true
    }

    /// Opens `path` of environment `env` in the file manager (`explorer.exe`, `xdg-open`).
    fn reveal(&mut self, env: &str, path: &str, cx: &mut Context<Self>) {
        let root = self
            .session
            .as_ref()
            .and_then(|s| s.envs.iter().find(|c| c.spec.id == env))
            .and_then(paste::automount_root);
        if let Err(text) = crate::ui::file_manager::open(cx, env, path, root) {
            self.notice = Some(Notice::new(NoticeKind::Error, text));
            cx.notify();
        }
    }

    /// Whether the last removal from a list can be undone: its core is there.
    pub(super) fn can_undo(&self) -> bool {
        let envs = self.session.iter().flat_map(|s| &s.envs);
        let removed = self.removed.as_ref();
        removed.is_some_and(|removed| envs.clone().any(|conn| conn.spec.id == removed.env && conn.admits()))
    }

    /// Puts `removed` back on its list (AC-PROJ-42); the core opens its tabs again. While that core is not connected it can
    /// still be done later.
    pub(super) fn undo_removal(&mut self, removed: &OffList, cx: &mut Context<Self>) {
        if self.notice.as_ref().is_some_and(|notice| notice.undo.is_some()) {
            self.notice = None;
        }
        let mut envs = self.session.iter_mut().flat_map(|s| &mut s.envs);
        if let Some(conn) = envs.find(|conn| conn.spec.id == removed.env)
            && !conn.undo_removal(&removed.id, &removed.name)
        {
            let lost = not_connected(&conn.spec.name);
            self.notice = Some(notice::undo_failed(&removed.name, &lost));
        } else {
            self.removed.take_if(|last| last == removed);
            self.agent_notices
                .retain(|(notice, _)| notice.undo.as_ref() != Some(removed));
        }
        cx.notify();
    }

    fn notice_action(&mut self, label: &str, cx: &mut Context<Self>) {
        let notice = match self.notice.take() {
            Some(notice) => notice,
            None if self.agent_notices.is_empty() => return,
            None => self.agent_notices.remove(0).0,
        };
        if let Some(removed) = notice.undo.as_ref().filter(|_| label == notice::UNDO) {
            self.undo_removal(removed, cx);
        } else if label != DISMISS
            && let Some(path) = &notice.reveal
        {
            let env = self
                .session
                .as_ref()
                .map(|s| s.env().spec.id.clone())
                .unwrap_or_default();
            self.reveal(&env, path, cx);
        }
        cx.notify();
    }

    /// The notice bar under the connection banner (`term.notice`): its sign, the text, then its actions.
    pub(super) fn notice_row(&self, notice: &Notice, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let actions: Vec<AnyElement> = notice
            .actions(host())
            .into_iter()
            .map(|label| {
                bar_action(
                    format!("term.notice.action:{label}"),
                    label.to_owned(),
                    window,
                    cx.listener(move |this, _, _, cx| this.notice_action(label, cx)),
                )
            })
            .collect();
        let behind = self.notices_behind();
        let more = (behind > 0).then(|| more(behind, "term.notice.more"));
        let row = bar(window)
            .children(notice.sign().map(|of| sign(of, "term.notice.sign", cx)))
            .child(bar_text(notice.text.clone(), self.panes.sides.hold))
            .children(more)
            .children(actions);
        ui_id(row, "term.notice").into_any_element()
    }
}

/// How many more a bar stands for.
pub(super) fn more(count: usize, id: &'static str) -> impl gpui::IntoElement {
    let text = div().flex_none().text_color(theme::MUTED);
    ui_id(text.child(MORE.replace("{n}", &count.to_string())), id)
}
