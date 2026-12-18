//! Resume retries (D41, PLAN retry rules): only a spawn failure or an unsuccessful early exit of a resume launch
//! (non-zero code or a signal within [`EARLY_MS`]) is retried, after 1.5, 3, 6, 12, 30, 60 s; the
//! [`MAX_FAILURES`]th consecutive failure ends retries as `stopped{resume_failed}`. A clean exit, a user stop or a
//! close never counts.

use zookeepr_proto::model::{Retry, TermState};

use crate::core::startup::RESUME_FAILED;

/// The delays after the 1st, 2nd, … failure; later failures wait the last one.
pub const DELAYS_MS: [u64; 6] = [1_500, 3_000, 6_000, 12_000, 30_000, 60_000];

/// Consecutive failed attempts after which a terminal is `stopped{resume_failed}`.
pub const MAX_FAILURES: u32 = 5;

/// A resume launch that ends unsuccessfully before this is a failed attempt; later it is an ordinary exit.
pub const EARLY_MS: u64 = 10_000;

/// The wait after the `failures`th consecutive failure (`failures` ≥ 1).
pub fn delay_ms(failures: u32) -> u64 {
    let at = usize::try_from(failures.max(1) - 1).unwrap_or(usize::MAX);
    DELAYS_MS[at.min(DELAYS_MS.len() - 1)]
}

/// The retry state after another failed attempt at `now_ms` (wall ms): one more failure, the next attempt's time,
/// and whether there is one.
pub fn failed(prev: Option<&Retry>, now_ms: u64) -> Retry {
    let failures = prev.map_or(0, |retry| retry.failures) + 1;
    let eligible = failures < MAX_FAILURES;
    Retry {
        failures,
        next_at_ms: if eligible {
            now_ms.saturating_add(delay_ms(failures))
        } else {
            now_ms
        },
        eligible,
    }
}

/// How long, from `now_ms` (wall ms), a recorded retry still waits: its persisted attempt time is ahead (a
/// daemon that restarts mid-backoff keeps the delay). `None` when it may launch now or has no attempt left.
pub fn remaining_ms(retry: Option<&Retry>, now_ms: u64) -> Option<u64> {
    retry
        .filter(|retry| retry.eligible && retry.next_at_ms > now_ms)
        .map(|retry| retry.next_at_ms - now_ms)
}

/// The record state `retry` puts a terminal in: `backoff` while another attempt is due, else
/// `stopped{resume_failed}`.
pub fn state(retry: &Retry) -> TermState {
    if retry.eligible {
        TermState::Backoff
    } else {
        TermState::Stopped {
            reason: RESUME_FAILED.to_owned(),
        }
    }
}

/// Whether an exit (`code`, `signal`) at `now_ms` of a resume launched at `launched_ms` is a failed attempt: under
/// [`EARLY_MS`] and not a clean exit (code 0, no signal).
pub fn early_failure(code: Option<i32>, signal: Option<i32>, launched_ms: u64, now_ms: u64) -> bool {
    let clean = code == Some(0) && signal.is_none();
    !clean && now_ms.saturating_sub(launched_ms) < EARLY_MS
}
