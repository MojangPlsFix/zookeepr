//! The project tree's wiring (M1.U22, M1.U25): feeding it from the environments' snapshots, its events (open,
//! reorder, row actions), its focus and its filter.

use gpui::{Context, Window};
use zookeepr_proto::model::{ProjectView, Worktree};

use super::editing::GROUP_REMOVE;
use super::{PROJECT_REMOVE, RootEvent, RootView, WORKTREE_REMOVE};
use crate::ui::projects::ProjectsEvent;
use crate::vm::tree::{Reorder, RowKey, row_actions};

impl RootView {
    /// Replaces the tree's projects and worktrees (tests; the app feeds it from the selected environment).
    pub fn set_tree(&mut self, projects: &[ProjectView], worktrees: &[Worktree], cx: &mut Context<Self>) {
        self.projects
            .update(cx, |view, cx| view.refresh(projects, worktrees, cx));
    }

    /// Feeds the tree from environment `env`'s projects and worktrees (muted while they are its cached snapshot's),
    /// then makes its remembered worktree current again while it is listed (AC-RAIL-19).
    pub(super) fn feed_tree(&mut self, env: usize, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else { return };
        let conn = &s.envs[env];
        let stale = s.envs[env].stale;
        let remembered = self.ui.env_selection(&conn.spec.id).and_then(|e| e.worktree.as_deref());
        self.projects.update(cx, |view, cx| {
            view.refresh(conn.projects(), &conn.listed_worktrees(), cx);
            view.set_stale(stale, cx);
            if let Some(worktree) = remembered {
                view.select(worktree, cx);
            }
        });
        self.variable_places_changed(cx);
    }

    /// The selected environment's current worktree is `worktree` now: `ui.json` remembers it and its project.
    pub(super) fn remember_worktree(&mut self, worktree: &str, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else { return };
        let tree = self.projects.read(cx).tree();
        let Some(project) = tree
            .worktrees()
            .iter()
            .find(|w| w.id.as_str() == worktree)
            .map(|w| w.project.clone())
        else {
            return;
        };
        self.ui.record_worktree(&s.env().spec.id, project.as_str(), worktree);
        self.changed(cx);
    }

    /// Makes the first worktree of `project` current in the selected environment; remembered now, as in
    /// [`Self::open_worktree`].
    /// False when it may not come to the front now.
    pub(super) fn open_project(&mut self, project: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.may_come(window, cx) {
            return false;
        }
        self.leave_settings(window, cx);
        self.projects.update(cx, |p, cx| p.select_project(project, cx));
        let current = self.projects.read(cx).tree().selected();
        let current = current.filter(|w| w.project.as_str() == project).map(|w| w.id.clone());
        if let Some(worktree) = current {
            self.remember_worktree(worktree.as_str(), cx);
        }
        true
    }

    /// Makes `worktree` current in the selected environment, as a click in the tree does: the strip shows its
    /// tabs and its terminal takes focus (also the palette's jump, M2.U2). False when it may not
    /// come to the front now.
    pub fn open_worktree(&mut self, worktree: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.may_come(window, cx) {
            return false;
        }
        self.chose();
        self.projects.update(cx, |p, cx| p.select(worktree, cx));
        // Remembered now, not only once the tree's `Selected` event is delivered: a `feed_tree` from a later update
        // of the same batch would otherwise make the previous worktree current again.
        self.remember_worktree(worktree, cx);
        self.leave_settings(window, cx);
        self.focus_shown(window, cx);
        true
    }

    /// He goes somewhere: a jump that still waits for its environment is over.
    pub(super) fn chose(&mut self) {
        if self.is_by_hand() {
            self.lists.jump.cancel();
        }
    }

