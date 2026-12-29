//! Palette state: modes, fuzzy ranking, selection and Enter/Escape outcomes (M1.U19, M2.U2, D29; R4, R14).
//!
//! Modes: the command list (actions, then the current environment's worktree jump rows), settings, confirmations,
//! the search, the new-tab chooser, and one-line text steps (`Add project ›` with `fs.complete` rows,
//! `Rename tab ›`, `New worktree ›` and its `from ›` ref step). Rows sort by kind first ([`Group`]); a kind's
//! heading is drawn only when the visible rows mix kinds (AC-PAL-08). What was used last in the command list stands on top
//! of it until something is typed (AC-PAL-28).
//!
//! Scoring lives in `score`, row types in `row`, the add-project paths in `text`.

#![allow(
    clippy::single_range_in_vec_init,
    reason = "highlight ranges are lists that often hold one range"
)]

use std::borrow::Cow;

use crate::vm::keymap::PaletteKey;
use crate::vm::new_worktree::{self, Choice, Command, Source};
use crate::vm::sounds::Moment;

mod clone;
mod row;
mod score;
mod text;

pub use clone::{Answer, Cloning, Planned};
pub use row::{Face, Group, Lead, Line, PaletteItem, Span, clip, segments};
pub use score::{Match, Ranked, fuzzy_match, rank, run_match};
pub use text::{completion_answer, descend, routed_prefix};

/// The id of the Cancel row of a confirmation.
pub const CANCEL: &str = "palette.cancel";
/// `copy.palette_command_placeholder`.
pub const COMMAND_PLACEHOLDER: &str = "Type a command";
/// The add-project step's path.
pub const ADD_PROJECT_PATH: &str = "Add project ›";
/// `copy.palette_add_project_placeholder`.
pub const ADD_PROJECT_PLACEHOLDER: &str = "Folder or Git address";
/// `copy.palette_clone_to_placeholder`.
pub const CLONE_TO_PLACEHOLDER: &str = "Folder";
/// `copy.palette_new_worktree_path`.
pub const NEW_WORKTREE_PATH: &str = "New worktree ›";
/// `copy.branch_placeholder`.
pub const BRANCH_PLACEHOLDER: &str = "Branch name";
/// The end text of a Create row held until `worktree.branches` names the base.
pub const PENDING_END: &str = "Reading branches…";
/// `copy.search_placeholder` (AC-COPY-14): also what the panel's search row reads.
pub const SEARCH_PLACEHOLDER: &str = "Search everything";
/// The new-tab chooser placeholder (`copy.tooltip_new_tab` without its chord).
pub const NEW_TAB_PLACEHOLDER: &str = "New tab";
/// Accepted default (DECISIONS 2026-12-16): the `Move worktree to group…` step's placeholder (M2.U5).
pub const MOVE_GROUP_PLACEHOLDER: &str = "Move to group";

/// A one-line text step: the query is its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// `Add project ›`: a path, completed through `fs.complete` (rows from [`Palette::set_items`]).
    AddProject,
    /// `Clone <name> to ›`: the folder the repository of the address goes into, completed as in the step before.
    CloneTo { address: String, name: String },
    /// `Rename tab ›` over this tab (AC-TABS-23).
    RenameTab(String),
    /// `Variable for project shop ›`: `NAME=value` (`vm/variables.rs`).
    Variable(crate::vm::variables::Target),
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
    /// A yes/no step (start a stopped distro): the accept row runs `action`.
    Confirm {
        prompt: Cow<'static, str>,
        action: &'static str,
    },
    /// The search: open tabs, projects and worktrees of every environment (`vm/search.rs`, AC-PAL-15).
    Search,
    /// The new-tab chooser (AC-TABS-21).
    NewTab,
    /// `Move worktree to group…`: the project's groups and `No group` (`vm/groups.rs`).
    MoveToGroup,
    /// A choice among the rows, with what it is for as the placeholder.
    Pick(&'static str),
    /// `Reopen closed tab…` (`vm/closed_tabs.rs`).
    Closed,
    /// The sound of a notice (`vm/sounds.rs`): the step stays, so that one can be heard after the other.
    Sound(Moment),
    Text(Step),
}

