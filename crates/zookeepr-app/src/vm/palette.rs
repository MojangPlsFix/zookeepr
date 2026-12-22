//! Palette state: modes, fuzzy ranking, selection and Enter/Escape outcomes (M1.U19, M2.U2, D29; R4, R14).
//!
//! Modes: the command list (actions, then the current environment's worktree jump rows), settings, confirmations,
//! Go to project, the new-tab chooser, and one-line text steps (`Add project ›` with `fs.complete` rows,
//! `Rename tab ›`, `New worktree ›` and its `from ›` ref step). Rows sort by kind first ([`Group`]); a kind's
//! heading is drawn only when the visible rows mix kinds (AC-PAL-08).
//!
//! Scoring lives in `score`, row types in `row`, the add-project paths in `text`.

#![allow(
    clippy::single_range_in_vec_init,
    reason = "highlight ranges are lists that often hold one range"
)]

use std::borrow::Cow;

use crate::vm::keymap::PaletteKey;
use crate::vm::new_worktree::{self, Choice, Command, Source};

mod row;
mod score;
mod text;

pub use row::{Face, Group, Lead, Line, PaletteItem, Span, clip, segments};
pub use score::{Match, Ranked, fuzzy_match, rank, run_match};
pub use text::{completion_answer, descend, routed_prefix};

/// The id of the Cancel row of a confirmation.
pub const CANCEL: &str = "palette.cancel";
/// `copy.palette_command_placeholder`.
pub const COMMAND_PLACEHOLDER: &str = "Type a command";
/// The add-project step's path.
pub const ADD_PROJECT_PATH: &str = "Add project ›";
/// `copy.palette_new_worktree_path`.
pub const NEW_WORKTREE_PATH: &str = "New worktree ›";
/// `copy.branch_placeholder`.
pub const BRANCH_PLACEHOLDER: &str = "Branch name";
/// The end text of a Create row held until `worktree.branches` names the base.
pub const PENDING_END: &str = "Reading branches…";
/// The Go to project placeholder: the action's title without its ellipsis.
pub const PROJECT_PLACEHOLDER: &str = "Go to project";
/// `copy.palette_session_placeholder` (AC-COPY-14).
pub const SESSION_PLACEHOLDER: &str = "Go to session";
/// The new-tab chooser placeholder (`copy.tooltip_new_tab` without its chord).
pub const NEW_TAB_PLACEHOLDER: &str = "New tab";
/// Accepted default (DECISIONS 2026-12-16): the `Move worktree to group…` step's placeholder (M2.U5).
pub const MOVE_GROUP_PLACEHOLDER: &str = "Move to group";

/// A one-line text step: the query is its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// `Add project ›`: a path, completed through `fs.complete` (rows from [`Palette::set_items`]).
    AddProject,
    /// `Rename tab ›` over this tab (AC-TABS-23).
    RenameTab(String),
    /// `New worktree ›`: the branch name, with Create rows and the project's branches.
    NewWorktree(Source),
    /// `New worktree › <branch> › from ›`: the ref the new branch starts from.
    From(Source, String),
}

/// What the palette is showing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    /// `Ctrl+Shift+P`: every action, then the current environment's worktrees.
    Commands,
    /// The rail settings button: Open config, Manage agent skills, Open logs folder (AC-RAIL-15).
    Settings,
    /// A yes/no step (start a stopped distro, quit and stop all terminals): the accept row runs `action`.
    Confirm {
        prompt: Cow<'static, str>,
        action: &'static str,
    },
    /// Go to project: the projects of every environment (AC-PAL-19).
    GoToProject,
    /// Go to session: every terminal of every environment, by recency (`vm/session.rs`, AC-PAL-15).
    GoToSession,
    /// The new-tab chooser (AC-TABS-21).
    NewTab,
    /// `Move worktree to group…`: the project's groups and `No group` (`vm/groups.rs`).
    MoveToGroup,
    Text(Step),
}

