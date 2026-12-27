//! The PROJECTS tree (M2.U1; R1–R3, R8, D26, D31; `layout-c3.html`): the environment's projects, their manual
//! groups and worktrees flattened into rows, the current worktree (R1), the keyboard cursor (R3), which projects
//! and groups are folded, and what a list key does.
//!
//! Rows: a project at level 0; its ungrouped worktrees (user order, the main checkout first), then its groups in
//! creation order at level 1; a group's worktrees at level 2 (R8: at most three levels). Groups have no id: a
//! group is its project plus its name (D31), so its key is `<project id>/<name>`. A worktree whose group is not
//! (or no longer) one of its project's groups is shown ungrouped.
//!
//! The current worktree owns the tab strip; it only changes by a choice (click, Enter, `worktree.next/prev`) or
//! when it disappears. The cursor exists only while the tree has keyboard focus, which the view decides; data
//! updates keep it on its row (AC-TREE-22). Reordering asks the daemon (`project.update`/`worktree.update
//! {id, order}`, AC-TREE-17); the rows move when its events arrive.

use std::collections::BTreeSet;

use zookeepr_proto::model::{GitStatus, Icon, ProjectView, Worktree};

use crate::vm::filter::{self, Marks};
use crate::vm::folder;
use crate::vm::keymap::ListKey;

/// Which row: a project, a group of a project, or a worktree.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RowKey {
    Project(String),
    Group { project: String, name: String },
    Worktree(String),
}

impl RowKey {
    /// The `panel.tree.row:<key>` key and the `ui.json` `collapsed_projects` entry: the id, or
    /// `<project id>/<group name>`.
    pub fn ui_key(&self) -> String {
        match self {
            RowKey::Project(id) | RowKey::Worktree(id) => id.clone(),
            RowKey::Group { project, name } => format!("{project}/{name}"),
        }
    }
}

/// A project or group row: chevron · icon · name (AC-TREE-02).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    /// The alias, else the name.
    pub name: String,
    pub icon: Option<Icon>,
    /// A swatch name or `#rrggbb` (D31); tints only a glyph icon.
    pub color: Option<String>,
    pub open: bool,
}

/// A worktree row: glyph slot · name · branch · counters (AC-TREE-04).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeRow {
    /// The alias, else the directory name.
    pub name: String,
    /// The branch, only for an aliased worktree (the name already says it otherwise).
    pub branch: Option<String>,
    /// `* ↑2 ↓1`; empty when clean and even (DD10).
    pub counters: String,
    /// Branch (or detached commit) and path, for the tooltip.
    pub tooltip: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowKind {
    Folder(Folder),
    Worktree(WorktreeRow),
}

/// One visible row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub key: RowKey,
    /// 0 project, 1 group or worktree, 2 grouped worktree.
    pub level: usize,
    pub kind: RowKind,
}

/// A reorder request (AC-TREE-17, AC-TREE-24): `order` is the position the row takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reorder {
    /// `project.update {id, order}`.
    Project { id: String, order: u32 },
    /// `worktree.update {id, order}`.
    Worktree { id: String, order: u32 },
}

/// What a list key did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing changed.
    None,
    /// The cursor moved.
    Moved,
    /// A project or group folded or unfolded: the rows changed and the folded set is to be stored.
    Folded,
    /// The worktree became current: show its tabs and focus its terminal.
    Open(String),
    /// Escape: focus returns to the terminal.
    Leave,
    /// `Delete` on a project or worktree row: its remove action, with the row as target.
    Remove(RowKey),
    Reorder(Reorder),
}

/// `*` when anything is staged, unstaged, untracked or conflicted, then `↑n` and `↓n` when non-zero, joined by
/// spaces; empty for a clean, even worktree or one without git facts (DD10).
pub fn counters(status: Option<&GitStatus>) -> String {
    let Some(s) = status else {
        return String::new();
    };
    let dirty = s.staged > 0 || s.unstaged > 0 || s.conflicted > 0 || s.untracked.is_some_and(|n| n > 0);
    let mut parts = Vec::new();
    if dirty {
        parts.push("*".to_owned());
    }
    if s.ahead > 0 {
        parts.push(format!("↑{}", s.ahead));
    }
    if s.behind > 0 {
        parts.push(format!("↓{}", s.behind));
    }
    parts.join(" ")
}

