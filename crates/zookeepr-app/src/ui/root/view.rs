//! Which terminal the user really sees: what the cores hear of it (`app.view`), and so whose results count as seen and
//! who raises no notification.

use gpui::{Context, Window};

use super::RootView;
use crate::vm::conn_state::{ViewInput, view_for};

impl RootView {
    /// Whether something stands in the terminal's place or over most of it: the settings page, the page of the
    /// files, the Agents page or the error list. Dialogs, the palette and the popovers are small and leave it readable around them.
    pub(super) fn terminal_covered(&self) -> bool {
        self.settings.is_some() || self.files_page_shown() || self.page_open()
    }

    /// The terminal the user has in front of them while the window has the focus, and its environment (index into
    /// `envs`): its results are seen and raise no notification.
    pub(super) fn seen_terminal(&self) -> Option<(usize, &str)> {
        let s = self.session.as_ref()?;
        let id = s.active.as_deref()?;
        // One that another app shows is not in front of him here.
        let shown = !s.pending.contains(id) && s.taken().is_none();
        (!self.terminal_covered() && shown).then_some((s.selected, id))
    }

    /// Whether [`Self::seen_terminal`] is `terminal` of environment `env`.
    pub(super) fn sees(&self, env: &str, terminal: &str) -> bool {
        let seen = self.seen_terminal().zip(self.session.as_ref());
        seen.is_some_and(|((at, id), s)| id == terminal && s.envs[at].spec.id == env)
    }

    /// Tells the cores what the user sees (`app.view`) once that is settled. Going to another place takes several
    /// steps, some of them events: sent in between, a terminal that never showed would count as seen.
    pub(super) fn push_views(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The first turn comes after the events of the steps made so far, the second after what these did.
        cx.defer_in(window, |_, window, cx| {
            cx.defer_in(window, |this, window, cx| this.send_views(window, cx));
        });
    }

    /// The user sees tab `id` of the selected environment: a mark it had ([`super::focus`]) goes.
    fn seen(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let marked = self.session.as_mut().is_some_and(|s| {
            let at = s.selected;
            s.envs[at].unmark(id)
        });
        if marked {
            self.refresh_rail(cx);
            self.refresh_tabs(window, cx);
        }
    }

    /// The user looks at terminal `id` of the selected environment, or at none: how its last command ended goes.
    pub(super) fn look(&mut self, id: Option<&str>, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let mut went = false;
        for (at, conn) in s.envs.iter_mut().enumerate() {
            went |= conn.commands.look(id.filter(|_| at == s.selected));
        }
        if let (true, Some(window)) = (went, window) {
            self.refresh_tabs(window, cx);
        }
    }

    /// `app.view` on every connection (AC-PROTO-38).
    fn send_views(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Closed meanwhile: the cores were told that nothing is visible.
        if self.window.is_none() {
            return;
        }
        self.note_place(cx);
        let tree = self.projects.read(cx).tree();
        let project = tree.selected_project().map(|p| p.project.id.as_str().to_owned());
        let worktree = tree.selected_id().map(str::to_owned);
        let focused = window.is_window_active();
        let visible = self.seen_terminal().map(|(_, id)| id.to_owned());
        if focused && let Some(id) = &visible {
            self.seen(id, window, cx);
            self.withdraw_toasts(true, cx);
        }
        self.look(visible.as_deref().filter(|_| focused), Some(window), cx);
        let Some(s) = self.session.as_mut() else { return };
        let selected_env = s.env().spec.id.clone();
        let input = ViewInput {
            shown: true,
            focused,
            selected_env: &selected_env,
            selected_project: project.as_deref(),
            selected_worktree: worktree.as_deref(),
            visible_terminal: visible.as_deref(),
        };
        let views: Vec<_> = s.envs.iter().map(|e| view_for(&e.spec.id, &input)).collect();
        for (conn, view) in s.envs.iter_mut().zip(views) {
            conn.push_view(view);
        }
    }
}
