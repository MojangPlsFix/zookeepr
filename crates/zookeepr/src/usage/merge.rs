//! Merge and stale policy (M4.Q5; DECISIONS "The provider's answer is the usage"). Pure: how a new reading combines
//! with the one held for the same provider, and when held values stop being trusted.
//!
//! - A poll is the provider's answer: it replaces the held windows, lower or not, and a limit it no longer names is
//!   gone. An answer observed before the held polled one (a cache) is ignored.
//! - A Claude status line repeats what its session's last answer said, so it may be old. [`status_line`] lets it only
//!   raise a value; one that says less asks for a poll. A window a poll lowered is not raised to the old value again.
//! - A window whose reset has passed is dropped.
//! - An error keeps the held windows for [`KEEP_MS`] (24 h for `rate_limited` and `stale_token`), then clears
//!   them. Signed-out (`missing_credentials`), `unavailable`, an `unavailable` status or another account clears
//!   at once.

use zookeepr_proto::usage::{Failure, Reading, Source, Status, Window};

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

fn same_window(a: &Window, b: &Window) -> bool {
    match (a.resets_at_ms, b.resets_at_ms) {
        (Some(x), Some(y)) => (x - y).abs() <= RESET_TOLERANCE_MS,
        (None, None) => true,
        _ => false,
    }
}

/// The other accounts' windows, as [`live`]; an account without one is gone.
fn live_others(reading: &mut Reading, now_ms: i64) {
    for other in &mut reading.others {
        other.windows = live(&other.windows, now_ms);
    }
    reading.others.retain(|other| !other.windows.is_empty());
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
        Status::Ok if incoming.source == Source::ClaudeStatusline => {
            status_line(Some(old), incoming, &[], &[], true, now_ms)
                .map_or_else(|| old.clone(), |posted| posted.reading)
        }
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
    live_others(&mut reading, now_ms);
    reading
}

fn other_account(a: &Reading, b: &Reading) -> bool {
    matches!((&a.account, &b.account), (Some(a), Some(b)) if a != b)
}

/// What the provider answered to a poll (or a cache of such an answer).
fn merge_ok(old: &Reading, new: Reading, now_ms: i64) -> Reading {
    if other_account(old, &new) {
        return settle(new, now_ms);
    }
    let polled = old.source != Source::ClaudeStatusline && old.status == Status::Ok;
    if polled && new.observed_at_ms < old.observed_at_ms {
        return old.clone();
    }
    let mut windows = new.windows.clone();
    for window in &mut windows {
        // Reset times jitter: the held one stands, so that alone is no change.
        if let Some(held) = old
            .windows
            .iter()
            .find(|w| w.kind == window.kind && same_window(w, window))
        {
            window.resets_at_ms = held.resets_at_ms;
        }
    }
    let merged = Reading {
        account: new.account.clone().or_else(|| old.account.clone()),
        account_label: new.account_label.clone().or_else(|| old.account_label.clone()),
        plan: new.plan.clone().or_else(|| old.plan.clone()),
        windows,
        failure: None,
        message: None,
        checked_at_ms: new.checked_at_ms.max(old.checked_at_ms),
        retry_at_ms: None,
        ..new
    };
    settle(merged, now_ms)
}

/// What a Claude status line post leads to.
#[derive(Debug, PartialEq)]
pub struct Posted {
    pub reading: Reading,
    /// It says less than what is held: only a poll can say who is right.
    pub ask: bool,
}

