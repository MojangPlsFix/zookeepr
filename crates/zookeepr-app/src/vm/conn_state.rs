//! Connection state of one environment (M1.U15; PLAN §States, §Autostart 6, D7, D9, D10): the reconnect backoff,
//! the phase machine behind frozen frames, input gating and the banners, and the connection-scoped `app.view`.
//!
//! - **Backoff** (AC-CORE-22): after a failed attempt the next waits 0, 1, 2, 5, 10, then 30 s, and no 60 s window
//!   ever holds more than 5 attempts (the cap wins: attempts at 0, 1, 3, 8, 18, 60 s). A `welcome` resets the
//!   sequence. Every attempt spawns `zookeepr core connect`, which autostarts a missing core.
//! - **Phases**: a WSL environment whose core is not deployed stays [`Phase::NotDeployed`] (no attempt, M1.W2).
//!   Losing an established connection freezes and dims the frames, gates input and shows the reconnect banner;
//!   after `limits.disconnected_fallback_s` the banner becomes "Core not running" (AC-STATE-08, AC-STATE-09). A
//!   `welcome` clears both (AC-STATE-10); `persistence:"degraded"` keeps the degraded banner (AC-STATE-11).
//! - **Connect deadline** (M1.W3, AC-STATE-07): an attempt without `welcome` within
//!   `limits.wsl_connect_timeout_s` ends its link and backs off like any failed attempt. Until then the first
//!   attempt reports [`Phase::Starting`].
//! - **`app.view`** (AC-PROTO-38): `visible` is true only on the selected environment's connection while the
//!   window is shown; a push is sent only when it differs from the last one on that connection.
//! - **Update banner** (D11, DECISIONS "PTY holder now"): its action says the terminals keep running only when the
//!   core advertised [`PTY_HOLDER`] in its `welcome` or `refused`; restarting a core without it ends them.
//! - **A server** says why its link ended ([`End`]). What only the user can change is not tried again. One that stays
//!   away is tried only every [`SERVER_SLOW_MS`] in the end, and at once when the user is back ([`ConnState::hurry`]).
//!
//! - **Stopped elsewhere**: another app ended the core and everything in it on purpose. It is not started again before
//!   the user says so ([`ConnState::stop_elsewhere`]); any other end of a core, a restart too, reconnects.
//! - **A stopped distro** says so in its banner, which has the start ([`Banner::DistroStopped`]). Its first attempt after that
//!   is a start of its own ([`ConnState::start`]): how long it was away does not count.
//!
//! Pure: times are milliseconds on a monotonic clock the caller reads.

use std::collections::VecDeque;

use zookeepr_proto::handshake::PTY_HOLDER;

use crate::vm::env_chooser;
use crate::vm::server::End;
use crate::vm::server_state::ServerBanner;
use crate::vm::sign::Sign;

/// Nominal waits before the next attempt, by the number of failures in a row (the last repeats).
pub const BACKOFF_MS: [u64; 6] = [0, 1_000, 2_000, 5_000, 10_000, 30_000];
/// At most this many attempts …
pub const CAP_ATTEMPTS: usize = 5;
/// … in any window of this length.
pub const CAP_WINDOW_MS: u64 = 60_000;
/// `limits.disconnected_fallback_s`: the reconnect banner becomes "Core not running".
pub const FALLBACK_MS: u64 = 30_000;
/// `limits.wsl_connect_timeout_s`: an attempt without `welcome` by then is over.
pub const CONNECT_TIMEOUT_MS: u64 = 45_000;

/// A server that was away for [`SERVER_SLOW_AFTER_MS`] is tried only this often: each attempt starts a program and wakes
/// the network.
pub const SERVER_SLOW_MS: u64 = 300_000;
pub const SERVER_SLOW_AFTER_MS: u64 = 600_000;
/// Only a wait longer than this is cut short by [`ConnState::hurry`].
const HURRY_MS: u64 = 5_000;

