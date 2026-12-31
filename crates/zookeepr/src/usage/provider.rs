//! The seam later tasks plug into (M4.Q4, Q6–Q9, Q12): a provider fetches one environment's reading from local
//! credentials, and the scheduler decides when. A provider never schedules, retries or persists; it reads, asks
//! and classifies. Tokens stay inside `fetch`: the result type cannot carry one.

use std::path::{Path, PathBuf};

use zookeepr_proto::model::EnvId;
use zookeepr_proto::msg::UsageSwitches;
use zookeepr_proto::usage::{AccountKey, Failure, OtherAccount, Provider, Reading, Source, Status};

use super::creds::Signature;

/// The longest `message` a reading carries.
pub const MAX_MESSAGE_CHARS: usize = 200;

/// A message fit for a reading: lines that look like request headers or credentials are dropped, whitespace is
/// collapsed and the text is cut at [`MAX_MESSAGE_CHARS`]. `None` when nothing is left.
pub fn clean_message(raw: &str) -> Option<Box<str>> {
    let kept: Vec<&str> = raw
        .lines()
        .filter(|line| {
            let lower = line.to_ascii_lowercase();
            !["authorization", "bearer ", "x-api-key", "cookie:"]
                .iter()
                .any(|bad| lower.contains(bad))
        })
        .collect();
    let text: String = kept.join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = text.chars().take(MAX_MESSAGE_CHARS).collect();
    (!cut.is_empty()).then(|| cut.into_boxed_str())
}

/// What one fetch is told.
#[derive(Clone, Copy, Debug)]
pub struct FetchCtx<'a> {
    pub env: &'a EnvId,
    /// Unix ms.
    pub now_ms: i64,
    /// The `[usage.*]` switches in force (Claude's `poll` gates its OAuth source).
    pub switches: &'a UsageSwitches,
    /// A user's manual reload rather than the schedule.
    pub manual: bool,
}

/// Why a fetch produced no reading.
#[derive(Clone, Debug, PartialEq)]
pub struct FetchError {
    pub failure: Failure,
    /// Shown in the tooltip; never contains a credential.
    pub message: Option<Box<str>>,
    /// The source that was tried.
    pub source: Source,
    pub account: Option<AccountKey>,
    /// A `Retry-After` the provider sent, in ms (already capped at 24 h by the HTTP layer).
    pub retry_after_ms: Option<i64>,
    /// An authentication-class answer (HTTP 401/403): counts toward the three-strike hold (Q6).
    pub auth: bool,
    /// The numbers of the other accounts, which the failure is not about.
    pub others: Vec<OtherAccount>,
}

impl FetchError {
    pub fn new(failure: Failure, source: Source) -> Self {
        Self {
            failure,
            message: None,
            source,
            account: None,
            retry_after_ms: None,
            auth: false,
            others: Vec::new(),
        }
    }

    /// The error reading `provider` shows at `now_ms`: `unavailable` for a provider that cannot be read at all, an
    /// error otherwise. It carries no windows; the merge decides what is kept.
    pub fn into_reading(self, provider: Provider, env: &EnvId, now_ms: i64) -> Reading {
        let status = if self.failure == Failure::Unavailable {
            Status::Unavailable
        } else {
            Status::Error
        };
        Reading {
            provider,
            env: env.clone(),
            account: self.account,
            account_label: None,
            plan: None,
            windows: Vec::new(),
            status,
            failure: Some(self.failure),
            message: self.message.as_deref().and_then(clean_message),
            source: self.source,
            observed_at_ms: now_ms,
            checked_at_ms: now_ms,
            retry_at_ms: self.retry_after_ms.map(|ms| now_ms.saturating_add(ms)),
            others: self.others,
        }
    }
}

/// One provider's reader. Implementations are blocking and run on a worker thread.
pub trait UsageProvider: Send + Sync {
    fn provider(&self) -> Provider;

    /// The credential files whose (length, mtime) signature the watcher compares (Q6); under the instance
    /// layout's provider roots.
    fn credential_files(&self) -> Vec<PathBuf>;

    /// What tells one sign-in from another: the credential files' signatures as `stat` reads them, unless the provider
    /// knows better.
    fn signatures(&self, stat: &dyn Fn(&Path) -> Option<Signature>) -> Vec<Option<Signature>> {
        self.credential_files().iter().map(|file| stat(file)).collect()
    }

    /// Reads local credentials and asks the provider. `Ok` readings have status `ok` and windows.
    fn fetch(&self, ctx: &FetchCtx<'_>) -> Result<Reading, FetchError>;
}

/// The providers a daemon was built with. Empty until each provider's task lands.
pub type Providers = Vec<Box<dyn UsageProvider>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_reading_binds_retry_after_to_now_and_hides_nothing_it_should_not() {
        let mut err = FetchError::new(Failure::RateLimited, Source::ClaudeOauth);
        err.retry_after_ms = Some(120_000);
        err.message = Some("slow down".into());
        err.account = Some(AccountKey("a".into()));
        let r = err.into_reading(Provider::Claude, &EnvId::Native, 1_000);
        assert_eq!((r.status, r.failure), (Status::Error, Some(Failure::RateLimited)));
        assert_eq!(r.retry_at_ms, Some(121_000));
        assert_eq!((r.observed_at_ms, r.checked_at_ms), (1_000, 1_000));
        assert_eq!(r.account, Some(AccountKey("a".into())));
        assert!(r.windows.is_empty());
    }

    #[test]
    fn messages_are_short_single_line_and_header_free() {
        assert_eq!(clean_message("  a\n\tb   c "), Some("a b c".into()));
        assert_eq!(clean_message(""), None);
        assert_eq!(clean_message("  \n "), None);
        let leaked = "HTTP 401\nAuthorization: Bearer sk-secret\nbody says bearer token abc\nCookie: x=1\nretry later";
        assert_eq!(clean_message(leaked), Some("HTTP 401 retry later".into()));
        let long = "x".repeat(MAX_MESSAGE_CHARS + 50);
        assert_eq!(clean_message(&long).unwrap().chars().count(), MAX_MESSAGE_CHARS);
        let exact = "é".repeat(MAX_MESSAGE_CHARS);
        assert_eq!(
            clean_message(&exact).unwrap().chars().count(),
            MAX_MESSAGE_CHARS,
            "cut on characters, not bytes"
        );
    }

    #[test]
    fn unavailable_is_its_own_status() {
        let r =
            FetchError::new(Failure::Unavailable, Source::CodexHttp).into_reading(Provider::Codex, &EnvId::Native, 5);
        assert_eq!((r.status, r.retry_at_ms), (Status::Unavailable, None));
        let r = FetchError::new(Failure::CliUnavailable, Source::CopilotGh).into_reading(
            Provider::Copilot,
            &EnvId::Native,
            5,
        );
        assert_eq!(r.status, Status::Error);
    }
}
