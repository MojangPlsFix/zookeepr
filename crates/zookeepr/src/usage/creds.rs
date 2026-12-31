//! Credential watch and auth hold (M4.Q6, D50, D51): pure state machine; the file stat and the random key are in
//! `creds_sys`.
//!
//! A provider's credential file is watched by a (length, mtime) [`Signature`]. A change invalidates the cached
//! reading and resets the [`Guard`]. The guard decides whether a request may go out: authentication-class failures
//! (401/403) of one token (identified by a keyed [`TokenFp`], never the token) count as strikes; the third holds the
//! token, so it is not sent again except for one manual retry. Other failures follow the 30 s → 15 min backoff and
//! `Retry-After`. Tokens are never refreshed.

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Duration;

/// Authentication-class failures of one token that put it on hold.
pub const AUTH_STRIKES: u32 = 3;
/// First backoff step; doubles per consecutive failure.
pub const BACKOFF_BASE_MS: i64 = 30_000;
/// Backoff ceiling.
pub const BACKOFF_MAX_MS: i64 = 15 * 60_000;
/// A Claude access token is skipped once its `expiresAt` has passed.
pub const CLAUDE_EXPIRY_MARGIN_MS: i64 = 0;
/// A Codex token needs `exp > now + 60 s`.
pub const CODEX_EXPIRY_MARGIN_MS: i64 = 60_000;

/// What a stat of the credential file saw: its size and modification time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Signature {
    pub len: u64,
    pub mtime_ms: i64,
}

impl Signature {
    /// That of what a credential file says, where the file itself changes without it.
    #[must_use]
    pub fn of(said: &impl Hash) -> Self {
        let mut hasher = DefaultHasher::new();
        said.hash(&mut hasher);
        Self {
            len: hasher.finish(),
            mtime_ms: 0,
        }
    }
}

/// Remembers the last [`Signature`] of one credential file (`None` inside = file absent).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Watch {
    last: Option<Option<Signature>>,
}

impl Watch {
    #[must_use]
    pub const fn new() -> Self {
        Self { last: None }
    }

    /// Record the current signature; `true` when it differs from the previous observation. The first
    /// observation is a baseline, not a change.
    pub fn observe(&mut self, now: Option<Signature>) -> bool {
        let changed = self.last.is_some_and(|prev| prev != now);
        self.last = Some(now);
        changed
    }
}

/// `true` when a token that expires at `expires_at_ms` (Unix ms; `None` = unknown) is still usable at `now_ms`
/// with `margin_ms` to spare. Unknown expiry is usable: the server decides.
#[must_use]
pub fn token_usable(expires_at_ms: Option<i64>, now_ms: i64, margin_ms: i64) -> bool {
    expires_at_ms.is_none_or(|exp| exp > now_ms.saturating_add(margin_ms))
}

/// Keyed fingerprint of a token (HMAC-SHA256 under a per-process key): comparable, not reversible.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TokenFp([u8; 32]);

impl std::fmt::Debug for TokenFp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TokenFp(..)")
    }
}

/// Makes [`TokenFp`]s under one key.
#[derive(Clone)]
pub struct Fingerprinter {
    key: [u8; 32],
}

impl Fingerprinter {
    #[must_use]
    pub const fn new(key: [u8; 32]) -> Self {
        Self { key }
    }

    #[must_use]
    pub fn fingerprint(&self, token: &str) -> TokenFp {
        // A 32-byte key is always valid for HMAC, so `new_from_slice` cannot fail; the fallback is unreachable.
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).unwrap_or_else(|_| unreachable!());
        mac.update(token.as_bytes());
        TokenFp(mac.finalize().into_bytes().into())
    }
}

/// Backoff after `streak` consecutive failures: 30 s × 2^(n−1) up to 15 min; none for zero.
#[must_use]
pub fn backoff_ms(streak: u32) -> i64 {
    if streak == 0 {
        return 0;
    }
    let shift = (streak - 1).min(16);
    (BACKOFF_BASE_MS << shift).min(BACKOFF_MAX_MS)
}

/// What a request attempt ended in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Success,
    /// 401/403 that counts as an authentication failure of this token.
    Auth {
        retry_after: Option<Duration>,
    },
    /// Network, 429, 5xx, parse: back off, honour `Retry-After`.
    Transient {
        retry_after: Option<Duration>,
    },
    /// `missing_scope`, `no_subscription`, `unavailable`: no automatic retry until the credentials change.
    NoRetry,
}

/// Whether the attempt is scheduled or the user's reload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Auto,
    Manual,
}