/// `copy.window_title` (D30).
pub const WINDOW_TITLE: &str = "zookeepr";
/// `copy.window_title_attention`: the title with `{n}` blocked agents (D30, AC-TRAY-23).
pub const WINDOW_TITLE_ATTENTION: &str = "({n}) zookeepr";
/// `copy.window_title_reconnecting`.
pub const WINDOW_TITLE_RECONNECTING: &str = "zookeepr — reconnecting";
pub const DISCONNECTED_TEXT: &str = "Core disconnected, reconnecting…";
pub const NOT_RUNNING_TEXT: &str = "Core not running.";
pub const RESTART_CORE: &str = "Restart core";

/// Why nothing is added or cloned where no connection is live (a stopped distro, a lost core).
pub fn not_connected(env: &str) -> String {
    format!("{env} is not connected")
}
/// Why something has no answer: its connection ended first.
pub const LINK_ENDED: &str = "the connection ended";
/// `copy.stopped_elsewhere` and `copy.stopped_elsewhere_action`: another app on this computer stopped everything.
pub const STOPPED_TEXT: &str = "All terminals were stopped outside this window.";
pub const START_AGAIN: &str = "Start again";
/// `copy.tab_taken`: on a server, else in another app of this computer; and `copy.tab_taken_action`.
pub const TAKEN_TEXT: [&str; 2] = [
    "This terminal was opened on another computer.",
    "This terminal was opened in another zookeepr.",
];
pub const SHOW_HERE: &str = "Show it here";
/// The safe-mode banner (PLAN §States, D41): the core did not resume anything after crashing repeatedly.
pub const SAFE_MODE_TEXT: &str = "Core crashed repeatedly.";
/// Its action: `core.resume_all`.
pub const RESUME_ALL: &str = "Resume all";
pub const OPEN_LOGS: &str = "Open logs folder";
/// `copy.update_restarting_title`.
pub const UPDATE_RESTARTING_TEXT: &str = "Restarting the core…";
/// `copy.update_pending_title`.
pub const UPDATE_PENDING_TEXT: &str = "Core update pending.";
/// `welcome.warnings` / `core` event code: the core runs inside an outer kill-on-close launcher job (D10, S5 P4).
pub const OUTER_KILL_JOB: &str = "outer_kill_job";
/// `copy.outer_kill_job`: the degraded banner and tooltip line of an [`OUTER_KILL_JOB`] core.
pub const OUTER_KILL_JOB_TEXT: &str =
    "Closing the program that started zookeepr interrupts your terminals. They resume on the next start.";
/// `welcome.warnings` / `core` event code: Windows terminals run on the inbox ConPTY (D20).
pub const CONPTY_INBOX: &str = "conpty_inbox";
/// The muted tooltip line of a [`CONPTY_INBOX`] environment (PLAN §States "ConPTY degraded").
pub const CONPTY_INBOX_NOTE: &str = "Status degraded (inbox ConPTY)";

/// Reconnect timing: failures in a row and the times of the last [`CAP_ATTEMPTS`] attempts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Backoff {
    failures: usize,
    recent: VecDeque<u64>,
}

impl Backoff {
    /// When the next attempt may start, `now` being when the last one ended.
    pub fn next_at(&self, now: u64) -> u64 {
        let nominal = now.saturating_add(self.wait());
        self.full_until().map_or(nominal, |free| nominal.max(free))
    }

    /// What the failures in a row make the next attempt wait.
    fn wait(&self) -> u64 {
        BACKOFF_MS[self.failures.min(BACKOFF_MS.len() - 1)]
    }

    /// When the oldest of [`CAP_ATTEMPTS`] attempts leaves their window; `None` with fewer.
    fn full_until(&self) -> Option<u64> {
        let oldest = self.recent.front().filter(|_| self.recent.len() >= CAP_ATTEMPTS)?;
        Some(oldest + CAP_WINDOW_MS)
    }

    /// Whether the window holds as many attempts as it may at `now`.
    fn capped(&self, now: u64) -> bool {
        self.full_until().is_some_and(|free| free > now)
    }

