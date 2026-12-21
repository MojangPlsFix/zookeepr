//! Merge and stale policy (M4.Q5; PLAN §Usage). Pure: how a new reading combines with the one held for the same
//! provider, and when held values stop being trusted.
//!
//! - Same window: the larger `used_pct` wins, with its reset time (usage only grows inside a window, so a lagging
//!   source cannot lower it). Windows are the same when they reset within [`RESET_TOLERANCE_MS`] of each other (or neither resets).
//!   A different window is a newer cycle: the later reset wins.
//! - A reading from the same source observed before the held one is ignored.
//! - A window whose reset has passed is dropped.
//! - A Claude statusline only ticks while Claude runs: past [`STATUSLINE_FRESH_MS`] its windows no longer take
//!   part in a merge with a poll, which replaces them.
//! - An error keeps the held windows for [`KEEP_MS`] (24 h for `rate_limited` and `stale_token`), then clears
//!   them. Signed-out (`missing_credentials`), `unavailable`, an `unavailable` status or another account clears
//!   at once.

use zookeepr_proto::usage::{Failure, Reading, Source, Status, WinKind, Window};

/// A statusline reading older than this no longer counts as live (a poll may replace it).
pub const STATUSLINE_FRESH_MS: i64 = 10 * 60_000;
/// How long held windows survive an error.
pub const KEEP_MS: i64 = 30 * 60_000;
/// How long held windows survive `rate_limited` and `stale_token` (nothing the user does in the meantime helps).
pub const KEEP_LONG_MS: i64 = 24 * 3_600_000;
/// Reset times this close are the same window (providers round and jitter them).
pub const RESET_TOLERANCE_MS: i64 = 60_000;

/// How long held windows survive an error of kind `failure`.
pub fn keep_limit_ms(failure: Option<Failure>) -> i64 {
    match failure {
        Some(Failure::RateLimited | Failure::StaleToken) => KEEP_LONG_MS,
        _ => KEEP_MS,
    }
}

/// Whether `failure` means there is nothing to show at all: no credentials or nothing to read.
fn clears(failure: Option<Failure>) -> bool {
    matches!(failure, Some(Failure::MissingCredentials | Failure::Unavailable))
}

/// Whether `reading` is a live Claude statusline reading at `now_ms` (the OAuth poll is skipped while it is).
pub fn statusline_fresh(reading: &Reading, now_ms: i64) -> bool {
    reading.source == Source::ClaudeStatusline
        && reading.status == Status::Ok
        && now_ms.saturating_sub(reading.observed_at_ms) <= STATUSLINE_FRESH_MS
}

fn same_window(a: &Window, b: &Window) -> bool {
    match (a.resets_at_ms, b.resets_at_ms) {
        (Some(x), Some(y)) => (x - y).abs() <= RESET_TOLERANCE_MS,
        (None, None) => true,
        _ => false,
    }
}

/// The window two observations of one kind add up to.
fn pick(old: Option<&Window>, old_at: i64, new: Option<&Window>, new_at: i64) -> Option<Window> {
    let (old, new) = match (old, new) {
        (Some(o), Some(n)) => (o, n),
        (o, n) => return n.or(o).cloned(),
    };
    let newer = if new_at >= old_at { new } else { old };
    if same_window(old, new) {
        // The higher value wins with its own reset time; a tie keeps the held window, so jittering reset times
        // never make a changed view.
        return Some((if new.used_pct > old.used_pct { new } else { old }).clone());
    }
    // Different cycles: the one that resets later is the current one; with a reset on one side only, the newer
    // observation is.
    Some(match (old.resets_at_ms, new.resets_at_ms) {
        (Some(o), Some(n)) => (if new.resets_at_ms == Some(o.max(n)) { new } else { old }).clone(),
        _ => newer.clone(),
    })
}

/// Windows whose reset is still ahead (or unknown).
fn live(windows: &[Window], now_ms: i64) -> Vec<Window> {
    windows
        .iter()
        .filter(|w| w.resets_at_ms.is_none_or(|at| at > now_ms))
        .cloned()
        .collect()
}

fn cleared(mut reading: Reading) -> Reading {
    reading.windows.clear();
    reading
}

/// `incoming` combined with the `existing` reading of its provider at `now_ms`.
pub fn merge(existing: Option<&Reading>, incoming: Reading, now_ms: i64) -> Reading {
    let Some(old) = existing else {
        return settle(incoming, now_ms);
    };
    match incoming.status {
        Status::Ok => merge_ok(old, incoming, now_ms),
        Status::Fetching => {
            let mut held = old.clone();
            held.status = Status::Fetching;
            held.failure = None;
            held.message = None;
            held
        }
        Status::Error | Status::Unavailable | Status::Unknown => after_error(old, incoming, now_ms),
    }
}

