//! OS notifications (M3.U9; D30, D28a; PLAN §Attention and notifications): what the app's toasts say, when it
//! raises one, and which tab a click opens.
//!
//! - The daemon decides when an agent asks for the user (`attention`, M3.A11: it entered blocked or error, or has a
//!   new result, while its tab is not watched; at most one per terminal per 5 s). The app turns each such event
//!   into a toast from the `[copy]` templates (AC-TRAY-17).
//! - `notify` events (OSC 9/777, `zookeepr notify`) become toasts too, under the same limit of one toast per
//!   terminal per `limits.notify_rate_limit_s`, counted from that terminal's last toast of either kind.
//! - The end of a long command of the user's (`command_ended`) becomes one too (AC-NOTIF-23), under the same limits.
//! - What an agent asks for or has done is told once it stood for [`SETTLE_MS`] ([`Notifier::hold`], AC-NOTIF-26).
//! - `notify.show` says who shows a toast and plays its sound (`ui/root/toasts.rs`): zookeepr's own window ([`Card`],
//!   `vm/notices.rs`), the desktop, or nobody.
//! - `notify.show = "off"` raises none (AC-NOTIF-07), nor does the switch of its kind (AC-NOTIF-24); neither does a terminal whose tab is shown in the
//!   focused window (AC-NOTIF-04). Tray-only, nothing is watched (AC-NOTIF-08).
//! - A notification goes by itself once the user looked at the agent or it goes on ([`Notifier::over`], AC-NOTIF-22),
//!   and all of them when the app goes: nobody would answer a click.
//! - The payload names the terminal, never a tab index: a click resolves it against the current lists to its
//!   environment, project, worktree and tab (AC-NOTIF-09, AC-NOTIF-13).
//! - Route (D28a, AC-TRAY-19): Linux sets the Huddle image as the freedesktop `app_icon`; Windows relies on the
//!   registry AUMID's `IconUri` when it reads back as the Huddle image, else each toast carries it as
//!   `appLogoOverride`.
//!
//! The platform calls are `notify_sys`; the encodings (toast XML, file URI, the image) are `vm::toast`.

use std::collections::{HashMap, VecDeque};

use zookeepr_proto::model::{StatusView, Style, Word};
use zookeepr_proto::notify::{Attention, AttentionReason, CommandEnded, Notify};

use crate::vm::agents::{DOT, Session};
use crate::vm::session::Target;
use crate::vm::status::sanitize_msg;
use crate::vm::tabs::{Harness, TabStatus, short_name};
use crate::vm::trust::NotifyBudget;

/// The AppUserModelID Windows toasts are raised under. The app registers it in `HKCU` ([`AUMID_KEY`]:
/// `DisplayName`, `IconUri`), so uninstalled builds show toasts too; `install.ps1`'s Start-menu shortcut carries the
/// same id (M5.B2).
pub const AUMID: &str = "zookeepr.app";
/// The `HKCU` key registering [`AUMID`].
pub const AUMID_KEY: &str = r"Software\Classes\AppUserModelId\zookeepr.app";
/// The app name a toast shows (the AUMID's `DisplayName`, the freedesktop `app_name`).
pub const APP_NAME: &str = crate::vm::tray::TITLE;
/// `limits.notify_rate_limit_s`, in ms.
pub const RATE_LIMIT_MS: u64 = 5_000;
/// Clicks resolve for this many recent toasts; an older one that still stands in the desktop's list is taken back.
pub const KEPT: usize = 64;
/// An `attention` for a terminal the app does not list yet waits this long (ms) for its listing.
pub const DEFER_MS: u64 = 10_000;
/// At most this many `attention` events of an environment wait.
const DEFERRED: usize = KEPT;
/// `limits.notify_settle_s`, in ms: an agent that asks or is done for less than that is not told of.
pub const SETTLE_MS: u64 = 1_000;
/// The longest command a notification shows, in characters.
const COMMAND_MAX: usize = 60;
/// The longest project name a server's notification shows, in characters: its own name follows on the same line.
const PROJECT_MAX: usize = 40;

/// Whether `agent.mark_unread` applies to the agent with status `view`: its latest turn ended done or failed
/// ([`zookeepr_proto::model::AgentStatus::result`]) and that result was seen.
pub fn can_mark_unread(view: &StatusView) -> bool {
    view.status.result().is_some() && view.seen
}