    /// An attempt started at `at`.
    pub fn attempted(&mut self, at: u64) {
        if self.recent.len() >= CAP_ATTEMPTS {
            self.recent.pop_front();
        }
        self.recent.push_back(at);
    }

    /// The attempt ended without a `welcome`, or a welcomed connection was lost.
    pub fn failed(&mut self) {
        self.failures += 1;
    }

    /// A `welcome`: the next loss reconnects at once. The attempt history still counts toward the cap.
    pub fn succeeded(&mut self) {
        self.failures = 0;
    }
}

/// Where one environment's connection is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// A WSL environment whose core is not deployed yet: nothing is spawned.
    NotDeployed,
    /// The first attempt since the app started is running, until its `welcome` or its deadline; nothing was ever
    /// shown, so nothing is frozen (`Starting <env>`, AC-STATE-07).
    Starting,
    /// Welcomed and subscribed.
    Connected,
    /// No connection since `since` (the loss, or the first failed attempt); reconnecting with backoff.
    Disconnected { since: u64 },
    /// The core refused the handshake (another `proto`); only a restart helps (D11).
    Refused { live_terminals: u32 },
}

/// The banner above the terminal (`term.banner:<key>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Banner {
    /// "Core disconnected, reconnecting".
    Disconnected,
    /// "Core not running" with "Restart core" and "Open logs folder".
    NotRunning,
    /// Another app stopped the core: "Start again".
    Stopped,
    /// The distro called `name` does not run: "Start <name>".
    DistroStopped { name: String },
    /// It was started, or found running again, and its core has not answered yet; `setting_up`: zookeepr is being put there.
    DistroStarting { name: String, setting_up: bool },
    /// Another app shows the visible tab, on another `computer` or on this one: "Show it here".
    Taken { computer: bool },
    /// Terminals of this environment do not survive closing its WSL windows (D7), or, in an outer kill-on-close
    /// launcher job, closing that launcher (D10): `text` says which.
    Degraded { text: String },
    /// "Core update pending" with "Restart core (n terminals keep running)", or with "Restart core (ends n
    /// terminals)" when the core runs no PTY holder (`holder` false: its restart ends them).
    Update { live_terminals: u32, holder: bool },
    /// The update banner once confirmed: no action.
    Restarting,
    /// "Core crashed repeatedly" with "Resume all": nothing was resumed (D41).
    SafeMode,
    /// A server is not connected, or ends programs at logout (`vm/server_state.rs`).
    Server(ServerBanner),
}

