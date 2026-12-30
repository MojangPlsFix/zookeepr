//! The menu of a tab, opened on it in the strip or on its row in the panel, and the pin that puts it into the panel's
//! Pinned section (AC-PANEL-59, AC-TABS-34). The palette lists the same actions for the tab in front.

use gpui::{Context, Window};
use zookeepr_proto::msg::TerminalInfo;

use super::agents::AGENT_MARK_UNREAD;
use super::status::{tab_close_status, tab_harness};
use super::{RootView, TAB_CLOSE, TAB_RENAME};
use crate::ui::files::hub::Place;
use crate::vm::close::{TabClose, TabFacts, running_program};
use crate::vm::close_others::{Beside, Others, close_others};
use crate::vm::files::state::Page;
use crate::vm::files::tree;
use crate::vm::jump;
use crate::vm::palette::{Mode, Palette, PaletteItem};
use crate::vm::projects::tab_worktree;
use crate::vm::resume::can_restart;
use crate::vm::tab_move;
use crate::vm::tabs::PAGE;

/// `tab.pin`, named `Unpin tab` where it is pinned.
pub(super) const TAB_PIN: &str = "tab.pin";

/// The rest of the strip's tabs close, with one question for all that something runs in (`vm/close_others.rs`).
pub(super) const TAB_CLOSE_OTHERS: &str = "tab.close_others";
/// The folder the tab is in goes to the clipboard.
pub(super) const TAB_COPY_PATH: &str = "tab.copy_path";
/// Opens the list of the environment's other worktrees (`vm/tab_move.rs`).
pub(super) const TAB_TO_WORKTREE: &str = "tab.to_worktree";

/// `agent.restart`: the agent of the tab ends and comes back in its conversation.
pub(super) const AGENT_RESTART: &str = "agent.restart";

/// The menu's rows: what closes stands last, away from a right-click and `Enter`.
const MENU: [&str; 8] = [
    TAB_RENAME,
    TAB_COPY_PATH,
    TAB_TO_WORKTREE,
    TAB_PIN,
    AGENT_MARK_UNREAD,
    AGENT_RESTART,
    TAB_CLOSE_OTHERS,
    TAB_CLOSE,
];

/// The tab `tab.pin` acts on.
pub(super) struct PinTarget {
    /// Index of its environment.
    env: usize,
    tab: String,
    pub(super) pinned: bool,
}

impl RootView {
    /// The menu of tab `tab` of environment `env`: what can be done with it now.
    pub(super) fn open_tab_menu(&mut self, env: &str, tab: &str, window: &mut Window, cx: &mut Context<Self>) {
        let of = Some((env.to_owned(), tab.to_owned()));
        let before = std::mem::replace(&mut self.menu_tab, of.clone());
        let items = self.menu_items(&MENU, cx);
        self.menu_tab = before;
        let sessions = self.lists.model.read(cx).sessions();
        let name = sessions.iter().find(|s| s.env == env && s.tab == tab);
        let name = name.map(|s| s.agent_tooltip()).unwrap_or_default();
        if self.open_menu(&name, items, 0, window, cx) {
            self.menu_tab = of;
        }
    }

