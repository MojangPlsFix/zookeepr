//! The root's side of the notifications (M3.U9, D30): `attention` and `notify` updates from every connected
//! environment become toasts, with or without a window (tray-only, AC-NOTIF-08); a click shows the window on the
//! toast's exact tab, creating the window when tray-only (AC-NOTIF-09, AC-TRAY-18). They go by themselves (AC-NOTIF-22).
//! The decisions are `vm::attention`. `notify.show` says who shows one (AC-NOTIF-07): zookeepr itself (`ui/notices.rs`),
//! the desktop, which is installed as the [`Toasts`] global (`notify_sys` in the app, a recorder under the e2e control
//! channel), or nobody. Without that global (the UI suite) no toast is raised.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use gpui::{App, AppContext as _, BorrowAppContext as _, Context, Global, Task, Window};

use super::front::ByItself as _;
use super::{Errand, RootView, Update};
use crate::conn::env::EnvConn;
use crate::notify_sys;
use crate::tray_sys::Sink;
use crate::ui::notices;
use crate::ui::window::AppConfig;
use crate::vm::agents::{Session, with_latest_msgs};
use crate::vm::attention::{Facts, Kind, Notifier, Now, Order, Route, Toast, click_target};
use crate::vm::config::Show;
use crate::vm::rail::env_label;
use crate::vm::trust;
use zookeepr_proto::notify::AttentionReason;

/// The app's notifications: what the platform does and the toasts raised so far.
pub struct Toasts {
    notifier: Notifier,
    platform: Box<dyn Fn(Order)>,
    /// Looks again when the next one that asks is to be told.
    look: Option<Task<()>>,
}

impl Global for Toasts {}

impl Toasts {
    /// Installs the `platform` that carries out the orders; its toasts take `route`.
    pub fn install(cx: &mut App, route: Route, platform: Box<dyn Fn(Order)>) {
        cx.set_global(Toasts {
            notifier: Notifier::new(route),
            platform,
            look: None,
        });
    }

    /// Starts the OS notifications with the Huddle image in `state_dir`; their clicks reach the tray's `sink`.
    /// `None` (logged) when they cannot start.
    pub fn platform(state_dir: &Path, sink: Sink) -> Option<notify_sys::Handle> {
        notify_sys::start(state_dir, sink)
            .map_err(|e| tracing::error!("OS notifications are off: {e}"))
            .ok()
    }

    /// The desktop shows `toast`.
    pub fn by_desktop(toast: Toast, cx: &App) {
        if let Some(toasts) = cx.try_global::<Toasts>() {
            (toasts.platform)(Order::Show(Box::new(toast)));
        }
    }

    /// Installs the OS notifications. Without any zookeepr still shows its own, and is heard.
    pub fn install_platform(cx: &mut App, platform: Option<notify_sys::Handle>) {
        match platform {
            Some(platform) => Toasts::install(cx, platform.route(), Box::new(move |order| platform.carry_out(order))),
            None => Toasts::install(cx, Route::NONE, Box::new(|_| {})),
        }
    }
}

/// What a notification calls the environment of `conn` when it is a server.
fn server_label(conn: &EnvConn) -> Option<String> {
    let spec = &conn.spec;
    trust::is_server(&spec.id).then(|| env_label(&spec.id, &spec.name))
}

/// What environment `env` says of `terminal`.
fn now_of<'a>(envs: &'a [EnvConn], env: &str, terminal: &str) -> Now<'a> {
    match envs.iter().find(|conn| conn.spec.id == env) {
        None => Now::Gone,
        Some(conn) if !conn.terminals_live() => Now::Unknown,
        Some(conn) if conn.terminals.iter().any(|t| t.id.as_str() == terminal) => Now::Open(conn.status_now(terminal)),
        Some(_) => Now::Gone,
    }
}

