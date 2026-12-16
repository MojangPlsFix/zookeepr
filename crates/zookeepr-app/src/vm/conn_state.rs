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
//!
//! Pure: times are milliseconds on a monotonic clock the caller reads.

use std::collections::VecDeque;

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

/// `copy.window_title` (D30).
pub const WINDOW_TITLE: &str = "zookeepr";
/// `copy.window_title_reconnecting`.
pub const WINDOW_TITLE_RECONNECTING: &str = "zookeepr — reconnecting";
/// `icons.disconnected` (U+EAD0), the banner glyph of every connection banner.
pub const DISCONNECTED_GLYPH: char = '\u{ead0}';
pub const DISCONNECTED_TEXT: &str = "Core disconnected, reconnecting";
pub const NOT_RUNNING_TEXT: &str = "Core not running";
pub const RESTART_CORE: &str = "Restart core";
pub const OPEN_LOGS: &str = "Open logs folder";
/// `copy.update_pending_title`.
pub const UPDATE_PENDING_TEXT: &str = "Core update pending";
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
        let wait = BACKOFF_MS[self.failures.min(BACKOFF_MS.len() - 1)];
        let nominal = now.saturating_add(wait);
        match self.recent.front() {
            Some(&oldest) if self.recent.len() >= CAP_ATTEMPTS => nominal.max(oldest + CAP_WINDOW_MS),
            _ => nominal,
        }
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
    /// Terminals of this environment do not survive closing its WSL windows (D7), or, in an outer kill-on-close
    /// launcher job, closing that launcher (D10): `text` says which.
    Degraded { text: String },
    /// "Core update pending" with "Restart core (n terminals; agents resume)".
    Update { live_terminals: u32 },
}

impl Banner {
    /// The `ui_id` key: `term.banner:<key>`.
    pub fn key(&self) -> &'static str {
        match self {
            Banner::Disconnected => "disconnected",
            Banner::NotRunning => "reconnect_failed",
            Banner::Degraded { .. } => "degraded",
            Banner::Update { .. } => "update",
        }
    }

    pub fn text(&self) -> String {
        match self {
            Banner::Disconnected => DISCONNECTED_TEXT.to_owned(),
            Banner::NotRunning => NOT_RUNNING_TEXT.to_owned(),
            Banner::Degraded { text } => text.clone(),
            Banner::Update { .. } => UPDATE_PENDING_TEXT.to_owned(),
        }
    }

    /// The banner's actions, in order.
    pub fn actions(&self) -> Vec<String> {
        match self {
            Banner::Disconnected | Banner::Degraded { .. } => Vec::new(),
            Banner::NotRunning => vec![RESTART_CORE.to_owned(), OPEN_LOGS.to_owned()],
            Banner::Update { live_terminals } => vec![restart_core_action(*live_terminals)],
        }
    }
}

/// The degraded-persistence line, shared by the banner and the environment tooltip (AC-STATE-11).
pub fn degraded_text(env: &str) -> String {
    format!("Terminals in {env} won't survive closing WSL windows")
}

/// `copy.restart_core_action`.
pub fn restart_core_action(live_terminals: u32) -> String {
    format!("Restart core ({live_terminals} terminals; agents resume)")
}

/// What the connection shows on this environment (`app.view`, connection-scoped).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnvView {
    pub visible: bool,
    pub focused: bool,
    pub selected_project: Option<String>,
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
    /// The core's last `warnings` (`welcome`, then `core` events).
    warnings: Vec<String>,
    /// The last `app.view` sent on the current connection.
    sent_view: Option<EnvView>,
    /// When the running attempt is over without a `welcome`; `None` once it was answered or ended.
    deadline: Option<u64>,
    /// "Restart core" was chosen on the update banner: once the refusing core is gone, reconnect (the app's own
    /// build autostarts) instead of staying refused.
    restart: Restart,
}

