//! Tabs opened before their terminal exists (`tab.new`, quick launch, Start fresh), bound to their request.

use zookeepr_proto::model::Style;

use super::Harness;
use crate::vm::closed_tabs;
use crate::vm::notice::Notice;
use crate::vm::remove::spawn_failed;

/// Prefix of a pending tab's id; daemon terminal ids (`t_…`) never start with it.
pub const PENDING_PREFIX: &str = "pending:";

/// One tab whose `terminal.new` is in flight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingTab {
    /// Its tab and mirror id until the terminal exists.
    pub key: String,
    /// The tab that was visible before it opened, shown again when the terminal is not created.
    pub previous: Option<String>,
    /// The tab it stands behind: the one that was visible, or another pending one's key until that has its terminal. `None`:
    /// behind them all.
    pub beside: Option<String>,
    /// Opened by `agent.spawn` rather than `terminal.new`: a refusal is shown in the notice bar.
    pub agent: bool,
    /// A closed tab opened again: it may belong to another worktree, which is shown once it exists.
    pub reopen: bool,
    /// The failed tab a Start fresh spawn replaces: closed once the spawn is answered ok.
    pub replaces: Option<String>,
    /// The worktree it was opened in: its strip alone has it.
    pub worktree: Option<String>,
    /// It is the one that shows of its worktree, also while another worktree or environment does.
    pub front: bool,
    /// The look its terminal is started with.
    pub style: Style,
    /// The program that starts in it, and what the user calls that where it is one of his own.
    pub harness: Harness,
    pub name: Option<String>,
    pub(super) env: usize,
    pub(super) request: u64,
}

impl PendingTab {
    /// What its tab says until its program gives it a title.
    pub fn title(&self) -> &str {
        self.name.as_deref().unwrap_or(self.harness.name())
    }

    /// Its terminal will not exist: why.
    pub fn refused(&self, message: &str) -> Notice {
        if self.reopen {
            closed_tabs::refused(message)
        } else {
            spawn_failed(self.agent, message)
        }
    }
}

/// Tabs opened before their terminal exists (`tab.new`, `+`, Restart): selected and focused at once, so keys
/// typed right after the chord wait in the new tab (and go out after its first paint) instead of reaching the
/// previous tab's program. Each is bound to its `terminal.new` request in environment `env`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PendingTabs {
    tabs: Vec<PendingTab>,
    /// The requests whose tabs the user closed: what still comes of them is closed too.
    closed: Vec<(usize, u64)>,
}

impl PendingTabs {
    /// A pending tab for `request` in `place`, an environment and a worktree of it, opened while `previous` was visible;
    /// returns its key.
    pub fn open(&mut self, place: (usize, Option<String>), request: u64, previous: Option<String>) -> String {
        self.push(place, request, previous, None)
    }

    /// The tab opened last looks as `style` says and has this name.
    pub fn dress(&mut self, style: Style, name: Option<String>) {
        if let Some(pending) = self.tabs.last_mut() {
            pending.style = style;
            pending.name = name;
        }
    }

    /// As [`Self::open`] for a `terminal.reopen` `request`.
    pub fn open_reopen(&mut self, place: (usize, Option<String>), request: u64, previous: Option<String>) -> String {
        let key = self.open(place, request, previous);
        if let Some(pending) = self.tabs.last_mut() {
            pending.reopen = true;
            pending.beside = None;
        }
        key
    }

    /// As [`Self::open`] for an `agent.spawn` `request` of `harness`, which replaces the failed tab `replaces` when given.
    pub fn open_agent(
        &mut self,
        place: (usize, Option<String>),
        request: u64,
        previous: Option<String>,
        (harness, replaces): (Harness, Option<String>),
    ) -> String {
        self.push(place, request, previous, Some((harness, replaces)))
    }

