//! The Edit modal's wiring (M2.U5; D31, R6): the palette actions `Edit project…` (`project.rename`), `Edit group…`
//! (`group.rename`), `Edit worktree…` (`worktree.rename`) and `New group…` (`group.create`) open [`EditModal`] on
//! the row whose menu they are in or that the keyboard is on, else on the current worktree, its group or its project;
//! `Edit tab…` (`tab.rename`) on the tab whose menu it is in, else the one in front. Every menu opens it with
//! [`RootView::edit_thing`]. While it is open
//! it takes its keys first and swallows the global chords; a save goes to the selected environment's core (P8), and
//! closing returns focus to where it was (AC-KEY-07). `Choose image…` asks the platform file chooser and maps the
//! file into the environment's namespace (a WSL distro reads `C:\x.png` as `/mnt/c/x.png`).
//! `Move worktree to group…` opens a palette step of the project's groups; `Remove group` removes one at once
//! (`vm/groups.rs`).

use gpui::{AppContext as _, Context, Entity, Focusable as _, KeyDownEvent, PathPromptOptions, Window};

use zookeepr_proto::model::EnvId;

use super::front::ByItself as _;
use super::{RootEvent, RootView, paste, status::tab_harness};
use crate::ui::{
    actions,
    edit_modal::{EditModal, ModalEvent, modal_key},
    theme,
};
use crate::vm::conn_state::not_connected;
use crate::vm::edit::{Edit, Kind, Request};
use crate::vm::far_picture;
use crate::vm::groups::{MoveToGroup, remove_group};
use crate::vm::keymap::{self, Focus, Route};
use crate::vm::new_worktree::tilde;
use crate::vm::palette::{Mode, Palette};
use crate::vm::remove::remove_failed;
use crate::vm::tree::RowKey;

/// The palette actions that open the modal (their ids are the CLI verbs, D29).
pub(super) const PROJECT_EDIT: &str = "project.rename";
pub(super) const GROUP_EDIT: &str = "group.rename";
pub(super) const WORKTREE_EDIT: &str = "worktree.rename";
pub(super) const GROUP_CREATE: &str = "group.create";
/// Membership (`vm/groups.rs`): the `Move worktree to group…` palette step and `Remove group`.
pub(super) const WORKTREE_MOVE: &str = "worktree.move";
pub(super) const GROUP_REMOVE: &str = "group.remove";

/// Whether `id` is one of the row editing actions here.
pub(super) fn is_edit(id: &str) -> bool {
    matches!(
        id,
        PROJECT_EDIT | GROUP_EDIT | WORKTREE_EDIT | GROUP_CREATE | WORKTREE_MOVE | GROUP_REMOVE
    )
}

/// What the Edit modal opens on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Editable {
    /// A project, group or worktree of the selected environment.
    Row(RowKey),
    /// A tab of the selected environment, by its terminal's id.
    Tab(String),
    /// An environment, by its id.
    Env(String),
}

/// The open modal and where focus returns when it closes.
#[derive(Default)]
pub(super) struct Editing {
    modal: Option<Entity<EditModal>>,
    /// The chrome focus stop that had focus when it opened (`None`: the terminal did).
    invoker: Option<gpui::FocusHandle>,
    /// The open `Move worktree to group…` step.
    move_to: Option<MoveToGroup>,
}

impl Editing {
    /// The worktree of the open `Move worktree to group…` step.
    pub(super) fn moves(&self) -> Option<&str> {
        self.move_to.as_ref().map(MoveToGroup::worktree)
    }
}

