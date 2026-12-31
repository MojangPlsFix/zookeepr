//! The root's side of the tray (AC-TRAY-02, AC-TRAY-28 to 31): the menu follows the lists, the usage and the update notice,
//! and a click on it, or on a notification, shows its place in the window, creating the window when tray-only. The
//! decisions are `vm::tray::menu`.

use gpui::{App, Context, Window};

use super::front::Wants;
use super::{RootEvent, RootView};
use crate::vm::agents::Session;
use crate::vm::attention::click_target;
use crate::vm::rail::RailAction;
use crate::vm::session::Target;
use crate::vm::tray::menu::{Action, Facts, View};
use crate::vm::usage;

/// What a click outside the window asks it to show.
pub enum Errand {
    Tab(Target),
    /// The update card.
    Update,
    /// The settings page.
    Settings,
    /// The question sessions wait for before they come back.
    Question,
}

impl RootView {
    /// What the tray icon says now.
    pub fn tray_view(&self) -> &View {
        self.tray.view()
    }

    /// What a click on row `id` of the tray menu does.
    pub fn tray_action(&self, id: i32) -> Option<Action> {
        self.tray.action(id)
    }

    /// The tray follows `sessions`, the lists as they are now; it hears only of what it shows ([`RootEvent::Tray`]).
    pub(super) fn refresh_tray(&mut self, sessions: &[Session], cx: &mut Context<Self>) {
        let remaining = super::usage::show_remaining(cx);
        let usage = self
            .usage_store()
            .and_then(|store| usage::tightest_line(store.readings(), remaining));
        let update = self
            .updates()
            .and_then(|u| u.offer())
            .map(|offer| offer.version.to_string());
        let live = self.session.iter().flat_map(|s| &s.envs).filter(|e| e.terminals_live());
        let unanswered = live.map(|e| e.versions.sessions.unanswered()).sum();
        let changed = self.tray.follow(Facts {
            sessions,
            unanswered,
            usage: usage.as_deref(),
            update: update.as_deref(),
        });
        if changed {
            cx.emit(RootEvent::Tray);
        }
    }

    /// Where a click on `action` leads in the window: a tab in the lists as they are now, `None` when it is gone.
    pub fn tray_errand(&self, action: Action, cx: &App) -> Option<Errand> {
        match action {
            Action::Tab { env, tab } => click_target(&env, Some(&tab), &self.sessions_now(cx)).map(Errand::Tab),
            Action::Update => Some(Errand::Update),
            Action::Settings => Some(Errand::Settings),
            Action::Question => Some(Errand::Question),
            Action::Command(_) => None,
        }
    }

    /// Tray-only: `errand` is done once the window it asks for is bound.
    pub fn queue_errand(&mut self, errand: Option<Errand>) {
        self.lists.errand = errand;
    }

    /// Shows what `errand` asks for, the terminal focused when it is a tab.
    pub fn run_errand(&mut self, errand: Errand, window: &mut Window, cx: &mut Context<Self>) {
        self.came(cx);
        match errand {
            Errand::Tab(target) => {
                self.close_pages(cx);
                // Also what is open over that very tab.
                self.dismiss_overlays(cx);
                self.open_session(target, window, cx);
            }
            Errand::Update => self.open_update_card(cx),
            Errand::Settings => {
                self.close_pages(cx);
                // Unanswered: it is asked again once the page closes.
                self.withdraw_question(window, cx);
                self.dismiss_overlays(cx);
                self.open_settings(window, cx);
            }
            // Answered meanwhile, in the menu that was still open: whatever the window shows stays.
            Errand::Question if !self.sessions_wait() || self.asks_update_first(cx) => {}
            Errand::Question => {
                self.note_asked(Wants::Front, window, cx);
                self.show_asking_server(window, cx);
                self.close_pages(cx);
                // The setup's question closes unanswered: it comes back after this one's answer.
                self.withdraw_question(window, cx);
                self.dismiss_overlays(cx);
                self.drop_update_card();
                self.leave_settings(window, cx);
                self.open_waiting(window, cx);
            }
        }
    }

    /// Whether sessions wait for an answer anywhere, also on a server that asks only while it is selected.
    fn sessions_wait(&self) -> bool {
        let mut envs = self.session.iter().flat_map(|s| &s.envs);
        envs.any(|conn| conn.versions.sessions.asks())
    }

    /// The user wants the question that only a server has now: it is selected, so that it may ask.
    fn show_asking_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_unanswered() {
            return;
        }
        let envs = self.session.iter().flat_map(|s| &s.envs);
        let id = envs
            .filter(|conn| conn.versions.sessions.asks())
            .map(|conn| conn.spec.id.clone())
            .next();
        if let Some(id) = id {
            self.rail_action(RailAction::SelectEnv(id), window, cx);
        }
    }

    /// The window was bound: the queued errand is done.
    pub fn finish_errand(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(errand) = self.lists.errand.take() {
            self.run_errand(errand, window, cx);
        }
    }
}