    fn push(
        &mut self,
        (env, worktree): (usize, Option<String>),
        request: u64,
        previous: Option<String>,
        agent: Option<(Harness, Option<String>)>,
    ) -> String {
        let is_agent = agent.is_some();
        let (harness, replaces) = agent.unwrap_or((Harness::Shell, None));
        let key = format!("{PENDING_PREFIX}{env}:{request}");
        self.tabs.push(PendingTab {
            key: key.clone(),
            beside: previous.clone(),
            previous,
            agent: is_agent,
            reopen: false,
            replaces,
            worktree,
            front: false,
            style: Style::default(),
            harness,
            name: None,
            env,
            request,
        });
        key
    }

    /// Whether `id` is a pending tab's key.
    pub fn contains(&self, id: &str) -> bool {
        self.tabs.iter().any(|p| p.key == id)
    }

    /// The pending tabs of environment `env`, oldest first.
    pub fn of_env(&self, env: usize) -> impl Iterator<Item = &PendingTab> {
        self.tabs.iter().filter(move |p| p.env == env)
    }

    /// Those of `worktree` of environment `env`, oldest first. Before the worktrees are known they are of any.
    pub fn of_worktree(&self, env: usize, worktree: Option<&str>) -> impl Iterator<Item = &PendingTab> {
        self.of_env(env).filter(move |p| is_in(p, worktree))
    }

    /// Tab `id` shows in `worktree` of environment `env`.
    pub fn shown(&mut self, env: usize, worktree: Option<&str>, id: Option<&str>) {
        for tab in self.tabs.iter_mut().filter(|p| p.env == env && is_in(p, worktree)) {
            tab.front = id == Some(tab.key.as_str());
        }
    }

    /// `request` of `env` was answered (created or refused): its pending tab is over.
    pub fn take(&mut self, env: usize, request: u64) -> Option<PendingTab> {
        let at = self.tabs.iter().position(|p| p.env == env && p.request == request)?;
        Some(self.tabs.remove(at))
    }

    /// The user closed the pending tab `key`: it is over, and what comes of its request is not wanted any more
    /// ([`Self::was_closed`]).
    pub fn close(&mut self, key: &str) -> Option<PendingTab> {
        let at = self.tabs.iter().position(|p| p.key == key)?;
        let tab = self.tabs.remove(at);
        self.closed.push((tab.env, tab.request));
        Some(tab)
    }

    /// `request` of `env` was answered: whether the user had closed its tab before.
    pub fn was_closed(&mut self, env: usize, request: u64) -> bool {
        let at = self.closed.iter().position(|closed| *closed == (env, request));
        at.map(|at| self.closed.remove(at)).is_some()
    }

    /// The pending tab `key` became `terminal`: what stood behind it stands behind that. Returns the terminal the tab
    /// `beside` stands behind, past those that have none yet.
    pub fn became(&mut self, key: &str, terminal: &str, beside: Option<String>) -> Option<String> {
        for pending in &mut self.tabs {
            for tab in [&mut pending.beside, &mut pending.previous].into_iter().flatten() {
                if tab == key {
                    *tab = terminal.to_owned();
                }
            }
        }
        let mut beside = beside?;
        while let Some(pending) = self.tabs.iter().find(|p| p.key == beside) {
            beside = pending.beside.clone()?;
        }
        Some(beside)
    }

    /// The link of `env` ended: no answer comes for its requests, so its pending tabs are over.
    pub fn take_env(&mut self, env: usize) -> Vec<PendingTab> {
        let (over, keep) = std::mem::take(&mut self.tabs).into_iter().partition(|p| p.env == env);
        self.tabs = keep;
        self.closed.retain(|(of, _)| *of != env);
        over
    }

    /// Every pending tab is over (the window that showed them closed); what the user closed before stays closed.
    pub fn clear(&mut self) {
        self.tabs.clear();
    }
}

fn is_in(tab: &PendingTab, worktree: Option<&str>) -> bool {
    tab.worktree
        .as_deref()
        .zip(worktree)
        .is_none_or(|(of, here)| of == here)
}

#[cfg(test)]
#[path = "pending_tests.rs"]
mod tests;
