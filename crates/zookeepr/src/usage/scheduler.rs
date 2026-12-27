//! The usage scheduler's decisions (M4.Q4, D50; PLAN §Scheduler and triggers). Pure: every method takes the time
//! (unix ms) and what the daemon holds, and answers what to fetch and when to look again. The thread that sleeps
//! until [`Scheduler::next_deadline`] and the fetch workers are in `scheduler_sys`.
//!
//! An **automatic** fetch of provider *p* happens only when all of these hold: the app watches this environment
//! (`visible && focused`, see [`Scheduler::set_watched`]), `usage.<p>.enabled` (and `usage.claude.poll` for the
//! Claude OAuth source), no fetch of *p* is running, and its [`Guard`] lets an automatic attempt through (no
//! `Retry-After`, no failure backoff, no auth hold, no `NoRetry` answer). When it is due:
//!
//! - with no reading, or a last check at least [`STALE_MS`] old when the watch began: [`FOCUS_DELAY_MS`] after the
//!   watch began;
//! - else one cadence after the last check: [`REGULAR_MS`], or [`STALE_MS`] while the reading is a live Claude
//!   statusline one (the OAuth poll is skipped while the statusline is fresh);
//! - after a failure, once the guard allows (30 s doubling to 15 min, never before a `Retry-After`).
//!
//! A status line that says less than is held asks for one Claude fetch soon ([`Scheduler::hint`]): as an automatic
//! one, but [`manual::MIN_GAP_MS`] after the last send instead of a cadence after it.
//!
//! A credential change ([`Scheduler::observe`]) resets the guard and tells the caller to drop the cached reading;
//! the provider then counts as having no reading, so it is fetched [`FOCUS_DELAY_MS`] after the watch begins, and
//! never while unwatched. A **manual** reload ([`Scheduler::manual`]) bypasses the watch, never the switches, a
//! `Retry-After`, the 30 s gap or an auth hold.

use std::time::Duration;

use zookeepr_proto::msg::UsageSwitches;
use zookeepr_proto::usage::{Failure, Provider, Reading, Source, ThrottleReason, Throttled};

use super::creds::{Fingerprinter, Gate, Guard, Outcome, Signature, TokenFp, Trigger, Watch};
use super::http::RETRY_AFTER_CAP;
use super::manual::{self, Facts, Plan, enabled};
use super::provider::FetchError;
use super::state::Backoff;

/// Cadence of the regular poll.
pub const REGULAR_MS: i64 = 15 * 60_000;
/// A reading this old is refetched when the app starts watching; a Claude statusline reading younger than this
/// makes the OAuth poll unnecessary.
pub const STALE_MS: i64 = 5 * 60_000;
/// Wait after the watch begins before the first fetch.
pub const FOCUS_DELAY_MS: i64 = 1_000;

/// What the held reading of a provider says about when it was last checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    /// Unix ms of the last attempt.
    pub checked_at_ms: i64,
    /// The reading is a live Claude statusline one.
    pub statusline: bool,
}

impl Seen {
    pub fn of(reading: &Reading) -> Self {
        Self {
            checked_at_ms: reading.checked_at_ms,
            statusline: reading.source == Source::ClaudeStatusline,
        }
    }
}

/// The readings held, in [`Provider::ALL`] order (`None`: no reading).
pub type SeenAll = [Option<Seen>; 3];

fn index(provider: Provider) -> usize {
    match provider {
        Provider::Claude => 0,
        Provider::Codex => 1,
        Provider::Copilot => 2,
        Provider::Unknown => 3,
    }
}

struct Slot {
    /// A provider implementation exists; nothing else is scheduled.
    registered: bool,
    guard: Guard,
    /// The guard's identity of the credentials. Tokens are never read here: a provider's credentials change only
    /// with its credential files, and a changed signature resets the guard ([`Scheduler::observe`]).
    fp: TokenFp,
    watches: Vec<Watch>,
    in_flight: bool,
    last_manual_ms: Option<i64>,
    /// The last fetch failed, so the guard's backoff, not the cadence, says when to try again.
    failing: bool,
    last_done_ms: Option<i64>,
    /// A fetch was asked for ([`Scheduler::hint`]) and none has been sent since.
    hinted: bool,
}

/// The decisions of one environment's usage scheduler.
pub struct Scheduler {
    slots: [Slot; 4],
    switches: UsageSwitches,
    /// Unix ms the app began watching this environment; `None` while unwatched.
    watched_since_ms: Option<i64>,
}