impl RootView {
    /// The row Edit action `id` acts on now ([`Self::meant_row`]). `New group…` targets a project.
    fn edit_target(&self, id: &str, cx: &gpui::App) -> Option<RowKey> {
        let tree = self.projects.read(cx).tree();
        match id {
            PROJECT_EDIT => self.meant_project(cx),
            WORKTREE_EDIT | WORKTREE_MOVE => self.meant_worktree(cx),
            GROUP_CREATE => {
                let current = tree.selected().map(|w| RowKey::Worktree(w.id.as_str().to_owned()));
                let row = self.meant_row(|_| true, current)?;
                tree.project_of(&row).map(|project| RowKey::Project(project.to_owned()))
            }
            GROUP_EDIT | GROUP_REMOVE => {
                let current = || {
                    let w = tree.selected()?;
                    let project = tree.projects().iter().find(|p| p.project.id == w.project)?;
                    let group = w.group.as_deref();
                    let name = group.filter(|g| project.project.groups.iter().any(|x| x.name == *g))?;
                    Some(RowKey::Group {
                        project: w.project.as_str().to_owned(),
                        name: name.to_owned(),
                    })
                };
                self.meant_row(|row| matches!(row, RowKey::Group { .. }), current())
            }
            _ => None,
        }
    }

    /// Whether Edit action `id` has a row to act on.
    pub(super) fn edit_handles(&self, id: &str, cx: &gpui::App) -> bool {
        match (id, self.edit_target(id, cx)) {
            (WORKTREE_MOVE, Some(RowKey::Worktree(wid))) => self.move_step(&wid, cx).is_some(),
            (_, target) => target.is_some(),
        }
    }

    /// The `Move worktree to group…` step for worktree `wid`; `None` when it has nowhere to go.
    fn move_step(&self, wid: &str, cx: &gpui::App) -> Option<MoveToGroup> {
        let tree = self.projects.read(cx).tree();
        let worktree = tree.worktrees().iter().find(|w| w.id.as_str() == wid)?;
        let project = tree.projects().iter().find(|p| p.project.id == worktree.project)?;
        MoveToGroup::new(project, worktree)
    }

    /// The request of row `id` of the open `Move worktree to group…` step, which ends with it.
    pub(super) fn take_move(&mut self, id: &str) -> Option<Request> {
        self.editing.move_to.take()?.resolve(id)
    }

    /// A row edit for the selected environment's core; without a session it is emitted for the app. While the core is not
    /// connected, why nothing was sent.
    pub(super) fn send_request(&mut self, request: Request, cx: &mut Context<Self>) -> Result<(), String> {
        let Request { method, params } = request;
        let Some(s) = self.session.as_mut() else {
            cx.emit(RootEvent::Request { method, params });
            return Ok(());
        };
        let conn = &mut s.envs[s.selected];
        if conn.edit(method, params) {
            return Ok(());
        }
        Err(format!("Not saved: {}.", not_connected(&conn.spec.name)))
    }

    /// Runs Edit action `id` on its target row; false without one.
    pub(super) fn run_edit(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.edit_target(id, cx) {
            Some(target) => self.open_edit(id, &target, window, cx),
            None => false,
        }
    }

    /// Opens the modal of Edit action `id` on row `target` (also the row menu and scripted dispatch); false when
    /// the row does not fit the action or is gone.
    pub fn open_edit(&mut self, id: &str, target: &RowKey, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match (id, target) {
            (WORKTREE_MOVE, RowKey::Worktree(wid)) => {
                let Some(step) = self.move_step(wid, cx) else {
                    return false;
                };
                self.open_palette(Palette::open(Mode::MoveToGroup, step.items()), window, cx);
                self.editing.move_to = Some(step);
                return true;
            }
            (GROUP_REMOVE, RowKey::Group { project, name }) => {
                let Some(s) = self.session.as_mut() else {
                    return self.send_request(remove_group(project, name), cx).is_ok();
                };
                let conn = &mut s.envs[s.selected];
                if !conn.remove_group(project, name) {
                    self.notice = Some(remove_failed(name, &not_connected(&conn.spec.name)));
                    cx.notify();
                }
                return true;
            }
            (GROUP_CREATE, RowKey::Project(pid)) => {
                let tree = self.projects.read(cx).tree();
                let project = tree.projects().iter().find(|p| p.project.id.as_str() == pid);
                let edit = project.map(|p| Edit::new_group(p, &theme::CURATED_ICONS, &theme::SWATCHES));
                return edit.is_some_and(|edit| self.show_here(edit, window, cx));
            }
            (PROJECT_EDIT, RowKey::Project(_))
            | (GROUP_EDIT, RowKey::Group { .. })
            | (WORKTREE_EDIT, RowKey::Worktree(_)) => {}
            _ => return false,
        }
        self.edit_thing(&Editable::Row(target.clone()), window, cx)
    }

