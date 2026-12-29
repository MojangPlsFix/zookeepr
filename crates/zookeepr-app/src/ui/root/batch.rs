//! What the cores send, applied batch by batch. The lists an environment's records change are rebuilt once per batch,
//! however many events it holds, and the window is drawn again only for what it shows: a view that shows a change asks
//! for its own redraw, and the root for the little it draws of the lists itself ([`Drawn`]).

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use gpui::{Context, Window};

use super::search::searchable;
use super::{Incoming, RootView, Session, Update};
use crate::conn::env::EnvConn;
use crate::vm::held_note;
use crate::vm::resume::{self, Bar};
use crate::vm::terminal_input::DrainTurn;
use crate::vm::trust;

/// Output of a server that its mirrors have not parsed yet, in bytes, past which no more of it is taken. A core keeps to
/// 1 MiB for each terminal beside its paints; one that does not has the rest of it wait in its own link.
const BEHIND: usize = 32 << 20;

/// A batch as it is worked through. The native core's and the distros' items all have their turn in it. A server's are
/// taken while the turn lasts and its output is parsed; the rest waits for the next one, after input and painting, so a
/// server cannot make the window stand still. Its first item always has its turn.
pub(super) struct Batch {
    items: std::iter::Enumerate<std::vec::IntoIter<Incoming>>,
    turn: DrainTurn,
    /// The servers that had an item in this turn.
    begun: BTreeSet<usize>,
    /// Those whose turn is over.
    stopped: BTreeSet<usize>,
    held: Vec<(usize, Incoming)>,
    /// What an item changed in another environment, to be applied next.
    others: Vec<(usize, Vec<Update>)>,
}

impl Batch {
    pub(super) fn new(items: Vec<Incoming>) -> Batch {
        Batch {
            items: items.into_iter().enumerate(),
            turn: DrainTurn::start(Instant::now()),
            begun: BTreeSet::new(),
            stopped: BTreeSet::new(),
            held: Vec::new(),
            others: Vec::new(),
        }
    }

    /// The next item and what it changes in `s` at `now` (the session's clock and the wall's, in ms); at the end the rest
    /// goes back.
    pub(super) fn next(
        &mut self,
        s: &mut Session,
        now: (u64, u64),
        changes: &mut Changes,
    ) -> Option<(usize, Vec<Update>)> {
        if let Some(other) = self.others.pop() {
            return Some(other);
        }
        for (at, incoming) in self.items.by_ref() {
            let env = incoming.env;
            let Some(conn) = s.envs.get(env) else { continue };
            if trust::is_server(&conn.spec.id) {
                let behind = env == s.selected && s.mirrors.waiting() >= BEHIND;
                let over = self.begun.contains(&env) && !self.turn.more(Instant::now());
                // In order: nothing of it overtakes what was held.
                if behind || over || self.stopped.contains(&env) {
                    self.stopped.insert(env);
                    self.held.push((at, incoming));
                    continue;
                }
                self.begun.insert(env);
            }
            let mut updates = receive(s, incoming, now, changes);
            if updates.contains(&Update::Phase) {
                self.part(s, env, now.0, &mut updates);
            }
            return Some((env, updates));
        }
        if !self.held.is_empty() {
            s.inbox.give_back(std::mem::take(&mut self.held));
        }
        None
    }

    /// Environment `env` may have been welcomed by a core that another one has or had. This computer's own keeps it, and of
    /// two servers the one that is connected to it; the other lists nothing of it.
    fn part(&mut self, s: &mut Session, env: usize, now: u64, updates: &mut Vec<Update>) {
        let Some(conn) = s.envs.get(env) else { return };
        let named = |conn: &EnvConn| (conn.spec.id.clone(), conn.spec.name.clone());
        let twins = s.envs.iter();
        let twins = twins.filter(|other| other.index != env && conn.leads_to_core_of(other));
        let twins: Vec<&EnvConn> = twins.collect();
        let has = twins.iter().find(|twin| twin.welcome.is_some());
        if trust::is_server(&conn.spec.id)
            && let Some((id, name)) = has.map(|twin| named(twin))
        {
            *updates = s.envs[env].yield_to(id, name, now);
            return;
        }
        let servers = twins.iter().filter(|twin| trust::is_server(&twin.spec.id));
        let servers: Vec<usize> = servers.map(|twin| twin.index).collect();
        let (id, name) = named(conn);
        for at in servers {
            // One that knows already.
            if s.envs[at].twin().is_none_or(|(of, _)| of != id) {
                self.others
                    .push((at, s.envs[at].yield_to(id.clone(), name.clone(), now)));
            }
        }
    }
}

/// What `incoming` changes. A terminal's id belongs to one environment: a server's is not listed while another one has it,
/// and leaves its list when the native core or a distro lists it.
fn receive(s: &mut Session, incoming: Incoming, (now, unix_ms): (u64, u64), changes: &mut Changes) -> Vec<Update> {
    let Incoming { env, link, item } = incoming;
    let selected = env == s.selected;
    let (before, rest) = s.envs.split_at_mut(env);
    let Some((conn, after)) = rest.split_first_mut() else {
        return Vec::new();
    };
    let server = trust::is_server(&conn.spec.id);
    let mut updates = conn.receive(link, item, now, unix_ms, |id| {
        let mut others = before.iter().chain(after.iter());
        others.any(|other| other.terminals.iter().any(|t| t.id.as_str() == id))
    });
    if server {
        // They fill what is open in the window, which is another environment's.
        if !selected {
            let fills = |update: &Update| {
                matches!(
                    update,
                    Update::Completed { .. } | Update::ClonePlanned { .. } | Update::BranchesFailed { .. }
                )
            };
            updates.retain(|update| !fills(update));
        }
    } else if updates.iter().any(|update| matches!(update, Update::Terminals)) {
        let others = before.iter_mut().chain(after.iter_mut());
        for other in others.filter(|other| trust::is_server(&other.spec.id)) {
            if other.disown(|id| conn.terminals.iter().any(|t| t.id.as_str() == id)) {
                changes.note(other.index, Update::Terminals);
            }
        }
    }
    updates
}

