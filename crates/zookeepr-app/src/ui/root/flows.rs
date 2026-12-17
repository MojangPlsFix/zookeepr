//! The worktree and project flows (M2.U3; D35; PLAN §Create flow, §Remove flow): the end of a `worktree.create`
//! (the new worktree becomes current with one focused shell tab), `Remove worktree…` / `Remove project…` (palette,
//! tree `Delete`) behind their confirmation dialogs, the core's guards and results in the notice bar
//! (`term.notice`), and "Open in Explorer" (`worktree.reveal`). The decisions are `vm/remove.rs`'s.

use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, Window, div, px};

use super::status::{tab_harness, tab_status};
use super::{
    DISCONNECTED_GLYPH, ICON_BOX, PROJECT_REMOVE, RootView, WORKTREE_REMOVE, bar, bar_action, fonts, not_connected,
};
use crate::conn::env::Update;
use crate::ui::{test_ids::ui_id, theme};
use crate::vm::close::{Action, Dialog};
use crate::vm::projects::tab_worktree;
use crate::vm::remove::{
    self, DISMISS, HideWorktree, HostOs, Notice, NoticeKind, Refusal, RemoveWorktree, RunningTab, WorktreeFacts,
    delete_step, hide_step, on_hide_error, on_remove_error, on_removed,
};
use crate::vm::tree::RowKey;

/// "Open in Explorer" on the tree's cursor worktree, else the current one.
pub(super) const WORKTREE_REVEAL: &str = "worktree.reveal";

/// The OS this app runs on.
fn host() -> HostOs {
    HostOs::from_os(std::env::consts::OS)
}

impl RootView {
    /// The row remove or reveal action `id` acts on now: the tree's cursor row of its kind, else the current
    /// worktree (its project for `Remove project…`).
    fn flow_target(&self, id: &str, cx: &gpui::App) -> Option<RowKey> {
        let tree = self.projects.read(cx).tree();
        let cursor = tree.cursor().cloned();
        let current = tree.selected();
        match id {
            WORKTREE_REMOVE | WORKTREE_REVEAL => cursor
                .filter(|k| matches!(k, RowKey::Worktree(_)))
                .or_else(|| current.map(|w| RowKey::Worktree(w.id.as_str().to_owned()))),
            PROJECT_REMOVE => cursor
                .filter(|k| matches!(k, RowKey::Project(_)))
                .or_else(|| current.map(|w| RowKey::Project(w.project.as_str().to_owned()))),
            _ => None,
        }
    }

    /// Whether flow action `id` runs now (connected, with a row to act on).
    pub(super) fn flow_handles(&self, id: &str, cx: &gpui::App) -> bool {
        matches!(id, WORKTREE_REMOVE | PROJECT_REMOVE | WORKTREE_REVEAL)
            && self.session.is_some()
            && self.flow_target(id, cx).is_some()
    }

