//! The palette and its steps: opening and closing it, the chooser steps (`New worktree…`, the new tab),
//! their picks and commands, and the `Add project…` path step.

use gpui::{AppContext as _, Context, Entity, Focusable as _, Window};
use zookeepr_proto::worktree::Branches;

use super::front::Wants;
use super::{RootEvent, RootView};
use crate::ui::menu;
use crate::ui::motion::{Leaving, Slides};
use crate::ui::palette::{PaletteEvent, PaletteView};
use crate::ui::skills::SkillsEvent;
use crate::vm::clone::Failed;
use crate::vm::close::Subject;
use crate::vm::closed_tabs;
use crate::vm::conn_state::not_connected;
use crate::vm::errors::Command as ErrorsCommand;
use crate::vm::new_worktree::Command as WorktreeCommand;
use crate::vm::palette::{Mode, Outcome, Palette, Step, routed_prefix};
use crate::vm::{distro_add, folder, jump, programs, tabs as tabs_vm};

impl RootView {
    /// `worktree.create` (`Ctrl+Shift+N`): the `New worktree ›` step for the project whose menu it was chosen in, else
    /// for the current worktree's.
    pub(super) fn open_new_worktree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tree = self.projects.read(cx).tree();
        let project = match &self.menu_row {
            Some(row) => tree.project_of(row),
            None => tree.selected().map(|w| w.project.as_str()),
        };
        let project = project.map(str::to_owned);
        if let Some(project) = project {
            self.open_new_worktree_in(&project, window, cx);
        }
    }

    /// The `New worktree ›` step for project `id` of the selected environment (also a tree row's `+`); for a folder project
    /// the notice bar says why there is none.
    pub(super) fn open_new_worktree_in(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &self.session else { return };
        let conn = s.env();
        let Some(project) = conn.projects().iter().find(|p| p.project.id.as_str() == id) else {
            return;
        };
        if !folder::has_worktrees(&project.project) {
            self.notice = Some(folder::no_worktrees(&project.project));
            cx.notify();
            return;
        }
        let home = conn.welcome.as_ref().map_or("", |w| w.env.home.as_str());
        let source = jump::worktree_source(project, conn.worktrees(), home);
        self.open_palette(Palette::text(Step::NewWorktree(source), ""), window, cx);
        // The local and `origin` branches (M2.P9) replace the worktrees' branches when they arrive.
        if let Some(s) = self.session.as_mut() {
            let conn = &mut s.envs[s.selected];
            // Unsent, no answer comes: a Create would be held for ever.
            if !conn.worktree_branches(id)
                && let Some(view) = &self.palette
            {
                let message = not_connected(&conn.spec.name);
                view.update(cx, |view, cx| view.branches_failed(id, &message, cx));
            }
        }
    }

    /// `worktree.branches` answered: the open new-worktree step of `project` lists them, and a Create its Enter
    /// held runs now.
    pub(super) fn branches_arrived(
        &mut self,
        env: usize,
        project: &str,
        branches: &Branches,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(s), Some(view)) = (&self.session, &self.palette) else {
            return;
        };
        let conn = &s.envs[env];
        let Some(view_project) = conn.projects().iter().find(|p| p.project.id.as_str() == project) else {
            return;
        };
        let home = conn.welcome.as_ref().map_or("", |w| w.env.home.as_str());
        let now = self.clock.unix_ms();
        let source = jump::branches_source(view_project, conn.worktrees(), home, branches, now);
        if let Some(Outcome::Worktree(command)) = view.update(cx, |view, cx| view.set_source(source, cx)) {
            // his-hand: his Enter in the step waited for this answer.
            self.as_his(|this| {
                this.close_palette(window, cx);
                this.worktree_command(command, window, cx);
            });
        }
    }

    /// The new-tab menu under `+` (AC-TABS-21, AC-TABS-29): the programs on PATH and the user's own, the last
    /// used one preselected.
    pub(super) fn open_chooser(&mut self, chooser: tabs_vm::Chooser, window: &mut Window, cx: &mut Context<Self>) {
        if self.new_tab_worktree(window, cx).is_none() {
            return;
        }
        // The programs on PATH are read again on every open; a changed answer redraws the open chooser.
        if let Some(s) = self.session.as_mut() {
            s.envs[s.selected].core_status();
        }
        let items = self.chooser_items(&chooser.entries, cx);
        let at = |key: &str| items.iter().position(|item| item.id == key);
        let own = self.ui.new_tab_program().and_then(at);
        let last = own.or_else(|| at(&jump::harness_key(chooser.preselected())));
        menu::under("tabs.add", cx);
        self.open_menu(tabs_vm::NEW_TAB, items, last.unwrap_or(0), window, cx);
    }

    /// The selected environment's programs or the user's own changed: an open new-tab chooser lists them now.
    pub(super) fn refresh_chooser(&mut self, cx: &mut Context<Self>) {
        let (Some(view), Some(s)) = (self.menu().cloned(), self.session.as_ref()) else {
            return;
        };
        if !view.read(cx).is_of("tabs.add") {
            return;
        }
        let entries = tabs_vm::chooser_entries(s.env().harnesses());
        let items = self.chooser_items(&entries, cx);
        view.update(cx, |view, cx| view.set_items(items, cx));
    }

    /// A chosen palette row that is not an action: a distro to add, a worktree jump or a program for a new tab.
    pub(super) fn pick(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(tab) = closed_tabs::of_row(key) {
            self.reopen_tab(Some(tab), window, cx);
            return true;
        }
        if let Some(id) = distro_add::of_row(key) {
            self.choose_distro(id, false, window, cx);
            return true;
        }
        if let Some(worktree) = jump::worktree_of(key) {
            self.open_worktree(worktree, window, cx);
            return true;
        }
        if let Some(harness) = jump::harness_of(key) {
            if self.ui.record_new_tab_kind(harness) {
                self.changed(cx);
                // The strip's chooser preselects the kind from now on.
                self.refresh_tabs(window, cx);
            }
            self.start_tab(harness, window, cx);
            return true;
        }
        if let Some(name) = programs::of_row(key) {
            if self.ui.record_new_tab_program(key) {
                self.changed(cx);
            }
            return self.start_program(name, window, cx);
        }
        self.tab_move_pick(key, cx)
            || self.comment_pick(key, cx)
            || self.file_pick(key, window, cx)
            || self.link_pick(key, window, cx)
    }

    /// The new-worktree step's choice: create (UI creates focus) or open the existing checkout.
    pub(super) fn worktree_command(&mut self, command: WorktreeCommand, window: &mut Window, cx: &mut Context<Self>) {
        self.note_asked(Wants::Front, window, cx);
        match command {
            WorktreeCommand::Open { worktree } => self.open_checkout(&worktree, window, cx),
            WorktreeCommand::Create { project, branch, from } => {
                if let Some(s) = self.session.as_mut() {
                    let sent = s.envs[s.selected].create_worktree(&project, &branch, Some(&from), false);
                    self.creating(&branch, sent, cx);
                }
            }
            WorktreeCommand::Existing { project, branch } => {
                if let Some(s) = self.session.as_mut() {
                    let sent = s.envs[s.selected].create_worktree(&project, &branch, None, true);
                    self.creating(&branch, sent, cx);
                }
            }
        }
    }

    /// The palette or a step of it opens; false when it may not now.
    pub(super) fn open_palette(&mut self, mut palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.may_come(window, cx) {
            return false;
        }
        self.chooser = None;
        self.drop_menu(cx);
        self.clear_targets();
        self.start_prompt = None;
        self.search = None;
        if let (Mode::Text(Step::AddProject), Some(s)) = (palette.mode(), &self.session)
            && let Some(help) = s.env().cannot_clone()
        {
            palette.cannot_clone(help);
        }
        // Over nothing it slides in; a step replacing an open palette stays put.
        let fresh = self.palette.is_none();
        let view = cx.new(|cx| {
            let mut view = PaletteView::new(palette, cx);
            if fresh {
                view.slide_in(cx);
            }
            view
        });
        cx.subscribe_in(&view, window, |this, _, event: &PaletteEvent, window, cx| match event {
            PaletteEvent::Complete(prefix) => {
                if let Some(s) = this.session.as_mut() {
                    // Completed where the path would be added (M2.P7): a WSL UNC prefix by its distro.
                    let on = &s.envs[s.selected];
                    let (env, path) = crate::conn::project_target(prefix, &on.spec.id, on.windows_server());
                    let routed = routed_prefix(prefix, path);
                    if let Some(conn) = s.envs.iter_mut().find(|e| e.spec.id == env) {
                        conn.fs_complete(prefix, &routed);
                    }
                }
            }
            PaletteEvent::Clone(question) => this.plan_clone(question, window, cx),
            PaletteEvent::Clicked(mode, outcome) => this.palette_outcome(mode, outcome.clone(), window, cx),
        })
        .detach();
        self.note_invoker(window, cx);
        self.focus_opened(&view.focus_handle(cx), window, cx);
        self.replace_leaving(cx);
        self.palette = Some(view);
        cx.notify();
        true
    }

    /// Before a palette, dialog or page opens over nothing: its invoker, the chrome focus stop that has focus (`None`
    /// for the terminal). The cores hear whether it covers the terminal.
    pub(super) fn note_invoker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(window, cx);
        if self.palette.is_none() && self.dialog.is_none() && !self.page_open() {
            self.invoker = self.chrome_focus(window, cx);
        }
        self.push_views(window, cx);
    }

    /// Opens a palette text step with its starting text in the field (selected when `select`).
    pub(super) fn open_text(&mut self, palette: Palette, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_palette(palette, window, cx)
            && let Some(view) = &self.palette
        {
            view.update(cx, |view, cx| view.prefill(select, window, cx));
        }
    }

    pub(super) fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_palette(cx);
        self.restore_invoker(window, cx);
        cx.notify();
    }

    /// The palette and the state of its step go (a jump waiting for its start confirmation with them); the palette
    /// slides out.
    pub(super) fn drop_palette(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.palette.take() {
            self.leave(view, cx);
        }
        self.chooser = None;
        self.clear_targets();
        self.start_prompt = None;
        self.search = None;
        self.lists.jump.dismiss();
    }

    /// The visible session changed (another tab or environment) under the overlays it owned: an open dialog or
    /// Edit modal closes as Cancel, sending nothing, and the palette closes. Focus is the caller's: it shows the
    /// new session. A question about every environment's agents stays. True when something was closed.
    pub(super) fn dismiss_overlays(&mut self, cx: &mut Context<Self>) -> bool {
        let dialog = self.dialog.is_some() && !self.asks(cx);
        let question = self.hide_question(cx);
        let modal = question || self.edit_modal().is_some() || self.server_dialog().is_some();
        let menu = self.drop_menu(cx).is_some();
        let open = menu || self.palette.is_some() || dialog || modal || self.usage.is_some();
        if self.palette.is_some() {
            self.drop_palette(cx);
        }
        if dialog {
            self.close_dialog(cx);
        }
        self.usage = None;
        self.close_edit_modal(cx);
        self.close_server_dialog(cx);
        self.invoker = None;
        if open {
            cx.notify();
        }
        open
    }

    /// The current worktree (`moved`) or the visible tab is another one: what is about something that went closes, and where it
    /// was in front (`about`) a menu and a list of the palette about it too. The rest stays, with what was typed. True when
    /// something was closed.
    pub(super) fn drop_moot(&mut self, about: bool, moved: bool, cx: &mut Context<Self>) -> bool {
        let menu = about && self.drop_moot_menu(moved, cx);
        let conn = self.session.as_ref().map(|s| s.env());
        let gone = |subject: Subject<'_>| conn.is_some_and(|conn| conn.lacks(subject));
        let palette = self.palette.as_ref().is_some_and(|view| {
            let moved = self.editing.moves().is_some_and(|id| gone(Subject::Worktree(id)));
            match view.read(cx).palette().mode() {
                Mode::Commands | Mode::Pick(_) => about,
                Mode::MoveToGroup => moved,
                Mode::Text(Step::NewWorktree(source) | Step::From(source, _)) => {
                    gone(Subject::Project(&source.project))
                }
                _ => false,
            }
        });
        let edit = self
            .edit_modal()
            .is_some_and(|view| gone(view.read(cx).edit().subject()));
        if palette {
            self.drop_palette(cx);
        }
        if edit {
            self.close_edit_modal(cx);
        }
        menu || palette || edit
    }

    /// The Agents page and the error list close for a terminal the user goes to from outside the window; the focus is
    /// that terminal's.
    pub(super) fn close_pages(&mut self, cx: &mut Context<Self>) {
        if let Some(page) = &self.skills {
            page.update(cx, |_, cx| cx.emit(SkillsEvent::Close));
            self.invoker = None;
        }
        if let Some(page) = self.errors.view() {
            page.update(cx, |_, cx| cx.emit(ErrorsCommand::Close));
            self.invoker = None;
        }
    }

    /// A closed overlay slides out (`motion.close_slide_ms`), drawn under any open one; under reduced motion it goes
    /// at once.
    pub(super) fn leave<V: Slides>(&mut self, view: Entity<V>, cx: &mut Context<Self>) {
        self.leaving.extend(Leaving::start(view, cx));
    }

    /// An overlay opens: the closed ones still sliding out go at once, as a palette step replacing an open palette
    /// does not slide. Two dialogs in a row (a refusal after a confirmation) never show the same controls twice, and
    /// the one the user sees is the only one there.
    pub(super) fn replace_leaving(&mut self, cx: &mut Context<Self>) {
        self.drop_menu(cx);
        self.leaving.clear();
    }

    /// The open dialog, if any, closes (sliding out); focus is the caller's.
    pub(super) fn close_dialog(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.dialog.take() {
            self.leave(view, cx);
        }
    }

    /// Opens the add-project step (`Add project ›`, paths completed through `fs.complete`).
    pub(super) fn open_add_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let again = self
            .session
            .as_mut()
            .and_then(|s| s.envs[s.selected].failed_to_repeat());
        // What was entered for a clone that failed, selected: typing replaces it.
        let step = match again {
            Some(Failed {
                address,
                name,
                folder: Some(folder),
                ..
            }) => Palette::clone_to(&address, &name, &folder),
            Some(failed) => Palette::text(Step::AddProject, &failed.address),
            None => Palette::text(Step::AddProject, ""),
        };
        self.open_text(step, true, window, cx);
        // Nothing typed yet: the environment's home folders are the first rows.
        if let Some(view) = &self.palette {
            view.update(cx, |view, cx| view.request_completion(cx));
        }
    }

    /// The text a step submitted: `project.add {path}`, or a variable's value.
    pub(super) fn submit_step(&mut self, step: &Mode, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.note_asked(Wants::Front, window, cx);
        match (step, self.session.as_mut()) {
            (Mode::Text(Step::AddProject), Some(s)) => {
                // A WSL UNC path goes to its distro's core with the Linux path (M2.P7); an environment the app
                // does not list leaves the path to the selected core, which names the right one when it refuses.
                let on = &s.envs[s.selected];
                let (env, path) = crate::conn::project_target(text, &on.spec.id, on.windows_server());
                let (at, path) = match s.envs.iter().position(|e| e.spec.id == env) {
                    Some(at) => (at, path),
                    None => (s.selected, text.to_owned()),
                };
                // Nothing is sent to an environment that is not connected (a stopped distro): say so (P2-2).
                if !s.envs[at].add_project(&path) {
                    let message = not_connected(&s.envs[at].spec.name);
                    self.add_project_failed(text, &message, window, cx);
                }
            }
            (Mode::Text(Step::AddProject), None) => cx.emit(RootEvent::AddProject(text.to_owned())),
            _ => {}
        }
    }

    /// `project.add` refused `path`: the step opens again with `message` under the field.
    pub fn add_project_failed(&mut self, path: &str, message: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_text(Palette::failed(path, message), false, window, cx);
    }
}
