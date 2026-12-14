//! The minimal project list (M1.U22; grows into the PROJECTS tree in M2.U1): a flat list of plain-folder
//! projects fed by a [`ProjectsSource`], one selected project that owns the tab strip, and the palette
//! "Add project" path prompt's state.
//!
//! A folder project has exactly one worktree, at its root (D31), so its tabs are the terminals whose worktree
//! path is the project root ([`ProjectList::tabs_of_selected`]). Path completion through `fs.complete` joins the
//! prompt in M2.U2 (DECISIONS: path completion in Add project).

use crate::vm::keymap::PaletteKey;

/// One project row as the panel shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectRow {
    /// The project id; the row's `panel.tree.row:<id>` key.
    pub id: String,
    pub name: String,
    /// The project's root path in its environment; its single worktree's path.
    pub root: String,
}

/// Where the list's rows come from: the daemon's `project.list` in the app, fixed rows in tests. Rows come in the
/// persisted user order.
pub trait ProjectsSource {
    fn projects(&self) -> Vec<ProjectRow>;
}

impl ProjectsSource for [ProjectRow] {
    fn projects(&self) -> Vec<ProjectRow> {
        self.to_vec()
    }
}

impl ProjectsSource for Vec<ProjectRow> {
    fn projects(&self) -> Vec<ProjectRow> {
        self.as_slice().projects()
    }
}

/// The rows and the selected project.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectList {
    rows: Vec<ProjectRow>,
    selected: Option<String>,
}

impl ProjectList {
    pub fn rows(&self) -> &[ProjectRow] {
        &self.rows
    }

    /// The `Projects` header count: the number of projects, absent while there are none (AC-STATE-01).
    pub fn count(&self) -> Option<usize> {
        (!self.rows.is_empty()).then_some(self.rows.len())
    }

    pub fn selected_id(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub fn selected(&self) -> Option<&ProjectRow> {
        let id = self.selected.as_deref()?;
        self.rows.iter().find(|row| row.id == id)
    }

    /// Replaces the rows from `source`. The selection stays on its project; when that is gone (or nothing was
    /// selected) the first project is selected, so the tab strip always has an owner. Returns whether the selected
    /// project changed.
    pub fn refresh(&mut self, source: &dyn ProjectsSource) -> bool {
        self.rows = source.projects();
        let kept = self
            .selected
            .as_deref()
            .is_some_and(|id| self.rows.iter().any(|row| row.id == id));
        if kept {
            return false;
        }
        let first = self.rows.first().map(|row| row.id.clone());
        let changed = self.selected != first;
        self.selected = first;
        changed
    }

    /// Selects `id`; false when there is no such project or it already is the selection.
    pub fn select(&mut self, id: &str) -> bool {
        if self.selected.as_deref() == Some(id) || !self.rows.iter().any(|row| row.id == id) {
            return false;
        }
        self.selected = Some(id.to_owned());
        true
    }

    /// The tabs of the selected project: those whose worktree path (`worktree_of`) is the project's root. Without
    /// a selection there are none.
    pub fn tabs_of_selected<'a, T>(&self, tabs: &'a [T], worktree_of: impl Fn(&T) -> &str) -> Vec<&'a T> {
        let Some(project) = self.selected() else {
            return Vec::new();
        };
        tabs.iter().filter(|tab| worktree_of(tab) == project.root).collect()
    }
}

/// The path that places a tab in a project ([`ProjectList::tabs_of_selected`]): the worktree it started in, fixed
/// for its life, so a `cd` never moves the tab out of its project; a record without one (written before the field
/// existed) falls back to its cwd.
pub fn tab_worktree<'a>(worktree: &'a str, cwd: &'a str) -> &'a str {
    if worktree.is_empty() { cwd } else { worktree }
}

/// What a key did in the add-project prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptOutcome {
    Stay,
    /// Escape: the prompt closes and focus returns to its invoker.
    Close,
    /// Enter on a non-empty path: the prompt closes and `project.add {path}` is requested.
    Add(String),
}

/// A palette text step: one line of text (the add-project path, a tab's new name). Completions (M2.U2) will list
/// under the add-project path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PathPrompt {
    text: String,
    error: Option<String>,
}

impl PathPrompt {
    /// An empty prompt.
    pub fn new() -> PathPrompt {
        PathPrompt::default()
    }

    /// A prompt holding `text` (a rename starts from the current name).
    pub fn with_text(text: &str) -> PathPrompt {
        PathPrompt {
            text: text.to_owned(),
            error: None,
        }
    }

