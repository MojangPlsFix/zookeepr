//! What came to the front from elsewhere than the list: its row is brought into sight (AC-TREE-33). Every way there leads
//! through here: [`ProjectsView::select`], [`ProjectsView::select_project`], [`ProjectsView::step`], and another environment.

use gpui::Pixels;

use super::*;

/// Whose rows these are, and whether the row of the current worktree is to be brought into sight.
#[derive(Default)]
pub(super) struct Follow {
    env: Option<String>,
    due: bool,
    /// How high the list was drawn last.
    height: Pixels,
}

impl ProjectsView {
    /// Makes worktree `id` current. Also when it is already: he, or a command that may, goes there.
    pub fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.tree.select(id) {
            cx.emit(ProjectsEvent::Selected(id.to_owned()));
        }
        self.follow(cx);
    }

    /// Makes the first worktree of project `id` current.
    pub fn select_project(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.tree.select_project(id)
            && let Some(id) = self.tree.selected_id()
        {
            cx.emit(ProjectsEvent::Selected(id.to_owned()));
        }
        self.follow(cx);
    }

    /// `worktree.next` / `worktree.prev`.
    pub fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(id) = self.tree.step(forward) {
            cx.emit(ProjectsEvent::Selected(id));
        }
        self.follow(cx);
    }

    /// The rows are those of environment `env` now, whose current worktree was `worktree`. That comes with every change of
    /// them, by itself, so the list stays where it is unless the environment is another.
    pub fn restore(&mut self, env: &str, worktree: Option<&str>, cx: &mut Context<Self>) {
        if let Some(id) = worktree.filter(|id| self.tree.select(id)) {
            cx.emit(ProjectsEvent::Selected(id.to_owned()));
            cx.notify();
        }
        if self.follow.env.as_deref() != Some(env) {
            self.follow.env = Some(env.to_owned());
            self.follow(cx);
        }
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        self.follow.due = true;
        cx.notify();
    }

    /// The list is `height` high now and stands at `offset`: where it lost some of that, as the sections below it grew, to the
    /// row of the current worktree, the row comes back.
    pub(super) fn keep_in_sight(&mut self, height: Pixels, offset: Pixels, row_height: Pixels, window: &Window) {
        let before = std::mem::replace(&mut self.follow.height, height);
        let bottom = self
            .tree
            .current_index()
            .map(|at| row_height * (at + 1) as f32 + offset);
        if bottom.is_some_and(|bottom| bottom <= before && bottom > height) {
            self.follow.due = true;
            window.request_animation_frame();
        }
    }

    /// Once the list is drawn, with the rows it has then: a hidden panel does it when it opens. Nothing unfolds, as no click
    /// on a row would; the row of what hides the worktree stands for it.
    pub(super) fn show_current(&mut self) {
        if std::mem::take(&mut self.follow.due)
            && let Some(index) = self.tree.current_index()
        {
            self.reveal(index);
        }
    }
}