impl Mode {
    /// The muted path left of the query (AC-PAL-03); `None` outside text steps.
    pub fn path(&self) -> Option<Cow<'static, str>> {
        let Mode::Text(step) = self else { return None };
        Some(match step {
            Step::AddProject => Cow::Borrowed(ADD_PROJECT_PATH),
            Step::RenameTab(_) => Cow::Borrowed(crate::vm::tabs::RENAME_TAB_PATH),
            Step::NewWorktree(_) => Cow::Borrowed(NEW_WORKTREE_PATH),
            Step::From(_, branch) => Cow::Owned(format!("{NEW_WORKTREE_PATH} {branch} › from ›")),
        })
    }

    /// The query field's placeholder.
    pub fn placeholder(&self) -> Cow<'static, str> {
        match self {
            Mode::Commands | Mode::Settings => Cow::Borrowed(COMMAND_PLACEHOLDER),
            Mode::Confirm { prompt, .. } => prompt.clone(),
            Mode::GoToProject => Cow::Borrowed(PROJECT_PLACEHOLDER),
            Mode::GoToSession => Cow::Borrowed(SESSION_PLACEHOLDER),
            Mode::NewTab => Cow::Borrowed(NEW_TAB_PLACEHOLDER),
            Mode::MoveToGroup => Cow::Borrowed(MOVE_GROUP_PLACEHOLDER),
            Mode::Text(Step::NewWorktree(_)) => Cow::Borrowed(BRANCH_PLACEHOLDER),
            Mode::Text(_) => Cow::Borrowed(""),
        }
    }

    /// Text steps whose Enter takes the typed text unless a row was moved to: no row starts selected.
    fn field_first(&self) -> bool {
        matches!(self, Mode::Text(Step::AddProject | Step::RenameTab(_)))
    }

    /// The rows of a step that derives them from the query; `None` keeps the current rows.
    fn rows_for(&self, query: &str) -> Option<Vec<PaletteItem>> {
        match self {
            Mode::Text(Step::NewWorktree(source)) => Some(new_worktree::name_items(source, query)),
            Mode::Text(Step::From(source, _)) => Some(new_worktree::from_items(source)),
            _ => None,
        }
    }
}

/// The result of a palette key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The palette stays open.
    Stay,
    /// Closed without running anything; focus returns to the invoker (AC-PAL-11).
    Close,
    /// Closed; the chosen row's key (an action id, `wt:<id>`, `project:<id>`, `harness:<kind>`).
    Run(Cow<'static, str>),
    /// Closed; a text step's trimmed, non-empty text (the path to add, the tab's new name).
    Submit(String),
    /// Stays open; the field now reads this text (an accepted path completion, the next step's empty query).
    Fill(String),
    /// Closed; the new-worktree flow's choice.
    Worktree(Command),
}

/// The open palette.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    mode: Mode,
    items: Vec<PaletteItem>,
    query: String,
    results: Vec<Ranked>,
    selected: Option<usize>,
    /// A refusal shown under the field until the text changes (`project.add` failed).
    error: Option<String>,
    /// The Create row Enter chose before `worktree.branches` named the base: it runs when the answer arrives.
    pending: Option<String>,
    /// Why `worktree.branches` gave no base (a folder project, a git failure): a Create shows it.
    no_base: Option<String>,
}

impl Palette {
    /// Opens with an empty query and the first row selected.
    pub fn open(mode: Mode, items: Vec<PaletteItem>) -> Palette {
        let mut palette = Palette {
            mode,
            items,
            query: String::new(),
            results: Vec::new(),
            selected: None,
            error: None,
            pending: None,
            no_base: None,
        };
        palette.refresh();
        palette
    }

    /// A text step holding `text` (a rename starts from the current name).
    pub fn text(step: Step, text: &str) -> Palette {
        let mode = Mode::Text(step);
        let items = mode.rows_for(text).unwrap_or_default();
        let mut palette = Palette::open(mode, items);
        palette.query = text.to_owned();
        palette.refresh();
        palette
    }

