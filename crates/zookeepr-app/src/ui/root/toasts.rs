//! The root's side of OS notifications (M3.U9, D30): `attention` and `notify` updates from every connected
//! environment become toasts, with or without a window (tray-only, AC-NOTIF-08); a click shows the window on the
//! toast's exact tab, creating the window when tray-only (AC-NOTIF-09, AC-TRAY-18). They go by themselves (AC-NOTIF-22).
//! The decisions are `vm::attention`; what carries out its orders is installed as the [`Toasts`] global (`notify_sys` in the app, a recorder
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
use crate::vm::attention::{Facts, Kind, Notifier, Now, Order, Route, click_target};
use crate::vm::rail::env_label;
use crate::vm::trust;
use zookeepr_proto::notify::Attention;

/// The app's notifications: what the platform does and the toasts raised so far.
pub struct Toasts {
    notifier: Notifier,
    platform: Box<dyn Fn(Order)>,
}

impl Global for Toasts {}

impl Toasts {
    /// Installs the `platform` that carries out the orders; its toasts take `route`.
    pub fn install(cx: &mut App, route: Route, platform: Box<dyn Fn(Order)>) {
        cx.set_global(Toasts {
            notifier: Notifier::new(route),
            platform,
        });
    }

    /// Starts the OS notifications with the Huddle image in `state_dir`; their clicks reach the tray's `sink`.
    /// `None` (logged) when they cannot start: the app then raises none.
    pub fn platform(state_dir: &Path, sink: Sink) -> Option<notify_sys::Handle> {
        notify_sys::start(state_dir, sink)
            .map_err(|e| tracing::error!("OS notifications are off: {e}"))
            .ok()
    }

    /// Installs the started OS notifications.
    pub fn install_platform(cx: &mut App, platform: notify_sys::Handle) {
        Toasts::install(cx, platform.route(), Box::new(move |order| platform.carry_out(order)));
    }
}

/// What a notification calls the environment of `conn` when it is a server.
fn server_label(conn: &EnvConn) -> Option<String> {
    let spec = &conn.spec;
    trust::is_server(&spec.id).then(|| env_label(&spec.id, &spec.name))
}

impl RootView {
    /// An `attention`, `command_ended` or `notify` update from environment `env`: a toast unless the user wants none, the
    /// user sees the terminal ([`RootView::sees`]) in the focused window (`focused`) or it is rate-limited; with it its sound.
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
            Update::CommandEnded(ended) => Some(ended.terminal.as_str()),
            Update::Notify(notify) => notify.terminal.as_ref().map(|t| t.as_str()),
            _ => return,
        };
        let kind = match update {
            Update::Attention(attention) => Kind::of(attention.reason),
            Update::CommandEnded(ended) => Kind::of_command(ended),
            _ => Kind::Notify,
        };
        let watched = focused && terminal.is_some_and(|terminal| self.sees(&env_id, terminal));
        let sessions = self.toast_sessions(cx);
        let now_ms = self.now_ms(cx);
        let notify = &AppConfig::get(cx).config().notify;
        let facts = Facts {
            enabled: notify.wants(kind),
            sounds: notify.sound,
            watched,
            now_ms,
            session: terminal.and_then(|t| sessions.iter().find(|x| x.env == env_id && x.tab == t)),
            server: server.as_deref(),
        };
        let raised = cx.update_global::<Toasts, _>(|toasts, _| {
            let toast = match update {
                Update::Attention(attention) => toasts.notifier.on_attention(&env_id, attention, facts),
                Update::CommandEnded(ended) => toasts.notifier.on_command(&env_id, ended, facts),
                Update::Notify(notify) => toasts.notifier.on_notify(&env_id, notify, facts),
                _ => None,
            };
            toast.map(|toast| (toasts.platform)(Order::Show(toast))).is_some()
        });
        if raised {
            Self::sound(kind, now_ms, cx);
        }
    }

    /// Delivers the `attention` events that waited for their terminal to be listed, now that it may be.
    pub(super) fn flush_deferred_toasts(&mut self, focused: bool, cx: &mut Context<Self>) {
        if !cx.has_global::<Toasts>() || !cx.global::<Toasts>().notifier.has_deferred() {
            return;
        }
        let sessions = self.toast_sessions(cx);
        let notify = AppConfig::get(cx).config().notify.clone();
        let now_ms = self.now_ms(cx);
        let envs = self.session.iter().flat_map(|s| &s.envs);
        let servers: HashMap<&str, String> = envs
            .filter_map(|conn| Some((conn.spec.id.as_str(), server_label(conn)?)))
            .collect();
        let facts_of = |env: &str, attention: &Attention| {
            let terminal = attention.terminal.as_str();
            Facts {
                enabled: notify.wants(Kind::of(attention.reason)),
                sounds: notify.sound,
                watched: focused && self.sees(env, terminal),
                now_ms,
                session: sessions.iter().find(|x| x.env == env && x.tab == terminal),
                server: servers.get(env).map(String::as_str),
            }
        };
        let raised = cx.update_global::<Toasts, _>(|toasts, _| {
            let raised = toasts.notifier.retry_deferred(facts_of);
            let kinds: Vec<Kind> = raised.iter().map(|toast| toast.kind).collect();
            for toast in raised {
                (toasts.platform)(Order::Show(toast));
            }
            kinds
        });
        for kind in raised {
            Self::sound(kind, now_ms, cx);
        }
    }

    /// Takes back the toasts that are answered, and with `looks` (the window has the focus, and what it shows is
    /// settled) those of the terminal the user has in front of them.
    pub(super) fn withdraw_toasts(&mut self, looks: bool, cx: &mut Context<Self>) {
        if !cx.try_global::<Toasts>().is_some_and(|t| t.notifier.any_stands()) {
            return;
        }
        let Some(s) = self.session.as_ref() else { return };
        let seen = self.seen_terminal().filter(|_| looks);
        let seen = seen.map(|(env, terminal)| (s.envs[env].spec.id.as_str(), terminal));
        let now = |env: &str, terminal: &str| match s.envs.iter().find(|conn| conn.spec.id == env) {
            None => Now::Gone,
            Some(conn) if !conn.terminals_live() => Now::Unknown,
            Some(conn) if conn.terminals.iter().any(|t| t.id.as_str() == terminal) => {
                Now::Open(conn.status_now(terminal))
            }
            Some(_) => Now::Gone,
        };
        cx.update_global::<Toasts, _>(|toasts, _| {
            let over = toasts.notifier.over(seen, now);
            if !over.is_empty() {
                (toasts.platform)(Order::Withdraw(over));
            }
        });
    }

    /// The app goes, and no click on its toasts would lead anywhere.
    pub(super) fn withdraw_every_toast(cx: &App) {
        if let Some(toasts) = cx.try_global::<Toasts>().filter(|t| t.notifier.any_stands()) {
            (toasts.platform)(Order::WithdrawAll);
        }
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

    /// What a click on toast `id` shows, in the lists as they are now: its tab.
    pub fn toast_errand(&self, id: u64, cx: &App) -> Option<Errand> {
        let (env, terminal) = cx.try_global::<Toasts>()?.notifier.clicked(id)?;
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
