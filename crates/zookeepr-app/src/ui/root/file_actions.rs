//! The actions on the files and changes of the worktree: those of the page, of the sidebar and of a file's menu.

use gpui::{Context, Window};
use zookeepr_proto::files::{Against, ChangeGroup, ChangeId, ChangeKind};

use super::front::ByItself as _;
use super::status::{tab_harness, tab_status};
use super::{RootView, Session};
use crate::ui::file_manager::{self, OpenFile};
use crate::ui::files::hub::Hub;
use crate::ui::files::page;
use crate::ui::motion;
use crate::vm::files::state::{Page, Side};
use crate::vm::files::{ask, changes, tree};
use crate::vm::find::{self, EDIT_FIND};
use crate::vm::notice::NoticeKind;
use crate::vm::old_branch;
use crate::vm::palette::{Group, PaletteItem};
use crate::vm::projects::tab_worktree;
use crate::vm::scroll_step::ScrollStep;
use crate::vm::tabs::{Harness, TabStatus};

/// The sidebar opens and closes, `Ctrl+Shift+G`.
pub(super) const TOGGLE: &str = "files.toggle";
const FIND: &str = "files.find";
pub(super) const EDIT_COPY: &str = "edit.copy";
const SHOW_CHANGES: &str = "changes.show";
const BASE: &str = crate::ui::files::changes_rows::CHOOSE_BASE;
const AS_LIST: &str = "changes.as_list";
const AS_TREE: &str = "changes.as_tree";
const FOLD: &str = "change.fold";
const STAGE: &str = "changes.stage";
const UNSTAGE: &str = "changes.unstage";
const STAGE_PART: &str = "changes.stage_part";
const UNSTAGE_PART: &str = "changes.unstage_part";
const SHOW: &str = "file.show";
const COPY_PATH: &str = "file.copy_path";
const COPY_RELATIVE: &str = "file.copy_relative_path";
const OPEN_EDITOR: &str = "file.open_editor";
const REVEAL: &str = "file.reveal";
const GIVE: &str = "file.give";

/// The menu of a file.
const MENU: &[&str] = &[
    SHOW,
    FOLD,
    STAGE,
    UNSTAGE,
    GIVE,
    COPY_PATH,
    COPY_RELATIVE,
    OPEN_EDITOR,
    REVEAL,
];

/// The rows of the pickers: a branch to compare with, a terminal to give the file to.
const BASE_ROW: &str = "base:";
const GIVE_ROW: &str = "give:";
const PICK_BASE: &str = "Compare with";
const PICK_AGENT: &str = "Give to agent";

pub(super) fn is_file(id: &str) -> bool {
    [
        TOGGLE,
        FIND,
        SHOW_CHANGES,
        BASE,
        AS_LIST,
        AS_TREE,
        page::NEXT,
        page::PREV,
        page::SPLIT,
        page::SPACING,
        page::LOOK,
        STAGE_PART,
        UNSTAGE_PART,
    ]
    .contains(&id)
        || MENU.contains(&id)
}

/// `relative` in the folder `root`, written as `root` is.
fn join(root: &str, relative: &str) -> String {
    if root.contains('\\') {
        return format!("{}\\{}", root.trim_end_matches('\\'), relative.replace('/', "\\"));
    }
    format!("{}/{relative}", root.trim_end_matches('/'))
}

impl RootView {
    /// What action `id` does while the page is in front instead of on the terminal it covers; false for any other.
    pub(super) fn page_action(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let page = self.files.page.clone();
        match (id, ScrollStep::from_action(id)) {
            (EDIT_COPY, _) => {
                page.update(cx, |page, cx| page.copy(cx));
            }
            (EDIT_FIND, _) => page.update(cx, |page, cx| page.open_find(window, cx)),
            (_, Some(ScrollStep::PageUp)) => page.update(cx, |page, cx| page.page_by(-1.0, cx)),
            (_, Some(ScrollStep::PageDown)) => page.update(cx, |page, cx| page.page_by(1.0, cx)),
            (_, Some(ScrollStep::Top)) => page.update(cx, |page, cx| page.to_end(false, cx)),
            (_, Some(ScrollStep::Bottom)) => page.update(cx, |page, cx| page.to_end(true, cx)),
            _ => return false,
        }
        true
    }