    /// The add-project step reopened after `project.add` refused `path` with `message`.
    pub fn failed(path: &str, message: &str) -> Palette {
        let mut palette = Palette::text(Step::AddProject, path);
        palette.error = Some(message.to_owned());
        palette
    }

    /// A confirmation step: `accept` runs `action`, Cancel closes.
    pub fn confirm(
        prompt: impl Into<Cow<'static, str>>,
        accept: impl Into<Cow<'static, str>>,
        action: &'static str,
    ) -> Palette {
        Palette::open(
            Mode::Confirm {
                prompt: prompt.into(),
                action,
            },
            vec![PaletteItem::new(action, accept), PaletteItem::new(CANCEL, "Cancel")],
        )
    }

    pub fn mode(&self) -> &Mode {
        &self.mode
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn items(&self) -> &[PaletteItem] {
        &self.items
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether the open step still waits for `worktree.branches` (neither its base nor its failure arrived).
    pub fn branches_pending(&self) -> bool {
        matches!(&self.mode, Mode::Text(Step::NewWorktree(s) | Step::From(s, _)) if s.base.is_none())
            && self.no_base.is_none()
    }

    /// The key of the Create row waiting for the base, if Enter chose one before it was known.
    pub fn pending(&self) -> Option<&str> {
        self.pending.as_deref()
    }

    /// The visible rows in order.
    pub fn results(&self) -> &[Ranked] {
        &self.results
    }

    /// Index into [`Palette::results`] of the selected row; `None` while the field is the target.
    pub fn selected_index(&self) -> Option<usize> {
        self.selected
    }

    /// The selected item, if a row is selected.
    pub fn selected(&self) -> Option<&PaletteItem> {
        let ranked = self.results.get(self.selected?)?;
        self.items.get(ranked.index)
    }

    /// Whether the group headings are drawn: the visible rows mix kinds (AC-PAL-08).
    pub fn headings(&self) -> bool {
        let mut groups = self
            .results
            .iter()
            .filter_map(|r| self.items.get(r.index))
            .map(|i| i.group);
        groups.next().is_some_and(|first| groups.any(|g| g != first))
    }

    /// Re-ranks and resets the selection: the first row, or none for a field-first step.
    fn refresh(&mut self) {
        self.results = match self.mode {
            Mode::GoToSession => crate::vm::session::rank(&self.query, &self.items),
            _ => rank(&self.query, &self.items),
        };
        self.selected = (!self.mode.field_first() && !self.results.is_empty()).then_some(0);
    }

    /// A new query: the step's rows follow it, a stale refusal goes away, the selection resets.
    pub fn set_query(&mut self, query: &str) {
        if self.query == query {
            return;
        }
        query.clone_into(&mut self.query);
        self.error = None;
        // A new name is a new choice: a held Create is dropped.
        self.pending = None;
        if let Some(items) = self.mode.rows_for(query) {
            self.items = items;
        }
        self.refresh();
    }

    /// The open step's source, when it is the new-worktree (or ref) step of `project`.
    fn source_of(&mut self, project: &str) -> Option<&mut Source> {
        match &mut self.mode {
            Mode::Text(Step::NewWorktree(s) | Step::From(s, _)) if s.project == project => Some(s),
            _ => None,
        }
    }

    /// Rebuilds the step's rows for the query, marking a held Create row with [`PENDING_END`].
    fn rebuild(&mut self) {
        if let Some(items) = self.mode.rows_for(&self.query) {
            self.items = items;
        }
        let pending = self.pending.clone();
        if let Some(row) = self
            .items
            .iter_mut()
            .find(|i| Some(i.id.as_ref()) == pending.as_deref())
        {
            row.end = Some(Cow::Borrowed(PENDING_END));
        }
        let selected = self.selected;
        self.refresh();
        // The held row stays selected while it waits.
        if pending.is_some() {
            self.selected = selected;
        }
    }

    /// New rows for the current query (path completions as they arrive).
    pub fn set_items(&mut self, items: Vec<PaletteItem>) {
        self.items = items;
        self.refresh();
    }

    /// `worktree.branches` answered for the open new-worktree step: its rows are rebuilt from `source` for the
    /// current query, and a Create held by an earlier Enter runs now (the returned outcome, for the host to apply
    /// as if Enter was pressed). Any other palette, or another project's step, is left alone.
    pub fn set_source(&mut self, source: Source) -> Option<Outcome> {
        let current = self.source_of(&source.project)?;
        *current = source;
        self.no_base = None;
        let held = self.pending.take();
        self.rebuild();
        let command = match (&self.mode, held) {
            (Mode::Text(Step::NewWorktree(source)), Some(key)) => new_worktree::choose(source, None, &key),
            _ => None,
        };
        match command {
            Some(Choice::Command(command)) => Some(Outcome::Worktree(command)),
            _ => None,
        }
    }

    /// `worktree.branches` for `project` failed with `message` (a folder project has no branches): a held Create
    /// shows it as the step's refusal, and so does any later Create.
    pub fn branches_failed(&mut self, project: &str, message: &str) {
        if self.source_of(project).is_none() {
            return;
        }
        self.no_base = Some(message.to_owned());
        if self.pending.take().is_some() {
            self.error = Some(message.to_owned());
            self.rebuild();
        }
    }

    /// The prefix to complete through `fs.complete`: the add-project step's text, empty included (the
    /// environment lists its home folder's folders for it).
    pub fn completion_prefix(&self) -> Option<&str> {
        matches!(self.mode, Mode::Text(Step::AddProject)).then_some(self.query.as_str())
    }

    /// `fs.complete`'s answer for `prefix` becomes the rows, unless the text moved on since it was asked. The row the
    /// user selected stays selected while it is still there: the one before showed it for the text so far.
    pub fn complete(&mut self, prefix: &str, paths: &[String]) {
        if self.completion_prefix() != Some(prefix) {
            return;
        }
        let items = paths
            .iter()
            .map(|p| PaletteItem::new(format!("path:{p}"), p.clone()).group(Group::Choices))
            .collect::<Vec<PaletteItem>>();
        let selected = self.selected().map(|item| item.id.clone());
        self.set_items(items);
        if let Some(id) = selected {
            self.select(&id);
        }
    }

    /// Selects the row with key `id` when it is visible (the new-tab chooser's last-used kind).
    pub fn select(&mut self, id: &str) {
        if let Some(at) = self
            .results
            .iter()
            .position(|r| self.items.get(r.index).is_some_and(|i| i.id == id))
        {
            self.selected = Some(at);
        }
    }

    /// The open new-tab chooser lists `items` now (the core's programs changed): the row that was selected stays
    /// selected while it is still there, else the first is. Any other step is left alone.
    pub fn replace_chooser(&mut self, items: Vec<PaletteItem>) {
        if self.mode != Mode::NewTab {
            return;
        }
        let held = self.selected().map(|i| i.id.to_string());
        self.set_items(items);
        if let Some(held) = held {
            self.select(&held);
        }
    }

    /// Moves the selection, stopping at the last row; ↑ from the first row of a field-first step returns to the
    /// field.
    pub fn move_selection(&mut self, down: bool) {
        let last = self.results.len().checked_sub(1);
        self.selected = match (self.selected, down) {
            (None, true) => last.map(|_| 0),
            (None, false) => None,
            (Some(i), true) => last.map(|last| (i + 1).min(last)),
            (Some(0), false) if self.mode.field_first() => None,
            (Some(i), false) => Some(i.saturating_sub(1)),
        };
    }

    /// ↑/↓ move, Enter runs the selected row (Cancel closes; a path completion fills the field; `from…` opens
    /// the ref step) or submits a text step's text, Escape closes (AC-PAL-11).
    pub fn handle(&mut self, key: PaletteKey) -> Outcome {
        match key {
            PaletteKey::Up | PaletteKey::Down => {
                self.move_selection(key == PaletteKey::Down);
                Outcome::Stay
            }
            PaletteKey::Escape => Outcome::Close,
            PaletteKey::Enter => self.enter(),
        }
    }

    fn enter(&mut self) -> Outcome {
        let Some(item) = self.selected().cloned() else {
            return match (&self.mode, self.query.trim()) {
                (Mode::Text(Step::AddProject | Step::RenameTab(_)), text) if !text.is_empty() => {
                    Outcome::Submit(text.to_owned())
                }
                _ => Outcome::Stay,
            };
        };
        if item.id == CANCEL {
            return Outcome::Close;
        }
        match &self.mode {
            Mode::Text(Step::AddProject) => Outcome::Fill(descend(item.title.as_ref())),
            // A Create before the base is known waits for it (or shows why there is none).
            Mode::Text(Step::NewWorktree(source)) if source.base.is_none() && item.id.starts_with("create:") => {
                match &self.no_base {
                    Some(message) => self.error = Some(message.clone()),
                    None => {
                        self.pending = Some(item.id.into_owned());
                        self.rebuild();
                    }
                }
                Outcome::Stay
            }
            Mode::Text(Step::NewWorktree(source) | Step::From(source, _)) => {
                let branch = match &self.mode {
                    Mode::Text(Step::From(_, branch)) => Some(branch.as_str()),
                    _ => None,
                };
                match new_worktree::choose(source, branch, &item.id) {
                    Some(Choice::Command(command)) => Outcome::Worktree(command),
                    Some(Choice::From(branch)) => {
                        let step = Step::From(source.clone(), branch);
                        self.mode = Mode::Text(step);
                        self.query.clear();
                        self.error = None;
                        self.items = self.mode.rows_for("").unwrap_or_default();
                        self.refresh();
                        Outcome::Fill(String::new())
                    }
                    None => Outcome::Stay,
                }
            }
            _ => Outcome::Run(item.id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(list: &[&'static str]) -> Vec<PaletteItem> {
        list.iter().map(|t| PaletteItem::new(*t, *t)).collect()
    }

    fn keys(p: &Palette) -> Vec<String> {
        p.results().iter().map(|r| p.items()[r.index].id.to_string()).collect()
    }

    fn run(id: &'static str) -> Outcome {
        Outcome::Run(Cow::Borrowed(id))
    }

    #[test]
    fn selection_enter_escape() {
        let mut p = Palette::open(
            Mode::Commands,
            items(&["New worktree…", "Next worktree", "Open config"]),
        );
        assert_eq!(p.mode(), &Mode::Commands);
        assert_eq!(p.selected().map(|i| i.id.as_ref()), Some("New worktree…"));
        assert_eq!(p.handle(PaletteKey::Up), Outcome::Stay);
        assert_eq!(p.selected_index(), Some(0));
        assert_eq!(p.handle(PaletteKey::Down), Outcome::Stay);
        p.handle(PaletteKey::Down);
        p.handle(PaletteKey::Down);
        assert_eq!(p.selected_index(), Some(2));
        assert_eq!(p.handle(PaletteKey::Up), Outcome::Stay);
        assert_eq!(p.handle(PaletteKey::Enter), run("Next worktree"));
        p.set_query("conf");
        assert_eq!(p.query(), "conf");
        assert_eq!(p.selected_index(), Some(0));
        assert_eq!(p.results().len(), 1);
        assert_eq!(p.handle(PaletteKey::Enter), run("Open config"));
        // Same query keeps the selection.
        p.set_query("");
        p.handle(PaletteKey::Down);
        p.set_query("");
        assert_eq!(p.selected_index(), Some(1));
        p.set_query("qqq");
        assert!(p.results().is_empty());
        assert_eq!(p.selected(), None);
        p.handle(PaletteKey::Down);
        p.handle(PaletteKey::Up);
        assert_eq!(p.selected_index(), None);
        assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay);
        assert_eq!(p.handle(PaletteKey::Escape), Outcome::Close);
        assert_eq!(p.items().len(), 3);
        assert_eq!(p.error(), None);
    }

    #[test]
    fn confirmation_mode() {
        let mut p = Palette::confirm("Start Ubuntu?", "Start Ubuntu", "env.start");
        assert_eq!(
            p.mode(),
            &Mode::Confirm {
                prompt: "Start Ubuntu?".into(),
                action: "env.start"
            }
        );
        assert_eq!(p.mode().placeholder(), "Start Ubuntu?");
        assert_eq!(p.handle(PaletteKey::Enter), run("env.start"));
        p.handle(PaletteKey::Down);
        assert_eq!(p.selected().map(|i| i.title.as_ref()), Some("Cancel"));
        assert_eq!(p.handle(PaletteKey::Enter), Outcome::Close);
        assert_eq!(p.handle(PaletteKey::Escape), Outcome::Close);
    }

    #[test]
    fn groups_sort_first_and_headings_need_a_mix() {
        let list = vec![
            PaletteItem::new("wt:w_login", "Login rework").group(Group::Worktrees),
            PaletteItem::new("worktree.create", "New worktree…"),
            PaletteItem::new("worktree.next", "Next worktree"),
        ];
        let mut p = Palette::open(Mode::Commands, list);
        // f3-palette: the actions come first although the worktree is listed first.
        p.set_query("work");
        assert_eq!(keys(&p), ["worktree.create", "worktree.next", "wt:w_login"]);
        assert!(p.headings());
        p.set_query("next");
        assert_eq!(keys(&p), ["worktree.next"]);
        assert!(!p.headings(), "one kind: no heading");
        p.set_query("login");
        assert!(!p.headings());
        p.set_query("qqq");
        assert!(!p.headings());
        assert_eq!(
            [
                Group::Choices,
                Group::Actions,
                Group::Worktrees,
                Group::Local,
                Group::Remote
            ]
            .map(Group::heading),
            [
                None,
                Some("Actions"),
                Some("Worktrees"),
                Some("Local branches"),
                Some("Remote branches")
            ]
        );
        assert_eq!(
            [
                Group::Choices,
                Group::Actions,
                Group::Worktrees,
                Group::Local,
                Group::Remote
            ]
            .map(Group::slug),
            ["choices", "actions", "worktrees", "local", "remote"]
        );
    }

    #[test]
    fn a_chooser_refresh_keeps_a_still_listed_selection() {
        let mut p = Palette::open(Mode::NewTab, items(&["harness:shell", "harness:codex", "harness:pi"]));
        p.select("harness:codex");
        p.replace_chooser(items(&["harness:shell", "harness:claude", "harness:codex"]));
        assert_eq!(p.items().len(), 3);
        assert_eq!(p.selected().map(|i| i.id.to_string()).as_deref(), Some("harness:codex"));
        p.replace_chooser(items(&["harness:shell", "harness:claude"]));
        assert_eq!(p.selected().map(|i| i.id.to_string()).as_deref(), Some("harness:shell"));
        let mut other = Palette::open(Mode::Commands, items(&["a"]));
        other.replace_chooser(items(&["b", "c"]));
        assert_eq!(other.items().len(), 1, "another step is left alone");
    }

    #[test]
    fn select_by_key() {
        let mut p = Palette::open(Mode::NewTab, items(&["harness:shell", "harness:codex"]));
        p.select("harness:codex");
        assert_eq!(p.selected_index(), Some(1));
        p.select("harness:pi");
        assert_eq!(p.selected_index(), Some(1), "an absent key keeps the selection");
        assert_eq!(p.handle(PaletteKey::Enter), run("harness:codex"));
        assert_eq!(p.mode().placeholder(), NEW_TAB_PLACEHOLDER);
        assert_eq!(p.mode().path(), None);
    }

    fn completions(paths: &[&'static str]) -> Vec<PaletteItem> {
        paths
            .iter()
            .map(|p| PaletteItem::new(format!("path:{p}"), *p).group(Group::Choices))
            .collect()
    }

    #[test]
    fn add_project_step_submits_the_field_or_fills_a_completion() {
        let mut p = Palette::text(Step::AddProject, "");
        assert_eq!(p.mode().path().as_deref(), Some(ADD_PROJECT_PATH));
        assert_eq!(p.mode().placeholder(), "");
        assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay, "empty");
        p.set_query("  ");
        assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay, "blank");
        p.set_query("/home/u/s");
        p.set_items(completions(&["/home/u/src", "/home/u/snap", "/elsewhere"]));
        // No row starts selected: Enter takes the typed path.
        assert_eq!(p.selected_index(), None);
        assert_eq!(
            keys(&p),
            ["path:/home/u/src", "path:/home/u/snap"],
            "a stale completion is dropped"
        );
        assert_eq!(p.results()[0].ranges, [0..9]);
        assert_eq!(p.handle(PaletteKey::Enter), Outcome::Submit("/home/u/s".into()));
        // ↓ moves to a completion; Enter fills the field with it, ready for its children.
        p.handle(PaletteKey::Down);
        p.handle(PaletteKey::Down);
        p.handle(PaletteKey::Down);
        assert_eq!(p.selected_index(), Some(1));
        p.handle(PaletteKey::Up);
        assert_eq!(p.handle(PaletteKey::Enter), Outcome::Fill("/home/u/src/".into()));
        p.handle(PaletteKey::Up);
        assert_eq!(p.selected_index(), None, "↑ from the first row returns to the field");
        p.handle(PaletteKey::Up);
        assert_eq!(p.selected_index(), None);
        p.set_query(" /home/u/src ");
        assert_eq!(p.handle(PaletteKey::Enter), Outcome::Submit("/home/u/src".into()));
    }

    #[test]
    fn completions_follow_the_text() {
        let mut empty = Palette::text(Step::AddProject, "");
        assert_eq!(empty.completion_prefix(), Some(""), "the home folder's folders");
        empty.complete("", &["src".into(), "snap".into()]);
        assert_eq!(keys(&empty), ["path:src", "path:snap"]);
        let mut p = Palette::text(Step::AddProject, "");
        p.set_query("/home/u/s");
        assert_eq!(p.completion_prefix(), Some("/home/u/s"));
        p.complete("/home/u/", &["/home/u/x".into()]);
        assert!(p.items().is_empty(), "a stale answer is dropped");
        p.complete("/home/u/s", &["/home/u/src".into(), "/home/u/snap".into()]);
        assert_eq!(keys(&p), ["path:/home/u/src", "path:/home/u/snap"]);
        assert!(
            p.items()
                .iter()
                .all(|i| i.group == Group::Choices && i.title.starts_with("/home/u/s"))
        );
        assert_eq!(p.selected_index(), None);
        // The same answer again (a repeated request for the same text) keeps the selected row.
        p.handle(PaletteKey::Down);
        p.handle(PaletteKey::Down);
        assert_eq!(p.selected_index(), Some(1));
        p.complete("/home/u/s", &["/home/u/src".into(), "/home/u/snap".into()]);
        assert_eq!(p.selected_index(), Some(1));
        // A different answer keeps it too while it lists that row, and clears it when the row is gone.
        p.complete("/home/u/s", &["/home/u/snap".into()]);
        assert_eq!(p.selected().map(|i| &*i.id), Some("path:/home/u/snap"));
        p.complete("/home/u/s", &["/home/u/src".into()]);
        assert_eq!(keys(&p), ["path:/home/u/src"]);
        assert_eq!(p.selected_index(), None);
        let rename = Palette::text(Step::RenameTab("t".into()), "x");
        assert_eq!(rename.completion_prefix(), None);
        let mut commands = Palette::open(Mode::Commands, items(&["a"]));
        commands.set_query("a");
        assert_eq!(commands.completion_prefix(), None);
        commands.complete("a", &["/x".into()]);
        assert_eq!(keys(&commands), ["a"]);
    }

    #[test]
    fn a_refusal_shows_until_the_text_changes() {
        let mut p = Palette::failed("/nope", "No such folder");
        assert_eq!((p.query(), p.error()), ("/nope", Some("No such folder")));
        assert_eq!(p.mode(), &Mode::Text(Step::AddProject));
        p.set_query("/nope");
        assert_eq!(p.error(), Some("No such folder"), "same text keeps it");
        p.set_query("/nop");
        assert_eq!(p.error(), None);
    }

    #[test]
    fn rename_step() {
        let mut p = Palette::text(Step::RenameTab("t_zsh".into()), "zsh");
        assert_eq!(p.query(), "zsh");
        assert_eq!(p.mode().path().as_deref(), Some("Rename tab ›"));
        assert!(p.results().is_empty());
        assert_eq!(p.handle(PaletteKey::Down), Outcome::Stay);
        assert_eq!(p.handle(PaletteKey::Enter), Outcome::Submit("zsh".into()));
        p.set_query("");
        assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay);
        assert_eq!(p.handle(PaletteKey::Escape), Outcome::Close);
    }

    fn source(project: &str, base: &str, branches: &[&str]) -> Source {
        Source {
            project: project.into(),
            root: "/src/app".into(),
            home: String::new(),
            base: Some(base.into()),
            branches: branches
                .iter()
                .map(|name| new_worktree::Branch {
                    name: (*name).into(),
                    remote: name.starts_with("origin/"),
                    checkout: None,
                    end: None,
                })
                .collect(),
        }
    }

    #[test]
    fn branches_arriving_rebuild_the_open_step() {
        let mut waiting = Palette::text(
            Step::NewWorktree(Source {
                base: None,
                ..source("p_1", "x", &[])
            }),
            "",
        );
        assert!(waiting.branches_pending());
        waiting.branches_failed("p_1", "no git");
        assert!(!waiting.branches_pending(), "a failure is an answer");
        assert!(!Palette::open(Mode::Commands, Vec::new()).branches_pending());
        let mut p = Palette::text(Step::NewWorktree(source("p_1", "HEAD", &[])), "");
        assert!(!p.branches_pending(), "base known");
        p.set_query("fix");
        assert_eq!(keys(&p), ["create:fix", "create_from:fix"]);
        p.set_source(source("p_1", "origin/main", &["fix-ui", "origin/hotfix"]));
        assert_eq!(
            keys(&p),
            ["create:fix", "create_from:fix", "branch:fix-ui", "branch:origin/hotfix"]
        );
        assert_eq!(p.query(), "fix", "the typed name stays");
        assert_eq!(p.items()[0].title, "Create branch fix from origin/main");
        // Another project's answer is not this step's.
        p.set_source(source("p_2", "x", &["fix-other"]));
        assert!(!keys(&p).contains(&"branch:fix-other".to_owned()));
        assert_eq!(p.items()[0].title, "Create branch fix from origin/main");
        // The ref step takes it too, keeping its branch.
        p.handle(PaletteKey::Down);
        p.handle(PaletteKey::Enter);
        p.set_source(source("p_1", "origin/dev", &["origin/hotfix"]));
        assert_eq!(
            p.mode(),
            &Mode::Text(Step::From(
                source("p_1", "origin/dev", &["origin/hotfix"]),
                "fix".into()
            ))
        );
        assert_eq!(keys(&p), ["ref:origin/dev", "ref:origin/hotfix"]);
        // Any other palette is left alone.
        let mut commands = Palette::open(Mode::Commands, items(&["a"]));
        commands.set_source(source("p_1", "x", &["b"]));
        assert_eq!(keys(&commands), ["a"]);
    }

    #[test]
    fn placeholders_and_paths() {
        assert_eq!(Mode::Commands.placeholder(), COMMAND_PLACEHOLDER);
        assert_eq!(Mode::Settings.placeholder(), COMMAND_PLACEHOLDER);
        assert_eq!(Mode::GoToProject.placeholder(), PROJECT_PLACEHOLDER);
        assert_eq!(Mode::GoToSession.placeholder(), "Go to session");
        assert_eq!(Mode::MoveToGroup.placeholder(), MOVE_GROUP_PLACEHOLDER);
        assert_eq!(Mode::Text(Step::RenameTab("t".into())).placeholder(), "");
        assert_eq!(Mode::Commands.path(), None);
    }
}