/// What a project or group icon draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconDraw {
    Glyph(char),
    /// An image file in the environment, drawn untinted (AC-TREE-09).
    Image(String),
}

/// The glyph or image of `icon`. `{"nf": …}` holds a codepoint (`U+F03D2`) or a glyph name; names resolve through
/// `curated` (`[icons] curated`), with or without the Material Design `md-` prefix. `None` (no icon, an unknown
/// name, a codepoint that is no char) draws the default folder (AC-TREE-07).
pub fn icon_draw(icon: Option<&Icon>, curated: &[(&str, char)]) -> Option<IconDraw> {
    match icon? {
        Icon::Image(path) => Some(IconDraw::Image(path.as_str().to_owned())),
        Icon::Nf(spec) => {
            let hex = spec.strip_prefix("U+").or_else(|| spec.strip_prefix("u+"));
            if let Some(hex) = hex {
                let code = u32::from_str_radix(hex, 16).ok()?;
                return char::from_u32(code).map(IconDraw::Glyph);
            }
            let name = spec.strip_prefix("md-").unwrap_or(spec);
            curated
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, c)| IconDraw::Glyph(*c))
        }
        Icon::Unknown(_) => None,
    }
}

/// The `0xRRGGBB` ink of `color`: a swatch from `swatches` by name, or `#rrggbb`; `None` leaves the icon muted.
pub fn tint(color: Option<&str>, swatches: &[(&str, u32)]) -> Option<u32> {
    let color = color?;
    if let Some(hex) = color.strip_prefix('#') {
        let valid = hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit());
        return valid.then(|| u32::from_str_radix(hex, 16).ok()).flatten();
    }
    swatches.iter().find(|(n, _)| *n == color).map(|(_, rgb)| *rgb)
}

/// The palette actions `⋯` lists for a row (AC-TREE-12, D29): those that act on the tree's cursor row of its kind,
/// in registry order once the host filters them. `New worktree…` does what the row's `+` does (user, 2026-12-26), so a folder
/// project (`worktrees` is false) has neither.
pub fn row_actions(key: &RowKey, worktrees: bool) -> &'static [&'static str] {
    let all: &[&str] = match key {
        RowKey::Project(_) => &[
            "worktree.create",
            "project.rename",
            "group.create",
            "project.move_up",
            "project.move_down",
            "project.remove",
        ],
        RowKey::Group { .. } => &["worktree.create", "group.rename", "group.remove"],
        RowKey::Worktree(_) => &[
            "worktree.create",
            "worktree.rename",
            "worktree.move",
            "worktree.reveal",
            "worktree.move_up",
            "worktree.move_down",
            "worktree.remove",
        ],
    };
    if worktrees { all } else { &all[1..] }
}

/// The tree's state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tree {
    projects: Vec<ProjectView>,
    worktrees: Vec<Worktree>,
    /// Folded projects and groups, by [`RowKey::ui_key`].
    collapsed: BTreeSet<String>,
    rows: Vec<Row>,
    /// The current worktree.
    selected: Option<String>,
    cursor: Option<RowKey>,
    /// The row under the pointer (R2): its fill and its actions (`+`, `⋯`).
    hovered: Option<RowKey>,
    /// The panel filter's query (M2.U4); while it is not empty the rows are its matches, unfolded.
    query: String,
    /// The filter's marks, one per row; empty without a query.
    marks: Vec<Marks>,
}

/// The group `worktree` shows under: its group when `project` has one by that name.
fn group_of<'a>(project: &ProjectView, worktree: &'a Worktree) -> Option<&'a str> {
    let name = worktree.group.as_deref()?;
    project.project.groups.iter().any(|g| g.name == name).then_some(name)
}