    /// Opens the Edit modal for `thing`: its name, icon and colour. False when it is gone.
    pub fn edit_thing(&mut self, thing: &Editable, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let env = self.session.as_ref().map(|s| s.env());
        let home = env
            .and_then(|env| env.welcome.as_ref())
            .map_or("", |w| w.env.home.as_str());
        // An older core would leave them out in silence.
        let keeps = env.is_none_or(|env| env.keeps_styles());
        let styled = |edit: Edit| if keeps { edit } else { edit.without_style() };
        let tree = self.projects.read(cx).tree();
        let project = |pid: &str| tree.projects().iter().find(|p| p.project.id.as_str() == pid);
        let (curated, own_first, swatches) = (&theme::CURATED_ICONS, &theme::ICONS_WITH_DEFAULT, &theme::SWATCHES);
        let edit = match thing {
            Editable::Row(RowKey::Project(pid)) => {
                project(pid).map(|p| Edit::project(p, tilde(p.project.root.as_str(), home), curated, swatches))
            }
            Editable::Row(RowKey::Group { project: pid, name }) => {
                project(pid).and_then(|p| Edit::group(p, name, curated, swatches))
            }
            Editable::Row(RowKey::Worktree(wid)) => {
                let worktree = tree.worktrees().iter().find(|w| w.id.as_str() == wid);
                worktree.map(|w| styled(Edit::worktree(w, own_first, swatches)))
            }
            Editable::Tab(tab) => {
                let tab = env.and_then(|env| env.terminals.iter().find(|t| t.id.as_str() == tab));
                tab.map(|t| {
                    let (icon, folder) = (tab_harness(t).icon(), tilde(&t.cwd, home));
                    styled(Edit::terminal(t, icon, folder, own_first, swatches))
                })
            }
            Editable::Env(id) => {
                self.open_env_edit(id, window, cx);
                return self.edit_modal().is_some();
            }
        };
        edit.is_some_and(|edit| self.show_here(edit, window, cx))
    }