/// The session `agent.mark_unread` acts on: the one of `row` (its tab: the menu's, or the keyboard's in Attention or Agents), else of
/// the `visible` tab (environment, tab). `None` unless its result can be marked and it is not drawn from a snapshot.
pub fn mark_target<'a>(
    sessions: &'a [Session],
    row: Option<&str>,
    visible: Option<(&str, &str)>,
) -> Option<&'a Session> {
    let found = match row {
        Some(tab) => sessions.iter().find(|s| s.tab == tab),
        None => {
            let (env, tab) = visible?;
            sessions.iter().find(|s| s.env == env && s.tab == tab)
        }
    };
    found.filter(|s| s.markable && !s.stale)
}

/// What raised a toast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Blocked,
    Error,
    Done,
    /// A long command ended.
    Command {
        failed: bool,
    },
    /// A `notify` event.
    Notify,
}

impl Kind {
    /// What an agent asks for; one of a newer core still asks for the user.
    pub fn of(reason: AttentionReason) -> Kind {
        match reason {
            AttentionReason::Blocked | AttentionReason::Unknown => Kind::Blocked,
            AttentionReason::Error => Kind::Error,
            AttentionReason::Done => Kind::Done,
        }
    }

    pub fn of_command(ended: &CommandEnded) -> Kind {
        Kind::Command {
            failed: ended.code.is_some_and(|code| code != 0),
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Kind::Blocked => "blocked",
            Kind::Error => "error",
            Kind::Done => "done",
            Kind::Command { .. } => "command",
            Kind::Notify => "notify",
        }
    }
}

/// How the toast shows the Huddle image (D28a); the recorded platform call names it (AC-TRAY-19).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// Windows: the registry AUMID's `IconUri`; the toast sets no `appLogoOverride`.
    AumidIconUri,
    /// Windows: the toast's `appLogoOverride` image.
    AppLogoOverride,
    /// Linux: the `org.freedesktop.Notifications` `app_icon`.
    FdoAppIcon,
}

impl Route {
    /// For a desktop that is told of none.
    pub const NONE: Route = if cfg!(windows) {
        Route::AppLogoOverride
    } else {
        Route::FdoAppIcon
    };

    pub const fn name(self) -> &'static str {
        match self {
            Route::AumidIconUri => "aumid_icon_uri",
            Route::AppLogoOverride => "app_logo_override",
            Route::FdoAppIcon => "fdo_app_icon",
        }
    }
}

/// The Windows route: the registry `IconUri` when it is verified, else `appLogoOverride`.
pub const fn windows_route(icon_uri_verified: bool) -> Route {
    if icon_uri_verified {
        Route::AumidIconUri
    } else {
        Route::AppLogoOverride
    }
}

/// Whether this instance registers the AUMID, whose `IconUri` names a file that is `there`. The key is the user's, one
/// for every instance: one with its own `ZOOKEEPR_HOME` (a dev build, a test) leaves an icon that works, whoever wrote it.
/// One that is gone it replaces: the installed app may have such a home too, set for the whole user.
pub const fn registers_aumid(own_home: bool, there: bool) -> bool {
    !(own_home && there)
}

/// Whether the AUMID's `IconUri` is the Huddle image: the value read back (`read`) is `icon`, which exists.
pub fn icon_uri_verified(read: Option<&str>, icon: &str, exists: bool) -> bool {
    exists && read == Some(icon)
}

/// One toast, the payload every platform shows (AC-TRAY-17).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toast {
    /// Identifies the toast in a click.
    pub id: u64,
    pub kind: Kind,
    pub env: String,
    pub terminal: Option<String>,
    pub title: String,
    pub body: String,
    pub attribution: Option<String>,
    pub route: Route,
    /// The desktop makes no sound of its own with it: zookeepr's are on.
    pub silent: bool,
    pub card: Card,
}

/// The same as zookeepr's own notification says it, which draws the sign and who it is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    /// None for what a program says by `notify`, and for a command that ended without saying how.
    pub sign: Option<TabStatus>,
    /// The program of its tab, and the icon and colour the user gave that.
    pub program: Harness,
    pub style: Style,
    pub title: String,
    pub body: String,
    /// Its project and environment.
    pub place: Option<String>,
}