impl Tree {
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn projects(&self) -> &[ProjectView] {
        &self.projects
    }

    /// Every worktree as fed, shown or folded away.
    pub fn worktrees(&self) -> &[Worktree] {
        &self.worktrees
    }

    /// The `Projects` header count: the number of projects, absent while there are none (AC-STATE-01).
    pub fn count(&self) -> Option<usize> {
        (!self.projects.is_empty()).then_some(self.projects.len())
    }

    pub fn selected_id(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    /// The current worktree.
    pub fn selected(&self) -> Option<&Worktree> {
        let id = self.selected.as_deref()?;
        self.worktrees.iter().find(|w| w.id.as_str() == id)
    }

    /// The worktree a new tab opens in (no terminal outside a project, DECISIONS 2026-12-14): the current
    /// worktree; else the primary (main, else first) worktree of the project the cursor is on; else the worktree
    /// whose path is `visible_tab` (the visible tab's); else the first project's primary worktree. `None` when
    /// there is no worktree at all.
    pub fn new_tab_target(&self, visible_tab: Option<&str>) -> Option<&Worktree> {
        if let Some(current) = self.selected() {
            return Some(current);
        }
        let cursor_project = self.cursor.as_ref().and_then(|key| self.project_of(key));
        let primary = |project: &ProjectView| {
            let members = self.members(project);
            members
                .iter()
                .copied()
                .find(|w| w.main)
                .or_else(|| members.first().copied())
        };
        cursor_project
            .and_then(|id| self.projects.iter().find(|p| p.project.id.as_str() == id))
            .and_then(primary)
            .or_else(|| {
                let path = visible_tab?;
                self.worktrees.iter().find(|w| w.path.as_str() == path)
            })
            .or_else(|| self.projects.iter().find_map(primary))
    }

    /// The project of the current worktree.
    pub fn selected_project(&self) -> Option<&ProjectView> {
        let worktree = self.selected()?;
        self.projects.iter().find(|p| p.project.id == worktree.project)
    }

    pub fn cursor(&self) -> Option<&RowKey> {
        self.cursor.as_ref()
    }

    /// The visible row of `key`.
    pub fn index_of(&self, key: &RowKey) -> Option<usize> {
        self.rows.iter().position(|r| r.key == *key)
    }

    pub fn cursor_index(&self) -> Option<usize> {
        self.index_of(self.cursor.as_ref()?)
    }

    /// The row under the pointer.
    pub fn hovered(&self) -> Option<&RowKey> {
        self.hovered.as_ref()
    }

    /// The pointer entered (`hovered`) or left row `key`. Leaving a row clears only that row, so a late leave of
    /// the previous row does not clear the next one. True when the hovered row changed.
    pub fn hover(&mut self, key: &RowKey, hovered: bool) -> bool {
        let current = self.hovered.as_ref() == Some(key);
        if hovered == current {
            return false;
        }
        self.hovered = hovered.then(|| key.clone());
        true
    }

    /// The project a row belongs to: the project itself, a group's project, a worktree's project (the row's `+`
    /// creates a worktree there, AC-TREE-12).
    pub fn project_of<'a>(&'a self, key: &'a RowKey) -> Option<&'a str> {
        match key {
            RowKey::Project(id) | RowKey::Group { project: id, .. } => Some(id),
            RowKey::Worktree(id) => self
                .worktrees
                .iter()
                .find(|w| w.id.as_str() == id)
                .map(|w| w.project.as_str()),
        }
    }

    /// Whether worktrees can be made in the project of `key`.
    pub fn has_worktrees(&self, key: &RowKey) -> bool {
        let id = self.project_of(key);
        let project = self.projects.iter().find(|p| Some(p.project.id.as_str()) == id);
        project.is_some_and(|p| folder::has_worktrees(&p.project))
    }

    /// The folded projects and groups, by [`RowKey::ui_key`] (`ui.json` `collapsed_projects`).
    pub fn collapsed(&self) -> impl Iterator<Item = &str> {
        self.collapsed.iter().map(String::as_str)
    }

    /// The panel filter's query.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Filters the rows by `query` (M2.U4, `vm/filter.rs`); an empty query shows the tree again. A cursor whose row
    /// is filtered away is dropped.
    pub fn set_query(&mut self, query: &str) {
        query.clone_into(&mut self.query);
        self.rebuild();
        if self.cursor_index().is_none() {
            self.cursor = None;
        }
    }

    /// How each row draws while filtering, by row index; empty without a query.
    pub fn marks(&self) -> &[Marks] {
        &self.marks
    }

    /// Restores the folded set (from `ui.json`).
    pub fn set_collapsed<'a>(&mut self, keys: impl IntoIterator<Item = &'a str>) {
        self.collapsed = keys.into_iter().map(str::to_owned).collect();
        self.rebuild();
    }