impl RootView {
    /// An `attention`, `command_ended` or `notify` update from environment `env`: what asks is told by [`Self::tell_who_asks`],
    /// the others are a toast at once unless the user wants none, the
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
        let now_ms = self.now_ms(cx);
        if let Update::Attention(attention) = update {
            // Told by the look that ends the batch, when every status of it is known.
            cx.update_global::<Toasts, _>(|toasts, _| toasts.notifier.on_attention(&env_id, attention, now_ms));
            return;
        }
        let kind = match update {
            Update::CommandEnded(ended) => Kind::of_command(ended),
            _ => Kind::Notify,
        };
        let watched = focused && terminal.is_some_and(|terminal| self.sees(&env_id, terminal));
        let sessions = self.toast_sessions(cx);
        let notify = &AppConfig::get(cx).config().notify;
        let facts = Facts {
            enabled: notify.wants(kind),
            sounds: notify.show.sounds(),
            watched,
            now_ms,
            session: terminal.and_then(|t| sessions.iter().find(|x| x.env == env_id && x.tab == t)),
            server: server.as_deref(),
        };
        let toast = cx.update_global::<Toasts, _>(|toasts, _| match update {
            Update::CommandEnded(ended) => toasts.notifier.on_command(&env_id, ended, facts),
            Update::Notify(notify) => toasts.notifier.on_notify(&env_id, notify, facts),
            _ => None,
        });
        if let Some(toast) = toast {
            Self::tell(toast, now_ms, cx);
        }
    }

    /// `toast` is shown by who the user chose, and heard with it.
    fn tell(toast: Toast, now_ms: u64, cx: &mut Context<Self>) {
        let kind = toast.kind;
        match AppConfig::get(cx).config().notify.show {
            Show::Zookeepr => match notices::get(cx).filter(|_| notices::possible(cx)) {
                Some(own) => own.update(cx, |own, cx| own.show(toast, cx)),
                None => Toasts::by_desktop(toast, cx),
            },
            Show::System => Toasts::by_desktop(toast, cx),
            Show::Sound | Show::Off => {}
        }
        Self::sound(kind, now_ms, cx);
    }

    /// Looks again when the next one is to be told; a timer may end a moment early.
    fn look_at_asks(now_ms: u64, cx: &mut Context<Self>) {
        let wait = cx.global::<Toasts>().notifier.next_due(now_ms);
        let look = wait.map(|wait| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(wait)).await;
                // The app or its window may be gone by now.
                let window = this.read_with(cx, |root, _| root.window).ok().flatten();
                let focused =
                    window.and_then(|window| cx.update_window(window, |_, window, _| window.is_window_active()).ok());
                let _ = this.by_itself(cx, |root, cx| root.tell_who_asks(focused == Some(true), cx));
            })
        });
        cx.update_global::<Toasts, _>(|toasts, _| toasts.look = look);
    }

    /// Tells of the agents that ask, once they stood for their moment and within the limits ([`Notifier::look`]).
    pub(super) fn tell_who_asks(&mut self, focused: bool, cx: &mut Context<Self>) {
        if !cx
            .try_global::<Toasts>()
            .is_some_and(|toasts| toasts.notifier.watches())
        {
            return;
        }
        let now_ms = self.now_ms(cx);
        // Out of the global while it looks: the facts read the app.
        let route = cx.global::<Toasts>().notifier.route();
        let mut notifier =
            cx.update_global::<Toasts, _>(|toasts, _| std::mem::replace(&mut toasts.notifier, Notifier::new(route)));
        let notify = AppConfig::get(cx).config().notify.clone();
        let envs = self.session.as_ref().map_or(&[][..], |s| &s.envs);
        let servers: HashMap<&str, String> = envs
            .iter()
            .filter_map(|conn| Some((conn.spec.id.as_str(), server_label(conn)?)))
            .collect();
        // Most looks have nothing to tell.
        let sessions = OnceCell::new();
        let now = |env: &str, terminal: &str| {
            let conn = envs.iter().find(|conn| conn.spec.id == env);
            let info = conn.and_then(|conn| conn.terminals.iter().find(|t| t.id.as_str() == terminal));
            (now_of(envs, env, terminal), info.is_some_and(|info| info.quiet))
        };
        let facts_of = |env: &str, terminal: &str, reason: AttentionReason| Facts {
            enabled: notify.wants(Kind::of(reason)),
            sounds: notify.show.sounds(),
            watched: focused && self.sees(env, terminal),
            now_ms,
            session: sessions
                .get_or_init(|| self.toast_sessions(cx))
                .iter()
                .find(|x| x.env == env && x.tab == terminal),
            server: servers.get(env).map(String::as_str),
        };
        let toasts = notifier.look(now_ms, now, facts_of);
        cx.update_global::<Toasts, _>(|toasts, _| toasts.notifier = notifier);
        for toast in toasts {
            Self::tell(toast, now_ms, cx);
        }
        Self::look_at_asks(now_ms, cx);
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
        let now = |env: &str, terminal: &str| now_of(&s.envs, env, terminal);
        let over = cx.update_global::<Toasts, _>(|toasts, _| toasts.notifier.over(seen, now));
        if over.is_empty() {
            return;
        }
        // Whoever showed them: the choice may have changed since.
        if let Some(own) = notices::get(cx) {
            own.update(cx, |own, cx| own.take(&over, cx));
        }
        (cx.global::<Toasts>().platform)(Order::Withdraw(over));
    }

    /// The app goes, and no click on its toasts would lead anywhere.
    pub(super) fn withdraw_every_toast(cx: &mut App) {
        if let Some(own) = notices::get(cx) {
            own.update(cx, |own, cx| own.clear(cx));
        }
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