    /// The menu of the page's tab: that of its file, as in the sidebar, and what closes tabs.
    pub(super) fn open_page_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let file = match self.files.hub.read(cx).files().page() {
            Some(Page::File(path)) => Some(path.clone()),
            Some(Page::Changes) => None,
            None => return,
        };
        let mut items = match &file {
            Some(path) => self.file_menu_items(path, cx),
            None => Vec::new(),
        };
        let of = self.selected_env().map(|env| (env.to_owned(), PAGE.to_owned()));
        let before = std::mem::replace(&mut self.menu_tab, of.clone());
        items.extend(self.menu_items(&[TAB_CLOSE_OTHERS, TAB_CLOSE], cx));
        self.menu_tab = before;
        let name = file.as_deref().map_or("Changes", tree::name).to_owned();
        if self.open_menu(&name, items, 0, window, cx) {
            self.files.menu = file;
            self.menu_tab = of;
        }
    }

    /// The tab an action names: the one whose menu it was chosen in, else the one in front, a file's too ([`PAGE`]). Of the
    /// selected environment.
    pub(super) fn named_tab(&self) -> Option<&str> {
        match &self.menu_tab {
            Some((_, tab)) => self.menu_tab_here().then_some(tab.as_str()),
            None if self.files.shown => Some(PAGE),
            None => self.active_tab(),
        }
    }

    /// Whether what a menu is open on, if one is, can be closed and renamed here: tabs of another environment have no strip.
    pub(super) fn menu_tab_here(&self) -> bool {
        let menu = self.menu_tab.as_ref();
        menu.is_none_or(|(env, _)| self.selected_env() == Some(env.as_str()))
    }

    /// The tab of the menu, else of the row the keyboard is on in Attention or Agents.
    pub(super) fn row_tab(&self) -> Option<&str> {
        let menu = self.menu_tab.as_ref().map(|(_, tab)| tab.as_str());
        menu.or(self.lists.row.as_deref())
    }

    /// The tab a pin is for: [`Self::row_tab`], else the one in front, where its connected core keeps pins. A file's has none.
    pub(super) fn pin_target(&self, cx: &gpui::App) -> Option<PinTarget> {
        let s = self.session.as_ref()?;
        let sessions = self.lists.model.read(cx).sessions();
        let of = |env: &str, tab: &str| sessions.iter().find(|x| x.env == env && x.tab == tab);
        let found = match (&self.menu_tab, &self.lists.row) {
            (Some((env, tab)), _) => of(env, tab),
            (None, Some(tab)) => sessions.iter().find(|x| x.tab == *tab),
            (None, None) => of(self.selected_env()?, self.named_tab()?),
        };
        let found = found.filter(|x| !x.stale)?;
        let env = s.envs.iter().position(|e| e.spec.id == found.env)?;
        s.envs[env].pins().then(|| PinTarget {
            env,
            tab: found.tab.clone(),
            pinned: found.pinned,
        })
    }

    /// The tab whose agent `agent.restart` restarts: [`Self::named_tab`], where its agent has a conversation to come back to.
    pub(super) fn restart_target(&self) -> Option<&str> {
        let tab = self.named_tab()?;
        let env = self.session.as_ref()?.env();
        let info = env.terminals.iter().find(|t| t.id.as_str() == tab)?;
        (env.restarts_agents() && can_restart(info)).then_some(tab)
    }

    /// Asks the core for it; it refuses one that works, waits or has company in its shell, and the user is asked.
    pub(super) fn restart_agent(&mut self) {
        let Some(tab) = self.restart_target().map(str::to_owned) else {
            return;
        };
        if let Some(s) = self.session.as_mut() {
            let env = s.selected;
            s.envs[env].restart_agent(&tab, false);
        }
    }

    /// Pins the tab, or takes its pin away.
    pub(super) fn pin_tab(&mut self, cx: &gpui::App) {
        if let Some(target) = self.pin_target(cx)
            && let Some(s) = self.session.as_mut()
        {
            s.envs[target.env].pin(&target.tab, !target.pinned);
        }
    }

    /// The terminal of [`Self::named_tab`]; a file's tab, and one whose terminal does not exist yet, have none.
    fn named_terminal(&self) -> Option<&TerminalInfo> {
        let tab = self.named_tab()?;
        let terminals = &self.session.as_ref()?.env().terminals;
        terminals.iter().find(|t| t.id.as_str() == tab)
    }

    /// Whether one of the actions of this file that name a tab can do something now.
    pub(super) fn tab_handles(&self, id: &str, cx: &gpui::App) -> bool {
        match id {
            TAB_CLOSE_OTHERS => self
                .beside(cx)
                .is_some_and(|beside| !beside.tabs.is_empty() || self.page_beside(&beside, cx).is_some()),
            TAB_RENAME | TAB_COPY_PATH => self.named_terminal().is_some(),
            TAB_TO_WORKTREE => self
                .named_terminal()
                .is_some_and(|t| !self.other_worktrees(t, cx).is_empty()),
            _ => false,
        }
    }

    pub(super) fn run_tab(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if id == TAB_CLOSE_OTHERS {
            if let Some(beside) = self.beside(cx)
                && let Some(s) = self.session.as_mut()
            {
                s.envs[s.selected].check_close_others(beside);
            }
            return;
        }
        let Some(tab) = self.named_terminal().cloned() else {
            return;
        };
        match id {
            TAB_COPY_PATH => self.copy_text(tab.cwd, cx),
            TAB_TO_WORKTREE => {
                let items = self.other_worktrees(&tab, cx);
                self.open_palette(Palette::open(Mode::Pick(tab_move::PICK), items), window, cx);
            }
            _ => {}
        }
    }

    /// `decide` on what the selected environment knows about closing tab `id`; `None` when it lists no such tab.
    pub(super) fn judge_close<R>(
        &self,
        id: &str,
        decide: impl FnOnce(&TabFacts<'_>) -> R,
        cx: &gpui::App,
    ) -> Option<R> {
        let one = std::slice::from_ref(&id);
        self.with_tab_facts(one, |facts| facts.first().map(decide), cx)
            .flatten()
    }

    /// `decide` on what the selected environment knows about closing the tabs `ids` it lists.
    pub(super) fn with_tab_facts<R>(
        &self,
        ids: &[impl AsRef<str>],
        decide: impl FnOnce(&[TabFacts<'_>]) -> R,
        cx: &gpui::App,
    ) -> Option<R> {
        let tree = self.projects.read(cx).tree();
        let s = self.session.as_ref()?;
        // The one the tab is in, which need not be the current one.
        let named = |info: &TerminalInfo| {
            let path = tab_worktree(&info.worktree, &info.cwd);
            let worktree = tree.worktrees().iter().find(|w| w.path.as_str() == path);
            worktree.map_or(s.env().spec.name.as_str(), |w| w.display_name())
        };
        let terminals = ids
            .iter()
            .filter_map(|id| s.env().terminals.iter().find(|t| t.id.as_str() == id.as_ref()));
        let facts = terminals.map(|info| TabFacts {
            id: info.id.as_str(),
            harness: tab_harness(info),
            status: tab_close_status(info),
            running: info.running,
            foreground_child: running_program(info, tab_harness(info)),
            worktree: named(info),
        });
        Some(decide(&facts.collect::<Vec<_>>()))
    }

    /// What `Close other tabs` is about now: [`Self::named_tab`], which stays, and the terminals of its worktree that close; not
    /// the pinned ones, which are to stay, nor those that only begin.
    fn beside(&self, cx: &gpui::App) -> Option<Beside> {
        let (kept, conn) = (self.named_tab()?, self.session.as_ref()?.env());
        let tree = self.projects.read(cx).tree();
        let path = match kept {
            PAGE => tree.selected().map(|w| w.path.as_str()),
            _ => self.named_terminal().map(|t| tab_worktree(&t.worktree, &t.cwd)),
        }?;
        // Without a project the strip has them all.
        let here = |t: &&TerminalInfo| tree.count().is_none() || tab_worktree(&t.worktree, &t.cwd) == path;
        let others = conn.terminals.iter().filter(here).filter(|t| !t.pinned);
        let ids = others.map(|t| t.id.as_str()).filter(|id| *id != kept);
        let worktree = tree.worktrees().iter().find(|w| w.path.as_str() == path);
        Some(Beside {
            kept: kept.to_owned(),
            worktree: worktree.map(|w| w.id.as_str().to_owned()),
            tabs: ids.map(str::to_owned).collect(),
        })
    }

    /// The worktree of `beside`, while a file's tab is open there that closes too.
    fn page_beside(&self, beside: &Beside, cx: &gpui::App) -> Option<Place> {
        let conn = self.session.as_ref()?.env();
        let place = Place {
            env: conn.spec.id.clone(),
            worktree: beside.worktree.clone().filter(|_| beside.kept != PAGE)?,
        };
        let hub = self.files.hub.read(cx);
        let open = if hub.place() == Some(&place) {
            hub.files().page().is_some()
        } else {
            conn.shows_files() && self.ui.files.tab_in(&place.env, &place.worktree).is_some()
        };
        open.then_some(place)
    }

    /// The rows of the worktrees `tab` can move to, those of its project first; none where its core cannot move it.
    fn other_worktrees(&self, tab: &TerminalInfo, cx: &gpui::App) -> Vec<PaletteItem> {
        let Some(env) = self.session.as_ref().map(|s| s.env()).filter(|env| env.moves_tabs()) else {
            return Vec::new();
        };
        let worktrees = tab_move::places(&env.listed_worktrees(), tab_worktree(&tab.worktree, &tab.cwd));
        let rows = jump::worktree_items(env.projects(), &worktrees, self.projects.read(cx).status());
        tab_move::items(tab.id.as_str(), rows)
    }

    /// A row of the list of worktrees was chosen; false for any other.
    pub(super) fn tab_move_pick(&mut self, key: &str) -> bool {
        let Some((tab, worktree)) = tab_move::of_row(key) else {
            return false;
        };
        self.send_tab(tab, worktree);
        true
    }

    /// Tab `tab` of the selected environment goes to `worktree`; the core's records show it there.
    pub(super) fn send_tab(&mut self, tab: &str, worktree: &str) {
        if let Some(s) = self.session.as_mut() {
            s.envs[s.selected].move_to_worktree(tab, worktree);
        }
    }

    /// The core said what runs in the tabs: those of `beside` that are still there and not pinned by now close, or one question
    /// about them opens. Nothing does when the one that was to stay is gone.
    pub(super) fn decide_close_others(&mut self, beside: &Beside, window: &mut Window, cx: &mut Context<Self>) {
        let Some(conn) = self.session.as_ref().map(|s| s.env()) else {
            return;
        };
        let find = |id: &str| conn.terminals.iter().find(|t| t.id.as_str() == id);
        if beside.kept != PAGE && find(&beside.kept).is_none() {
            return;
        }
        let left = |id: &&String| find(id.as_str()).is_some_and(|t| !t.pinned);
        let ids: Vec<&String> = beside.tabs.iter().filter(left).collect();
        let env = conn.spec.id.clone();
        match self.with_tab_facts(&ids, |facts| close_others(beside, facts), cx) {
            Some(TabClose::Now(action)) => self.perform(action, &env, window, cx),
            Some(TabClose::Confirm(dialog)) => self.open_dialog(dialog, window, cx),
            None => {}
        }
    }

    /// The tab that stays shows, unless the user is at another worktree, then the others close.
    pub(super) fn close_all_but(&mut self, all: Others, env: &str, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.projects.read(cx).tree().selected_id();
        let here = self.selected_env() == Some(env) && (all.worktree.is_none() || current == all.worktree.as_deref());
        if all.kept == PAGE {
            if here {
                self.show_files_page(true, window, cx);
            }
        } else {
            if here {
                self.select_tab(Some(all.kept), window, cx);
            }
            if let Some(worktree) = all.worktree {
                let env = env.to_owned();
                self.close_page_in(&Place { env, worktree }, window, cx);
            }
        }
        let mut envs = self.session.iter_mut().flat_map(|s| &mut s.envs);
        if let Some(conn) = envs.find(|conn| conn.spec.id == env) {
            for (id, force) in &all.close {
                if *force {
                    conn.close_terminal(id);
                } else {
                    conn.try_close(id);
                }
            }
        }
        self.refresh_tabs(window, cx);
    }

    /// `tab.next` / `tab.prev` along the strip, wrapping; the tab of a file is one of them.
    pub(super) fn cycle_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.strip_tabs(cx);
        if tabs.is_empty() {
            return;
        }
        let at = tabs.iter().position(|tab| tab.active).unwrap_or(0);
        let step = if forward { 1 } else { tabs.len() - 1 };
        let next = &tabs[(at + step) % tabs.len()];
        if next.page.is_some() {
            self.show_files_page(true, window, cx);
            return;
        }
        self.select_tab(Some(next.id.clone()), window, cx);
        self.refresh_tabs(window, cx);
    }
}