/// A status line's `post` against the `held` reading. `last` is what the same terminal posted before: what it only
/// repeats says nothing new. `lowered` are the windows a poll lowered, as they stood before. With `polls`, a value
/// only rises and a lower one asks for a poll; without one to ask, the status line is all there is. `None`: the post
/// says nothing.
pub fn status_line(
    held: Option<&Reading>,
    post: Reading,
    last: &[Window],
    lowered: &[Window],
    polls: bool,
    now_ms: i64,
) -> Option<Posted> {
    let mut windows = held.map_or_else(Vec::new, |held| live(&held.windows, now_ms));
    let (mut taken, mut ask) = (false, false);
    for new in live(&post.windows, now_ms) {
        let old = windows.iter().position(|w| w.kind == new.kind);
        // A window of before a poll lowered it, from a session that has not asked since.
        let before = lowered.iter().find(|w| w.kind == new.kind && same_window(w, &new));
        let Some(i) = old else {
            if before.is_none_or(|before| !polls || pct(&new) < pct(before)) {
                windows.push(new);
                taken = true;
            }
            continue;
        };
        let held = &windows[i];
        let renewed = !same_window(held, &new);
        let past = matches!((held.resets_at_ms, new.resets_at_ms), (Some(h), Some(n)) if renewed && n < h);
        if last.contains(&new) || past {
            continue;
        }
        if polls && let Some(before) = before {
            if !same_window(before, held) {
                continue;
            }
            if pct(&new) >= pct(before) {
                ask = true;
                continue;
            }
        }
        let less = pct(&new) < pct(held);
        ask |= less && polls;
        let later = matches!((held.resets_at_ms, new.resets_at_ms), (Some(h), Some(n)) if renewed && n > h);
        if !polls || later || !less {
            taken = true;
            if renewed || !polls || new.used_pct > held.used_pct {
                windows[i] = new;
            }
        }
    }
    let reading = match held {
        Some(held) if !taken => ask.then(|| held.clone())?,
        _ if !taken => return None,
        Some(held) => Reading {
            account: held.account.clone(),
            account_label: held.account_label.clone(),
            plan: held.plan.clone(),
            windows,
            checked_at_ms: now_ms.max(held.checked_at_ms),
            ..post
        },
        None => Reading { windows, ..post },
    };
    Some(Posted { reading, ask })
}

/// The windows a poll lowered, as they stood before: `lowered` so far, then what `polled` says about `held`. One is
/// forgotten once a poll shows that much again or its reset passes.
pub fn lowered(lowered: &[Window], held: &Reading, polled: &Reading, now_ms: i64) -> Vec<Window> {
    let mut windows = live(lowered, now_ms);
    let says = |w: &Window| polled.windows.iter().find(|n| n.kind == w.kind);
    windows.retain(|w| says(w).is_none_or(|n| !same_window(w, n) || pct(n) < pct(w)));
    for old in &held.windows {
        if says(old).is_none_or(|n| pct(n) >= pct(old)) {
            continue;
        }
        match windows.iter_mut().find(|w| w.kind == old.kind) {
            Some(known) if same_window(known, old) && pct(known) >= pct(old) => {}
            Some(known) => *known = old.clone(),
            None => windows.push(old.clone()),
        }
    }
    windows
}

fn after_error(old: &Reading, err: Reading, now_ms: i64) -> Reading {
    let age = now_ms.saturating_sub(old.observed_at_ms);
    let kept = live(&old.windows, now_ms);
    if err.status == Status::Unavailable
        || clears(err.failure)
        || other_account(old, &err)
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
    let before = (reading.windows.len(), reading.others.clone());
    let over = matches!(reading.status, Status::Error | Status::Unavailable)
        && now_ms.saturating_sub(reading.observed_at_ms) > keep_limit_ms(reading.failure);
    reading.windows = if over {
        Vec::new()
    } else {
        live(&reading.windows, now_ms)
    };
    live_others(reading, now_ms);
    (reading.windows.len(), &reading.others) != (before.0, &before.1)
}

fn pct(w: &Window) -> i32 {
    w.used_pct.round() as i32
}

/// Whether `a` and `b` look the same to the user: everything but the timestamps, with percentages rounded to 1 %. The age of
/// the other accounts' numbers is shown, so it counts.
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
        // Copilot's numbers can be older than their check, and their own age shows.
        && (a.provider != zookeepr_proto::usage::Provider::Copilot || a.observed_at_ms == b.observed_at_ms)
        && a.others == b.others
        && a.windows.len() == b.windows.len()
        && a.windows.iter().zip(&b.windows).all(|(x, y)| {
            x.kind == y.kind && pct(x) == pct(y) && x.window_min == y.window_min && x.resets_at_ms == y.resets_at_ms
        })
}

#[cfg(test)]
#[path = "merge_tests.rs"]
mod tests;
