//! The menu of a tab, opened on it in the strip or on its row in the panel, and the pin that puts it into the panel's
//! Pinned section (AC-PANEL-59, AC-TABS-34). The palette lists the same actions for the tab in front.

use gpui::{Context, Window};

use super::agents::AGENT_MARK_UNREAD;
use super::{RootView, TAB_CLOSE, TAB_RENAME};
use crate::ui::actions;
use crate::vm::palette::{Mode, Palette};
use crate::vm::resume::can_restart;

/// `tab.pin`, named `Unpin tab` where it is pinned.
pub(super) const TAB_PIN: &str = "tab.pin";

/// `agent.restart`: the agent of the tab ends and comes back in its conversation.
pub(super) const AGENT_RESTART: &str = "agent.restart";

/// The menu's rows, in the registry's order.
const MENU: [&str; 5] = [TAB_CLOSE, TAB_RENAME, TAB_PIN, AGENT_MARK_UNREAD, AGENT_RESTART];

/// The tab `tab.pin` acts on.
pub(super) struct PinTarget {
    /// Index of its environment.
    env: usize,
    tab: String,
    pub(super) pinned: bool,
}

impl RootView {
    /// The menu of tab `tab` of environment `env`: the palette of what can be done with it now.
    pub(super) fn open_tab_menu(&mut self, env: &str, tab: &str, window: &mut Window, cx: &mut Context<Self>) {
        let of = Some((env.to_owned(), tab.to_owned()));
        let before = std::mem::replace(&mut self.menu_tab, of.clone());
        let mut items = actions::listed_items(&MENU, &self.keymap, &|action| self.handles(action, cx));
        self.name_switches(&mut items, cx);
        self.menu_tab = before;
        if !items.is_empty() {
            self.open_palette(Palette::open(Mode::Commands, items), window, cx);
            self.menu_tab = of;
        }
    }

    /// The tab an action names: the one whose menu it was chosen in, else the one in front. Of the selected environment.
    pub(super) fn named_tab(&self) -> Option<&str> {
        match &self.menu_tab {
            Some((_, tab)) => self.menu_tab_here().then_some(tab.as_str()),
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

    /// The tab a pin is for: [`Self::row_tab`], else the one in front, where its connected core keeps pins.
    pub(super) fn pin_target(&self, cx: &gpui::App) -> Option<PinTarget> {
        let s = self.session.as_ref()?;
        let sessions = self.lists.model.read(cx).sessions();
        let found = match self.row_tab() {
            Some(tab) => sessions.iter().find(|x| x.tab == tab),
            None => {
                let (env, tab) = (self.selected_env()?, self.active_tab()?);
                sessions.iter().find(|x| x.env == env && x.tab == tab)
            }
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
}