impl Banner {
    /// The `ui_id` key: `term.banner:<key>`.
    pub fn key(&self) -> &'static str {
        match self {
            Banner::Disconnected => "disconnected",
            Banner::NotRunning => "reconnect_failed",
            Banner::Stopped => "stopped",
            Banner::DistroStopped { .. } => "distro_stopped",
            Banner::DistroStarting { .. } => "distro_starting",
            Banner::Taken { .. } => "taken",
            Banner::Degraded { .. } => "degraded",
            Banner::Update { .. } | Banner::Restarting => "update",
            Banner::SafeMode => "safe_mode",
            Banner::Server(banner) => banner.key,
        }
    }

    /// What is lost has the plug and what goes on the arc of work; what is only told, a stopped distro among it, has none.
    pub fn sign(&self) -> Option<Sign> {
        match self {
            Banner::Disconnected | Banner::NotRunning | Banner::Stopped => Some(Sign::Lost),
            Banner::DistroStarting { .. } | Banner::Restarting => Some(Sign::Works),
            Banner::SafeMode => Some(Sign::Failed),
            Banner::DistroStopped { .. } | Banner::Taken { .. } | Banner::Degraded { .. } | Banner::Update { .. } => {
                None
            }
            Banner::Server(banner) => banner.sign,
        }
    }

    pub fn text(&self) -> String {
        match self {
            Banner::Disconnected => DISCONNECTED_TEXT.to_owned(),
            Banner::NotRunning => NOT_RUNNING_TEXT.to_owned(),
            Banner::Stopped => STOPPED_TEXT.to_owned(),
            Banner::DistroStopped { name } => format!("{}.", env_chooser::stopped_text(name)),
            Banner::DistroStarting { name, setting_up } => env_chooser::starting_text(name, *setting_up),
            Banner::Taken { computer } => TAKEN_TEXT[usize::from(!computer)].to_owned(),
            Banner::Degraded { text } => text.clone(),
            Banner::Update { .. } => UPDATE_PENDING_TEXT.to_owned(),
            Banner::Restarting => UPDATE_RESTARTING_TEXT.to_owned(),
            Banner::SafeMode => SAFE_MODE_TEXT.to_owned(),
            Banner::Server(banner) => banner.text.clone(),
        }
    }

    /// The banner's actions, in order.
    pub fn actions(&self) -> Vec<String> {
        match self {
            Banner::Disconnected | Banner::Degraded { .. } | Banner::DistroStarting { .. } => Vec::new(),
            Banner::Stopped => vec![START_AGAIN.to_owned()],
            Banner::DistroStopped { name } => vec![env_chooser::start_label(name)],
            Banner::Taken { .. } => vec![SHOW_HERE.to_owned()],
            Banner::NotRunning => vec![RESTART_CORE.to_owned(), OPEN_LOGS.to_owned()],
            Banner::Update {
                live_terminals,
                holder: true,
            } => vec![restart_core_action(*live_terminals)],
            Banner::Update {
                live_terminals,
                holder: false,
            } => vec![restart_core_ends_action(*live_terminals)],
            Banner::SafeMode => vec![RESUME_ALL.to_owned()],
            Banner::Restarting => Vec::new(),
            Banner::Server(banner) => banner.actions.iter().map(|(label, _)| (*label).to_owned()).collect(),
        }
    }
}

/// The degraded-persistence line, shared by the banner and the environment tooltip (AC-STATE-11).
pub fn degraded_text(env: &str) -> String {
    format!("Terminals in {env} end when its WSL windows close.")
}

/// The title of a connected window: `(N) zookeepr` with N blocked agents, `zookeepr` for none (AC-TRAY-23).
pub fn window_title(blocked: u32) -> String {
    if blocked == 0 {
        WINDOW_TITLE.to_owned()
    } else {
        WINDOW_TITLE_ATTENTION.replace("{n}", &blocked.to_string())
    }
}

/// `copy.restart_core_action`, `copy.restart_core_action_one`.
pub fn restart_core_action(live_terminals: u32) -> String {
    match live_terminals {
        1 => "Restart core (1 terminal keeps running)".to_owned(),
        n => format!("Restart core ({n} terminals keep running)"),
    }
}

/// `copy.restart_core_ends_action`: the action for a core that owns its PTYs (no [`PTY_HOLDER`]).
pub fn restart_core_ends_action(live_terminals: u32) -> String {
    match live_terminals {
        1 => "Restart core (ends 1 terminal)".to_owned(),
        n => format!("Restart core (ends {n} terminals)"),
    }
}

/// What the connection shows on this environment (`app.view`, connection-scoped).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnvView {
    pub visible: bool,
    pub focused: bool,
    pub selected_project: Option<String>,
    /// Its core counts the changed lines of this one alone.
    pub selected_worktree: Option<String>,
    pub visible_terminal: Option<String>,
}

/// The window and selection the `app.view` pushes are computed from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewInput<'a> {
    /// The window is shown (not closed to the tray, not minimized).
    pub shown: bool,
    pub focused: bool,
    pub selected_env: &'a str,
    pub selected_project: Option<&'a str>,
    pub selected_worktree: Option<&'a str>,
    pub visible_terminal: Option<&'a str>,
}

/// The `app.view` for environment `env` (AC-PROTO-38): only the selected environment, while shown, is visible.
pub fn view_for(env: &str, input: &ViewInput<'_>) -> EnvView {
    if !input.shown || env != input.selected_env {
        return EnvView::default();
    }
    EnvView {
        visible: true,
        focused: input.focused,
        selected_project: input.selected_project.map(str::to_owned),
        selected_worktree: input.selected_worktree.map(str::to_owned),
        visible_terminal: input.visible_terminal.map(str::to_owned),
    }
}