/// What the platform is told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Order {
    Show(Box<Toast>),
    /// The toasts with these ids go, from the screen and from the desktop's list of past ones.
    Withdraw(Vec<u64>),
    /// Every toast of this app goes, before the app does.
    WithdrawAll,
}

/// What an environment says of the terminal a toast was raised for.
#[derive(Clone, Copy, Debug)]
pub enum Now<'a> {
    /// Nothing: its lists are not live.
    Unknown,
    /// The terminal is closed.
    Gone,
    Open(Option<&'a StatusView>),
}

/// Whether the agent that raised a toast for `kind` no longer asks for that: it goes on, its result was seen (on another
/// screen too), or its terminal is closed. What a command or a program told by `notify` waits for the user's look alone.
fn answered(kind: Kind, now: Now<'_>) -> bool {
    let status = match now {
        Now::Unknown => return false,
        Now::Gone => return true,
        Now::Open(status) => status,
    };
    match kind {
        Kind::Blocked => !status.is_some_and(|view| view.status.word == Some(Word::Blocked)),
        Kind::Error | Kind::Done => !status.is_some_and(|view| view.status.result().is_some() && !view.seen),
        Kind::Command { .. } | Kind::Notify => false,
    }
}

/// Whether an agent that raised `attention` a moment ago no longer asks for that, by what `now` says of its terminal. One
/// that is not listed may not be listed yet.
pub fn passed(attention: &Attention, now: Now<'_>) -> bool {
    let known = attention.reason != AttentionReason::Unknown && matches!(now, Now::Open(_));
    known && answered(Kind::of(attention.reason), now)
}

/// What the app knows when an event arrives.
#[derive(Clone, Copy, Debug)]
pub struct Facts<'a> {
    /// Whether the user wants this notice ([`crate::vm::config::Notify::wants`]).
    pub enabled: bool,
    /// zookeepr plays its own sound, so the toast is silent ([`crate::vm::config::Show::sounds`]).
    pub sounds: bool,
    /// The terminal's tab is shown in the focused window.
    pub watched: bool,
    pub now_ms: u64,
    /// The terminal's session, when the app lists it.
    pub session: Option<&'a Session>,
    /// The environment's label when it is a server, which has a limit of its own and is always named.
    pub server: Option<&'a str>,
}

impl Facts<'_> {
    fn quiet(&self) -> bool {
        !self.enabled || self.watched
    }
}

/// `copy.toast_title_blocked`, `toast_title_error`, `toast_title_done` with `{worktree}` = the session's label.
fn title(reason: AttentionReason, label: &str) -> String {
    match reason {
        AttentionReason::Blocked => format!("{label} waits for you"),
        AttentionReason::Error => format!("{label} hit an error"),
        AttentionReason::Done => format!("{label} is done"),
        AttentionReason::Unknown => format!("{label} needs you"),
    }
}

/// `copy.toast_body`: the sanitized status message, else the tab title, else the program's name.
fn body(session: &Session) -> String {
    session
        .msg
        .clone()
        .or_else(|| Some(sanitize_msg(&session.title)).filter(|t| !t.is_empty()))
        .unwrap_or_else(|| session.harness.name().to_owned())
}

/// `copy.toast_attribution` (`{harness} · {project} · {env}`); a terminal outside every project has no project.
fn attribution(session: &Session, server: bool) -> String {
    [session.harness.name(), &place(session, server)].join(DOT)
}

/// `copy.notice_place` (`{project} · {env}`).
fn place(session: &Session, server: bool) -> String {
    let project = |name: &str| {
        if server {
            short_name(name, PROJECT_MAX)
        } else {
            sanitize_msg(name)
        }
    };
    let mut parts: Vec<String> = session.project_name.as_deref().map(project).into_iter().collect();
    parts.push(sanitize_msg(&session.env_label));
    parts.join(DOT)
}

/// How long a command ran: `41 s`, `4 min 12 s`, `1 h 3 min`.
fn lasted(ms: u64) -> String {
    let s = ms / 1_000;
    match (s / 3_600, s / 60 % 60, s % 60) {
        (0, 0, s) => format!("{s} s"),
        (0, min, s) => format!("{min} min {s} s"),
        (h, min, _) => format!("{h} h {min} min"),
    }
}