    /// Replaces the data. The current worktree stays while it exists; when it is gone (or there was none) the
    /// first worktree of its project, else the first in tree order, becomes current. The cursor stays on its row,
    /// or on the row now at its index when that row went away. Returns whether the current worktree changed.
    pub fn refresh(&mut self, projects: &[ProjectView], worktrees: &[Worktree]) -> bool {
        let at = self.cursor_index();
        let old_project = self.selected().map(|w| w.project.clone());
        projects.clone_into(&mut self.projects);
        worktrees.clone_into(&mut self.worktrees);
        self.rebuild();
        if self.cursor.is_some() && self.cursor_index().is_none() {
            let last = self.rows.len().checked_sub(1);
            let index = at.zip(last).map(|(at, last)| at.min(last));
            self.cursor = index.map(|i| self.rows[i].key.clone());
        }
        if self.selected().is_some() {
            return false;
        }
        let in_project = old_project.and_then(|p| self.ordered().into_iter().find(|w| w.project == p));
        let next = in_project
            .or_else(|| self.ordered().into_iter().next())
            .map(|w| w.id.as_str().to_owned());
        let changed = next != self.selected;
        self.selected = next;
        changed
    }

    /// The tabs of the current worktree: those whose worktree path (`worktree_of`) is its path. Without a current
    /// worktree there are none.
    pub fn tabs_of_selected<'a, T>(&self, tabs: &'a [T], worktree_of: impl Fn(&T) -> &str) -> Vec<&'a T> {
        let Some(worktree) = self.selected() else {
            return Vec::new();
        };
        tabs.iter()
            .filter(|tab| worktree_of(tab) == worktree.path.as_str())
            .collect()
    }

    /// Makes worktree `id` current; false when there is no such worktree or it already is current.
    pub fn select(&mut self, id: &str) -> bool {
        if self.selected.as_deref() == Some(id) || !self.worktrees.iter().any(|w| w.id.as_str() == id) {
            return false;
        }
        self.selected = Some(id.to_owned());
        true
    }

    /// Makes the first worktree of project `id` (in tree order) current (`focus_requested`, the search); false
    /// when the project has no worktree or that one already is current.
    pub fn select_project(&mut self, id: &str) -> bool {
        let first = self.ordered().into_iter().find(|w| w.project.as_str() == id);
        let Some(first) = first.map(|w| w.id.as_str().to_owned()) else {
            return false;
        };
        self.select(&first)
    }

    /// The row a palette move action (`project.move_up/down`, `worktree.move_up/down`) acts on: the cursor's row
    /// when it is of that kind, else the current worktree or its project.
    pub fn move_target(&self, project: bool) -> Option<RowKey> {
        let cursor = self.cursor.clone().filter(|key| match key {
            RowKey::Project(_) => project,
            RowKey::Worktree(_) => !project,
            RowKey::Group { .. } => false,
        });
        cursor.or_else(|| {
            let current = self.selected()?;
            Some(if project {
                RowKey::Project(current.project.as_str().to_owned())
            } else {
                RowKey::Worktree(current.id.as_str().to_owned())
            })
        })
    }

    /// The tree gains keyboard focus (`sidebar.focus`): the cursor goes to the current row, or to its nearest
    /// visible ancestor while it is folded away, else to the first row. Returns the cursor's index.
    pub fn focus(&mut self) -> Option<usize> {
        let current = self.selected().map(|w| {
            let project = self.projects.iter().find(|p| p.project.id == w.project);
            let group = project.and_then(|p| group_of(p, w));
            [
                Some(RowKey::Worktree(w.id.as_str().to_owned())),
                group.map(|name| RowKey::Group {
                    project: w.project.as_str().to_owned(),
                    name: name.to_owned(),
                }),
                Some(RowKey::Project(w.project.as_str().to_owned())),
            ]
        });
        let index = current
            .into_iter()
            .flatten()
            .flatten()
            .find_map(|key| self.index_of(&key))
            .or_else(|| (!self.rows.is_empty()).then_some(0));
        self.cursor = index.map(|i| self.rows[i].key.clone());
        index
    }

    /// Puts the cursor on `key` (a click); false when the row is not shown.
    pub fn set_cursor(&mut self, key: &RowKey) -> bool {
        if self.index_of(key).is_none() {
            return false;
        }
        self.cursor = Some(key.clone());
        true
    }

    /// Folds or unfolds a project or group row; false for a worktree or an unknown row.
    pub fn toggle(&mut self, key: &RowKey) -> bool {
        let Some(open) = self.folder_open(key) else {
            return false;
        };
        self.set_open(key, !open);
        true
    }

    /// Whether a project or group row is unfolded; `None` for a worktree, a row not shown, or any row while
    /// filtering (the filtered tree shows every match and does not fold).
    fn folder_open(&self, key: &RowKey) -> Option<bool> {
        if !self.query.is_empty() {
            return None;
        }
        match &self.rows[self.index_of(key)?].kind {
            RowKind::Folder(folder) => Some(folder.open),
            RowKind::Worktree(_) => None,
        }
    }

    /// Folds or unfolds `key`; a cursor folded away moves onto `key`.
    fn set_open(&mut self, key: &RowKey, open: bool) {
        let ui_key = key.ui_key();
        if open {
            self.collapsed.remove(&ui_key);
        } else {
            self.collapsed.insert(ui_key);
        }
        self.rebuild();
        if self.cursor.is_some() && self.cursor_index().is_none() {
            self.cursor = Some(key.clone());
        }
    }

    /// `worktree.next` / `worktree.prev`: the current worktree steps through the visible worktree rows (wrapping);
    /// from a folded-away current worktree the step starts at its place in the unfolded order. Returns the new
    /// current worktree.
    pub fn step(&mut self, forward: bool) -> Option<String> {
        let selected = self.selected.clone();
        let shown_row = |id: &str| self.rows.iter().any(|r| r.key == RowKey::Worktree(id.to_owned()));
        let shown: Vec<&str> = self
            .ordered()
            .into_iter()
            .map(|w| w.id.as_str())
            .filter(|id| Some(*id) == selected.as_deref() || shown_row(id))
            .collect();
        let len = shown.len();
        let next = match shown.iter().position(|id| Some(*id) == selected.as_deref()) {
            Some(at) if forward => shown[(at + 1) % len],
            Some(at) => shown[(at + len - 1) % len],
            None => shown.first()?,
        }
        .to_owned();
        self.select(&next).then_some(next)
    }

    /// Every worktree in tree order with every row unfolded.
    fn ordered(&self) -> Vec<&Worktree> {
        let mut out = Vec::new();
        for project in &self.projects {
            let members = self.members(project);
            out.extend(members.iter().filter(|w| group_of(project, w).is_none()));
            for group in &project.project.groups {
                out.extend(
                    members
                        .iter()
                        .filter(|w| group_of(project, w) == Some(group.name.as_str())),
                );
            }
        }
        out
    }

    /// `project`'s worktrees in user order.
    fn members(&self, project: &ProjectView) -> Vec<&Worktree> {
        let mut members: Vec<&Worktree> = self
            .worktrees
            .iter()
            .filter(|w| w.project == project.project.id)
            .collect();
        members.sort_by_key(|w| w.order);
        members
    }

    /// The texts a row matches besides its shown name and branch (AC-PANEL-10): a project's own name under its
    /// alias; a worktree's name (its directory) and branch.
    fn searchable(&self, row: &Row) -> Vec<String> {
        match &row.key {
            RowKey::Project(id) => self
                .projects
                .iter()
                .find(|p| p.project.id.as_str() == id)
                .map(|p| vec![p.project.name.clone()])
                .unwrap_or_default(),
            RowKey::Worktree(id) => self
                .worktrees
                .iter()
                .find(|w| w.id.as_str() == id)
                .map(|w| [Some(w.name.clone()), w.branch.clone()].into_iter().flatten().collect())
                .unwrap_or_default(),
            RowKey::Group { .. } => Vec::new(),
        }
    }

    fn rebuild(&mut self) {
        let filtering = !self.query.is_empty();
        let mut rows = Vec::new();
        for project in &self.projects {
            let p = &project.project;
            let key = RowKey::Project(p.id.as_str().to_owned());
            let open = filtering || !self.collapsed.contains(&key.ui_key());
            rows.push(Row {
                key,
                level: 0,
                kind: RowKind::Folder(Folder {
                    name: p.alias.clone().unwrap_or_else(|| p.name.clone()),
                    icon: p.icon.clone(),
                    color: p.color.clone(),
                    open,
                }),
            });
            if !open {
                continue;
            }
            let members = self.members(project);
            for w in members.iter().filter(|w| group_of(project, w).is_none()) {
                rows.push(worktree_row(w, 1));
            }
            for group in &p.groups {
                let key = RowKey::Group {
                    project: p.id.as_str().to_owned(),
                    name: group.name.clone(),
                };
                let open = filtering || !self.collapsed.contains(&key.ui_key());
                rows.push(Row {
                    key,
                    level: 1,
                    kind: RowKind::Folder(Folder {
                        name: group.name.clone(),
                        icon: group.icon.clone(),
                        color: group.color.clone(),
                        open,
                    }),
                });
                if open {
                    let grouped = members
                        .iter()
                        .filter(|w| group_of(project, w) == Some(group.name.as_str()));
                    rows.extend(grouped.map(|w| worktree_row(w, 2)));
                }
            }
        }
        if filtering {
            let (rows, marks) = filter::apply(rows, |row| self.searchable(row), &self.query);
            self.rows = rows;
            self.marks = marks;
        } else {
            self.rows = rows;
            self.marks.clear();
        }
        // A hovered row that went away takes its hover along: it never sends the pointer's leave.
        if self.hovered.as_ref().is_some_and(|key| self.index_of(key).is_none()) {
            self.hovered = None;
        }
    }

    /// The row above `index` at a lower level: its parent.
    fn parent(&self, index: usize) -> Option<usize> {
        let level = self.rows[index].level;
        self.rows[..index].iter().rposition(|r| r.level < level)
    }

    /// What `key` does with the cursor on its row; without a cursor ↑/↓ start at the current row.
    pub fn handle(&mut self, key: ListKey) -> Outcome {
        let Some(at) = self.cursor_index() else {
            return match key {
                ListKey::Up | ListKey::Down => self.focus().map_or(Outcome::None, |_| Outcome::Moved),
                ListKey::Leave => Outcome::Leave,
                _ => Outcome::None,
            };
        };
        let row = self.rows[at].clone();
        let folder_open = match &row.kind {
            RowKind::Folder(folder) if self.query.is_empty() => Some(folder.open),
            _ => None,
        };
        match key {
            ListKey::Up => self.move_to(at.checked_sub(1)),
            ListKey::Down => self.move_to(Some(at + 1).filter(|i| *i < self.rows.len())),
            ListKey::Left if folder_open == Some(true) => {
                self.set_open(&row.key, false);
                Outcome::Folded
            }
            ListKey::Left => self.move_to(self.parent(at)),
            ListKey::Right if folder_open == Some(false) => {
                self.set_open(&row.key, true);
                Outcome::Folded
            }
            ListKey::Right => {
                let child = Some(at + 1).filter(|i| *i < self.rows.len() && self.parent(*i) == Some(at));
                self.move_to(child)
            }
            ListKey::Activate => match row.key {
                RowKey::Worktree(id) => {
                    self.select(&id);
                    Outcome::Open(id)
                }
                key => {
                    self.toggle(&key);
                    Outcome::Folded
                }
            },
            ListKey::Leave => Outcome::Leave,
            ListKey::Remove => match row.key {
                RowKey::Group { .. } => Outcome::None,
                key => Outcome::Remove(key),
            },
            ListKey::ReorderUp => self.reorder(&row.key, false),
            ListKey::ReorderDown => self.reorder(&row.key, true),
            ListKey::EnvPrev | ListKey::EnvNext => Outcome::None,
        }
    }

    fn move_to(&mut self, index: Option<usize>) -> Outcome {
        match index {
            Some(i) => {
                self.cursor = Some(self.rows[i].key.clone());
                Outcome::Moved
            }
            None => Outcome::None,
        }
    }

    /// `project.move_up/down`, `worktree.move_up/down` on `key`: the position of the neighbouring sibling (a
    /// worktree stays among the worktrees of its project and group, behind the main checkout, which never
    /// moves); nothing past the first or last sibling, and nothing for a group.
    pub fn reorder(&self, key: &RowKey, down: bool) -> Outcome {
        let neighbour = |at: usize, len: usize| {
            if down {
                Some(at + 1).filter(|i| *i < len)
            } else {
                at.checked_sub(1)
            }
        };
        match key {
            RowKey::Project(id) => {
                let Some(at) = self.projects.iter().position(|p| p.project.id.as_str() == id) else {
                    return Outcome::None;
                };
                match neighbour(at, self.projects.len()) {
                    Some(n) => Outcome::Reorder(Reorder::Project {
                        id: id.clone(),
                        order: self.projects[n].project.order,
                    }),
                    None => Outcome::None,
                }
            }
            RowKey::Worktree(id) => {
                let Some(w) = self.worktrees.iter().find(|w| w.id.as_str() == id && !w.main) else {
                    return Outcome::None;
                };
                let Some(project) = self.projects.iter().find(|p| p.project.id == w.project) else {
                    return Outcome::None;
                };
                let group = group_of(project, w);
                let siblings: Vec<&Worktree> = self
                    .members(project)
                    .into_iter()
                    .filter(|s| !s.main && group_of(project, s) == group)
                    .collect();
                let at = siblings.iter().position(|s| s.id == w.id).unwrap_or(0);
                match neighbour(at, siblings.len()) {
                    Some(n) => Outcome::Reorder(Reorder::Worktree {
                        id: id.clone(),
                        order: siblings[n].order,
                    }),
                    None => Outcome::None,
                }
            }
            RowKey::Group { .. } => Outcome::None,
        }
    }
}

fn worktree_row(w: &Worktree, level: usize) -> Row {
    let head = w.branch.as_deref().or(w.detached.as_deref());
    let tooltip = match head {
        Some(head) => format!("{head} · {}", w.path.as_str()),
        None => w.path.as_str().to_owned(),
    };
    Row {
        key: RowKey::Worktree(w.id.as_str().to_owned()),
        level,
        kind: RowKind::Worktree(WorktreeRow {
            name: w.display_name().to_owned(),
            branch: w.alias.as_ref().and(w.branch.clone()),
            counters: counters(w.status.as_ref()),
            tooltip,
        }),
    }
}

#[cfg(test)]
mod tests;
