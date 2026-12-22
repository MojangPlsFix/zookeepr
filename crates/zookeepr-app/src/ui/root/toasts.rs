//! The root's side of OS notifications (M3.U9, D30): `attention` and `notify` updates from every connected
//! environment become toasts, with or without a window (tray-only, AC-NOTIF-08); a click shows the window on the
//! toast's exact tab, creating the window when tray-only (AC-NOTIF-09, AC-TRAY-18). The decisions are
//! `vm::attention`; the platform's `show` is installed as the [`Toasts`] global (`notify_sys` in the app, a recorder
//! under the e2e control channel). Without it (the UI suite) no toast is raised.

use std::path::Path;

use gpui::{App, BorrowAppContext as _, Context, Global, Window};

use super::{RootView, Update};
use crate::notify_sys;
use crate::tray_sys::Sink;
use crate::ui::window::AppConfig;
use crate::vm::agents::{Session, with_latest_msgs};
use crate::vm::attention::{Facts, Notifier, Route, Toast, click_target};
use crate::vm::session::Target;
use zookeepr_proto::notify::Attention;

/// The app's notifications: the platform's `show` and the toasts raised so far.
pub struct Toasts {
    notifier: Notifier,
    show: Box<dyn Fn(&Toast)>,
}

impl Global for Toasts {}

impl Toasts {
    /// Installs the platform's `show`, whose toasts take `route`.
    pub fn install(cx: &mut App, route: Route, show: Box<dyn Fn(&Toast)>) {
        cx.set_global(Toasts {
            notifier: Notifier::new(route),
            show,
        });
    }

    /// Starts the OS notifications with the Huddle image in `state_dir`; their clicks reach the tray's `sink`.
    /// `None` (logged) when they cannot start: the app then raises none.
    pub fn platform(state_dir: &Path, sink: Sink) -> Option<notify_sys::Handle> {
        notify_sys::start(state_dir, sink)
            .map_err(|e| tracing::error!("OS notifications are off: {e}"))
            .ok()
    }

    /// The notification of a newer zookeepr.
    pub(super) fn raise_update(&mut self, title: String, body: &str, now_ms: u64) {
        let toast = self.notifier.on_update(title, body, now_ms);
        (self.show)(&toast);
    }

    /// Installs the started OS notifications.
    pub fn install_platform(cx: &mut App, platform: notify_sys::Handle) {
        Toasts::install(cx, platform.route(), Box::new(move |toast| platform.show(toast)));
    }
}

impl RootView {
    /// An `attention` or `notify` update from environment `env`: a toast unless `notify.os_toasts` is off, the
    /// terminal's tab is shown in the focused window (`focused`) or a `notify` is rate-limited.
    pub(super) fn raise_toast(&mut self, env: usize, update: &Update, focused: bool, cx: &mut Context<Self>) {
        if !cx.has_global::<Toasts>() {
            return;
        }
        let Some(s) = self.session.as_ref() else { return };
        let Some(conn) = s.envs.get(env) else { return };
        let env_id = conn.spec.id.clone();
        let terminal = match update {
            Update::Attention(attention) => Some(attention.terminal.as_str()),
            Update::Notify(notify) => notify.terminal.as_ref().map(|t| t.as_str()),
            _ => return,
        };
        let watched = focused && env == s.selected && terminal.is_some() && s.active.as_deref() == terminal;
        let sessions = self.toast_sessions(cx);
        let facts = Facts {
            enabled: AppConfig::get(cx).config().notify.os_toasts,
            watched,
            now_ms: self.now_ms(cx),
            session: terminal.and_then(|t| sessions.iter().find(|x| x.env == env_id && x.tab == t)),
        };
        cx.update_global::<Toasts, _>(|toasts, _| {
            let toast = match update {
                Update::Attention(attention) => toasts.notifier.on_attention(&env_id, attention, facts),
                Update::Notify(notify) => toasts.notifier.on_notify(&env_id, notify, facts),
                _ => None,
            };
            if let Some(toast) = toast {
                (toasts.show)(&toast);
            }
        });
    }

    /// Delivers the `attention` events that waited for their terminal to be listed, now that it may be.
    pub(super) fn flush_deferred_toasts(&mut self, focused: bool, cx: &mut Context<Self>) {
        if !cx.has_global::<Toasts>() || !cx.global::<Toasts>().notifier.has_deferred() {
            return;
        }
        let Some(s) = self.session.as_ref() else { return };
        let sessions = self.toast_sessions(cx);
        let enabled = AppConfig::get(cx).config().notify.os_toasts;
        let now_ms = self.now_ms(cx);
        let (selected, active) = (s.selected, s.active.as_deref());
        let envs: Vec<&str> = s.envs.iter().map(|e| e.spec.id.as_str()).collect();
        let facts_of = |env: &str, attention: &Attention| {
            let terminal = attention.terminal.as_str();
            Facts {
                enabled,
                watched: focused && envs.get(selected) == Some(&env) && active == Some(terminal),
                now_ms,
                session: sessions.iter().find(|x| x.env == env && x.tab == terminal),
            }
        };
        cx.update_global::<Toasts, _>(|toasts, _| {
            for toast in toasts.notifier.retry_deferred(facts_of) {
                (toasts.show)(&toast);
            }
        });
    }

    /// The sessions a toast describes: the lists' (`sessions_now`) with each terminal's latest message, not the one
    /// its paced glyph shows (AC-STAT-13), so a toast says what the agent that raised it says now.
    fn toast_sessions(&self, cx: &App) -> Vec<Session> {
        let mut sessions = self.sessions_now(cx);
        if let Some(s) = self.session.as_ref() {
            with_latest_msgs(&mut sessions, |env, tab| {
                s.envs.iter().find(|e| e.spec.id == env)?.status_now(tab)
            });
        }
        sessions
    }

    /// Where a click on toast `id` goes, in the lists as they are now.
    fn toast_target(&self, id: u64, cx: &App) -> Option<Target> {
        let (env, terminal) = cx.try_global::<Toasts>()?.notifier.clicked(id)?;
        click_target(env, terminal, &self.sessions_now(cx))
    }

    /// A click on toast `id` while the window is shown: its environment, worktree and tab open, the terminal
    /// focused.
    pub fn open_toast(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_update_toast(id, cx) {
            self.open_update_card(cx);
            return;
        }
        if let Some(target) = self.toast_target(id, cx) {
            self.open_session(target, window, cx);
        }
    }

    /// A click on toast `id` while tray-only: its tab opens once the window it asks for is bound.
    pub fn queue_toast(&mut self, id: u64, cx: &mut Context<Self>) {
        self.lists.toast_update = self.is_update_toast(id, cx);
        self.lists.toast_jump = self.toast_target(id, cx);
    }

    fn is_update_toast(&self, id: u64, cx: &App) -> bool {
        cx.try_global::<Toasts>()
            .is_some_and(|toasts| toasts.notifier.is_update(id))
    }

    /// The window was bound: a queued toast click opens its tab, or the update card.
    pub(super) fn finish_toast_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.lists.toast_update) {
            self.open_update_card(cx);
        }
        if let Some(target) = self.lists.toast_jump.take() {
            self.open_session(target, window, cx);
        }
    }
}