    /// One [`ProjectsEvent`] of the tree.
    pub(super) fn tree_event(&mut self, event: &ProjectsEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ProjectsEvent::Selected(id) => {
                cx.emit(RootEvent::SelectWorktree(id.clone()));
                self.remember_worktree(id, cx);
                // Connected: the strip shows the current worktree's tabs.
                if self.session.is_some() {
                    self.refresh_tabs(window, cx);
                    self.push_views(window, cx);
                }
            }
            ProjectsEvent::Opened(_) => {
                self.chose();
                self.leave_settings(window, cx);
                self.focus_shown(window, cx);
            }
            ProjectsEvent::Leave => self.focus_shown(window, cx),
            ProjectsEvent::Remove(key @ RowKey::Group { .. }) => {
                self.open_edit(GROUP_REMOVE, key, window, cx);
            }
            ProjectsEvent::Remove(key) => {
                let action = if matches!(key, RowKey::Project(_)) {
                    PROJECT_REMOVE
                } else {
                    WORKTREE_REMOVE
                };
                cx.emit(RootEvent::RowAction {
                    action,
                    target: key.ui_key(),
                });
                if self.session.is_some() {
                    self.ask_remove(action, key, window, cx);
                }
            }
            ProjectsEvent::Reorder(reorder) => self.reorder(reorder, cx),
            ProjectsEvent::Folded(keys) => {
                self.ui.collapsed_projects.clone_from(keys);
                self.changed(cx);
            }
            ProjectsEvent::AddRequested => self.open_add_project(window, cx),
            ProjectsEvent::NewWorktree(project) => self.open_new_worktree_in(project, window, cx),
            ProjectsEvent::Actions(key) => self.open_row_actions(key, window, cx),
        }
    }

    /// The menu of a row (AC-TREE-12): what can be done with it now.
    fn open_row_actions(&mut self, key: &RowKey, window: &mut Window, cx: &mut Context<Self>) {
        let tree = self.projects.read(cx).tree();
        let worktrees = tree.has_worktrees(key);
        let name = tree.name_of(key).to_owned();
        let before = self.menu_row.replace(key.clone());
        let items = self.menu_items(row_actions(key, worktrees), cx);
        self.menu_row = before;
        if self.open_menu(&name, items, 0, window, cx) {
            self.menu_row = Some(key.clone());
        }
    }

    /// The row an action is about: the one whose menu it was chosen in, else the one the keyboard was on, where it is one
    /// that `fits`, else `current`, what belongs to the current worktree. Never the row that was only clicked last.
    pub(super) fn meant_row(&self, fits: impl Fn(&RowKey) -> bool, current: Option<RowKey>) -> Option<RowKey> {
        match (&self.menu_row, &self.tree_row) {
            (Some(row), _) => Some(row).filter(|row| fits(row)).cloned(),
            (None, Some(row)) if fits(row) => Some(row.clone()),
            _ => current,
        }
    }

    /// The project an action is about.
    pub(super) fn meant_project(&self, cx: &gpui::App) -> Option<RowKey> {
        let current = self.projects.read(cx).tree().selected();
        let current = current.map(|w| RowKey::Project(w.project.as_str().to_owned()));
        self.meant_row(|row| matches!(row, RowKey::Project(_)), current)
    }

    /// The worktree an action is about.
    pub(super) fn meant_worktree(&self, cx: &gpui::App) -> Option<RowKey> {
        let current = self.projects.read(cx).tree().selected();
        let current = current.map(|w| RowKey::Worktree(w.id.as_str().to_owned()));
        self.meant_row(|row| matches!(row, RowKey::Worktree(_)), current)
    }

    /// `project.update` / `worktree.update {id, order}` to the selected environment; the rows move when its
    /// events arrive (AC-TREE-17).
    fn reorder(&mut self, reorder: &Reorder, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let env = s.selected;
        let conn = &mut s.envs[env];
        let (sent, what) = match reorder {
            Reorder::Project { id, order } => (conn.update_project_order(id, *order), "move the project"),
            Reorder::Worktree { id, order } => (conn.update_worktree_order(id, *order), "move the worktree"),
        };
        self.tell_unsent(env, sent, what, cx);
    }

    /// `sidebar.focus` (AC-TREE-15): shows the panel when hidden and puts keyboard focus on the current row.
    pub(super) fn focus_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.squeezed() {
            return;
        }
        if !self.ui.panel.visible {
            self.toggle_panel(cx);
        }
        self.projects.update(cx, |p, cx| p.focus_tree(window, cx));
    }

    /// `panel.search` (AC-PANEL-06): shows the panel when hidden and opens the project filter with focus.
    pub(super) fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.squeezed() {
            return;
        }
        if !self.ui.panel.visible {
            self.toggle_panel(cx);
        }
        self.projects.update(cx, |p, cx| p.focus_filter(window, cx));
    }

    /// The palette's move actions, of the project or the worktree that is meant.
    pub(super) fn move_row(&mut self, project: bool, down: bool, cx: &mut Context<Self>) {
        let row = if project {
            self.meant_project(cx)
        } else {
            self.meant_worktree(cx)
        };
        if let Some(reorder) = row.and_then(|row| self.projects.read(cx).move_request(&row, down)) {
            self.reorder(&reorder, cx);
        }
    }
}
