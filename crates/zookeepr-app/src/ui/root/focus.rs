//! What a core asks the window to show: `app.activate` and `focus_requested`.

use gpui::{Context, Window};
use zookeepr_proto::msg::{Activate, FocusRequested};

use super::RootView;
use crate::vm::rail::RailAction;
use crate::vm::session::focus_worktree;
use crate::vm::trust::{self, Asked};

/// What an `app.activate` or `focus_requested` from environment `env` (index into the session's) asks to show.
pub(super) struct Focus {
    env: usize,
    project: Option<String>,
    worktree: Option<String>,
    terminal: Option<String>,
}

impl Focus {
    pub(super) fn activate(env: usize, target: Activate) -> Focus {
        Focus {
            env,
            project: target.project.map(|p| p.as_str().to_owned()),
            worktree: target.worktree.map(|w| w.as_str().to_owned()),
            terminal: target.terminal.map(|t| t.as_str().to_owned()),
        }
    }

    /// Its `env` field is the core's own name for itself; the connection it came on is what the rail selects.
    pub(super) fn requested(env: usize, target: FocusRequested) -> Focus {
        let FocusRequested {
            project,
            worktree,
            terminal,
            ..
        } = target;
        Focus::activate(
            env,
            Activate {
                project,
                worktree,
                terminal,
            },
        )
    }
}

impl RootView {
    /// What `focus` may do ([`Raised::asked`]). A tab that is not to be shown gets its mark here.
    ///
    /// [`Raised::asked`]: crate::vm::trust::Raised::asked
    pub(super) fn heed(&mut self, focus: &Focus, cx: &mut Context<Self>) -> Asked {
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else {
            return Asked::Raise;
        };
        let selected = focus.env == s.selected;
        let Some(conn) = s.envs.get_mut(focus.env) else {
            return Asked::Raise;
        };
        let asked = conn.raised.asked(trust::is_server(&conn.spec.id), selected, now);
        if asked == Asked::Mark && focus.terminal.as_deref().is_some_and(|tab| conn.mark(tab)) {
            self.refresh_rail(cx);
        }
        asked
    }

    /// Whether tab `terminal` of environment `env` has the mark of one that asked to be shown.
    #[cfg(feature = "ui-test")]
    pub fn is_marked(&self, env: usize, terminal: &str) -> bool {
        self.session.as_ref().is_some_and(|s| s.envs[env].is_marked(terminal))
    }

    pub(super) fn activate(&mut self, focus: Focus, window: &mut Window, cx: &mut Context<Self>) {
        match self.heed(&focus, cx) {
            Asked::Raise => {
                if let Some(s) = self.session.as_mut() {
                    s.activations += 1;
                }
                window.activate_window();
            }
            Asked::Show => {}
            Asked::Mark => return,
        }
        self.show_focus(focus, window, cx);
        self.push_views(window, cx);
    }

    /// Shows what `focus` names: its environment (the one that asked), then its worktree (else its project's first)
    /// and its terminal. A bare `app.activate` (a second launch) names nothing and changes nothing.
    pub(super) fn show_focus(&mut self, focus: Focus, window: &mut Window, cx: &mut Context<Self>) {
        let Focus {
            env,
            project,
            worktree,
            terminal,
        } = focus;
        if project.is_none() && worktree.is_none() && terminal.is_none() {
            return;
        }
        let Some(id) = self
            .session
            .as_ref()
            .and_then(|s| s.envs.get(env))
            .map(|c| c.spec.id.clone())
        else {
            return;
        };
        let worktree = focus_worktree(worktree, terminal.as_deref(), &id, &self.sessions_now(cx));
        self.rail_action(RailAction::SelectEnv(id), window, cx);
        match (worktree, project) {
            // As a tree click: remembered at once, so the worktree the switch restored does not come back when the
            // tree's `Selected` events are delivered.
            (Some(worktree), _) => self.open_worktree(&worktree, window, cx),
            (None, Some(project)) => self.projects.update(cx, |p, cx| p.select_project(&project, cx)),
            (None, None) => {}
        }
        if let Some(id) = terminal {
            self.select_tab(Some(id), window, cx);
            self.refresh_tabs(window, cx);
        }
    }
}
