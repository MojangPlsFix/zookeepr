//! Agent status wiring (M3.U3, M3.U4, M3.U10): the daemon's `status` records reach the tab strip, the tree, the
//! rail badges and the close decision; the spinner timer runs only while a working glyph is on screen.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use gpui::{AppContext as _, Context, Window};
use zookeepr_proto::msg::TerminalInfo;

use super::RootView;
use crate::ui::status::Spinner;
use crate::ui::window::AppConfig;
use crate::vm::conn_state::Phase;
use crate::vm::projects::tab_worktree;
use crate::vm::resume;
use crate::vm::status::{self as status_vm, Motion, TreeStatus};
use crate::vm::tabs::{Harness, TabStatus};

/// What a terminal's glyph shows.
pub(super) fn tab_status(t: &TerminalInfo) -> Option<TabStatus> {
    status_vm::shown(t.status.as_ref(), resume::resuming(t.state.as_ref()))
}

/// The harness a terminal runs (its icon and name); a shell without one.
pub(super) fn tab_harness(t: &TerminalInfo) -> Harness {
    let app = t.status.as_ref().and_then(|s| s.status.app.as_deref());
    status_vm::harness_of(t.harness.as_deref(), app).unwrap_or(Harness::Shell)
}

/// The agent's status message.
pub(super) fn tab_msg(t: &TerminalInfo) -> Option<String> {
    t.status.as_ref().and_then(|s| s.status.msg.clone())
}

/// The timers that show held statuses (AC-STAT-13): one per environment, armed at its earliest due time.
#[derive(Default)]
pub(super) struct Releases(BTreeMap<usize, (u64, gpui::Task<()>)>);

/// The spinner's state: the timer while it runs, and the zero its steps count from.
#[derive(Default)]
pub(super) struct SpinnerState {
    zero: Option<Instant>,
    timer: Option<gpui::Task<()>>,
}

impl SpinnerState {
    /// Cancels the timer (the window went away).
    pub(super) fn stop(&mut self) {
        self.timer = None;
    }
}

impl RootView {
    /// `Update::StatusDue(due)` of environment `env`: shows what is held then.
    pub(super) fn arm_status_release(&mut self, env: usize, due: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.releases.0.get(&env).is_some_and(|(at, _)| *at <= due) {
            return;
        }
        let wait = Duration::from_millis(due.saturating_sub(self.now_ms(cx)));
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            // The root may be gone; nothing is left to show then.
            let _ = this.update_in(cx, |this, window, cx| this.release_statuses(env, window, cx));
        });
        self.releases.0.insert(env, (due, task));
    }

    fn release_statuses(&mut self, env: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.releases.0.remove(&env);
        let now = self.now_ms(cx);
        let Some(conn) = self.session.as_mut().and_then(|s| s.envs.get_mut(env)) else {
            return;
        };
        let updates = conn.release_statuses(now);
        let next = conn.next_status_due();
        for update in updates {
            self.apply(env, update, window, cx);
        }
        if let Some(due) = next {
            self.arm_status_release(env, due, window, cx);
        }
        cx.notify();
    }

    /// Blocked agents per connected environment id, for the rail badges (AC-RAIL-07); a disconnected or stopped
    /// one shows none, so the title is their sum.
    pub(super) fn blocked_per_env(&self) -> BTreeMap<String, u32> {
        let Some(s) = self.session.as_ref() else {
            return BTreeMap::new();
        };
        s.envs
            .iter()
            .map(|e| {
                (
                    e.spec.id.clone(),
                    status_vm::badge_count(
                        e.state.phase() == Phase::Connected,
                        status_vm::blocked_count(e.terminals.iter().map(tab_status)),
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
                    e.state.phase() == Phase::Connected,
                    status_vm::blocked_count(e.terminals.iter().map(tab_status)),
                )
            }))
        })
    }

    /// The OS window's title follows the selected environment's connection and the blocked count.
    pub(super) fn refresh_title(&self, window: &mut Window) {
        if let Some(s) = self.session.as_ref() {
            window.set_window_title(&s.env().state.title(self.title_count()));
        }
    }

    /// The tree's worktree glyphs and collapsed-project counts from the selected environment's tabs.
    pub(super) fn feed_tree_status(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else { return };
        let terminals = &s.env().terminals;
        let status = {
            let tree = self.projects.read(cx).tree();
            TreeStatus::new(
                tree.worktrees(),
                terminals.iter().map(|t| {
                    let msg = t.status.as_ref().and_then(|v| v.status.msg.as_deref());
                    (tab_worktree(&t.worktree, &t.cwd), tab_status(t), msg)
                }),
            )
        };
        self.projects.update(cx, |p, cx| p.set_status(status, cx));
    }

    /// Arms or cancels the spinner timer (AC-STAT-05/07, AC-PERF-02/03/04). Only the timer steps the working glyph
    /// and every step redraws the window, wherever the glyph is drawn (strip, tree, Agents, Attention, palette). A
    /// frame drawn for anything else never moves it: not one at a step boundary before the timer's task has run (two
    /// steps for one, AC-STAT-06), and not the output and input frames of a window whose timer is off (unfocused),
    /// where the glyph holds its pose instead of jumping to the clock's step at each redraw. Starting the timer shows
    /// the clock's step; reduced motion shows the static pose.
    pub(super) fn sync_spinner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let config = cx
            .try_global::<AppConfig>()
            .is_some_and(|c| c.config().ui.reduce_motion);
        let reduced = status_vm::reduce_motion(cx.reduce_motion(), config);
        let working_visible = self.session.as_ref().is_some_and(|s| {
            let strip = s
                .tabs
                .read(cx)
                .model()
                .tabs()
                .iter()
                .any(|t| t.status == Some(TabStatus::Working));
            // The panel's Agents list shows every agent of every environment.
            let panel = self.ui.panel.visible
                && s.envs
                    .iter()
                    .flat_map(|e| &e.terminals)
                    .any(|t| tab_status(t) == Some(TabStatus::Working));
            strip || panel
        });
        let motion = Motion {
            shown: self.window.is_some() && window.is_visible(),
            focused: window.is_window_active(),
            reduced,
            working_visible,
        };
        let now = cx.background_executor().now();
        let zero = *self.spinner.zero.get_or_insert(now);
        let running = self.spinner.timer.is_some();
        let (runs, pose) = status_vm::spinner_sync(motion, running, elapsed_ms(zero, now));
        if let Some(deg) = pose {
            set_pose(deg, window, cx);
        }
        if !runs {
            self.spinner.timer = None;
        }
        if !runs || running {
            return;
        }
        let executor = cx.background_executor().clone();
        let handle = window.window_handle();
        // Ends with the window (closed to the tray) even before the root hears of it.
        self.spinner.timer = Some(cx.spawn(async move |_, cx| {
            loop {
                let wait = status_vm::next_step_in(elapsed_ms(zero, executor.now()));
                executor.timer(Duration::from_millis(wait)).await;
                let deg = status_vm::spinner_deg(elapsed_ms(zero, executor.now()));
                if cx
                    .update_window(handle, |_, window, cx| set_pose(deg, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }
}

/// Shows the working glyph at `deg`, redrawing the window when it turned (a no-op inside a frame being drawn, which
/// reads the new pose as it goes).
fn set_pose(deg: f32, window: &mut Window, cx: &mut gpui::App) {
    if Spinner::get(cx) != deg {
        cx.set_global(Spinner { deg });
        window.refresh();
    }
}

fn elapsed_ms(zero: Instant, now: Instant) -> u64 {
    u64::try_from(now.saturating_duration_since(zero).as_millis()).unwrap_or(u64::MAX)
}