/// The guard's answer to "may I send now?".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Send,
    /// The token is on hold after [`AUTH_STRIKES`] failures (automatic) or its one manual retry is spent.
    Held,
    /// `Retry-After` binds until this Unix ms, for manual attempts too.
    RetryAfter {
        until_ms: i64,
    },
    /// Failure backoff until this Unix ms (automatic only).
    Backoff {
        until_ms: i64,
    },
    /// `NoRetry` outcome: only a credential change or a manual reload gets through.
    NoRetry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Hold {
    fp: TokenFp,
    manual_retry_used: bool,
}

/// Per-provider failure state: strikes, hold, backoff, `Retry-After`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Guard {
    streak: u32,
    strikes: u32,
    strike_fp: Option<TokenFp>,
    hold: Option<Hold>,
    backoff_until_ms: i64,
    retry_after_until_ms: i64,
    no_retry: bool,
}

impl Guard {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            streak: 0,
            strikes: 0,
            strike_fp: None,
            hold: None,
            backoff_until_ms: 0,
            retry_after_until_ms: 0,
            no_retry: false,
        }
    }

    /// The credential file changed: forget every failure, strike, hold and backoff.
    pub fn invalidate(&mut self) {
        *self = Self::new();
    }

    /// Decide whether a request with the token `fp` may go out, and reserve the manual retry when it uses it.
    pub fn admit(&mut self, fp: TokenFp, trigger: Trigger, now_ms: i64) -> Gate {
        if self.hold.is_some_and(|h| h.fp != fp) {
            self.hold = None;
            self.strikes = 0;
            self.strike_fp = None;
        }
        if now_ms < self.retry_after_until_ms {
            return Gate::RetryAfter {
                until_ms: self.retry_after_until_ms,
            };
        }
        if let Some(hold) = &mut self.hold {
            if trigger == Trigger::Auto || hold.manual_retry_used {
                return Gate::Held;
            }
            hold.manual_retry_used = true;
            return Gate::Send;
        }
        if trigger == Trigger::Manual {
            return Gate::Send;
        }
        if self.no_retry {
            return Gate::NoRetry;
        }
        if now_ms < self.backoff_until_ms {
            return Gate::Backoff {
                until_ms: self.backoff_until_ms,
            };
        }
        Gate::Send
    }

    /// Record how an admitted attempt with token `fp` ended.
    pub fn record(&mut self, fp: TokenFp, outcome: Outcome, now_ms: i64) {
        match outcome {
            Outcome::Success => self.invalidate(),
            Outcome::NoRetry => self.no_retry = true,
            Outcome::Transient { retry_after } => self.fail(retry_after, now_ms),
            Outcome::Auth { retry_after } => {
                self.fail(retry_after, now_ms);
                if self.strike_fp != Some(fp) {
                    self.strike_fp = Some(fp);
                    self.strikes = 0;
                }
                self.strikes += 1;
                if self.strikes >= AUTH_STRIKES && self.hold.is_none() {
                    self.hold = Some(Hold {
                        fp,
                        manual_retry_used: false,
                    });
                }
            }
        }
    }

    fn fail(&mut self, retry_after: Option<Duration>, now_ms: i64) {
        self.streak = self.streak.saturating_add(1);
        self.backoff_until_ms = now_ms.saturating_add(backoff_ms(self.streak));
        if let Some(wait) = retry_after {
            let ms = i64::try_from(wait.as_millis()).unwrap_or(i64::MAX);
            self.retry_after_until_ms = self.retry_after_until_ms.max(now_ms.saturating_add(ms));
        }
    }

    /// A guard that remembers what a previous run saved: `streak` consecutive failures (the next backoff step
    /// continues from it) and a `Retry-After` still binding until `retry_after_until_ms`. Strikes, holds and the
    /// backoff time itself do not survive a restart.
    #[must_use]
    pub const fn restored(streak: u32, retry_after_until_ms: i64) -> Self {
        Self {
            streak,
            retry_after_until_ms,
            ..Self::new()
        }
    }

    /// Consecutive failures since the last success.
    #[must_use]
    pub const fn streak(&self) -> u32 {
        self.streak
    }

    /// Unix ms a `Retry-After` binds until (automatic and manual), if one is still recorded.
    #[must_use]
    pub const fn retry_after_until_ms(&self) -> Option<i64> {
        if self.retry_after_until_ms > 0 {
            Some(self.retry_after_until_ms)
        } else {
            None
        }
    }

    /// Consecutive authentication failures of the current token.
    #[must_use]
    pub const fn strikes(&self) -> u32 {
        self.strikes
    }

    /// `true` while a token is on hold.
    #[must_use]
    pub const fn held(&self) -> bool {
        self.hold.is_some()
    }

    /// Earliest Unix ms an automatic attempt may go out, from backoff and `Retry-After`.
    #[must_use]
    pub fn next_auto_ms(&self) -> Option<i64> {
        let t = self.backoff_until_ms.max(self.retry_after_until_ms);
        (t > 0).then_some(t)
    }
}