impl ConnState {
    /// A connection that is attempted at once; `deployed` is false for a WSL environment without its core.
    pub fn new(deployed: bool) -> ConnState {
        ConnState {
            phase: if deployed { Phase::Starting } else { Phase::NotDeployed },
            backoff: Backoff::default(),
            degraded: false,
            warnings: Vec::new(),
            sent_view: None,
            deadline: None,
            restart: Restart::None,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// An attempt (a `core connect` spawn) starts at `now`; it must be welcomed by [`ConnState::welcome_deadline`].
    pub fn attempt(&mut self, now: u64) {
        self.backoff.attempted(now);
        self.deadline = Some(now.saturating_add(CONNECT_TIMEOUT_MS));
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
        self.restart = Restart::None;
        self.phase = Phase::Connected;
        self.degraded = degraded;
        self.backoff.succeeded();
        self.sent_view = None;
    }

    /// The core refused the handshake.
    pub fn refused(&mut self, live_terminals: u32) {
        self.deadline = None;
        self.phase = Phase::Refused { live_terminals };
        self.sent_view = None;
    }

    /// A `core` event updated the persistence marker.
    pub fn set_degraded(&mut self, degraded: bool) {
        self.degraded = degraded;
    }

    /// The core reported its `warnings` (`welcome`, `core` event).
    pub fn set_warnings(&mut self, warnings: &[String]) {
        warnings.clone_into(&mut self.warnings);
    }

    fn warned(&self, code: &str) -> bool {
        self.warnings.iter().any(|w| w == code)
    }

    /// The bridge ended (EOF, spawn failure, or no `welcome`) at `now`. The loss of a welcomed connection is not a
    /// failed attempt: its first reconnect waits 0 s, and so does the end of a refusing core the user restarted.
    /// A refusing core leaves the update banner up unless the user restarted it; a refusal after that restart (the
    /// old core still draining) reconnects with the backoff.
    pub fn lost(&mut self, now: u64) {
        self.sent_view = None;
        self.deadline = None;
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
        if matches!(self.phase, Phase::Refused { .. }) {
            self.restart = Restart::Asked;
        }
    }

    /// When to spawn the next `core connect`, `now` being when the last attempt ended; `None` when nothing is to be
    /// attempted.
    pub fn retry_at(&self, now: u64) -> Option<u64> {
        match self.phase {
            Phase::Disconnected { .. } => Some(self.backoff.next_at(now)),
            Phase::NotDeployed | Phase::Starting | Phase::Connected | Phase::Refused { .. } => None,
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
            Phase::Disconnected { since } if now.saturating_sub(since) >= FALLBACK_MS => Some(Banner::NotRunning),
            Phase::Disconnected { .. } => Some(Banner::Disconnected),
            Phase::Refused { live_terminals } => Some(Banner::Update { live_terminals }),
            Phase::Connected if self.degraded => Some(Banner::Degraded {
                text: if self.warned(OUTER_KILL_JOB) {
                    OUTER_KILL_JOB_TEXT.to_owned()
                } else {
                    degraded_text(env)
                },
            }),
            Phase::NotDeployed | Phase::Starting | Phase::Connected => None,
        }
    }

    /// The muted second line of the environment's rail tooltip at `now`: the degraded banner's text, then
    /// [`CONPTY_INBOX_NOTE`] on the inbox ConPTY (AC-STATE-11, AC-STATE-17, AC-STATE-18), one per line.
    pub fn note(&self, now: u64, env: &str) -> Option<String> {
        let degraded = match self.banner(now, env) {
            Some(Banner::Degraded { text }) => Some(text),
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
            Phase::Disconnected { since } if now < since + FALLBACK_MS => Some(since + FALLBACK_MS),
            _ => None,
        }
    }

    /// The window title while this environment is selected.
    pub fn title(&self) -> &'static str {
        if self.frozen() {
            WINDOW_TITLE_RECONNECTING
        } else {
            WINDOW_TITLE
        }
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
mod tests {
    use super::*;

    const S: u64 = 1_000;

    /// AC-CORE-22: every attempt fails at once; attempts land at 0, 1, 3, 8, 18, 60 s and no 60 s window ever
    /// holds more than 5; a `welcome` resets the waits.
    #[test]
    fn backoff_sequence_and_cap() {
        let mut b = Backoff::default();
        let mut at = 0;
        let mut times = Vec::new();
        for _ in 0..12 {
            b.attempted(at);
            times.push(at);
            b.failed();
            at = b.next_at(at);
        }
        assert_eq!(&times[..6], &[0, S, 3 * S, 8 * S, 18 * S, 60 * S]);
        assert_eq!(&times[6..8], &[90 * S, 120 * S]);
        for (i, &start) in times.iter().enumerate() {
            let inside = times[i..].iter().filter(|&&t| t < start + CAP_WINDOW_MS).count();
            assert!(inside <= CAP_ATTEMPTS, "window from {start} holds {inside}");
        }
        b.succeeded();
        assert_eq!(b.next_at(500 * S), 500 * S);
        b.failed();
        assert_eq!(b.next_at(500 * S), 501 * S);
    }

    #[test]
    fn the_cap_holds_even_after_a_welcome() {
        let mut b = Backoff::default();
        for t in 0..5 {
            b.attempted(t * S);
            b.succeeded();
        }
        assert_eq!(b.next_at(5 * S), 60 * S);
        b.attempted(60 * S);
        assert_eq!(b.next_at(61 * S), 61 * S);
    }

    #[test]
    fn four_attempts_do_not_reach_the_cap() {
        let mut b = Backoff::default();
        for t in 0..4 {
            b.attempted(t);
        }
        assert_eq!(b.next_at(10), 10);
    }

    /// AC-STATE-08, AC-STATE-09, AC-STATE-10: loss freezes and gates; the banner falls back after 30 s; a welcome
    /// clears it.
    #[test]
    fn disconnect_banner_fallback_and_recovery() {
        let mut c = ConnState::new(true);
        assert_eq!(c.phase(), Phase::Starting);
        assert!(!c.frozen() && !c.accepts_input());
        assert_eq!(c.banner(0, "Linux"), None);
        assert_eq!(c.retry_at(0), None);
        c.attempt(0);
        c.welcomed(false);
        assert!(c.accepts_input() && !c.frozen());
        assert_eq!(c.title(), WINDOW_TITLE);
        assert_eq!(c.banner(5, "Linux"), None);

        c.lost(100 * S);
        assert!(c.frozen() && !c.accepts_input());
        assert_eq!(c.title(), WINDOW_TITLE_RECONNECTING);
        assert_eq!(c.retry_at(100 * S), Some(100 * S), "the first reconnect is immediate");
        assert_eq!(c.banner(100 * S, "Linux"), Some(Banner::Disconnected));
        assert_eq!(c.banner_changes_at(100 * S), Some(130 * S));
        c.attempt(100 * S);
        c.lost(101 * S);
        assert_eq!(
            c.phase(),
            Phase::Disconnected { since: 100 * S },
            "a failed retry keeps the loss time"
        );
        assert_eq!(c.retry_at(101 * S), Some(102 * S));
        assert_eq!(c.banner(130 * S - 1, "Linux"), Some(Banner::Disconnected));
        assert_eq!(c.banner(130 * S, "Linux"), Some(Banner::NotRunning));
        assert_eq!(c.banner_changes_at(130 * S), None);

        c.restart();
        assert_eq!(c.retry_at(131 * S), Some(131 * S), "Restart core retries at once");
        c.welcomed(false);
        assert_eq!(c.banner(140 * S, "Linux"), None);
        assert!(!c.frozen());
    }

    /// The connection state records its attempts, so the rolling cap holds the sixth failing attempt.
    #[test]
    fn conn_state_attempts_feed_the_cap() {
        let mut c = ConnState::new(true);
        let mut at = 0;
        let mut times = Vec::new();
        for _ in 0..6 {
            c.attempt(at);
            times.push(at);
            c.lost(at);
            at = c.retry_at(at).expect("retrying");
        }
        assert_eq!(times, [0, S, 3 * S, 8 * S, 18 * S, 60 * S]);
    }

    /// M1.W3: an attempt without `welcome` within `limits.wsl_connect_timeout_s` (45 s) ends and backs off; a
    /// retry gets a fresh deadline.
    #[test]
    fn no_welcome_within_45s_ends_attempt() {
        let mut c = ConnState::new(true);
        assert_eq!(c.welcome_deadline(), None, "no attempt yet");
        assert!(!c.timed_out(u64::MAX));
        c.attempt(2 * S);
        assert_eq!(c.welcome_deadline(), Some(47 * S));
        assert!(!c.timed_out(47 * S - 1));
        assert!(c.timed_out(47 * S));
        c.lost(47 * S);
        assert_eq!(c.phase(), Phase::Disconnected { since: 47 * S });
        assert_eq!(c.welcome_deadline(), None, "the ended attempt no longer waits");
        assert!(!c.timed_out(u64::MAX));
        assert_eq!(c.retry_at(47 * S), Some(48 * S), "a timed-out attempt is a failed one");

        c.attempt(48 * S);
        assert_eq!(c.welcome_deadline(), Some(93 * S));
        c.refused(0);
        assert_eq!(c.welcome_deadline(), None, "a refusal answers the attempt");
    }

    /// AC-STATE-07: the first attempt reports `Starting` until its `welcome`, or until its deadline ends it.
    #[test]
    fn phase_is_starting_until_welcome_or_deadline() {
        let mut c = ConnState::new(true);
        c.attempt(0);
        for now in [0, 44 * S, CONNECT_TIMEOUT_MS - 1] {
            assert!(!c.timed_out(now));
            assert_eq!(c.phase(), Phase::Starting);
            assert_eq!(c.banner(now, "Arch"), None);
            assert!(!c.frozen() && !c.accepts_input());
        }
        c.welcomed(false);
        assert_eq!(c.phase(), Phase::Connected);
        assert!(!c.timed_out(u64::MAX), "a welcomed attempt never times out");

        let mut c = ConnState::new(true);
        c.attempt(0);
        assert!(c.timed_out(CONNECT_TIMEOUT_MS));
        c.lost(CONNECT_TIMEOUT_MS);
        assert_eq!(
            c.phase(),
            Phase::Disconnected {
                since: CONNECT_TIMEOUT_MS
            }
        );
    }

    #[test]
    fn a_failed_first_attempt_is_a_disconnect() {
        let mut c = ConnState::new(true);
        c.attempt(7);
        c.lost(9);
        assert_eq!(c.phase(), Phase::Disconnected { since: 9 });
        assert_eq!(c.retry_at(9), Some(9 + S));
    }

    #[test]
    fn not_deployed_never_retries_or_banners() {
        let mut c = ConnState::new(false);
        assert_eq!(c.phase(), Phase::NotDeployed);
        c.lost(5);
        assert_eq!(c.phase(), Phase::NotDeployed);
        assert_eq!(c.retry_at(5), None);
        assert_eq!(c.banner(FALLBACK_MS * 2, "Ubuntu"), None);
        assert!(!c.frozen() && !c.accepts_input());
    }

    /// AC-STATE-11, AC-STATE-13.
    #[test]
    fn degraded_and_refused_banners() {
        let mut c = ConnState::new(true);
        c.welcomed(true);
        let banner = c.banner(0, "Ubuntu").expect("degraded banner");
        assert_eq!(banner.key(), "degraded");
        assert_eq!(banner.text(), "Terminals in Ubuntu won't survive closing WSL windows");
        assert!(banner.actions().is_empty());
        c.set_degraded(false);
        assert_eq!(c.banner(0, "Ubuntu"), None);

        c.refused(4);
        assert_eq!(c.retry_at(0), None);
        c.lost(3);
        assert_eq!(c.phase(), Phase::Refused { live_terminals: 4 });
        let banner = c.banner(0, "Ubuntu").expect("update banner");
        assert_eq!(banner.key(), "update");
        assert_eq!(banner.text(), "Core update pending");
        assert_eq!(
            banner.actions(),
            vec!["Restart core (4 terminals; agents resume)".to_owned()]
        );
    }

    /// AC-UPG-11: "Restart core" on the update banner; once the old core exits, the app reconnects at once (spawn-
    /// if-absent autostarts its own build) and a refusal by the still-draining core retries with the backoff.
    #[test]
    fn restart_on_the_update_banner_reconnects_once_the_old_core_exits() {
        let mut c = ConnState::new(true);
        c.attempt(0);
        c.refused(3);
        c.restart();
        assert_eq!(
            c.phase(),
            Phase::Refused { live_terminals: 3 },
            "the banner stays until the core exits"
        );
        assert_eq!(c.retry_at(S), None);
        c.lost(2 * S);
        assert_eq!(c.phase(), Phase::Disconnected { since: 2 * S });
        assert_eq!(c.retry_at(2 * S), Some(2 * S), "the expected end reconnects at once");
        assert_eq!(c.banner(2 * S, "Linux"), Some(Banner::Disconnected));

        c.attempt(2 * S);
        c.refused(3);
        c.lost(3 * S);
        assert_eq!(
            c.phase(),
            Phase::Disconnected { since: 3 * S },
            "the restart is still pending"
        );
        assert_eq!(c.retry_at(3 * S), Some(4 * S), "a refusal after the restart backs off");
        c.attempt(4 * S);
        c.refused(3);
        c.lost(5 * S);
        assert_eq!(c.retry_at(5 * S), Some(7 * S), "and further");

        c.attempt(7 * S);
        c.welcomed(false);
        c.refused(1);
        c.lost(8 * S);
        assert_eq!(
            c.phase(),
            Phase::Refused { live_terminals: 1 },
            "a welcome completes the restart: a later mismatch stays refused"
        );
    }

    /// Without "Restart core", a refusing core that exits leaves the update banner; restarting elsewhere does not
    /// arm a later restart.
    #[test]
    fn a_refusal_without_restart_stays_refused() {
        let mut c = ConnState::new(true);
        c.restart();
        c.attempt(0);
        c.refused(2);
        c.lost(S);
        assert_eq!(c.phase(), Phase::Refused { live_terminals: 2 });
        assert_eq!(c.retry_at(S), None);
        assert_eq!(c.banner(S, "Linux").map(|b| b.key()), Some("update"));
    }

    /// AC-STATE-11, AC-STATE-17, AC-STATE-18: the tooltip note per degraded marker and core `warnings`.
    #[test]
    fn note_per_degraded_marker_and_warnings() {
        let warnings = |codes: &[&str]| codes.iter().map(|c| (*c).to_owned()).collect::<Vec<String>>();
        let degraded = degraded_text("Ubuntu");
        let mut c = ConnState::new(true);
        c.welcomed(false);
        assert_eq!(c.note(0, "Ubuntu"), None, "nothing to note");
        c.set_warnings(&warnings(&["other"]));
        assert_eq!(c.note(0, "Ubuntu"), None, "unknown codes add nothing");

        c.set_warnings(&warnings(&["other", CONPTY_INBOX]));
        assert_eq!(c.note(0, "Ubuntu").as_deref(), Some(CONPTY_INBOX_NOTE));
        c.set_degraded(true);
        assert_eq!(c.note(0, "Ubuntu"), Some(format!("{degraded}\n{CONPTY_INBOX_NOTE}")));

        c.set_warnings(&[]);
        assert_eq!(c.note(0, "Ubuntu"), Some(degraded));
        c.set_warnings(&warnings(&[OUTER_KILL_JOB]));
        assert_eq!(c.note(0, "Ubuntu").as_deref(), Some(OUTER_KILL_JOB_TEXT));
        assert_eq!(
            c.banner(0, "Ubuntu"),
            Some(Banner::Degraded {
                text: OUTER_KILL_JOB_TEXT.to_owned()
            })
        );
        c.set_warnings(&warnings(&[OUTER_KILL_JOB, CONPTY_INBOX]));
        assert_eq!(
            c.note(0, "Ubuntu"),
            Some(format!("{OUTER_KILL_JOB_TEXT}\n{CONPTY_INBOX_NOTE}"))
        );

        c.lost(S);
        assert_eq!(c.note(S, "Ubuntu"), None, "only a live connection notes its warnings");
    }

    #[test]
    fn banner_keys_texts_and_actions() {
        assert_eq!(Banner::Disconnected.key(), "disconnected");
        assert_eq!(Banner::Disconnected.text(), "Core disconnected, reconnecting");
        assert!(Banner::Disconnected.actions().is_empty());
        assert_eq!(Banner::NotRunning.key(), "reconnect_failed");
        assert_eq!(Banner::NotRunning.text(), "Core not running");
        assert_eq!(
            Banner::NotRunning.actions(),
            vec!["Restart core".to_owned(), "Open logs folder".to_owned()]
        );
    }

    /// AC-PROTO-38: two connections A and B.
    #[test]
    fn visible_only_on_selected_env() {
        let mut input = ViewInput {
            shown: true,
            focused: true,
            selected_env: "wsl:B",
            selected_project: Some("p_1"),
            visible_terminal: Some("t_1"),
        };
        let b = view_for("wsl:B", &input);
        assert_eq!(
            b,
            EnvView {
                visible: true,
                focused: true,
                selected_project: Some("p_1".into()),
                visible_terminal: Some("t_1".into()),
            }
        );
        assert_eq!(view_for("native", &input), EnvView::default());
        input.shown = false;
        assert_eq!(view_for("wsl:B", &input), EnvView::default());
        assert_eq!(view_for("native", &input), EnvView::default());
    }

    /// AC-TABS-18: the daemon marks a result seen only for the `visible_terminal` of a `focused` view, so the app's
    /// view names the tab as focused only while the window is focused and the tab is the visible one.
    #[test]
    fn ac_tabs_18_done_clears_only_with_tab_and_window_focused() {
        let seen_by = |view: &EnvView, t: &str| view.focused && view.visible_terminal.as_deref() == Some(t);
        let base = ViewInput {
            shown: true,
            focused: true,
            selected_env: "wsl:Ubuntu",
            selected_project: Some("p_1"),
            visible_terminal: Some("t_done"),
        };
        assert!(
            seen_by(&view_for("wsl:Ubuntu", &base), "t_done"),
            "tab and window focused"
        );
        let unfocused = ViewInput { focused: false, ..base };
        assert!(
            !seen_by(&view_for("wsl:Ubuntu", &unfocused), "t_done"),
            "window unfocused"
        );
        let other_tab = ViewInput {
            visible_terminal: Some("t_shell"),
            ..base
        };
        assert!(
            !seen_by(&view_for("wsl:Ubuntu", &other_tab), "t_done"),
            "another tab shown"
        );
        let hidden = ViewInput { shown: false, ..base };
        assert!(!seen_by(&view_for("wsl:Ubuntu", &hidden), "t_done"), "tray-only");
        assert!(!seen_by(&view_for("native", &base), "t_done"), "another environment");
    }

    #[test]
    fn view_pushes_only_changes_on_a_live_connection() {
        let mut c = ConnState::new(true);
        let view = EnvView {
            visible: true,
            ..EnvView::default()
        };
        assert_eq!(c.view_push(view.clone()), None, "not connected");
        c.welcomed(false);
        assert_eq!(c.view_push(view.clone()), Some(view.clone()));
        assert_eq!(c.view_push(view.clone()), None, "unchanged");
        c.lost(1);
        c.welcomed(false);
        assert_eq!(c.view_push(view.clone()), Some(view), "a new connection starts empty");
        c.refused(0);
        assert_eq!(c.view_push(EnvView::default()), None);
    }
}
