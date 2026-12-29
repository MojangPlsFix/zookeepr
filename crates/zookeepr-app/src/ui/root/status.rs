//! Agent status wiring (M3.U3, M3.U4, M3.U10): the daemon's `status` records reach the tab strip, the tree, the
//! rail badges and the close decision; working glyphs turn while the window is shown and motion is allowed.

use std::collections::BTreeMap;
use std::time::Duration;

use gpui::{AppContext as _, Context, Window};
use zookeepr_proto::msg::TerminalInfo;

use super::RootView;
use super::batch::Changes;
use crate::conn::env::EnvConn;
use crate::ui::status::Spinner;
use crate::vm::command_sign::CommandSign;
use crate::vm::projects::tab_worktree;
use crate::vm::resume;
use crate::vm::status::{self as status_vm, TreeStatus};
use crate::vm::tabs::{Harness, TabStatus};
use crate::vm::trust;

/// A count over an environment's terminal glyphs (`status_vm::blocked_count`, `status_vm::done_count`).
type Statuses = fn(&mut dyn Iterator<Item = Option<TabStatus>>) -> u32;

/// What the glyph of terminal `t` of `conn` shows.
pub(super) fn tab_status(conn: &EnvConn, t: &TerminalInfo) -> Option<TabStatus> {
    let status = status_vm::shown(t.status.as_ref(), resume::resuming(t.state.as_ref()));
    trust::marked(status, conn.is_marked(t.id.as_str()))
}

/// The status a close of the terminal is decided by ([`status_vm::close_status`]).
pub(super) fn tab_close_status(t: &TerminalInfo) -> Option<TabStatus> {
    status_vm::close_status(t.status.as_ref(), resume::resuming(t.state.as_ref()))
}

/// The harness a terminal runs (its icon and name); a shell without one.
pub(super) fn tab_harness(t: &TerminalInfo) -> Harness {
    let reported = t.status.as_ref().and_then(|s| s.status.harness.as_deref());
    status_vm::harness_of(t.harness.as_deref(), reported).unwrap_or(Harness::Shell)
}

/// The agent's status message.
pub(super) fn tab_msg(t: &TerminalInfo) -> Option<String> {
    t.status.as_ref().and_then(|s| s.status.msg.clone())
}

/// How the command of the tab goes ([`CommandSign::of`]); nothing where what is known is old.
pub(super) fn tab_command(conn: &EnvConn, t: &TerminalInfo) -> Option<CommandSign> {
    CommandSign::of(t).filter(|_| conn.terminals_live())
}

/// The timers that show held statuses (AC-STAT-13): one per environment, armed at its earliest due time.
#[derive(Default)]
pub(super) struct Releases(BTreeMap<usize, (u64, gpui::Task<()>)>);

