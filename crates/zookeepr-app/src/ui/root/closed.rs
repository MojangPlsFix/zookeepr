//! The root's side of closed tabs: `tab.reopen`, the list of `tab.closed` and the answers to both.

use gpui::{Context, Window};
use zookeepr_proto::closed::ClosedTab;
use zookeepr_proto::ids::TerminalId;

use super::RootView;
use super::focus::Focus;
use super::front::Wants;
use crate::vm::closed_tabs;
use crate::vm::notice::{Notice, NoticeKind};
use crate::vm::palette::{Mode, Palette};
use crate::vm::projects::tab_worktree;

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
        self.note_asked(Wants::Front, window, cx);
        self.refresh_tabs(window, cx);
    }

    /// The tab he opened again in the selected environment `env`, and waits in, is terminal `tab`. It may belong to another
    /// worktree: that one shows, unless he is at something else since; then he reads where it is.
    pub(super) fn reopened(&mut self, env: usize, tab: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let info = s.envs[env].terminals.iter().find(|t| t.id.as_str() == tab);
        let path = info.map(|t| tab_worktree(&t.worktree, &t.cwd).to_owned());
        let here = self.projects.read(cx).tree().selected();
        let is_here = here.map(|w| w.path.as_str()) == path.as_deref();
        if is_here {
            self.show_tab(Some(tab), window, cx);
        } else if let Ok(id) = tab.parse()
            && !self.show_focus(Focus::tab(env, id), window, cx)
        {
            self.keys_behind(env, &tab, cx);
            // It is in no strip here: the tab he came from shows again.
            if let Some(s) = self.session.as_mut() {
                s.active = None;
            }
            self.tab_shows_next(env, &tab, cx);
            let text = closed_tabs::open_in(path.as_deref().unwrap_or_default());
            self.tell_of(env, Notice::new(NoticeKind::Done, text), cx);
        }
    }

    /// `tab.closed`: the list is asked for; it opens on the answer.
    pub(super) fn list_closed(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.note_asked(Wants::Front, window, cx);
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
        if !self.may_come(window, cx) {
            // He is at something else since.
            self.notice = Some(Notice::new(NoticeKind::Info, closed_tabs::NOT_SHOWN.to_owned()));
            cx.notify();
            return;
        }
        let items = closed_tabs::items(tabs, self.clock.unix_ms());
        self.open_palette(Palette::open(Mode::Closed, items), window, cx);
    }
}