impl Mode {
    /// The muted path left of the query (AC-PAL-03); `None` outside text steps.
    pub fn path(&self) -> Option<Cow<'static, str>> {
        let Mode::Text(step) = self else { return None };
        Some(match step {
            Step::AddProject => Cow::Borrowed(ADD_PROJECT_PATH),
            Step::CloneTo { name, .. } => Cow::Owned(format!("Clone {name} to ›")),
            Step::RenameTab(_) => Cow::Borrowed(crate::vm::tabs::RENAME_TAB_PATH),
            Step::Variable(target) => Cow::Owned(target.path().to_owned()),
            Step::NewWorktree(_) => Cow::Borrowed(NEW_WORKTREE_PATH),
            Step::From(_, branch) => Cow::Owned(format!("{NEW_WORKTREE_PATH} {branch} › from ›")),
        })
    }

    /// The query field's placeholder.
    pub fn placeholder(&self) -> Cow<'static, str> {
        match self {
            Mode::Commands => Cow::Borrowed(COMMAND_PLACEHOLDER),
            Mode::Confirm { prompt, .. } => prompt.clone(),
            Mode::Search => Cow::Borrowed(SEARCH_PLACEHOLDER),
            Mode::NewTab => Cow::Borrowed(NEW_TAB_PLACEHOLDER),
            Mode::MoveToGroup => Cow::Borrowed(MOVE_GROUP_PLACEHOLDER),
            Mode::Pick(what) => Cow::Borrowed(what),
            Mode::Closed => Cow::Borrowed("Reopen closed tab"),
            Mode::Sound(moment) => Cow::Borrowed(moment.step()),
            Mode::Text(Step::NewWorktree(_)) => Cow::Borrowed(BRANCH_PLACEHOLDER),
            Mode::Text(Step::AddProject) => Cow::Borrowed(ADD_PROJECT_PLACEHOLDER),
            Mode::Text(Step::CloneTo { .. }) => Cow::Borrowed(CLONE_TO_PLACEHOLDER),
            Mode::Text(Step::Variable(_)) => Cow::Borrowed("NAME=value"),
            Mode::Text(_) => Cow::Borrowed(""),
        }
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
    /// Closed; the chosen row's key (an action id, `wt:<id>`, `harness:<kind>`).
    Run(Cow<'static, str>),
    /// Stays open; the row with this key was chosen.
    Try(Cow<'static, str>),
    /// Closed; a text step's trimmed, non-empty text (the path to add, the tab's new name).
    Submit(String),
    /// Stays open; the field now reads this text (an accepted path completion, the next step's empty query).
    Fill(String),
    /// Closed; the new-worktree flow's choice.
    Worktree(Command),
    /// Closed; clone, or add what is there already.
    Clone(Cloning),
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
    /// What there is to know about the step, under the field.
    note: Option<&'static str>,
    /// The Create row Enter chose before `worktree.branches` named the base: it runs when the answer arrives.
    pending: Option<String>,
    /// Why `worktree.branches` gave no base (a folder project, a git failure): a Create shows it.
    no_base: Option<String>,
    /// An address in the add steps: what the core said about it.
    clone: clone::Asked,
    /// How many of the first items were used last, by the kind each has while something is typed ([`Palette::last_used`]).
    last_used: Vec<Group>,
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
            note: None,
            pending: None,
            no_base: None,
            clone: clone::Asked::default(),
            last_used: Vec::new(),
        };
        palette.refresh();
        palette
    }

    /// The rows with the keys `ids`, the last used one first, stand on top under a heading of their own while nothing is
    /// typed (AC-PAL-28). With a query each is among its kind again, where it goes first of what matches alike.
    #[must_use]
    pub fn last_used(mut self, ids: &[String]) -> Palette {
        let mut top = Vec::with_capacity(self.items.len());
        for id in ids {
            let at = self.items.iter().position(|item| item.id == *id);
            top.extend(at.map(|at| self.items.remove(at)));
        }
        self.last_used = top.iter().map(|item| item.group).collect();
        top.append(&mut self.items);
        self.items = top;
        self.regroup();
        self.refresh();
        self
    }

    fn regroup(&mut self) {
        for (item, kind) in self.items.iter_mut().zip(&self.last_used) {
            item.group = if self.query.is_empty() { Group::LastUsed } else { *kind };
        }
    }

    /// A text step holding `text` (a rename starts from the current name).
    pub fn text(step: Step, text: &str) -> Palette {
        let mode = Mode::Text(step);
        let items = mode.rows_for(text).unwrap_or_default();
        let mut palette = Palette::open(mode, items);
        palette.query = text.to_owned();
        palette.clone_rows();
        palette.refresh();
        palette
    }

    /// The add-project step reopened after `project.add` refused `path` with `message`.
    pub fn failed(path: &str, message: &str) -> Palette {
        Palette::text(Step::AddProject, path).refused(message)
    }

    /// The step with `message` under its field.
    #[must_use]
    pub fn refused(mut self, message: &str) -> Palette {
        self.error = Some(message.to_owned());
        self
    }

    /// The step with `note` under its field, whatever is typed.
    #[must_use]
    pub fn noted(mut self, note: &'static str) -> Palette {
        self.note = Some(note);
        self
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

    pub fn note(&self) -> Option<&'static str> {
        self.note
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

    /// Whether Enter takes the typed text unless a row was moved to: no row starts selected.
    fn field_first(&self) -> bool {
        let field = matches!(
            self.mode,
            Mode::Text(Step::AddProject | Step::CloneTo { .. } | Step::RenameTab(_) | Step::Variable(_))
        );
        field && !self.offers_clone()
    }

    /// Re-ranks and resets the selection: the first row, or none for a field-first step.
    fn refresh(&mut self) {
        self.results = match self.mode {
            Mode::Search => crate::vm::search::rank(&self.query, &self.items),
            _ => rank(&self.query, &self.items),
        };
        self.selected = (!self.field_first() && !self.results.is_empty()).then_some(0);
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
        self.retype_clone();
        self.regroup();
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
            row.counted = false;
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
        self.last_used.clear();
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

    /// The prefix to complete through `fs.complete`: the text of a step that takes a folder, empty included (the
    /// environment lists its home folder's folders for it). An address has no completions.
    pub fn completion_prefix(&self) -> Option<&str> {
        let folder = match self.mode {
            Mode::Text(Step::AddProject) => clone::is_folder(&self.query),
            Mode::Text(Step::CloneTo { .. }) => true,
            _ => false,
        };
        folder.then_some(self.query.as_str())
    }

    /// `fs.complete`'s answer for `prefix` becomes the rows, unless the text moved on since it was asked. The row the
    /// user selected stays selected while it is still there: the one before showed it for the text so far.
    pub fn complete(&mut self, prefix: &str, paths: &[String]) {
        if self.completion_prefix() != Some(prefix) {
            return;
        }
        let selected = self.selected().map(|item| item.id.clone());
        let clone = std::mem::take(&mut self.items);
        let clone = clone.into_iter().filter(clone::is_row);
        let paths = paths
            .iter()
            .map(|p| PaletteItem::new(format!("path:{p}"), p.clone()).group(Group::Choices));
        let items = clone.chain(paths).collect();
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

    /// The open chooser of `mode` lists `items` now (the core's programs changed, or which distros run is known): the row
    /// that was selected stays selected while it is still there, else the first is. Any other step is left alone.
    pub fn replace_chooser(&mut self, mode: &Mode, items: Vec<PaletteItem>) {
        if self.mode != *mode {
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
            (Some(0), false) if self.field_first() => None,
            (Some(i), false) => Some(i.saturating_sub(1)),
        };
    }

    /// ↑/↓ move, Enter runs the selected row (Cancel closes; a path completion fills the field; `from…` opens
    /// the ref step) or submits a text step's text, Escape closes (AC-PAL-11), or goes back
    /// from the folder of a clone to its address.
    pub fn handle(&mut self, key: PaletteKey) -> Outcome {
        match key {
            PaletteKey::Up | PaletteKey::Down => {
                self.move_selection(key == PaletteKey::Down);
                Outcome::Stay
            }
            PaletteKey::Escape => self.back_to_address().unwrap_or(Outcome::Close),
            PaletteKey::Enter => self.enter(),
        }
    }

    fn enter(&mut self) -> Outcome {
        if let Some(outcome) = self.enter_clone() {
            return outcome;
        }
        let Some(item) = self.selected().cloned() else {
            return match (&self.mode, self.query.trim()) {
                (Mode::Text(Step::AddProject | Step::RenameTab(_) | Step::Variable(_)), text) if !text.is_empty() => {
                    Outcome::Submit(text.to_owned())
                }
                _ => Outcome::Stay,
            };
        };
        if item.id == CANCEL {
            return Outcome::Close;
        }
        match &self.mode {
            Mode::Text(Step::AddProject | Step::CloneTo { .. }) => Outcome::Fill(descend(item.title.as_ref())),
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
            Mode::Sound(_) => Outcome::Try(item.id),
            _ => Outcome::Run(item.id),
        }
    }
}

#[cfg(test)]
mod tests;
