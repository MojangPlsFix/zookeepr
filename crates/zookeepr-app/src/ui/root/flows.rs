//! The worktree and project flows (M2.U3; D35; PLAN §Create flow, §Remove flow): the end of a `worktree.create`
//! (the new worktree becomes current with one focused shell tab), `Remove worktree…` / `Remove project…` (palette,
//! tree `Delete`) behind their confirmation dialogs, the core's guards and results in the notice bar
//! (`term.notice`), and "Open in Explorer" (`worktree.reveal`). The decisions are `vm/remove.rs`'s.

use gpui::{
    AnyElement, ClipboardItem, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};

use super::status::{tab_close_status, tab_harness};
use super::{PROJECT_REMOVE, RootView, WORKTREE_REMOVE, bar, bar_action, paste, render::banner_glyph};
use crate::conn::env::Update;
use crate::vm::conn_state::not_connected;

use crate::ui::{tabs, test_ids::ui_id, theme};
use crate::vm::close::{Action, Dialog, running_program};
use crate::vm::notice::{self, Notice, NoticeKind, OffList};
use crate::vm::projects::tab_worktree;
use crate::vm::remove::{
    self, DISMISS, HideWorktree, HostOs, Refusal, RemoveWorktree, RunningTab, WorktreeFacts, delete_step, hide_step,
    on_hide_error, on_remove_error, on_removed,
};
use crate::vm::tray::menu::MORE;
use crate::vm::tree::RowKey;

