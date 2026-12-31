//! What is remembered of the sidebar "Files and changes" and its page.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::vm::files::bar;
use crate::vm::files::recent::Recent;
use crate::vm::files::state::kept::Kept;
use crate::vm::files::state::{Page, Side, shown};
use crate::vm::tabs::Spot;

/// The sidebar "Files and changes".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FilesState {
    pub width: u32,
    pub visible: bool,
    pub side: Side,
    /// A change shows its old lines beside the new ones where there is room.
    pub split: bool,
    /// The changed files stand in the sidebar as a list, and not as a tree under their folders.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub as_list: bool,
    /// The kinds of files that are shown as their code, and not as what it is for.
    pub code: Vec<shown::Kind>,
    /// Per environment id and worktree id: the open folders.
    pub open: OfWorktrees<Vec<String>>,
    /// The same: the files he opened last.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub recent: OfWorktrees<Recent>,
    /// The same: the open tab of a file or the changes.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub tabs: OfWorktrees<PageTab>,
}

/// The tab of a file or the changes: what it shows and where it stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageTab {
    pub shows: Page,
    #[serde(default)]
    pub spot: Spot,
}

/// Something of each worktree, by environment id and worktree id.
type OfWorktrees<T> = BTreeMap<String, BTreeMap<String, T>>;

fn of_worktree<'a, T>(all: &'a OfWorktrees<T>, env: &str, worktree: &str) -> Option<&'a T> {
    all.get(env)?.get(worktree)
}

/// `now` is that of `worktree`; true when that is new. An `empty` one takes no place.
fn record<T: Default + PartialEq>(all: &mut OfWorktrees<T>, env: &str, worktree: &str, now: T, empty: bool) -> bool {
    let same = match of_worktree(all, env, worktree) {
        Some(before) => *before == now,
        None => empty,
    };
    if same {
        return false;
    }
    let worktrees = all.entry(env.to_owned()).or_default();
    if empty {
        worktrees.remove(worktree);
    } else {
        worktrees.insert(worktree.to_owned(), now);
    }
    all.retain(|_, worktrees| !worktrees.is_empty());
    true
}

impl Default for FilesState {
    fn default() -> Self {
        Self {
            width: bar::DEFAULT_WIDTH,
            visible: false,
            side: Side::default(),
            split: false,
            as_list: false,
            code: Vec::new(),
            open: BTreeMap::new(),
            recent: BTreeMap::new(),
            tabs: BTreeMap::new(),
        }
    }
}

impl FilesState {
    /// The folders left open in `worktree` of environment `env`.
    pub fn open_in(&self, env: &str, worktree: &str) -> Vec<String> {
        of_worktree(&self.open, env, worktree).cloned().unwrap_or_default()
    }

    /// All that is remembered of the files of `worktree`.
    pub fn kept_in(&self, env: &str, worktree: &str) -> Kept {
        Kept {
            open: self.open_in(env, worktree),
            recent: of_worktree(&self.recent, env, worktree).cloned().unwrap_or_default(),
        }
    }

    /// `kept` is what is to be remembered now; true when something of it is new.
    pub fn record(&mut self, env: &str, worktree: &str, kept: Kept) -> bool {
        let Kept { open, recent } = kept;
        let no_recent = recent.is_empty();
        // Both, whatever the other says.
        self.record_open(env, worktree, open) | record(&mut self.recent, env, worktree, recent, no_recent)
    }

    /// The open tab of `worktree`.
    pub fn tab_in(&self, env: &str, worktree: &str) -> Option<&PageTab> {
        of_worktree(&self.tabs, env, worktree)
    }

    /// `tab` is that of `worktree` now, or it has none; true when that is new.
    pub fn record_tab(&mut self, env: &str, worktree: &str, tab: Option<PageTab>) -> bool {
        if self.tab_in(env, worktree) == tab.as_ref() {
            return false;
        }
        let tabs = self.tabs.entry(env.to_owned()).or_default();
        match tab {
            Some(tab) => tabs.insert(worktree.to_owned(), tab),
            None => tabs.remove(worktree),
        };
        self.tabs.retain(|_, tabs| !tabs.is_empty());
        true
    }

    /// The pending tab `key` has its terminal.
    pub fn tab_became(&mut self, key: &str, terminal: &str) {
        for tab in self.tabs.values_mut().flat_map(BTreeMap::values_mut) {
            tab.spot.became(key, terminal);
        }
    }

    pub(super) fn forget_env(&mut self, env: &str) {
        self.open.remove(env);
        self.recent.remove(env);
        self.tabs.remove(env);
    }

    /// `open` are the open folders of `worktree` now; true when that is new. One without any takes no place.
    pub fn record_open(&mut self, env: &str, worktree: &str, open: Vec<String>) -> bool {
        let empty = open.is_empty();
        record(&mut self.open, env, worktree, open, empty)
    }

    /// Of environment `env` only the worktrees `listed` are remembered.
    pub fn keep(&mut self, env: &str, listed: impl Fn(&str) -> bool) {
        fn keep<T>(all: &mut OfWorktrees<T>, env: &str, listed: &impl Fn(&str) -> bool) {
            if let Some(worktrees) = all.get_mut(env) {
                worktrees.retain(|worktree, _| listed(worktree));
            }
        }
        keep(&mut self.open, env, &listed);
        keep(&mut self.recent, env, &listed);
        keep(&mut self.tabs, env, &listed);
    }
}