    /// `tab.rename`: the modal of [`Self::named_tab`]; a pending one has no terminal yet.
    pub(super) fn edit_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.named_tab().map(str::to_owned) {
            self.edit_thing(&Editable::Tab(tab), window, cx);
        }
    }

    /// Opens the modal of `edit`, which is about something of the selected environment.
    fn show_here(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let shows = self.session.as_ref().is_none_or(|s| s.env().takes_picture());
        let edit = if !shows { edit.without_images() } else { edit };
        self.show_edit(edit, window, cx);
        true
    }

    /// Opens the modal of `edit`.
    pub(super) fn show_edit(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        self.editing.invoker = self.chrome_focus(window, cx);
        let view = cx.new(|cx| {
            let mut view = EditModal::new(edit, cx);
            view.slide_in(cx);
            view
        });
        cx.subscribe_in(&view, window, |this, _, event: &ModalEvent, window, cx| {
            this.edit_event(event.clone(), window, cx);
        })
        .detach();
        view.update(cx, |modal, cx| modal.prefill(window, cx));
        self.focus_opened(&view.focus_handle(cx), window, cx);
        self.replace_leaving(cx);
        self.editing.modal = Some(view);
        cx.notify();
    }

    /// The open Edit modal.
    pub fn edit_modal(&self) -> Option<&Entity<EditModal>> {
        self.editing.modal.as_ref()
    }

    /// The Edit modal goes without saving, at once (the window went), and focus is left to the caller.
    pub(super) fn drop_edit_modal(&mut self) {
        self.editing.modal = None;
        self.editing.invoker = None;
    }

    /// The Edit modal closes without saving, sliding out, and focus is left to the caller (a session switch,
    /// `dismiss_overlays`).
    pub(super) fn close_edit_modal(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.editing.modal.take() {
            self.leave(view, cx);
        }
        self.editing.invoker = None;
    }

    fn edit_event(&mut self, event: ModalEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ModalEvent::ChooseImage => return self.choose_image(window, cx),
            ModalEvent::SaveEnv(id, change) => return self.save_env_edit(&id, change, window, cx),
            ModalEvent::Write(write) => return self.save_variable(&write, window, cx),
            ModalEvent::SaveProgram(edit) => return self.save_program(&edit, window, cx),
            ModalEvent::Save(request) => {
                if let Err(why) = self.send_request(request, cx) {
                    // It stays, with what was typed.
                    if let Some(modal) = self.editing.modal.clone() {
                        modal.update(cx, |modal, cx| modal.refuse(why, window, cx));
                    }
                    return;
                }
            }
            ModalEvent::Closed => {}
        }
        self.end_edit(window, cx);
    }

    /// The Edit modal goes, and the focus back to where it was.
    pub(super) fn end_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.editing.modal.take() {
            self.leave(view, cx);
        }
        let invoker = self.editing.invoker.take();
        self.refocus(invoker, window, cx);
        cx.notify();
    }

    /// `Choose image…` (AC-MODAL-16): the platform chooser; the file, in the selected environment's namespace,
    /// becomes the icon in the window that asked, and in no other that is open by then.
    fn choose_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asked) = self.edit_modal().map(Entity::downgrade) else {
            return;
        };
        let (env, root) = self.session.as_ref().map_or_else(Default::default, |s| {
            let conn = s.env();
            (conn.spec.id.clone(), paste::automount_root(conn).map(str::to_owned))
        });
        // An environment's picture is drawn by this app, wherever the environment is.
        let here = self
            .edit_modal()
            .is_some_and(|modal| matches!(modal.read(cx).edit().kind(), Kind::Env { .. } | Kind::Program(_)));
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(path) = paths.first().map(|p| p.to_string_lossy().into_owned()) else {
                return;
            };
            let path = if here {
                path
            } else {
                let path = crate::conn::env_file_path(&path, &env, root.as_deref());
                match env.parse() {
                    Ok(EnvId::Native) => path,
                    _ => far_picture::mark(&env, &path),
                }
            };
            // The root or the modal may be gone by now; then nothing changes.
            let _ = this.by_itself_in(cx, |root, window, cx| {
                if let Some(modal) = root.editing.modal.clone().filter(|modal| asked == *modal) {
                    modal.update(cx, |m, cx| m.chosen(&path, window, cx));
                    if let Some(env) = root.session.as_ref().map(|s| s.selected) {
                        root.load_icon_pictures(env, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// While the modal is open its keys go to it first and the global chords are swallowed; typing reaches the
    /// focused field. False when no modal is open.
    pub(super) fn edit_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(modal) = self.editing.modal.clone() else {
            return false;
        };
        let Some(chord) = actions::chord_from_keystroke(&event.keystroke) else {
            return true;
        };
        if let Some(key) = modal_key(chord)
            && modal.read(cx).takes(key)
        {
            // A held key presses a button once, and not the one that its press opened the dialog with.
            if !(event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space")) {
                modal.update(cx, |m, cx| m.handle_key(key, window, cx));
            }
            cx.stop_propagation();
        } else if let Route::Global(_) = keymap::dispatch(&self.keymap, false, Focus::Field, chord) {
            cx.stop_propagation();
        }
        true
    }
}