    /// Runs flow action `id` on its target row; false without one.
    pub(super) fn run_flow(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(target) = self.flow_target(id, cx) else {
            return false;
        };
        match (id, &target) {
            (WORKTREE_REVEAL, RowKey::Worktree(w)) => self.reveal_worktree(w, cx),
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
                id: t.id.as_str(),
                harness: tab_harness(t),
                status: tab_status(t),
                foreground_child: t.foreground.as_deref(),
            })
            .collect();
        Ok(step(&tabs))
    }

    /// A confirmed removal: the request goes to environment `env`'s core (the one its dialog was opened for); the
    /// notice shows it running while that environment is the selected one. A delete whose tabs run something asks
    /// first ([`delete_step`]; a hide reads the programs first, `Update::HideChecked`).
    pub(super) fn send_removal(&mut self, action: Action, env: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Action::RemoveWorktree(request) = &action
            && !request.checked
        {
            let Some(at) = self
                .session
                .as_ref()
                .and_then(|s| s.envs.iter().position(|e| e.spec.id == env))
            else {
                return;
            };
            let selected = self.session.as_ref().is_some_and(|s| s.selected == at);
            match self.stop_step(at, &request.id, |tabs| delete_step(request, tabs)) {
                Ok(Some(dialog)) if selected => self.open_dialog(dialog, window, cx),
                Ok(Some(_)) | Err(()) => {}
                Ok(None) => {
                    let checked = RemoveWorktree {
                        checked: true,
                        ..request.clone()
                    };
                    self.send_removal(Action::RemoveWorktree(checked), env, window, cx);
                }
            }
            return;
        }
        let Some(s) = self.session.as_mut() else { return };
        let selected = s.env().spec.id == env;
        let Some(conn) = s.envs.iter_mut().find(|e| e.spec.id == env) else {
            return;
        };
        if let Action::RemoveWorktree(request) = &action {
            // The busy agents the user agreed to stop go first: the core refuses the delete while they run.
            for id in &request.stop {
                conn.close_terminal(id);
            }
        }
        let notice = match action {
            Action::RemoveWorktree(request) if conn.remove_worktree(&request) => remove::removing(&request.name),
            Action::RemoveWorktree(request) => remove::remove_failed(&request.name, &not_connected(&conn.spec.name)),
            Action::RemoveProject { id, name } if conn.remove_project(&id, &name) => return,
            Action::RemoveProject { name, .. } => remove::remove_failed(&name, &not_connected(&conn.spec.name)),
            // Unconfirmed, the programs in its tabs are read first (`Update::HideChecked`).
            Action::HideWorktree(request) if !request.checked && conn.check_hide(&request) => return,
            Action::HideWorktree(request)
                if request.checked && conn.hide_worktree(&request.id, &request.name, true, request.force) =>
            {
                return;
            }
            Action::HideWorktree(request) => remove::remove_failed(&request.name, &not_connected(&conn.spec.name)),
            Action::CloseTab { .. } | Action::QuitAndStop => return,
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
    /// environment: a result from another one (its notice was cleared when the user moved away) shows nothing.
    pub(super) fn flow_update(&mut self, env: usize, update: Update, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.session.as_ref().is_some_and(|s| s.selected == env);
        if !selected {
            // "Remove from list" was confirmed: the hide still goes to its own core when nothing runs there.
            if let Update::HideChecked(request) = update {
                self.hide_checked(env, request, window, cx);
            }
            return;
        }
        match update {
            Update::WorktreeCreated { worktree, created } => {
                self.notice = None;
                self.feed_tree(env, cx);
                self.open_worktree(worktree.id.as_str(), window, cx);
                // A new worktree opens one focused shell tab (user 2026-12-14); a reused one is only opened.
                if created {
                    self.open_tab(Some(worktree.path.as_str()), window, cx);
                } else {
                    self.focus_terminal(window, cx);
                }
            }
            Update::WorktreeCreateFailed { branch, message } => {
                self.notice = Some(remove::create_failed(&branch, &message));
            }
            Update::WorktreeRemoved { request, result } => self.notice = on_removed(&request, &result),
            Update::WorktreeRemoveFailed { request, code, message } => {
                self.notice = None;
                match on_remove_error(&request, code, &message) {
                    Refusal::Confirm(dialog) => self.open_dialog(dialog, window, cx),
                    Refusal::Notice(notice) => self.notice = Some(notice),
                }
            }
            Update::ProjectRemoveFailed { name, message } => {
                self.notice = Some(remove::remove_failed(&name, &message));
            }
            Update::HideChecked(request) => self.hide_checked(env, request, window, cx),
            Update::WorktreeShown(id) => {
                self.feed_tree(env, cx);
                self.open_worktree(&id, window, cx);
            }
            Update::WorktreeHideFailed { name, code, message } => {
                self.notice = Some(on_hide_error(&name, code, &message));
            }
            _ => {}
        }
        cx.notify();
    }

    /// The terminals were read again before "Remove from list": a busy agent or a program running in one of the
    /// worktree's tabs asks first (only in the selected environment; elsewhere the hide is dropped), else the
    /// worktree is hidden now.
    fn hide_checked(&mut self, env: usize, request: HideWorktree, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, selected)) = self
            .session
            .as_ref()
            .map(|s| (s.envs[env].spec.id.clone(), s.selected == env))
        else {
            return;
        };
        match self.stop_step(env, &request.id, |tabs| hide_step(&request, tabs)) {
            Ok(Some(dialog)) if selected => self.open_dialog(dialog, window, cx),
            Ok(Some(_)) | Err(()) => {}
            Ok(None) => self.send_removal(
                Action::HideWorktree(HideWorktree {
                    checked: true,
                    ..request
                }),
                &id,
                window,
                cx,
            ),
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
        self.notice.as_ref()
    }

    /// The open confirmation dialog.
    pub fn dialog<'a>(&self, cx: &'a gpui::App) -> Option<&'a Dialog> {
        self.dialog.as_ref().map(|view| view.read(cx).dialog())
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
        if let Err(text) = crate::open_path::open(env, path) {
            self.notice = Some(Notice {
                kind: NoticeKind::Error,
                text,
                reveal: None,
            });
            cx.notify();
        }
    }

    fn notice_action(&mut self, label: &str, cx: &mut Context<Self>) {
        let Some(notice) = self.notice.take() else { return };
        if label != DISMISS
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
    pub(super) fn notice_row(&self, notice: &Notice, cx: &mut Context<Self>) -> AnyElement {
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
        let mut row = bar();
        if notice.kind == NoticeKind::Error {
            row = row.child(
                div()
                    .font(fonts::ui_font(400))
                    .text_size(px(ICON_BOX))
                    .text_color(theme::ERROR.color)
                    .child(DISCONNECTED_GLYPH.to_string()),
            );
        }
        let ink = if notice.kind == NoticeKind::Progress {
            theme::MUTED
        } else {
            theme::FG
        };
        ui_id(
            row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(ink)
                    .child(notice.text.clone()),
            )
            .children(actions),
            "term.notice",
        )
        .into_any_element()
    }
}