/// Where a "Restart core" of a refusing core (the update banner, AC-UPG-11) stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Restart {
    #[default]
    None,
    /// The refusing core was asked to restart on the current link: its end is expected, not a failure.
    Asked,
    /// The old core is gone; refusals (it may still drain) reconnect with the backoff until a `welcome`.
    Reconnecting,
}

/// One environment's connection state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnState {
    phase: Phase,
    backoff: Backoff,
    /// The welcomed core reported `persistence:"degraded"`.
    degraded: bool,
    /// The core is in safe mode: it resumed nothing after crashing repeatedly (D41).
    safe_mode: bool,
    /// The core's last `warnings` (`welcome`, then `core` events).
    warnings: Vec<String>,
    /// The last `app.view` sent on the current connection.
    sent_view: Option<EnvView>,
    /// When the running attempt is over without a `welcome`; `None` once it was answered or ended.
    deadline: Option<u64>,
    /// Why the last attempt or connection to a server ended; `None` for any other environment, and once it is tried again.
    end: Option<End>,
    /// The last [`ConnState::end`], kept while the server is tried again and until it is connected.
    reason: Option<End>,
    /// The user started the last attempt.
    asked: bool,
    /// Another app stopped the core, and nobody here has started it again.
    stopped: bool,
    /// With `stopped`: it removed zookeepr there.
    removed: bool,
    /// The running attempt is the first one of a distro that was stopped.
    starting: bool,
    /// "Restart core" was chosen on the update banner: once the refusing core is gone, reconnect (the app's own
    /// build autostarts) instead of staying refused.
    restart: Restart,
    /// Update pending (M5.D1): the welcomed core runs another build and refused the silent restart with this many
    /// live terminals; the update banner shows until the user confirms.
    update: Option<u32>,
    /// The user confirmed that update: the core drains, and the bar says so until the link ends.
    restarting: bool,
    /// The core's terminals run in a PTY holder ([`PTY_HOLDER`] in its last `welcome` or `refused`): they keep
    /// running across its restart.
    holder: bool,
}