    /// The prompt reopened after `project.add` refused `path` with `message`.
    pub fn failed(path: &str, message: &str) -> PathPrompt {
        PathPrompt {
            text: path.to_owned(),
            error: Some(message.to_owned()),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The refusal shown under the field until the text changes.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The field's text changed; a stale refusal goes away.
    pub fn set_text(&mut self, text: &str) {
        if self.text != text {
            text.clone_into(&mut self.text);
            self.error = None;
        }
    }

    /// Enter adds the trimmed path unless it is empty; Escape closes; ↑/↓ have no rows to move over yet.
    pub fn handle(&mut self, key: PaletteKey) -> PromptOutcome {
        match key {
            PaletteKey::Escape => PromptOutcome::Close,
            PaletteKey::Enter => match self.text.trim() {
                "" => PromptOutcome::Stay,
                path => PromptOutcome::Add(path.to_owned()),
            },
            PaletteKey::Up | PaletteKey::Down => PromptOutcome::Stay,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, root: &str) -> ProjectRow {
        ProjectRow {
            id: id.into(),
            name: id.trim_start_matches("p_").into(),
            root: root.into(),
        }
    }

    fn rows(ids: &[&str]) -> Vec<ProjectRow> {
        ids.iter().map(|id| row(id, &format!("/src/{id}"))).collect()
    }

    #[test]
    fn empty_list_has_no_count_and_no_selection() {
        let mut list = ProjectList::default();
        assert!(!list.refresh(&Vec::<ProjectRow>::new()));
        assert_eq!((list.count(), list.selected_id(), list.rows().len()), (None, None, 0));
        assert!(list.selected().is_none());
    }

    #[test]
    fn refresh_selects_the_first_project_and_counts_rows() {
        let mut list = ProjectList::default();
        assert!(list.refresh(&rows(&["p_a", "p_b", "p_c"])));
        assert_eq!(list.count(), Some(3));
        assert_eq!(list.selected_id(), Some("p_a"));
        assert_eq!(list.selected().map(|r| r.name.as_str()), Some("a"));
        assert_eq!(
            list.rows().iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["p_a", "p_b", "p_c"]
        );
    }

    #[test]
    fn refresh_keeps_the_selection_while_its_project_exists() {
        let mut list = ProjectList::default();
        list.refresh(&rows(&["p_a", "p_b"]));
        assert!(list.select("p_b"));
        assert!(
            !list.refresh(&rows(&["p_c", "p_b", "p_a"])),
            "reordered, still selected"
        );
        assert_eq!(list.selected_id(), Some("p_b"));
        // The selected project disappears: the first remaining one takes over and the change is reported.
        assert!(list.refresh(&rows(&["p_c", "p_a"])));
        assert_eq!(list.selected_id(), Some("p_c"));
        // The list empties: no selection, reported once.
        assert!(list.refresh(&Vec::<ProjectRow>::new()));
        assert_eq!(list.selected_id(), None);
        assert!(!list.refresh(&Vec::<ProjectRow>::new()));
    }

    #[test]
    fn select_needs_a_known_other_project() {
        let mut list = ProjectList::default();
        list.refresh(&rows(&["p_a", "p_b"]));
        assert!(!list.select("p_a"), "already selected");
        assert!(!list.select("p_zzz"), "unknown");
        assert_eq!(list.selected_id(), Some("p_a"));
        assert!(list.select("p_b"));
        assert_eq!(list.selected().map(|r| r.id.as_str()), Some("p_b"));
    }

    #[test]
    fn tabs_belong_to_the_selected_project() {
        // (tab id, worktree path)
        let tabs = [
            ("t1", "/src/p_a"),
            ("t2", "/src/p_b"),
            ("t3", "/src/p_a"),
            ("t4", "/src/p_a/sub"),
        ];
        let mut list = ProjectList::default();
        let ids = |list: &ProjectList| {
            list.tabs_of_selected(&tabs, |t| t.1)
                .iter()
                .map(|t| t.0)
                .collect::<Vec<_>>()
        };
        assert!(ids(&list).is_empty(), "nothing selected");
        list.refresh(&rows(&["p_a", "p_b"]));
        assert_eq!(ids(&list), ["t1", "t3"]);
        list.select("p_b");
        assert_eq!(ids(&list), ["t2"]);
    }

    /// M1.U22: a tab stays in the project it started in after `cd /tmp`; a record without a worktree uses its cwd.
    #[test]
    fn a_tab_belongs_to_its_start_worktree_not_its_cwd() {
        assert_eq!(tab_worktree("/src/p_a", "/tmp"), "/src/p_a");
        assert_eq!(tab_worktree("", "/src/p_b"), "/src/p_b");
    }

    #[test]
    fn project_list_sources_are_slices_and_vecs() {
        let fixed = rows(&["p_a"]);
        assert_eq!(fixed.projects(), fixed);
        assert_eq!(fixed.as_slice().projects(), fixed);
    }

    #[test]
    fn prompt_enter_adds_the_trimmed_path() {
        let mut p = PathPrompt::new();
        assert_eq!(p.handle(PaletteKey::Enter), PromptOutcome::Stay, "empty");
        p.set_text("   ");
        assert_eq!(p.handle(PaletteKey::Enter), PromptOutcome::Stay, "blank");
        p.set_text("  ~/src/zookeepr \t");
        assert_eq!(p.text(), "  ~/src/zookeepr \t");
        assert_eq!(p.handle(PaletteKey::Enter), PromptOutcome::Add("~/src/zookeepr".into()));
    }

    #[test]
    fn prompt_escape_closes_and_arrows_stay() {
        let mut p = PathPrompt::new();
        p.set_text("~/x");
        assert_eq!(p.handle(PaletteKey::Escape), PromptOutcome::Close);
        assert_eq!(p.handle(PaletteKey::Up), PromptOutcome::Stay);
        assert_eq!(p.handle(PaletteKey::Down), PromptOutcome::Stay);
    }

    #[test]
    fn a_refusal_shows_until_the_text_changes() {
        let mut p = PathPrompt::failed("/nope", "No such folder");
        assert_eq!((p.text(), p.error()), ("/nope", Some("No such folder")));
        p.set_text("/nope");
        assert_eq!(p.error(), Some("No such folder"), "same text keeps it");
        p.set_text("/nop");
        assert_eq!((p.text(), p.error()), ("/nop", None));
        assert_eq!(PathPrompt::new().error(), None);
        let renamed = PathPrompt::with_text("zsh");
        assert_eq!((renamed.text(), renamed.error()), ("zsh", None));
    }
}