/// "Open in Explorer" on the tree's cursor worktree, else the current one.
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
    /// The row remove, reveal or copy action `id` acts on now: the tree's cursor row of its kind, else the current
    /// worktree (its project for `Remove project…`).
    fn flow_target(&self, id: &str, cx: &gpui::App) -> Option<RowKey> {
        let tree = self.projects.read(cx).tree();
        let cursor = tree.cursor().cloned();
        let current = tree.selected();
        match id {
            WORKTREE_REMOVE | WORKTREE_REVEAL | WORKTREE_COPY_PATH | WORKTREE_COPY_BRANCH => cursor
                .filter(|k| matches!(k, RowKey::Worktree(_)))
                .or_else(|| current.map(|w| RowKey::Worktree(w.id.as_str().to_owned()))),
            PROJECT_REMOVE => cursor
                .filter(|k| matches!(k, RowKey::Project(_)))
                .or_else(|| current.map(|w| RowKey::Project(w.project.as_str().to_owned()))),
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
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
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
        id: &str,
        step: impl FnOnce(&[RunningTab<'_>]) -> Option<Dialog>,
    ) -> Result<Option<Dialog>, ()> {
        let conn = self.session.as_ref().map(|s| &s.envs[env]).ok_or(())?;
        let path = conn
            .worktrees()
            .iter()
            .find(|w| w.id.as_str() == id)
            .ok_or(())?
            .path
            .clone();
        let tabs: Vec<RunningTab<'_>> = conn
            .terminals
            .iter()
            .filter(|t| t.running && tab_worktree(&t.worktree, &t.cwd) == path.as_str())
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
        let selected = s.env().spec.id == env;
        let Some(conn) = s.envs.iter_mut().find(|e| e.spec.id == env) else {
            return;
        };
        let notice = match action {
            // Unconfirmed, the programs and agents in its tabs are read first (`Update::RemovalChecked`).
            Action::RemoveWorktree(RemoveWorktree { checked: false, .. })
            | Action::HideWorktree(HideWorktree { checked: false, .. })
                if conn.check_removal(&action) =>
            {
                return;
            }
            Action::RemoveWorktree(request) if request.checked && conn.remove_worktree(&request) => {
                remove::removing(&request.name)
            }
            Action::RemoveWorktree(request) => remove::remove_failed(&request.name, &not_connected(&conn.spec.name)),
            Action::RemoveProject { id, name } if conn.remove_project(&id, &name) => return,
            Action::RemoveProject { name, .. } => remove::remove_failed(&name, &not_connected(&conn.spec.name)),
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
        if selected {
            self.notice = Some(notice);
            cx.notify();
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

    /// The end of a create or remove from environment `env`. The notice and the dialogs belong to the selected
    /// environment: a result from another one (its notice was cleared when the user moved away) shows nothing. Without a
    /// window the notice waits for the next one, and what a dialog would ask or a tab would show is dropped.
    pub(super) fn flow_update(
        &mut self,
        env: usize,
        update: Update,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let selected = self.session.as_ref().is_some_and(|s| s.selected == env);
        if !selected {
            // A removal was confirmed: it still goes to its own core when nothing runs there.
            if let (Update::RemovalChecked(removal), Some(window)) = (update, window) {
                self.removal_checked(env, removal, window, cx);
            }
            return;
        }
        match update {
            Update::WorktreeCreated { worktree, created } => {
                self.notice = None;
                self.feed_tree(env, cx);
                let Some(window) = window else { return };
                self.open_worktree(worktree.id.as_str(), window, cx);
                // A new worktree opens one focused shell tab (user 2026-12-14); a reused one is only opened.
                if created {
                    self.open_tab(Some(worktree.path.as_str()), &[], window, cx);
                } else {
                    self.focus_shown(window, cx);
                }
            }
            Update::WorktreeCreateFailed { branch, message } => {
                self.notice = Some(remove::create_failed(&branch, &message));
            }
            Update::WorktreeRemoved { request, result } => {
                let reveals = self.reveals();
                self.notice = on_removed(&request, &result).map(|notice| Notice {
                    reveal: notice.reveal.filter(|_| reveals),
                    ..notice
                });
            }
            Update::WorktreeRemoveFailed { request, code, message } => {
                self.notice = None;
                match on_remove_error(&request, code, &message) {
                    Refusal::Confirm(dialog) => {
                        if let Some(window) = window {
                            self.open_dialog(dialog, window, cx);
                        }
                    }
                    Refusal::Notice(notice) => self.notice = Some(notice),
                }
            }
            Update::ProjectRemoveFailed { name, message } => {
                self.notice = Some(remove::remove_failed(&name, &message));
            }
            Update::OffList { id, name } => {
                let Some(env) = self.session.as_ref().map(|s| s.envs[env].spec.id.clone()) else {
                    return;
                };
                let removed = OffList { env, id, name };
                self.removed = Some(removed.clone());
                self.notice = Some(notice::off_list(removed));
            }
            Update::UndoFailed { name, message } => {
                self.notice = Some(notice::undo_failed(&name, &message));
            }
            Update::RemovalChecked(removal) => {
                if let Some(window) = window {
                    self.removal_checked(env, removal, window, cx);
                }
            }
            Update::WorktreeShown(id) => {
                self.feed_tree(env, cx);
                if let Some(window) = window {
                    self.open_worktree(&id, window, cx);
                }
            }
            Update::WorktreeHideFailed { name, code, message } => {
                self.notice = Some(on_hide_error(&name, code, &message));
            }
            _ => {}
        }
        cx.notify();
    }

    /// The terminals were read again before "Remove from list" or "Delete worktree" (`removal`): a busy agent or a
    /// program running in one of the worktree's tabs asks first (only in the selected environment; elsewhere the
    /// removal is dropped), else the removal is sent now.
    fn removal_checked(&mut self, env: usize, removal: Action, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, selected)) = self
            .session
            .as_ref()
            .map(|s| (s.envs[env].spec.id.clone(), s.selected == env))
        else {
            return;
        };
        let (step, checked) = match removal {
            Action::HideWorktree(request) => (
                self.stop_step(env, &request.id, |tabs| hide_step(&request, tabs)),
                Action::HideWorktree(HideWorktree {
                    checked: true,
                    ..request
                }),
            ),
            Action::RemoveWorktree(request) => (
                self.stop_step(env, &request.id, |tabs| delete_step(&request, tabs)),
                Action::RemoveWorktree(RemoveWorktree {
                    checked: true,
                    ..request
                }),
            ),
            _ => return,
        };
        match step {
            Ok(Some(dialog)) if selected => self.open_dialog(dialog, window, cx),
            Ok(Some(_)) | Err(()) => {}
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
            None => self.open_worktree(worktree, window, cx),
            Some((true, ..)) => {}
            Some((false, name, env)) => {
                self.notice = Some(remove::remove_failed(&name, &not_connected(&env)));
                cx.notify();
            }
        }
    }

    /// The link of a running create or remove ended: no result comes for it.
    pub(super) fn flows_lost(&mut self) {
        if self.notice.as_ref().is_some_and(|n| n.kind == NoticeKind::Progress) {
            self.notice = None;
        }
    }

    /// The notice for tests and the e2e control channel.
    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref().or(self.agent_notices.first())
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

    /// Puts back what was taken off a list last (AC-PROJ-42); the core opens its tabs again.
    pub(super) fn undo_removal(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(removed) = self.removed.take() else {
            return false;
        };
        if self.notice.as_ref().is_some_and(|notice| notice.undo.is_some()) {
            self.notice = None;
        }
        let mut envs = self.session.iter_mut().flat_map(|s| &mut s.envs);
        if let Some(conn) = envs.find(|conn| conn.spec.id == removed.env)
            && !conn.undo_removal(&removed.id, &removed.name)
        {
            let lost = not_connected(&conn.spec.name);
            self.notice = Some(notice::undo_failed(&removed.name, &lost));
        }
        cx.notify();
        true
    }

    fn notice_action(&mut self, label: &str, cx: &mut Context<Self>) {
        let notice = match self.notice.take() {
            Some(notice) => notice,
            None if self.agent_notices.is_empty() => return,
            None => self.agent_notices.remove(0),
        };
        if label == notice::UNDO {
            self.undo_removal(cx);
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

    /// The notice bar under the connection banner (`term.notice`): the error glyph for a refusal, the text, then
    /// its actions.
    pub(super) fn notice_row(&self, notice: &Notice, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let actions: Vec<AnyElement> = notice
            .actions(host())
            .into_iter()
            .map(|label| {
                bar_action(
                    format!("term.notice.action:{label}"),
                    label.to_owned(),
                    cx.listener(move |this, _, _, cx| this.notice_action(label, cx)),
                )
            })
            .collect();
        let whole = notice.text.clone();
        let mut row = bar(window);
        if notice.kind == NoticeKind::Error {
            row = row.child(banner_glyph());
        }
        let ink = if notice.kind == NoticeKind::Progress {
            theme::MUTED
        } else {
            theme::FG
        };
        let behind = self.notices_behind();
        let more = (behind > 0).then(|| more(behind, "term.notice.more"));
        ui_id(
            row.child(
                div()
                    .id("term.notice.text")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(ink)
                    .child(notice.text.clone())
                    .tooltip(move |_, cx| tabs::tooltip(&whole, cx)),
            )
            .children(more)
            .children(actions),
            "term.notice",
        )
        .into_any_element()
    }
}

/// How many more a bar stands for.
pub(super) fn more(count: usize, id: &'static str) -> impl gpui::IntoElement {
    let text = div().flex_none().text_color(theme::MUTED);
    ui_id(text.child(MORE.replace("{n}", &count.to_string())), id)
}