impl Scheduler {
    /// A scheduler over the providers this build has (`registered`), unwatched.
    pub fn new(registered: &[Provider], switches: UsageSwitches) -> Self {
        let keys = Fingerprinter::new([0; 32]);
        let slot = |provider: Provider, label: &str| Slot {
            registered: registered.contains(&provider),
            guard: Guard::new(),
            fp: keys.fingerprint(label),
            watches: Vec::new(),
            in_flight: false,
            last_manual_ms: None,
            failing: false,
            last_done_ms: None,
            hinted: false,
        };
        Self {
            slots: [
                slot(Provider::Claude, "claude"),
                slot(Provider::Codex, "codex"),
                slot(Provider::Copilot, "copilot"),
                // Never registered, so never scheduled.
                slot(Provider::Unknown, "unknown"),
            ],
            switches,
            watched_since_ms: None,
        }
    }

    /// A provider implementation was registered after construction.
    pub fn register(&mut self, provider: Provider) {
        self.slot_mut(provider).registered = true;
    }

    fn slot(&self, provider: Provider) -> &Slot {
        &self.slots[index(provider)]
    }

    fn slot_mut(&mut self, provider: Provider) -> &mut Slot {
        &mut self.slots[index(provider)]
    }

    /// Takes a saved backoff (`usage.json`): the failure streak and a `Retry-After` still binding.
    pub fn restore(&mut self, provider: Provider, saved: Backoff) {
        let slot = self.slot_mut(provider);
        slot.guard = Guard::restored(saved.fail_streak, saved.retry_at_ms.unwrap_or(0));
        slot.failing = saved.fail_streak > 0;
    }

    /// The `[usage.*]` switches in force (a `core.settings` push).
    pub fn set_switches(&mut self, switches: UsageSwitches) {
        self.switches = switches;
    }

    /// The app now does or does not watch this environment (`app.view` visible and focused on this
    /// environment's connection; EOF is `false`). Beginning to watch starts the clock of the first fetches.
    pub fn set_watched(&mut self, watched: bool, now_ms: i64) {
        if !watched {
            self.watched_since_ms = None;
        } else if self.watched_since_ms.is_none() {
            self.watched_since_ms = Some(now_ms);
        }
    }

    /// Asks for a fetch of `provider` soon: what is held may be wrong.
    pub fn hint(&mut self, provider: Provider) {
        self.slot_mut(provider).hinted = true;
    }

    /// Whether Claude can be asked at all, which a status line's lower value waits for: polls are on, and the last
    /// one did not fail.
    pub fn claude_polls(&self, switches: &UsageSwitches) -> bool {
        let slot = self.slot(Provider::Claude);
        slot.registered && switches.claude.poll && !slot.failing
    }

    pub fn switches(&self) -> UsageSwitches {
        self.switches
    }

    pub fn watched(&self) -> bool {
        self.watched_since_ms.is_some()
    }

    /// Records the current signatures of `provider`'s credential files. `true` when one changed: the failure
    /// state is reset and the caller must drop the cached reading and saved backoff. No fetch follows by itself.
    pub fn observe(&mut self, provider: Provider, signatures: &[Option<Signature>]) -> bool {
        let slot = self.slot_mut(provider);
        slot.watches.resize(signatures.len(), Watch::new());
        let mut changed = false;
        for (watch, signature) in slot.watches.iter_mut().zip(signatures) {
            changed |= watch.observe(*signature);
        }
        if changed {
            slot.guard.invalidate();
            slot.failing = false;
            slot.last_done_ms = None;
            slot.hinted = false;
        }
        changed
    }

    /// Unix ms the next automatic fetch of `provider` is due, or `None` when none is scheduled.
    fn auto_at(&self, provider: Provider, seen: Option<Seen>) -> Option<i64> {
        let since = self.watched_since_ms?;
        let slot = self.slot(provider);
        if !slot.registered || slot.in_flight || !enabled(&self.switches, provider) {
            return None;
        }
        if provider == Provider::Claude && !self.switches.claude.poll {
            return None;
        }
        // Nothing but the clock can hold an attempt back once this admits at the end of time.
        let mut probe = slot.guard;
        if probe.admit(slot.fp, Trigger::Auto, i64::MAX) != Gate::Send {
            return None;
        }
        let until = slot.guard.next_auto_ms().unwrap_or(0);
        let first = since.saturating_add(FOCUS_DELAY_MS);
        let last_send = slot.last_done_ms.max(slot.last_manual_ms);
        let asked = slot
            .hinted
            .then(|| last_send.map_or(first, |at| at.saturating_add(manual::MIN_GAP_MS).max(first)));
        let base = match seen.filter(|_| !slot.failing) {
            None => first,
            Some(seen) => {
                let checked = slot
                    .last_done_ms
                    .map_or(seen.checked_at_ms, |done| done.max(seen.checked_at_ms));
                if checked.saturating_add(STALE_MS) <= since {
                    first
                } else {
                    let cadence = if seen.statusline { STALE_MS } else { REGULAR_MS };
                    checked.saturating_add(cadence)
                }
            }
        };
        Some(asked.map_or(base, |at| at.min(base)).max(until))
    }

