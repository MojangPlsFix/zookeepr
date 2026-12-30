//! The root's side of closed tabs: `tab.reopen`, the list of `tab.closed` and the answers to both.

use gpui::{Context, Window};
use zookeepr_proto::closed::ClosedTab;
use zookeepr_proto::ids::TerminalId;

use super::RootView;
use crate::vm::closed_tabs;
use crate::vm::notice::{Notice, NoticeKind};
use crate::vm::palette::{Mode, Palette};

impl RootView {
    /// Asks the selected environment's core to open the closed tab `id` again, the last closed one without, behind a
    /// pending tab as for a new one: keys typed until it exists wait in it, never reaching the previous tab's program.
    pub(super) fn reopen_tab(&mut self, id: Option<TerminalId>, window: &mut Window, cx: &mut Context<Self>) {
        let zoom = self.ui.zoom_state().terminal;
        let worktree = self.projects.read(cx).tree().selected_id().map(str::to_owned);
        let Some(s) = self.session.as_mut() else { return };
        let grid = s.area_grid(self.font, zoom);
        let env = s.selected;
        let Some(request) = s.envs[env].reopen_tab(id, grid) else {
            self.tell_unsent(env, false, "reopen the tab", cx);
            return;
        };
        let key = s.pending.open_reopen((env, worktree), request, s.active.clone());
        self.select_tab(Some(key), window, cx);
        self.refresh_tabs(window, cx);
    }

    /// `tab.closed`: the list is asked for; it opens on the answer.
    pub(super) fn list_closed(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.note_asked(window, cx);
        if let Some(s) = self.session.as_mut() {
            let env = s.selected;
            let sent = s.envs[env].closed_tabs();
            self.tell_unsent(env, sent, "list the closed tabs", cx);
        }
    }

    /// The closed tabs of the selected environment's core.
    pub(super) fn show_closed(&mut self, tabs: &[ClosedTab], window: &mut Window, cx: &mut Context<Self>) {
        if tabs.is_empty() {
            self.notice = Some(Notice::new(NoticeKind::Info, closed_tabs::NOTHING.to_owned()));
            cx.notify();
            return;
        }
        if self.has_his(window, cx) {
            // He is at something else since.
            self.notice = Some(Notice::new(NoticeKind::Info, closed_tabs::NOT_SHOWN.to_owned()));
            cx.notify();
            return;
        }
        let items = closed_tabs::items(tabs, self.clock.unix_ms());
        self.open_palette(Palette::open(Mode::Closed, items), window, cx);
    }
}
