//! What a core asks the window to show: `app.activate` and `focus_requested`.

use gpui::{Context, Window};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::msg::{Activate, FocusRequested};

use super::RootView;
use crate::vm::rail::RailAction;
use crate::vm::session::focus_worktree;
use crate::vm::trust::{self, Asked, Place};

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

    /// The environment it is about.
    pub(super) fn env(&self) -> usize {
        self.env
    }

    pub(super) fn at(self, env: usize) -> Focus {
        Focus { env, ..self }
    }

    pub(super) fn worktree(env: usize, worktree: &str) -> Focus {
        Focus {
            env,
            project: None,
            worktree: Some(worktree.to_owned()),
            terminal: None,
        }
    }

    /// The tab `terminal` of environment `env`.
    pub(super) fn tab(env: usize, terminal: TerminalId) -> Focus {
        Focus {
            env,
            project: None,
            worktree: None,
            terminal: Some(terminal.as_str().to_owned()),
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
    /// What `focus` may do ([`Shows::asked`]), `covered` when something is open over the terminal. A tab that is not to be
    /// shown gets its mark here.
    ///
    /// [`Shows::asked`]: crate::vm::trust::Shows::asked
    pub(super) fn heed(&mut self, focus: &Focus, covered: bool, cx: &mut Context<Self>) -> Asked {
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else {
            return Asked::Show;
        };
        let place = Place {
            selected: focus.env == s.selected,
            covered,
        };
        let seen = place.selected && !covered;
        let active = s.active.clone();
        let Some(conn) = s.envs.get_mut(focus.env) else {
            return Asked::Show;
        };
        let asked = conn.shows.asked(trust::is_server(&conn.spec.id), place, now);
        if asked == Asked::Mark
            && let Some(tab) = focus.terminal.as_deref()
            // The user is looking at it.
            && !(seen && active.as_deref() == Some(tab))
            && conn.mark(tab)
        {
            self.refresh_rail(cx);
            cx.notify();
        }
        asked
    }

    /// Whether what a program of environment `env` brings may take the one place in which something waits for the user
    /// to stop typing. A server's never takes it from another, and one that only gets a mark does not go there.
    pub(super) fn may_bring(&mut self, env: usize, window: &Window, cx: &mut Context<Self>) -> bool {
        let now = self.now_ms(cx);
        let covered = self.is_his(window, cx);
        let waits = self.front.is_waiting();
        let Some(s) = self.session.as_ref() else {
            return true;
        };
        let place = Place {
            selected: env == s.selected,
            covered,
        };
        s.envs.get(env).is_none_or(|conn| {
            let server = trust::is_server(&conn.spec.id);
            !(server && waits) && conn.shows.may_wait(server, place, now)
        })
    }

    /// The tab `focus` names gets a mark: it is not shown.
    pub(super) fn sign(&mut self, focus: &Focus, cx: &mut Context<Self>) {
        let conn = self.session.as_mut().and_then(|s| s.envs.get_mut(focus.env));
        let marked = conn
            .zip(focus.terminal.as_deref())
            .is_some_and(|(conn, tab)| conn.mark(tab));
        if marked {
            self.refresh_rail(cx);
            cx.notify();
        }
    }

    /// Whether tab `terminal` of environment `env` has the mark of one that asked to be shown.
    #[cfg(feature = "ui-test")]
    pub fn is_marked(&self, env: usize, terminal: &str) -> bool {
        self.session.as_ref().is_some_and(|s| s.envs[env].is_marked(terminal))
    }

    pub(super) fn raise(&mut self, window: &Window) {
        if let Some(s) = self.session.as_mut() {
            s.activations += 1;
        }
        window.activate_window();
    }

    pub(super) fn activate(&mut self, focus: Focus, window: &mut Window, cx: &mut Context<Self>) {
        let asked = self.heed(&focus, self.covered(), cx);
        self.front.came_as = Some(asked);
        if asked == Asked::Mark {
            // The strip of the selected server shows the mark.
            self.refresh_tabs(window, cx);
            return;
        }
        self.raise(window);
        self.show_focus(focus, window, cx);
        self.push_views(window, cx);
    }

    /// Shows what `focus` names: its environment (the one that asked), then its worktree (else its project's first)
    /// and its terminal. A bare `app.activate` (a second launch) names nothing and changes nothing.
    /// False when it may not come to the front now.
    pub(super) fn show_focus(&mut self, focus: Focus, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.may_come(window, cx) {
            return false;
        }
        let Focus {
            env,
            project,
            worktree,
            terminal,
        } = focus;
        if project.is_none() && worktree.is_none() && terminal.is_none() {
            return true;
        }
        let Some(id) = self
            .session
            .as_ref()
            .and_then(|s| s.envs.get(env))
            .map(|c| c.spec.id.clone())
        else {
            return true;
        };
        let worktree = focus_worktree(worktree, terminal.as_deref(), &id, &self.sessions_now(cx));
        self.rail_action(RailAction::SelectEnv(id), window, cx);
        match (worktree, project) {
            // As a tree click: remembered at once, so the worktree the switch restored does not come back when the
            // tree's `Selected` events are delivered.
            (Some(worktree), _) => {
                self.open_worktree(&worktree, window, cx);
            }
            (None, Some(project)) => {
                self.open_project(&project, window, cx);
            }
            (None, None) => {}
        }
        if let Some(id) = terminal {
            self.select_tab(Some(id), window, cx);
            self.refresh_tabs(window, cx);
        }
        true
    }
}