/// Whether a toast at `at` still holds back the next one of its terminal at `now_ms`.
fn recent(at: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(at) < RATE_LIMIT_MS
}

/// A toast that was raised.
#[derive(Clone, Debug)]
struct Shown {
    id: u64,
    env: String,
    terminal: Option<String>,
    /// What it waits for; [`Kind::Notify`] for a reason of a newer core, whose end this app cannot tell.
    waits: Kind,
    /// Not taken back yet.
    stands: bool,
}

/// An `attention` that waits: to stand for a moment ([`Notifier::hold`]), or for its terminal to be listed.
#[derive(Clone, Debug)]
struct Deferred {
    env: String,
    attention: Attention,
    arrived_ms: u64,
    /// It is not looked at before.
    due_ms: u64,
}

/// The toasts raised so far: ids, the per-terminal limit for `notify`, and the click targets of recent toasts.
#[derive(Clone, Debug)]
pub struct Notifier {
    route: Route,
    next: u64,
    /// The last toast of each `(env, terminal)` that had one within the limit.
    last: HashMap<(String, Option<String>), u64>,
    /// The last [`KEPT`] toasts.
    shown: VecDeque<Shown>,
    /// Toasts that left `shown` and still stand somewhere.
    pushed_out: Vec<u64>,
    deferred: Vec<Deferred>,
    /// What the servers may still raise.
    servers: NotifyBudget,
}

impl Notifier {
    pub fn new(route: Route) -> Notifier {
        Notifier {
            route,
            next: 0,
            last: HashMap::new(),
            shown: VecDeque::new(),
            pushed_out: Vec::new(),
            deferred: Vec::new(),
            servers: NotifyBudget::default(),
        }
    }

    /// Whether an `attention` waits.
    pub fn has_deferred(&self) -> bool {
        !self.deferred.is_empty()
    }

    /// In how many ms the first `attention` that is held has stood for its moment; none that is due already, which waits
    /// for its tab to be listed.
    pub fn next_due(&self, now_ms: u64) -> Option<u64> {
        let waits = self.deferred.iter().filter_map(|d| d.due_ms.checked_sub(now_ms));
        waits.filter(|wait| *wait > 0).min()
    }

    /// Whether `attention` waits for [`SETTLE_MS`] first: an agent may go on by itself in the next moment. An error is
    /// told at once.
    pub fn hold(&mut self, env: &str, attention: &Attention, now_ms: u64) -> bool {
        let holds = attention.reason != AttentionReason::Error;
        if holds {
            self.defer(env, attention, now_ms, now_ms + SETTLE_MS);
        }
        holds
    }

    fn defer(&mut self, env: &str, attention: &Attention, arrived_ms: u64, due_ms: u64) {
        self.deferred
            .retain(|d| !(d.env == env && d.attention.terminal == attention.terminal));
        let mut waiting = self.deferred.iter().enumerate().filter(|(_, d)| d.env == env);
        if let Some((first, _)) = waiting.next()
            && waiting.count() + 1 == DEFERRED
        {
            self.deferred.remove(first);
        }
        self.deferred.push(Deferred {
            env: env.to_owned(),
            attention: attention.clone(),
            arrived_ms,
            due_ms,
        });
    }