impl RootView {
    /// `Update::StatusDue(due)` of environment `env`: shows what is held then. The timer belongs to the root, not
    /// to a window: an armed timer is what later holds wait for, so it fires even when the window closed meanwhile
    /// or cannot be updated at that moment, and the held statuses show headless then.
    pub(super) fn arm_status_release(&mut self, env: usize, due: u64, cx: &mut Context<Self>) {
        if self.releases.0.get(&env).is_some_and(|(at, _)| *at <= due) {
            return;
        }
        let wait = Duration::from_millis(due.saturating_sub(self.now_ms(cx)));
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            crate::ui::press::released(cx).await;
            // The root may be gone; nothing is left to show then.
            let Ok(window) = this.read_with(cx, |root, _| root.window) else {
                return;
            };
            if let Some(handle) = window
                && cx
                    .update_window(handle, |_, window, cx| {
                        this.update(cx, |this, cx| this.release_statuses(env, window, cx))
                    })
                    .is_ok()
            {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.releases.0.remove(&env);
                this.release_held_statuses(env, cx);
            });
        });
        self.releases.0.insert(env, (due, task));
    }

    /// Terminal `terminal` printed something: its tab in the strip is marked, unless the user looks at it.
    pub(super) fn tab_output(&mut self, terminal: &str, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else { return };
        let marked = s.unseen.output(terminal, window.is_none(), now);
        let listed = s.strip.tabs.iter().any(|tab| tab.id == terminal);
        if marked
            && listed
            && let Some(window) = window
        {
            self.refresh_tabs(window, cx);
        }
    }

    fn release_statuses(&mut self, env: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.releases.0.remove(&env);
        let now = self.now_ms(cx);
        let Some(conn) = self.session.as_mut().and_then(|s| s.envs.get_mut(env)) else {
            return;
        };
        let updates = conn.release_statuses(now);
        let next = conn.next_status_due();
        let mut changes = Changes::default();
        self.apply_updates(env, updates, &mut changes, window, cx);
        self.settle(changes, window, cx);
        if let Some(due) = next {
            self.arm_status_release(env, due, cx);
        }
    }

    /// Blocked agents per connected environment id, for the rail badges (AC-RAIL-07); a disconnected or stopped one, or
    /// one that has not listed its terminals yet, shows none, so the title is their sum.
    pub(super) fn blocked_per_env(&self) -> BTreeMap<String, u32> {
        self.count_per_env(|statuses| status_vm::blocked_count(statuses))
    }

    /// Done agents not seen yet per connected environment id, for the rail's done dots (AC-RAIL-07).
    pub(super) fn done_per_env(&self) -> BTreeMap<String, u32> {
        self.count_per_env(|statuses| status_vm::done_count(statuses))
    }

    fn count_per_env(&self, count: Statuses) -> BTreeMap<String, u32> {
        let Some(s) = self.session.as_ref() else {
            return BTreeMap::new();
        };
        s.envs
            .iter()
            .map(|e| {
                (
                    e.spec.id.clone(),
                    status_vm::badge_count(
                        e.terminals_live(),
                        count(&mut e.terminals.iter().map(|t| tab_status(e, t))),
                    ),
                )
            })
            .filter(|(_, n)| *n > 0)
            .collect()
    }

    /// Blocked agents across the connected environments: the window title's count (AC-TRAY-23).
    pub(super) fn title_count(&self) -> u32 {
        self.session.as_ref().map_or(0, |s| {
            status_vm::title_count(s.envs.iter().map(|e| {
                (
                    e.terminals_live(),
                    status_vm::blocked_count(e.terminals.iter().map(|t| tab_status(e, t))),
                )
            }))
        })
    }

    /// The OS window's title follows the selected environment's connection and the blocked count, and so does its button.
    pub(super) fn refresh_title(&mut self, window: &mut Window, cx: &gpui::App) {
        let title = self.title(cx);
        if title != self.os_title
            && let Some(title) = title
        {
            window.set_window_title(&title);
            self.os_title = Some(title);
        }
        self.refresh_taskbar(Some(window), cx);
    }

    /// The tree's worktree glyphs and collapsed-project counts from the selected environment's tabs.
    pub(super) fn feed_tree_status(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else { return };
        let conn = s.env();
        let status = {
            let tree = self.projects.read(cx).tree();
            TreeStatus::new(
                tree.worktrees(),
                conn.terminals.iter().map(|t| {
                    let msg = t.status.as_ref().and_then(|v| v.status.msg.as_deref());
                    (tab_worktree(&t.worktree, &t.cwd), tab_status(conn, t), msg)
                }),
            )
        };
        self.projects.update(cx, |p, cx| p.set_status(status, cx));
    }

    /// Whether working glyphs turn (AC-STAT-05/07, AC-PERF-02/04): while the window is shown and motion is allowed,
    /// focused or not. Called on each frame and visibility change; a change redraws the window, so every glyph (strip,
    /// tree, Agents, Attention, palette) is painted turning or still. A turning glyph needs no timer and no redraw:
    /// the window moves its sprite before each present.
    pub(super) fn sync_spinner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reduced = crate::ui::motion::reduced(cx);
        let shown = self.window.is_some() && window.is_visible();
        let turning = status_vm::spinner_turns(shown, reduced);
        if Spinner::turning(cx) != turning {
            cx.set_global(Spinner { turning });
            window.refresh();
        }
    }
}