impl ConnState {
    /// A connection that is attempted at once; `deployed` is false for a WSL environment without its core.
    pub fn new(deployed: bool) -> ConnState {
        ConnState {
            phase: if deployed { Phase::Starting } else { Phase::NotDeployed },
            backoff: Backoff::default(),
            degraded: false,
            safe_mode: false,
            warnings: Vec::new(),
            sent_view: None,
            deadline: None,
            end: None,
            reason: None,
            asked: false,
            stopped: false,
            removed: false,
            starting: false,
            restart: Restart::None,
            update: None,
            restarting: false,
            holder: false,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// An attempt (a `core connect` spawn) starts at `now`; it must be welcomed by [`ConnState::welcome_deadline`].
    pub fn attempt(&mut self, now: u64) {
        self.backoff.attempted(now);
        self.stopped = false;
        self.end = None;
        self.deadline = Some(now.saturating_add(CONNECT_TIMEOUT_MS));
    }

    /// The attempt that just started is the user's, or the app's own.
    pub fn set_asked(&mut self, asked: bool) {
        self.asked = asked;
    }

    /// Whether the user started the last attempt.
    pub fn asked(&self) -> bool {
        self.asked
    }

    /// Another app ends the core for good, and with `removed` takes zookeepr away; its link ends next.
    pub fn stop_elsewhere(&mut self, removed: bool) {
        self.stopped = true;
        self.removed = removed;
    }

    /// Whether another app removed zookeepr there, when [`ConnState::is_stopped`].
    pub fn is_removed(&self) -> bool {
        self.removed
    }

    /// Whether another app stopped the core, and nobody here has started it again.
    pub fn is_stopped(&self) -> bool {
        self.stopped && self.frozen()
    }

    /// The server's link ends because of `end`; [`ConnState::lost`] follows.
    pub fn ended_by(&mut self, end: End) {
        self.reason = Some(end.clone());
        self.end = Some(end);
    }

    /// What ended the last connection does not hold any more.
    pub fn forget_end(&mut self) {
        self.end = None;
        self.reason = None;
    }

    /// Why the server was last not connected, also while it is tried again.
    pub fn reason(&self) -> Option<&End> {
        self.reason.as_ref()
    }

    /// Why the server is not connected.
    pub fn end(&self) -> Option<&End> {
        self.end.as_ref()
    }

    /// The user is back at `now`, and perhaps the network with him: a server that waits long for its next attempt starts the
    /// backoff again, with an attempt now. Whether it does.
    pub fn hurry(&mut self, now: u64) -> bool {
        let Phase::Disconnected { since } = self.phase else {
            return false;
        };
        let retries = !self.stopped && self.end.as_ref().is_some_and(End::retries);
        if !retries || self.backoff.capped(now) || self.server_wait(since, now) <= HURRY_MS {
            return false;
        }
        self.backoff.succeeded();
        self.phase = Phase::Disconnected { since: now };
        true
    }

    /// How long a server that is away `since` waits at `now` for its next attempt.
    fn server_wait(&self, since: u64, now: u64) -> u64 {
        if now.saturating_sub(since) >= SERVER_SLOW_AFTER_MS {
            SERVER_SLOW_MS
        } else {
            self.backoff.wait()
        }
    }

    /// When the running attempt ends unless welcomed, so the caller arms one timer; `None` when no attempt waits.
    pub fn welcome_deadline(&self) -> Option<u64> {
        self.deadline
    }

    /// The running attempt got no `welcome` by `now` and is to be ended with [`ConnState::lost`].
    pub fn timed_out(&self, now: u64) -> bool {
        self.deadline.is_some_and(|at| now >= at)
    }

    /// The core said `welcome`.
    pub fn welcomed(&mut self, degraded: bool) {
        self.deadline = None;
        self.starting = false;
        self.restart = Restart::None;
        self.update = None;
        self.restarting = false;
        self.reason = None;
        self.phase = Phase::Connected;
        self.degraded = degraded;
        self.backoff.succeeded();
        self.sent_view = None;
    }

    /// The core refused the handshake.
    pub fn refused(&mut self, live_terminals: u32) {
        self.deadline = None;
        self.starting = false;
        self.phase = Phase::Refused { live_terminals };
        self.reason = None;
        self.sent_view = None;
    }

    /// The core's `features` (`welcome`, `refused`): whether it runs a PTY holder.
    pub fn set_features(&mut self, features: &[String]) {
        self.holder = features.iter().any(|f| f == PTY_HOLDER);
    }

    /// The welcomed core refused the silent restart with `live_terminals` live (the update banner), or the update
    /// is no longer pending (`None`: the user confirmed).
    pub fn set_update(&mut self, live_terminals: Option<u32>) {
        self.update = live_terminals;
        self.restarting = false;
    }

    /// The user confirmed the update banner.
    pub fn restarting(&mut self) {
        self.restarting = true;
    }

    /// Whether the welcomed core said that its terminals can end with something else.
    pub fn degraded(&self) -> bool {
        self.degraded
    }

    /// A `core` event updated the persistence marker.
    pub fn set_degraded(&mut self, degraded: bool) {
        self.degraded = degraded;
    }

    /// The core reported (`welcome`, `core` event) whether it is in safe mode.
    pub fn set_safe_mode(&mut self, safe_mode: bool) {
        self.safe_mode = safe_mode;
    }

    /// The core reported its `warnings` (`welcome`, `core` event).
    pub fn set_warnings(&mut self, warnings: &[String]) {
        warnings.clone_into(&mut self.warnings);
    }

    pub fn warned(&self, code: &str) -> bool {
        self.warnings.iter().any(|w| w == code)
    }

    /// The bridge ended (EOF, spawn failure, or no `welcome`) at `now`. The loss of a welcomed connection is not a
    /// failed attempt: its first reconnect waits 0 s, and so does the end of a refusing core the user restarted.
    /// A refusing core leaves the update banner up unless the user restarted it; a refusal after that restart (the
    /// old core still draining) reconnects with the backoff.
    pub fn lost(&mut self, now: u64) {
        self.sent_view = None;
        self.deadline = None;
        self.starting = false;
        let refused = matches!(self.phase, Phase::Refused { .. });
        let expected = refused && self.restart == Restart::Asked;
        if self.phase != Phase::Connected && !expected {
            self.backoff.failed();
        }
        if refused && self.restart != Restart::None {
            self.restart = Restart::Reconnecting;
        }
        self.phase = match self.phase {
            Phase::NotDeployed => Phase::NotDeployed,
            Phase::Refused { .. } if self.restart == Restart::Reconnecting => Phase::Disconnected { since: now },
            Phase::Refused { live_terminals } => Phase::Refused { live_terminals },
            Phase::Disconnected { since } => Phase::Disconnected { since },
            Phase::Starting | Phase::Connected => Phase::Disconnected { since: now },
        };
    }

    /// "Restart core": the next attempt starts at once, whatever the backoff said (the cap still holds). On the
    /// update banner (AC-UPG-11) the refusing core is asked to restart; its exit then reconnects.
    pub fn restart(&mut self) {
        self.backoff.succeeded();
        self.stopped = false;
        self.end = None;
        if matches!(self.phase, Phase::Refused { .. }) {
            self.restart = Restart::Asked;
        }
    }

    /// The user wants the core back at `now`: [`ConnState::restart`], and the time it was away counts from here, so that the
    /// banner answers the click. The caller starts the attempt.
    pub fn again(&mut self, now: u64) {
        self.restart();
        if let Phase::Disconnected { since } = &mut self.phase {
            *since = now;
        }
    }

    /// A distro that was stopped is connected at `now`: the user started it, or it runs again. Whatever its core was before,
    /// a refusing one too, is gone. The caller starts the attempt.
    pub fn start(&mut self, now: u64) {
        if matches!(self.phase, Phase::Refused { .. }) {
            self.phase = Phase::Disconnected { since: now };
        }
        self.again(now);
        self.starting = true;
    }

    /// The refusing core did not take the restart either: it stays, and so does the banner when it ends by itself.
    pub fn restart_refused(&mut self) {
        self.restart = Restart::None;
    }

    /// When to spawn the next `core connect`, `now` being when the last attempt ended; `None` when nothing is to be
    /// attempted, also when a server waits for the user ([`End::retries`]).
    pub fn retry_at(&self, now: u64) -> Option<u64> {
        if self.stopped || self.end.as_ref().is_some_and(|end| !end.retries()) {
            return None;
        }
        match self.phase {
            Phase::Disconnected { since } if self.reason.is_some() => {
                let nominal = now.saturating_add(self.server_wait(since, now));
                Some(self.backoff.next_at(now).max(nominal))
            }
            Phase::Disconnected { .. } => Some(self.backoff.next_at(now)),
            Phase::NotDeployed | Phase::Starting | Phase::Connected | Phase::Refused { .. } => None,
        }
    }

    /// Whether nobody waits for the core at `now`: it is not tried by itself any more, or the window says that it does not run.
    pub fn given_up(&self, now: u64) -> bool {
        if self.starting {
            return false;
        }
        match self.phase {
            Phase::NotDeployed | Phase::Refused { .. } => true,
            Phase::Disconnected { since } => now.saturating_sub(since) >= FALLBACK_MS || self.retry_at(now).is_none(),
            Phase::Starting | Phase::Connected => false,
        }
    }

    /// Frames are frozen and dimmed, and keystrokes are not sent (AC-STATE-08).
    pub fn frozen(&self) -> bool {
        matches!(self.phase, Phase::Disconnected { .. })
    }

    /// Input may go to the core.
    pub fn accepts_input(&self) -> bool {
        self.phase == Phase::Connected
    }

    /// The banner at `now` for environment `env` (its display name).
    pub fn banner(&self, now: u64, env: &str) -> Option<Banner> {
        match self.phase {
            _ if self.starting => Some(Banner::DistroStarting {
                name: env.to_owned(),
                setting_up: false,
            }),
            Phase::Disconnected { .. } if self.stopped => Some(Banner::Stopped),
            Phase::Disconnected { since } if now.saturating_sub(since) >= FALLBACK_MS => Some(Banner::NotRunning),
            Phase::Disconnected { .. } => Some(Banner::Disconnected),
            Phase::Refused { live_terminals } => Some(Banner::Update {
                live_terminals,
                holder: self.holder,
            }),
            Phase::Connected if self.safe_mode => Some(Banner::SafeMode),
            Phase::Connected if self.update.is_some() && self.restarting => Some(Banner::Restarting),
            Phase::Connected if self.update.is_some() => Some(Banner::Update {
                live_terminals: self.update.unwrap_or_default(),
                holder: self.holder,
            }),
            Phase::Connected if self.degraded => Some(Banner::Degraded {
                text: self.degraded_line(env),
            }),
            Phase::NotDeployed | Phase::Starting | Phase::Connected => None,
        }
    }

    /// The degraded banner's text, also the tooltip's first line.
    fn degraded_line(&self, env: &str) -> String {
        if self.warned(OUTER_KILL_JOB) {
            OUTER_KILL_JOB_TEXT.to_owned()
        } else {
            degraded_text(env)
        }
    }

    /// The muted second line of the environment's rail tooltip at `now`: the degraded banner's text, then
    /// [`CONPTY_INBOX_NOTE`] on the inbox ConPTY (AC-STATE-11, AC-STATE-17, AC-STATE-18), one per line.
    pub fn note(&self, now: u64, env: &str) -> Option<String> {
        let degraded = match self.banner(now, env) {
            Some(Banner::Degraded { text }) => Some(text),
            // The safe-mode and update banners of a connected core take the banner's place, not the tooltip's line.
            Some(Banner::SafeMode | Banner::Update { .. }) if self.degraded && self.phase == Phase::Connected => {
                Some(self.degraded_line(env))
            }
            _ => None,
        };
        let conpty = (self.phase == Phase::Connected && self.warned(CONPTY_INBOX)).then_some(CONPTY_INBOX_NOTE);
        match (degraded, conpty) {
            (Some(text), Some(conpty)) => Some(format!("{text}\n{conpty}")),
            (Some(text), None) => Some(text),
            (None, conpty) => conpty.map(str::to_owned),
        }
    }

    /// When the banner changes by time alone (the "Core not running" fallback), so the caller arms one timer.
    pub fn banner_changes_at(&self, now: u64) -> Option<u64> {
        match self.phase {
            Phase::Disconnected { since }
                if self.reason.is_none() && !self.stopped && !self.starting && now < since + FALLBACK_MS =>
            {
                Some(since + FALLBACK_MS)
            }
            _ => None,
        }
    }

    /// The window title while this environment is selected, `blocked` agents waiting across the connected
    /// environments (AC-TRAY-23); the reconnect title carries no count.
    pub fn title(&self, blocked: u32) -> String {
        if self.frozen() && !self.stopped {
            WINDOW_TITLE_RECONNECTING.to_owned()
        } else {
            window_title(blocked)
        }
    }

    /// The last `app.view` pushed on the current connection.
    pub fn sent_view(&self) -> Option<&EnvView> {
        self.sent_view.as_ref()
    }

    /// The `app.view` to push on this connection, when connected and different from the last push.
    pub fn view_push(&mut self, view: EnvView) -> Option<EnvView> {
        if self.phase != Phase::Connected || self.sent_view.as_ref() == Some(&view) {
            return None;
        }
        self.sent_view = Some(view.clone());
        Some(view)
    }
}

#[cfg(test)]
mod tests;