    /// The earliest automatic fetch due, in unix ms; `None` when nothing is scheduled (the thread then waits
    /// without a deadline).
    pub fn next_deadline(&self, seen: &SeenAll) -> Option<i64> {
        Provider::ALL
            .iter()
            .filter_map(|&p| self.auto_at(p, seen[index(p)]))
            .min()
    }

    /// The providers to fetch automatically at `now_ms`; each is marked in flight.
    pub fn due(&mut self, now_ms: i64, seen: &SeenAll) -> Vec<Provider> {
        let due: Vec<Provider> = Provider::ALL
            .iter()
            .copied()
            .filter(|&p| self.auto_at(p, seen[index(p)]).is_some_and(|at| at <= now_ms))
            .collect();
        for &provider in &due {
            let slot = self.slot_mut(provider);
            slot.in_flight = true;
            slot.hinted = false;
        }
        due
    }

    /// Plans a manual reload of `wanted` at `now_ms` under `switches`: [`manual::plan`], then the auth hold. The
    /// providers to fetch are marked in flight and their reload time kept.
    pub fn manual(&mut self, wanted: &[Provider], switches: &UsageSwitches, now_ms: i64) -> Plan {
        let facts: Vec<Facts> = wanted
            .iter()
            .map(|&provider| {
                let slot = self.slot(provider);
                Facts {
                    provider,
                    enabled: enabled(switches, provider),
                    in_flight: slot.in_flight,
                    last_manual_ms: slot.last_manual_ms,
                    retry_at_ms: slot.guard.retry_after_until_ms(),
                }
            })
            .collect();
        let mut plan = manual::plan(&facts, now_ms);
        let candidates = std::mem::take(&mut plan.fetch);
        for provider in candidates {
            let slot = self.slot_mut(provider);
            match slot.guard.admit(slot.fp, Trigger::Manual, now_ms) {
                Gate::Send => {
                    slot.last_manual_ms = Some(now_ms);
                    slot.in_flight = true;
                    slot.hinted = false;
                    plan.fetch.push(provider);
                }
                Gate::RetryAfter { until_ms } => plan.throttled.push(Throttled {
                    provider,
                    until_ms,
                    reason: ThrottleReason::RetryAfter,
                }),
                // Only a hold keeps a manual attempt out (backoff and `NoRetry` bind automatic ones alone).
                Gate::Held | Gate::Backoff { .. } | Gate::NoRetry => plan.throttled.push(Throttled {
                    provider,
                    until_ms: now_ms,
                    reason: ThrottleReason::AuthHold,
                }),
            }
        }
        plan
    }

    /// A fetch of `provider` ended at `now_ms`: the guard learns how. Returns the backoff to save.
    pub fn finish(&mut self, provider: Provider, result: Result<(), &FetchError>, now_ms: i64) -> Backoff {
        let slot = self.slot_mut(provider);
        slot.guard.record(slot.fp, classify(result), now_ms);
        slot.failing = result.is_err();
        slot.last_done_ms = Some(now_ms);
        Backoff {
            fail_streak: slot.guard.streak(),
            retry_at_ms: slot.guard.retry_after_until_ms().filter(|at| *at > now_ms),
        }
    }

    /// `provider`'s fetch is over (its worker ended, whatever the outcome).
    pub fn end_flight(&mut self, provider: Provider) {
        self.slot_mut(provider).in_flight = false;
    }

    pub fn in_flight(&self, provider: Provider) -> bool {
        self.slot(provider).in_flight
    }

    pub fn any_in_flight(&self) -> bool {
        self.slots.iter().any(|slot| slot.in_flight)
    }
}

/// How a finished fetch counts for the guard: authentication-class errors strike, `missing_scope`,
/// `no_subscription` and `unavailable` end automatic retries until the credentials change, everything else backs
/// off. A `Retry-After` is honoured up to 24 h.
pub fn classify(result: Result<(), &FetchError>) -> Outcome {
    let Err(err) = result else {
        return Outcome::Success;
    };
    let retry_after = err
        .retry_after_ms
        .and_then(|ms| u64::try_from(ms).ok())
        .filter(|ms| *ms > 0)
        .map(|ms| Duration::from_millis(ms).min(RETRY_AFTER_CAP));
    match err.failure {
        Failure::MissingScope | Failure::NoSubscription | Failure::Unavailable => Outcome::NoRetry,
        _ if err.auth => Outcome::Auth { retry_after },
        _ => Outcome::Transient { retry_after },
    }
}

/// How long the thread may block for a deadline (`None`: without one), given the time now.
pub fn wait_for(deadline_ms: Option<i64>, now_ms: i64) -> Option<Duration> {
    deadline_ms.map(|at| Duration::from_millis(u64::try_from(at.saturating_sub(now_ms)).unwrap_or(0)))
}

#[cfg(test)]
#[path = "scheduler_tests.rs"]
mod tests;