/// Which of an environment's lists changed.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ListChange {
    pub(super) terminals: bool,
    /// Its core listed projects or worktrees.
    pub(super) projects: bool,
}

/// What updates applied one after another leave for their end.
#[derive(Default)]
pub(super) struct Changes {
    /// The changed lists by environment (index into the session's).
    lists: BTreeMap<usize, ListChange>,
    /// A paste target may have changed: every update but output can bring that.
    targets: bool,
}

impl Changes {
    /// Notes a change of `env`'s lists, or gives any other update back.
    pub(super) fn note(&mut self, env: usize, update: Update) -> Option<Update> {
        match update {
            Update::Terminals => self.lists.entry(env).or_default().terminals = true,
            Update::Projects => self.lists.entry(env).or_default().projects = true,
            update => return Some(update),
        }
        self.targets = true;
        None
    }

    pub(super) fn take_lists(&mut self) -> BTreeMap<usize, ListChange> {
        std::mem::take(&mut self.lists)
    }
}

/// What the root itself draws of the environments' lists.
#[derive(Default, PartialEq)]
pub(super) struct Drawn {
    /// The visible tab's bar.
    bar: Option<Bar>,
    /// The messages that wait for a line of the user's.
    held: Option<held_note::Note>,
    /// The panel has its search row.
    searchable: bool,
}

impl Drawn {
    pub(super) fn of(s: &Session, cx: &gpui::App) -> Drawn {
        let visible = s.active.as_deref();
        let visible = visible.and_then(|id| s.env().terminals.iter().find(|t| t.id.as_str() == id));
        Drawn {
            bar: visible.and_then(resume::bar),
            held: super::held_note::note(s, s.active.as_deref()),
            searchable: searchable(s, cx),
        }
    }
}

/// Whether everything that shows `update` asks for its own redraw; the root is drawn again after any other.
fn redraws_itself(update: &Update) -> bool {
    matches!(
        update,
        Update::Attached { .. }
            | Update::Closed { .. }
            | Update::Output(_)
            | Update::Usage
            | Update::Files { .. }
            | Update::Comments(_)
            | Update::Errors(_)
            | Update::ErrorsCleared
            | Update::Clipboard(_)
            | Update::Notify(_)
            | Update::Attention(_)
            | Update::CommandEnded(_)
    )
}

impl RootView {
    pub(super) fn on_batch(&mut self, batch: Vec<Incoming>, window: &mut Window, cx: &mut Context<Self>) {
        let now = (self.now_ms(cx), self.clock.unix_ms());
        let mut changes = Changes::default();
        let mut batch = Batch::new(batch);
        loop {
            let Some(s) = self.session.as_mut() else { return };
            let Some((env, updates)) = batch.next(s, now, &mut changes) else {
                break;
            };
            self.apply_updates(env, updates, &mut changes, window, cx);
        }
        self.settle(changes, window, cx);
        self.flush_deferred_toasts(window.is_window_active(), cx);
        self.withdraw_toasts(false, cx);
        self.settle_questions(cx);
        self.settle_app_asks(cx);
        self.sync_files(window, cx);
        self.open_waiting(window, cx);
        // Last, so the one frame that follows shows the output with everything else the batch brought.
        if let Some(s) = &self.session {
            s.mirrors.feed(cx);
        }
    }

    /// Applies `updates` of environment `env` in order. Changes of the lists are left in `changes` until an update that
    /// may read what shows them, or [`RootView::settle`].
    pub(super) fn apply_updates(
        &mut self,
        env: usize,
        updates: Vec<Update>,
        changes: &mut Changes,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for update in updates {
            match changes.note(env, update) {
                None => {}
                Some(update @ (Update::Stream { .. } | Update::StatusDue(_))) => {
                    self.apply(env, update, Some(&mut *window), cx)
                }
                Some(update) => {
                    self.show_lists(changes, window, cx);
                    if !redraws_itself(&update) {
                        cx.notify();
                    }
                    self.apply(env, update, Some(&mut *window), cx);
                    changes.targets = true;
                }
            }
        }
    }

    /// The end of a run of updates: what `changes` holds shows.
    pub(super) fn settle(&mut self, mut changes: Changes, window: &mut Window, cx: &mut Context<Self>) {
        self.show_lists(&mut changes, window, cx);
        if changes.targets {
            self.refresh_paste_targets();
        }
    }

    /// The changed lists show: the panel, the rail, the title and, of the selected environment, the tree and the tabs.
    pub(super) fn show_lists(&mut self, changes: &mut Changes, window: &mut Window, cx: &mut Context<Self>) {
        let lists = changes.take_lists();
        if lists.is_empty() {
            return;
        }
        for (env, change) in lists {
            self.lists_changed(env, change, cx);
            if change.projects {
                self.prune_files(env, cx);
            }
            if change.terminals {
                self.reread_versions(env, cx);
                self.refresh_title(window, cx);
            }
            if self.session.as_ref().is_some_and(|s| s.selected == env) {
                if change.projects {
                    self.feed_tree(env, cx);
                }
                self.refresh_tabs(window, cx);
                self.dismiss_moot_dialog(window, cx);
                self.finish_jump(env, window, cx);
            }
        }
        if self.session.as_ref().is_some_and(|s| Drawn::of(s, cx) != self.drawn) {
            cx.notify();
        }
    }
}
