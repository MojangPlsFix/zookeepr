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

    /// Arms or cancels the spinner timer and sets the working glyph's pose (AC-STAT-05/07, AC-PERF-02/03/04).
    pub(super) fn sync_spinner(&mut self, window: &Window, cx: &mut Context<Self>) {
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
        let deg = status_vm::spinner_deg(elapsed_ms(zero, now), reduced);
        if Spinner::get(cx) != deg {
            cx.set_global(Spinner { deg });
        }
        if !status_vm::spinner_runs(motion) {
            self.spinner.timer = None;
            return;
        }
        if self.spinner.timer.is_some() {
            return;
        }
        let executor = cx.background_executor().clone();
        let handle = window.window_handle();
        // Ends with the window (closed to the tray) even before the root hears of it.
        self.spinner.timer = Some(cx.spawn(async move |_, cx| {
            loop {
                let wait = status_vm::next_step_in(elapsed_ms(zero, executor.now()));
                executor.timer(Duration::from_millis(wait)).await;
                let deg = status_vm::spinner_deg(elapsed_ms(zero, executor.now()), false);
                if cx
                    .update_window(handle, |_, _, cx| cx.set_global(Spinner { deg }))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }
}

fn elapsed_ms(zero: Instant, now: Instant) -> u64 {
    u64::try_from(now.saturating_duration_since(zero).as_millis()).unwrap_or(u64::MAX)
}
