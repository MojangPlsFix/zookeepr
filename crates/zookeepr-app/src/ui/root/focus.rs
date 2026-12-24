//! What a core asks the window to show: `app.activate` and `focus_requested`.

use gpui::{Context, Window};
use zookeepr_proto::msg::{Activate, FocusRequested};

use super::RootView;
use crate::vm::rail::RailAction;
use crate::vm::session::focus_worktree;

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
    pub(super) fn activate(&mut self, focus: Focus, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.session.as_mut() {
            s.activations += 1;
        }
        window.activate_window();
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
