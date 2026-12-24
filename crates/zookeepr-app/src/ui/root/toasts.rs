//! The root's side of OS notifications (M3.U9, D30): `attention` and `notify` updates from every connected
//! environment become toasts, with or without a window (tray-only, AC-NOTIF-08); a click shows the window on the
//! toast's exact tab, creating the window when tray-only (AC-NOTIF-09, AC-TRAY-18). The decisions are
//! `vm::attention`; the platform's `show` is installed as the [`Toasts`] global (`notify_sys` in the app, a recorder
//! under the e2e control channel). Without it (the UI suite) no toast is raised.

use std::collections::HashMap;
use std::path::Path;

use gpui::{App, BorrowAppContext as _, Context, Global, Window};

use super::{Errand, RootView, Update};
use crate::conn::env::EnvConn;
use crate::notify_sys;
use crate::tray_sys::Sink;
use crate::ui::window::AppConfig;
use crate::vm::agents::{Session, with_latest_msgs};
use crate::vm::attention::{Facts, Notifier, Route, Toast, click_target};
use crate::vm::rail::env_label;
use crate::vm::trust;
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

/// What a notification calls the environment of `conn` when it is a server.
fn server_label(conn: &EnvConn) -> Option<String> {
    let spec = &conn.spec;
    trust::is_server(&spec.id).then(|| env_label(&spec.id, &spec.name))
}

impl RootView {
    /// An `attention` or `notify` update from environment `env`: a toast unless `notify.os_toasts` is off, the
    /// user sees the terminal ([`RootView::sees`]) in the focused window (`focused`) or a `notify` is rate-limited.
    pub(super) fn raise_toast(&mut self, env: usize, update: &Update, focused: bool, cx: &mut Context<Self>) {
        if !cx.has_global::<Toasts>() {
            return;
        }
        let Some(s) = self.session.as_ref() else { return };
        let Some(conn) = s.envs.get(env) else { return };
        let env_id = conn.spec.id.clone();
        let server = server_label(conn);
        let terminal = match update {
            Update::Attention(attention) => Some(attention.terminal.as_str()),
            Update::Notify(notify) => notify.terminal.as_ref().map(|t| t.as_str()),
            _ => return,
        };
        let watched = focused && terminal.is_some_and(|terminal| self.sees(&env_id, terminal));
        let sessions = self.toast_sessions(cx);
        let facts = Facts {
            enabled: AppConfig::get(cx).config().notify.os_toasts,
            watched,
            now_ms: self.now_ms(cx),
            session: terminal.and_then(|t| sessions.iter().find(|x| x.env == env_id && x.tab == t)),
            server: server.as_deref(),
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
        let sessions = self.toast_sessions(cx);
        let enabled = AppConfig::get(cx).config().notify.os_toasts;
        let now_ms = self.now_ms(cx);
        let envs = self.session.iter().flat_map(|s| &s.envs);
        let servers: HashMap<&str, String> = envs
            .filter_map(|conn| Some((conn.spec.id.as_str(), server_label(conn)?)))
            .collect();
        let facts_of = |env: &str, attention: &Attention| {
            let terminal = attention.terminal.as_str();
            Facts {
                enabled,
                watched: focused && self.sees(env, terminal),
                now_ms,
                session: sessions.iter().find(|x| x.env == env && x.tab == terminal),
                server: servers.get(env).map(String::as_str),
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

    /// What a click on toast `id` shows, in the lists as they are now: its tab, or the update card.
    pub fn toast_errand(&self, id: u64, cx: &App) -> Option<Errand> {
        let notifier = &cx.try_global::<Toasts>()?.notifier;
        if notifier.is_update(id) {
            return Some(Errand::Update);
        }
        let (env, terminal) = notifier.clicked(id)?;
        click_target(env, terminal, &self.sessions_now(cx)).map(Errand::Tab)
    }

    /// A click on toast `id` while the window is shown: its environment, worktree and tab open, the terminal
    /// focused.
    pub fn open_toast(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(errand) = self.toast_errand(id, cx) {
            self.run_errand(errand, window, cx);
        }
    }
}