/// A reading with nothing to merge into: stale windows dropped, and an error carries no windows it cannot back.
fn settle(mut reading: Reading, now_ms: i64) -> Reading {
    reading.windows = if reading.status == Status::Ok || reading.status == Status::Fetching {
        live(&reading.windows, now_ms)
    } else {
        Vec::new()
    };
    reading
}

fn merge_ok(old: &Reading, new: Reading, now_ms: i64) -> Reading {
    let other_account = matches!((&old.account, &new.account), (Some(a), Some(b)) if a != b);
    if other_account {
        return settle(new, now_ms);
    }
    let same_source = old.source == new.source;
    if same_source && old.status == Status::Ok && new.observed_at_ms < old.observed_at_ms {
        return old.clone();
    }
    // A lapsed statusline is replaced by a poll rather than maxed with it.
    let old_trusted = !(old.source == Source::ClaudeStatusline
        && new.source != Source::ClaudeStatusline
        && !statusline_fresh(old, now_ms));
    let old_windows: &[Window] = if old_trusted { &old.windows } else { &[] };
    let mut kinds: Vec<_> = new.windows.iter().map(|w| &w.kind).collect();
    if !same_source {
        for w in old_windows {
            if !kinds.contains(&&w.kind) {
                kinds.push(&w.kind);
            }
        }
    }
    fn find<'a>(windows: &'a [Window], kind: &WinKind) -> Option<&'a Window> {
        windows.iter().find(|w| &w.kind == kind)
    }
    let windows: Vec<Window> = kinds
        .into_iter()
        .filter_map(|kind| {
            pick(
                find(old_windows, kind),
                old.observed_at_ms,
                find(&new.windows, kind),
                new.observed_at_ms,
            )
        })
        .collect();
    let newest = if new.observed_at_ms >= old.observed_at_ms || !old_trusted {
        &new
    } else {
        old
    };
    let merged = Reading {
        account: new.account.clone().or_else(|| old.account.clone()),
        account_label: new.account_label.clone().or_else(|| old.account_label.clone()),
        plan: new.plan.clone().or_else(|| old.plan.clone()),
        windows,
        failure: None,
        message: None,
        source: newest.source,
        observed_at_ms: newest.observed_at_ms,
        checked_at_ms: new.checked_at_ms.max(old.checked_at_ms),
        retry_at_ms: None,
        ..new
    };
    settle(merged, now_ms)
}

fn after_error(old: &Reading, err: Reading, now_ms: i64) -> Reading {
    let other_account = matches!((&old.account, &err.account), (Some(a), Some(b)) if a != b);
    let age = now_ms.saturating_sub(old.observed_at_ms);
    let kept = live(&old.windows, now_ms);
    if err.status == Status::Unavailable
        || clears(err.failure)
        || other_account
        || kept.is_empty()
        || age > keep_limit_ms(err.failure)
    {
        return cleared(err);
    }
    Reading {
        account: err.account.clone().or_else(|| old.account.clone()),
        account_label: err.account_label.clone().or_else(|| old.account_label.clone()),
        plan: err.plan.clone().or_else(|| old.plan.clone()),
        windows: kept,
        source: old.source,
        observed_at_ms: old.observed_at_ms,
        ..err
    }
}

/// Applies time to a held reading: windows past their reset are dropped, and an error's kept windows are cleared
/// once its limit has passed. Returns whether anything changed.
pub fn expire(reading: &mut Reading, now_ms: i64) -> bool {
    let before = reading.windows.len();
    let over = matches!(reading.status, Status::Error | Status::Unavailable)
        && now_ms.saturating_sub(reading.observed_at_ms) > keep_limit_ms(reading.failure);
    reading.windows = if over {
        Vec::new()
    } else {
        live(&reading.windows, now_ms)
    };
    reading.windows.len() != before
}

fn pct(w: &Window) -> i32 {
    w.used_pct.round() as i32
}

/// Whether `a` and `b` look the same to the user: everything but the timestamps, with percentages rounded to 1 %.
/// This is what decides `usage.changed`.
pub fn same_view(a: Option<&Reading>, b: Option<&Reading>) -> bool {
    let (a, b) = match (a, b) {
        (Some(a), Some(b)) => (a, b),
        (None, None) => return true,
        _ => return false,
    };
    a.provider == b.provider
        && a.env == b.env
        && a.account == b.account
        && a.account_label == b.account_label
        && a.plan == b.plan
        && a.status == b.status
        && a.failure == b.failure
        && a.message == b.message
        && a.source == b.source
        && a.windows.len() == b.windows.len()
        && a.windows.iter().zip(&b.windows).all(|(x, y)| {
            x.kind == y.kind && pct(x) == pct(y) && x.window_min == y.window_min && x.resets_at_ms == y.resets_at_ms
        })
}

#[cfg(test)]
#[path = "merge_tests.rs"]
mod tests;