    /// The file the menu's actions are about: that of the open menu, else of the page, else of the sidebar's row that the
    /// keyboard is on.
    fn file_target(&self, cx: &gpui::App) -> Option<String> {
        if let Some(menu) = &self.files.menu {
            return Some(menu.clone());
        }
        let hub = self.files.hub.read(cx);
        hub.place()?;
        let files = hub.files();
        if self.files.shown {
            return match files.page()? {
                Page::File(path) => Some(path.clone()),
                Page::Changes => self.files.page.read(cx).file_meant(cx),
            }
            .filter(|path| !path.is_empty());
        }
        if !self.files_open(cx) || !self.files.on_rows {
            return None;
        }
        match self.files_side(cx) {
            Side::Files => files.tree.cursor_row().map(|row| row.path.clone()),
            Side::Changes => match files.list.cursor()? {
                changes::Key::File(id) => Some(id.path.clone()),
                changes::Key::Folder(_, dir) => Some(dir.clone()),
                changes::Key::Group(_) | changes::Key::Endings(_) => None,
            },
        }
    }

    /// The folder of the changes that is meant where [`Self::file_target`] is `path`: its row has the cursor.
    fn folder_target<'a>(&self, path: &str, cx: &'a gpui::App) -> Option<&'a changes::Key> {
        let of_rows = self.files.menu.is_some() || !self.files.shown;
        let key = self.files.hub.read(cx).files().list.cursor()?;
        let folder = matches!(key, changes::Key::Folder(_, dir) if dir == path);
        (of_rows && folder && self.files_side(cx) == Side::Changes).then_some(key)
    }

    /// The change that is folded: that of the open menu, else the one he reads, else the one the cursor of the
    /// sidebar is on.
    fn change_target(&self, cx: &gpui::App) -> Option<ChangeId> {
        let files = self.files.hub.read(cx).files();
        let read = || self.files.page.read(cx).change_read(cx).filter(|_| self.files.shown);
        let cursor = || match files.list.cursor()? {
            changes::Key::File(id) => (self.files_side(cx) == Side::Changes).then(|| id.clone()),
            _ => None,
        };
        let Some(menu) = &self.files.menu else {
            return match self.files.shown {
                true => read(),
                false => cursor().filter(|_| self.files_open(cx)),
            };
        };
        // Its path may stand in two groups: the row the menu is of has the cursor.
        let of_menu = |id: &ChangeId| id.path == *menu;
        let any = || files.list.files().iter().map(changes::id).find(of_menu);
        cursor().filter(of_menu).or_else(|| read().filter(of_menu)).or_else(any)
    }

    /// Whether `path` stands in `group` of what is not committed, and not in conflict; of a folder, whether such a file does.
    fn in_group(&self, path: &str, group: ChangeGroup, cx: &gpui::App) -> bool {
        let files = self.files.hub.read(cx).files();
        if let Some(folder) = self.folder_target(path, cx) {
            return folder.group() == group && files.list.stageable(folder);
        }
        files
            .list
            .files()
            .iter()
            .any(|file| file.group == group && file.path == path && file.kind != ChangeKind::Conflicted)
    }

    pub(super) fn file_handles(&self, id: &str, cx: &gpui::App) -> bool {
        let hub = self.files.hub.read(cx);
        let (here, git) = (hub.place().is_some(), hub.files().git());
        let target = || self.file_target(cx);
        match id {
            // Without room it says so.
            TOGGLE => here,
            FIND => here && self.files.room.is_some(),
            SHOW_CHANGES | BASE | AS_LIST | AS_TREE | page::NEXT | page::PREV | page::SPACING => here && git,
            page::SPLIT => here && git && self.files.shown,
            page::LOOK => self.files.shown && hub.files().turns(),
            STAGE_PART | UNSTAGE_PART => {
                let changes = self.files.shown && hub.files().page() == Some(&Page::Changes);
                changes && !hub.files().changes.chosen(id == STAGE_PART, false).is_empty()
            }
            // What folds is on the page.
            FOLD => self.files.shown && hub.files().page() == Some(&Page::Changes) && self.change_target(cx).is_some(),
            STAGE => target().is_some_and(|path| self.in_group(&path, ChangeGroup::Unstaged, cx)),
            UNSTAGE => target().is_some_and(|path| self.in_group(&path, ChangeGroup::Staged, cx)),
            SHOW => target().is_some_and(|path| {
                let is = Page::File(path.clone());
                let shown = self.files.shown && hub.files().page() == Some(&is);
                let folder = hub
                    .files()
                    .tree
                    .rows()
                    .iter()
                    .any(|row| row.path == path && row.is_dir());
                !shown && !folder && self.folder_target(&path, cx).is_none()
            }),
            OPEN_EDITOR | REVEAL => {
                let env = self.selected_env();
                target().is_some() && env.is_some_and(crate::reveal_plan::offered)
            }
            COPY_PATH | COPY_RELATIVE | GIVE => target().is_some(),
            _ => false,
        }
    }

    pub(super) fn run_file(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match id {
            TOGGLE if self.files.room.is_none() => {
                self.files_notice(NoticeKind::Info, super::files::NARROW, cx);
            }
            TOGGLE => {
                let open = self.files_open(cx);
                self.toggle_files(window, cx);
                if open {
                    self.focus_shown(window, cx);
                } else {
                    self.files.list.update(cx, |list, cx| list.focus_rows(window, cx));
                }
            }
            FIND => {
                self.set_files_side(Side::Files, window, cx);
                self.files.list.update(cx, |list, cx| list.focus_find(window, cx));
            }
            SHOW_CHANGES => self.open_changes(None, true, window, cx),
            BASE => self.pick_base(window, cx),
            page::NEXT | page::PREV => {
                let changes = self.files.hub.read(cx).files().page() == Some(&Page::Changes);
                if self.files.shown && changes {
                    self.files.page.update(cx, |page, cx| page.step(id == page::NEXT, cx));
                } else {
                    self.open_changes(None, true, window, cx);
                }
            }
            page::SPLIT => {
                self.ui.files.split = !self.ui.files.split;
                let split = self.ui.files.split;
                self.changed(cx);
                self.files.page.update(cx, |page, cx| page.set_split(split, cx));
            }
            AS_LIST | AS_TREE => {
                let as_list = id == AS_LIST;
                self.ui.files.as_list = as_list;
                self.changed(cx);
                self.files.hub.update(cx, |hub, cx| {
                    hub.set_as_list(as_list);
                    cx.notify();
                });
                self.files.list.update(cx, |list, cx| list.show_cursor(cx));
            }
            page::LOOK => {
                self.ui.files.code = self.files.hub.update(cx, Hub::turn_look);
                self.changed(cx);
            }
            FOLD => {
                if let Some(of) = self.change_target(cx) {
                    self.files.hub.update(cx, |hub, cx| {
                        hub.act(cx, |files, _| files.turn_fold(&of));
                    });
                }
            }
            STAGE_PART | UNSTAGE_PART => {
                self.files
                    .page
                    .update(cx, |page, cx| page.stage_chosen(id == STAGE_PART, cx));
            }
            page::SPACING => {
                self.files.hub.update(cx, |hub, cx| {
                    hub.act(cx, |files, now| files.set_ignore_spacing(!files.ignore_spacing(), now));
                });
            }
            _ => {
                if let Some(path) = self.file_target(cx) {
                    self.run_on_file(id, &path, window, cx);
                }
            }
        }
    }

    fn run_on_file(&mut self, id: &str, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((env, whole)) = self.whole_path(path, cx) else {
            return;
        };
        match id {
            SHOW => self.open_file(path, None, true, window, cx),
            STAGE | UNSTAGE => {
                let paths = match self.folder_target(path, cx) {
                    Some(folder) => self.files.hub.read(cx).files().list.paths(folder),
                    None => vec![path.to_owned()],
                };
                self.files.hub.update(cx, |hub, cx| hub.stage(paths, id == STAGE, cx));
            }
            COPY_PATH => self.copy_text(whole, cx),
            COPY_RELATIVE => self.copy_text(path.to_owned(), cx),
            OPEN_EDITOR => self.open_in_editor(env, path, whole, cx),
            REVEAL => {
                let conn = self.session.as_ref().map(Session::env);
                let root = conn.and_then(super::paste::automount_root);
                let folder = match tree::parent(path) {
                    "" => whole.strip_suffix(path).unwrap_or(&whole).to_owned(),
                    parent => self.whole_path(parent, cx).map_or(whole, |(_, whole)| whole),
                };
                if let Err(why) = file_manager::open(cx, &env, folder.trim_end_matches('/'), root) {
                    self.files_notice(NoticeKind::Error, &why, cx);
                }
            }
            GIVE => self.give(path, window, cx),
            _ => {}
        }
    }

    /// Opens the file in the user's editor, looked for now, at the line he has before him.
    fn open_in_editor(&mut self, env: String, path: &str, whole: String, cx: &mut Context<Self>) {
        let line = self.files_line(path, cx);
        let conn = self.session.as_ref().map(Session::env);
        let root = conn.and_then(super::paste::automount_root).map(str::to_owned);
        let folder = self.whole_path("", cx).map(|(_, folder)| folder).unwrap_or_default();
        let setting = super::files::editor_setting(cx).to_owned();
        let looked = file_manager::find(cx, setting);
        cx.spawn(async move |this, cx| {
            let found = looked.await;
            this.by_itself(cx, |this, cx| {
                let file = OpenFile {
                    env: &env,
                    folder: &folder,
                    path: &whole,
                    automount_root: root.as_deref(),
                    line,
                };
                if let Err(why) = file_manager::open_file(cx, &file, found) {
                    this.files_notice(NoticeKind::Error, &why, cx);
                }
            })
        })
        .detach();
    }

    /// The environment of the current worktree and the whole path of `relative` in it.
    pub(super) fn whole_path(&self, relative: &str, cx: &gpui::App) -> Option<(String, String)> {
        let place = self.files.hub.read(cx).place()?;
        let tree = self.projects.read(cx).tree();
        let worktree = tree
            .selected()
            .filter(|worktree| worktree.id.as_str() == place.worktree)?;
        Some((place.env.clone(), join(worktree.path.as_str(), relative)))
    }

    /// The file `path` of the current worktree was dropped on the terminal of tab `tab`: its whole path is typed there, as a
    /// dropped file's is. Both are on one machine, so it is that path in a distro and on a server too.
    pub(super) fn file_dropped(&mut self, tab: &str, path: &str, cx: &mut Context<Self>) {
        let Some((env, whole)) = self.whole_path(path, cx) else {
            return;
        };
        let here = self.session.as_ref().filter(|s| s.env().spec.id == env);
        if let Some(view) = here.and_then(|s| s.mirrors.view(tab)) {
            view.update(cx, |view, cx| view.paste_sent_files(&[whole], cx));
        }
    }

    /// The sidebar opens or closes; the focus stays.
    pub(super) fn toggle_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.files.room.is_none() || self.files.hub.read(cx).place().is_none() {
            return;
        }
        let focused = self.files.list.read(cx).is_focused(window, cx);
        self.files.resize.cancel();
        self.ui.files.visible = !self.ui.files.visible;
        self.panes.files.turn(self.ui.files.visible, motion::moves(cx));
        self.changed(cx);
        self.sync_files(window, cx);
        if focused && !self.ui.files.visible {
            self.focus_shown(window, cx);
        }
        cx.notify();
    }

    /// The sidebar is open on `side`.
    pub(super) fn set_files_side(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        self.ui.files.side = side;
        self.files.list.update(cx, |list, cx| list.set_side(side, cx));
        self.changed(cx);
        if !self.ui.files.visible {
            self.toggle_files(window, cx);
        }
        self.sync_files(window, cx);
    }

    pub(super) fn open_file_menu(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.file_menu_items(&path, cx);
        // Opening it forgets the file of the one before.
        if self.open_menu(tree::name(&path), items, 0, window, cx) {
            self.files.menu = Some(path);
        }
    }

    /// How the changed files stand in the sidebar.
    pub(super) fn open_list_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.menu_items(&[AS_LIST, AS_TREE], cx);
        let marked = items.iter().position(|item| item.checked == Some(true)).unwrap_or(0);
        self.open_menu("Changes", items, marked, window, cx);
    }

    /// What can be done with the file `path`.
    pub(super) fn file_menu_items(&mut self, path: &str, cx: &mut Context<Self>) -> Vec<PaletteItem> {
        self.files.menu = Some(path.to_owned());
        self.look_for_editor(cx);
        self.menu_items(MENU, cx)
    }

    pub(super) fn name_switches(&self, items: &mut [PaletteItem], cx: &gpui::App) {
        let files = self.files.hub.read(cx).files();
        let of = self.change_target(cx);
        crate::ui::actions::name_switches(items, &|id| match id {
            FOLD => of.as_ref().is_some_and(|of| files.changes.is_folded(of)),
            super::SIDEBAR_TOGGLE => self.panel_shown(),
            super::FULL_SCREEN => self.full_screen,
            super::tab_menu::TAB_PIN => self.pin_target(cx).is_some_and(|target| target.pinned),
            TOGGLE => self.files_open(cx),
            page::SPLIT => self.ui.files.split,
            page::LOOK => files.shows_code(),
            page::SPACING => files.ignore_spacing(),
            super::comment_actions::DONE => self.comment_is_done(cx),
            _ => false,
        });
        for item in items.iter_mut() {
            item.checked = match item.id.as_ref() {
                AS_LIST => Some(self.ui.files.as_list),
                AS_TREE => Some(!self.ui.files.as_list),
                _ => None,
            };
        }
        if let [(_, agent)] = self.takers(cx).0.as_slice()
            && let Some(item) = items.iter_mut().find(|item| item.id == GIVE)
        {
            // Without a choice it goes there at once.
            item.title = format!("Give file to {}", crate::ui::files::plain(agent)).into();
            item.keywords = Some("agent".into());
        }
        if self.files_page_shown()
            && let Some(item) = items.iter_mut().find(|item| item.id == EDIT_FIND)
        {
            item.title = match files.page() {
                Some(Page::Changes) => find::IN_CHANGES,
                _ => find::IN_FILE,
            }
            .into();
            item.keywords = Some(find::PLACEHOLDER.into());
        }
        let texts = self
            .file_target(cx)
            .is_some_and(|path| crate::open_plan::for_editor(&path));
        if let Some(editor) = self.editor().filter(|_| texts)
            && let Some(item) = items.iter_mut().find(|item| item.id == OPEN_EDITOR)
        {
            item.title = format!("Open in {}", crate::ui::files::plain(&editor.name)).into();
            item.keywords = Some("editor".into());
        }
    }

    /// `Compare with`: the usual base first, then the other branches.
    fn pick_base(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let files = self.files.hub.read(cx).files();
        let Some(bases) = files.bases() else {
            // Never opened, the sidebar has not asked yet.
            self.set_files_side(Side::Changes, window, cx);
            return;
        };
        let row = |name: &String| {
            let mut item = PaletteItem::new(format!("{BASE_ROW}{name}"), crate::ui::files::plain(name).to_string())
                .group(Group::Choices);
            let behind = bases.behind.as_ref().filter(|behind| behind.branch == *name);
            if *files.against() == Against::Branch(name.clone()) {
                item = item.end("Compared now");
            } else if let Some(behind) = behind {
                item = item.counted_end(old_branch::told(behind.count, &crate::ui::files::plain(&behind.of)));
            }
            item
        };
        let others = bases.branches.iter().filter(|name| Some(*name) != bases.usual.as_ref());
        let items: Vec<PaletteItem> = bases.usual.iter().chain(others).map(row).collect();
        if items.is_empty() {
            self.files_notice(NoticeKind::Info, "There is no other branch to compare with.", cx);
            return;
        }
        self.open_choice(PICK_BASE, items, window, cx);
        self.files
            .hub
            .update(cx, |hub, cx| hub.act(cx, |files, now| files.want_bases(now)));
    }

    /// A row of one of the pickers here was chosen; false for any other.
    pub(super) fn file_pick(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(base) = key.strip_prefix(BASE_ROW) {
            let against = Against::Branch(base.to_owned());
            self.set_files_side(Side::Changes, window, cx);
            self.files
                .hub
                .update(cx, |hub, cx| hub.act(cx, |files, now| files.compare_with(against, now)));
            return true;
        }
        if let Some(terminal) = key.strip_prefix(GIVE_ROW) {
            if let Some(path) = self.file_target(cx) {
                self.give_to(terminal, &path, window, cx);
            }
            return true;
        }
        false
    }

    /// The agents of the current worktree that can take a path: those that run and do not wait for an answer, which the
    /// path would be typed into.
    fn takers(&self, cx: &gpui::App) -> (Vec<(String, String)>, bool) {
        let tree = self.projects.read(cx).tree();
        let (Some(s), Some(worktree)) = (self.session.as_ref(), tree.selected()) else {
            return (Vec::new(), false);
        };
        let conn = s.env();
        let mut blocked = false;
        let mut takers = Vec::new();
        for t in &conn.terminals {
            let here = tab_worktree(&t.worktree, &t.cwd) == worktree.path.as_str();
            if !here || !t.running || tab_harness(t) == Harness::Shell {
                continue;
            }
            if tab_status(conn, t) == Some(TabStatus::Blocked) {
                blocked = true;
                continue;
            }
            takers.push((t.id.as_str().to_owned(), t.title.clone()));
        }
        (takers, blocked)
    }

    fn give(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.takers(cx) {
            (takers, blocked) if takers.is_empty() => {
                let (kind, why) = if blocked {
                    (NoticeKind::Waits, ask::WAITS)
                } else {
                    (NoticeKind::Info, ask::NO_AGENT)
                };
                self.files_notice(kind, why, cx);
            }
            (takers, _) if takers.len() == 1 => self.give_to(&takers[0].0, path, window, cx),
            (takers, _) => {
                let row = |(id, title): (String, String)| {
                    PaletteItem::new(format!("{GIVE_ROW}{id}"), title).group(Group::Choices)
                };
                let items = takers.into_iter().map(row).collect();
                self.open_choice(PICK_AGENT, items, window, cx);
                self.files.menu = Some(path.to_owned());
            }
        }
    }

    /// Terminal `id` shows, with the path of the file in its agent's input: the user goes on typing there.
    fn give_to(&mut self, id: &str, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, whole)) = self.whole_path(path, cx) else {
            return;
        };
        // What the agent does may have changed while the list of them was open.
        if !self.takers(cx).0.iter().any(|(taker, _)| taker == id) {
            self.files_notice(NoticeKind::Waits, "This agent waits for you first, or has ended.", cx);
            return;
        }
        self.select_tab(Some(id.to_owned()), window, cx);
        self.refresh_tabs(window, cx);
        if let Some(view) = self.terminal_view(id) {
            view.update(cx, |view, cx| view.paste_sent_files(&[whole], cx));
        }
        self.focus_shown(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_written_as_its_worktree_is() {
        assert_eq!(join("/home/n/shop", "src/a.ts"), "/home/n/shop/src/a.ts");
        assert_eq!(join("/", "a"), "/a");
        assert_eq!(join(r"C:\src\shop", "src/a.ts"), r"C:\src\shop\src\a.ts");
    }
}