    /// Delivers the deferred `attention` events that are due at `now_ms` and whose terminal is listed; `facts_of` reads the
    /// facts of one event, none where its agent went on. Those still unlisted wait, until [`DEFER_MS`] passed.
    pub fn retry_deferred<'a>(
        &mut self,
        now_ms: u64,
        mut facts_of: impl FnMut(&str, &Attention) -> Option<Facts<'a>>,
    ) -> Vec<Toast> {
        let waiting = std::mem::take(&mut self.deferred).into_iter();
        let (due, later): (Vec<Deferred>, _) = waiting.partition(|d| d.due_ms <= now_ms);
        self.deferred = later;
        let mut toasts = Vec::new();
        for Deferred {
            env,
            attention,
            arrived_ms,
            ..
        } in due
        {
            if now_ms.saturating_sub(arrived_ms) >= DEFER_MS {
                continue;
            }
            let Some(facts) = facts_of(&env, &attention) else {
                continue;
            };
            toasts.extend(self.on_attention(&env, &attention, facts));
            // Unlisted again: it is there with its first arrival time.
            let kept = self.deferred.last_mut();
            if let Some(kept) = kept.filter(|d| d.env == env && d.attention == attention) {
                kept.arrived_ms = arrived_ms;
            }
        }
        toasts
    }

    fn limited(&self, env: &str, terminal: Option<&str>, now_ms: u64) -> bool {
        self.last
            .get(&(env.to_owned(), terminal.map(str::to_owned)))
            .is_some_and(|&at| recent(at, now_ms))
    }

    /// The toast for the daemon's `attention` event in `env`, unless toasts are off, the tab is watched or the
    /// terminal had a toast less than 5 s ago. A terminal not listed yet defers the event until it is
    /// ([`Self::retry_deferred`]).
    pub fn on_attention(&mut self, env: &str, attention: &Attention, facts: Facts<'_>) -> Option<Toast> {
        if facts.quiet() || self.limited(env, Some(attention.terminal.as_str()), facts.now_ms) {
            return None;
        }
        let Some(session) = facts.session else {
            self.defer(env, attention, facts.now_ms, facts.now_ms);
            return None;
        };
        if facts.server.is_some() && !self.servers.take(env, facts.now_ms) {
            return None;
        }
        let payload = Payload {
            sign: Some(match attention.reason {
                AttentionReason::Error => TabStatus::Error,
                AttentionReason::Done => TabStatus::Done,
                AttentionReason::Blocked | AttentionReason::Unknown => TabStatus::Blocked,
            }),
            drawn: None,
            kind: Kind::of(attention.reason),
            title: title(attention.reason, &sanitize_msg(&session.label)),
            body: body(session),
            attribution: Some(attribution(session, facts.server.is_some())),
        };
        let toast = self.raise(env, Some(attention.terminal.as_str()), payload, facts);
        if attention.reason == AttentionReason::Unknown
            && let Some(shown) = self.shown.back_mut()
        {
            shown.waits = Kind::Notify;
        }
        Some(toast)
    }

    /// The toast for a `notify` event in `env`: its title (else the session's label, else the app name) and body,
    /// unless toasts are off, the tab is watched or its terminal had a toast less than 5 s ago.
    pub fn on_notify(&mut self, env: &str, notify: &Notify, facts: Facts<'_>) -> Option<Toast> {
        let terminal = notify.terminal.as_ref().map(|t| t.as_str());
        if facts.quiet() || self.limited(env, terminal, facts.now_ms) {
            return None;
        }
        if facts.server.is_some() && !self.servers.take(env, facts.now_ms) {
            return None;
        }
        let title = notify
            .title
            .as_deref()
            .map(sanitize_msg)
            .filter(|t| !t.is_empty())
            .or_else(|| facts.session.map(|s| sanitize_msg(&s.label)))
            .unwrap_or_else(|| facts.server.unwrap_or(APP_NAME).to_owned());
        let attributed = facts.session.map(|s| attribution(s, facts.server.is_some()));
        let payload = Payload {
            sign: None,
            drawn: None,
            kind: Kind::Notify,
            title,
            body: sanitize_msg(&notify.body),
            attribution: attributed.or_else(|| facts.server.map(str::to_owned)),
        };
        Some(self.raise(env, terminal, payload, facts))
    }

    /// The toast for the end of a long command in `env`, under the limits of the others: `✓ npm run build`, and how it went.
    pub fn on_command(&mut self, env: &str, ended: &CommandEnded, facts: Facts<'_>) -> Option<Toast> {
        let terminal = Some(ended.terminal.as_str());
        if facts.quiet() || self.limited(env, terminal, facts.now_ms) {
            return None;
        }
        if facts.server.is_some() && !self.servers.take(env, facts.now_ms) {
            return None;
        }
        let command = ended.command.as_deref().map(|command| short_name(command, COMMAND_MAX));
        let command = command.filter(|command| !command.is_empty());
        let command = command.as_deref().unwrap_or("A command");
        let (sign, went, status, now) = match ended.code {
            None => ("", "Ended after", None, "ended"),
            Some(0) => ("✓ ", "Worked, took", Some(TabStatus::Done), "is done"),
            Some(_) => ("✗ ", "Failed after", Some(TabStatus::Error), "failed"),
        };
        let time = lasted(ended.ms);
        let attributed = facts.session.map(|s| attribution(s, facts.server.is_some()));
        let payload = Payload {
            sign: status,
            drawn: Some((format!("{command} {now}"), format!("After {time}"))),
            kind: Kind::of_command(ended),
            title: format!("{sign}{command}"),
            body: format!("{went} {time}"),
            attribution: attributed.or_else(|| facts.server.map(str::to_owned)),
        };
        Some(self.raise(env, terminal, payload, facts))
    }

    fn raise(&mut self, env: &str, terminal: Option<&str>, payload: Payload, facts: Facts<'_>) -> Toast {
        let now_ms = facts.now_ms;
        self.next += 1;
        let terminal = terminal.map(str::to_owned);
        self.last.retain(|_, at| recent(*at, now_ms));
        self.last.insert((env.to_owned(), terminal.clone()), now_ms);
        if self.shown.len() == KEPT
            && let Some(oldest) = self.shown.pop_front()
            && oldest.stands
        {
            self.pushed_out.push(oldest.id);
        }
        self.shown.push_back(Shown {
            id: self.next,
            env: env.to_owned(),
            terminal: terminal.clone(),
            waits: payload.kind,
            stands: true,
        });
        let (title, body) = payload
            .drawn
            .unwrap_or_else(|| (payload.title.clone(), payload.body.clone()));
        let server = facts.server.is_some();
        let card = Card {
            sign: payload.sign,
            program: facts.session.map_or(Harness::Shell, |s| s.harness),
            style: facts.session.map(|s| s.style.clone()).unwrap_or_default(),
            title,
            body,
            place: facts
                .session
                .map(|s| place(s, server))
                .or_else(|| facts.server.map(str::to_owned)),
        };
        Toast {
            card,
            id: self.next,
            kind: payload.kind,
            env: env.to_owned(),
            terminal,
            title: payload.title,
            body: payload.body,
            attribution: payload.attribution,
            route: self.route,
            silent: facts.sounds,
        }
    }

    /// The `(env, terminal)` toast `id` was raised for, while it is one of the last [`KEPT`].
    pub fn clicked(&self, id: u64) -> Option<(&str, Option<&str>)> {
        self.shown
            .iter()
            .find(|shown| shown.id == id)
            .map(|shown| (shown.env.as_str(), shown.terminal.as_deref()))
    }

    /// Whether a toast may still stand on the screen or in the desktop's list.
    pub fn any_stands(&self) -> bool {
        !self.pushed_out.is_empty() || self.shown.iter().any(|shown| shown.stands)
    }

    /// The toasts to take back, each once (AC-NOTIF-22): those of the terminal the user has in front of them (`seen`:
    /// environment, terminal), those whose agent no longer asks by what `now` says of a terminal, and those too old
    /// for a click to lead anywhere.
    pub fn over<'a>(&mut self, seen: Option<(&str, &str)>, now: impl Fn(&str, &str) -> Now<'a>) -> Vec<u64> {
        let mut over = std::mem::take(&mut self.pushed_out);
        for shown in self.shown.iter_mut().filter(|shown| shown.stands) {
            let Some(terminal) = shown.terminal.as_deref() else {
                continue;
            };
            let env = shown.env.as_str();
            if seen == Some((env, terminal)) || answered(shown.waits, now(env, terminal)) {
                shown.stands = false;
                over.push(shown.id);
            }
        }
        over
    }
}

struct Payload {
    sign: Option<TabStatus>,
    /// `copy.notice_title_command` and `copy.notice_body_command`, where they differ from the title and the body.
    drawn: Option<(String, String)>,
    kind: Kind,
    title: String,
    body: String,
    attribution: Option<String>,
}

/// Where a click on a toast for `(env, terminal)` goes: the terminal's place in the current lists.
pub fn click_target(env: &str, terminal: Option<&str>, sessions: &[Session]) -> Option<Target> {
    let terminal = terminal?;
    sessions
        .iter()
        .find(|s| s.env == env && s.tab == terminal)
        .map(Target::of)
}

#[cfg(test)]
#[path = "attention_command_tests.rs"]
mod command_tests;
#[cfg(test)]
#[path = "attention_over_tests.rs"]
mod over_tests;
#[cfg(test)]
#[path = "attention_server_tests.rs"]
mod server_tests;
#[cfg(test)]
#[path = "attention_tests.rs"]
mod tests;
