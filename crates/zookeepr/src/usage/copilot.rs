//! Copilot provider (M4.Q12; D48, PLAN §Usage): the quota of the account the Copilot CLI is signed in as.
//!
//! Order: Copilot itself ([`super::copilot_ask`]: its own sign-in, so no token passes here and `gh` is not needed), then
//! for the account its `config.json` names `gh api --hostname <host> /copilot_internal/user`, when `gh` answers for that
//! same login, then the CLI's own `copilot-user-cache.json`. zookeepr never opens `gh`'s `hosts.yml` or a keychain. What
//! cannot be read says why in one sentence ([`Why`]); only where Copilot is not there at all is nothing said.
//!
//! Everything here is pure over one injected seam, [`System`]; the real one lives in `copilot_sys`.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;
use zookeepr_proto::model::EnvId;
use zookeepr_proto::usage::{AccountKey, Failure, OtherAccount, Provider, Reading, Source, Status};

use super::copilot_ask::{Answer, parse, rate_limited};
use super::copilot_files::{CacheMiss, Login, Quota, newest, parse_logins, parse_quota, pick_cache};
use super::creds::Signature;
use super::provider::{FetchCtx, FetchError, UsageProvider};

/// How long before a fetch began a copy of Copilot's can be from and still be its answer: clocks and rounding.
const JUST_NOW_MS: i64 = 60_000;
/// Deadline of the `gh` call.
pub const GH_TIMEOUT: Duration = Duration::from_secs(8);
/// Variables removed from the `gh` child: `GH_HOST` would override `--hostname`.
pub const GH_UNSET: &[&str] = &["GH_HOST"];

/// One `gh` invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhCall {
    /// `gh` and its arguments.
    pub argv: Vec<String>,
    pub timeout: Duration,
    /// Variables the child must not inherit.
    pub unset_env: &'static [&'static str],
}

/// A finished run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    /// `None` when a signal ended it.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// Why a program gave no output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunError {
    /// It is not where the user's terminals look for programs.
    NotFound,
    /// Its files are being replaced by an update.
    Updating,
    /// Copilot is older than what zookeepr asks ([`super::copilot_ask::may_ask`]).
    TooOld,
    Timeout,
    Failed,
}

/// Text files and programs of this environment. Blocking.
pub trait System: Send + Sync {
    /// The first of Copilot's `config.json` files that is there. With `wait`, where the login shell says it is too.
    fn config(&self, wait: bool) -> Option<String>;
    /// Copilot's caches that are there.
    fn caches(&self) -> Vec<String>;
    /// What the installed Copilot prints to [`super::copilot_ask::request`], after which its cache is as new for `others`.
    fn copilot(&self, others: &[Login]) -> Result<String, RunError>;
    fn gh(&self, call: &GhCall) -> Result<Output, RunError>;
}

/// Why there is no usage of a Copilot that is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Why {
    /// An account is named, the program is not found.
    NoProgram,
    TooOld,
    Updating,
    NoAnswer,
    SignedOut,
    Unreadable,
    /// GitHub no longer takes the sign-in.
    Expired,
    NoSubscription,
    /// No bucket of the plan has a limit, or GitHub names none.
    NoLimit,
    RateLimited,
    Server,
    Unreached,
}

impl Why {
    /// What GitHub's status means.
    fn of(status: u16) -> Why {
        match status {
            401 => Why::Expired,
            403 | 404 => Why::NoSubscription,
            429 => Why::RateLimited,
            500.. => Why::Server,
            _ => Why::NoAnswer,
        }
    }

    /// How the app takes it, and the sentence where that alone does not tell what is missing.
    fn told(self) -> (Failure, Option<&'static str>) {
        match self {
            Why::NoProgram => (Failure::CliUnavailable, Some("the program copilot was not found here")),
            Why::TooOld => (
                Failure::CliUnavailable,
                Some("this Copilot CLI is too old to tell its usage; update it"),
            ),
            Why::Updating => (Failure::CliUnavailable, Some("Copilot CLI is being updated")),
            Why::NoAnswer => (Failure::CliUnavailable, Some("Copilot CLI gave no answer")),
            Why::SignedOut => (
                Failure::MissingCredentials,
                Some("not signed in here; run copilot login"),
            ),
            Why::Unreadable => (
                Failure::MissingCredentials,
                Some("Copilot CLI cannot read its saved sign-in here"),
            ),
            Why::Expired => (
                Failure::MissingCredentials,
                Some("GitHub no longer accepts the sign-in; run copilot login"),
            ),
            Why::NoSubscription => (
                Failure::NoSubscription,
                Some("this account has no Copilot subscription"),
            ),
            Why::NoLimit => (
                Failure::NoSubscription,
                Some("GitHub names no usage limit for this account"),
            ),
            Why::RateLimited => (Failure::RateLimited, None),
            Why::Server => (Failure::Server, None),
            Why::Unreached => (Failure::Network, None),
        }
    }

    /// Whether nothing else is to be said of the account: GitHub answered for good, or took no sign-in, and older numbers would
    /// hide that.
    fn is_final(self) -> bool {
        matches!(self, Why::NoSubscription | Why::NoLimit | Why::SignedOut | Why::Expired)
    }

    /// Whether GitHub itself could not answer now, so asking it once more by `gh` is no use.
    fn is_github(self) -> bool {
        matches!(self, Why::RateLimited | Why::Server | Why::Unreached)
    }

    fn error(self, who: Option<&Login>) -> FetchError {
        let (failure, message) = self.told();
        let mut err = FetchError::new(failure, Source::CopilotCli);
        err.account = who.map(Login::account);
        err.message = message.map(Into::into);
        // Never `auth`: that waits for another sign-in to begin, and one of the same account looks like the last. No token of
        // the user's is sent here, and the usual backoff is slow enough.
        err
    }
}

/// What a failed `gh` call means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GhVerdict {
    /// 401 / not logged in.
    Auth,
    /// 403 / 404: the account has no Copilot.
    NoSubscription,
    RateLimited,
    Server,
    Other,
}

/// Classifies `gh`'s stderr (`gh: Bad credentials (HTTP 401)`, `gh: Not Found (HTTP 404)`, …).
pub fn classify_stderr(stderr: &str) -> GhVerdict {
    let lower = stderr.to_ascii_lowercase();
    let has = |code: &str| lower.split(|c: char| !c.is_ascii_alphanumeric()).any(|t| t == code);
    if has("429") || rate_limited(stderr) {
        GhVerdict::RateLimited
    } else if has("401") || lower.contains("bad credentials") || lower.contains("gh auth login") {
        GhVerdict::Auth
    } else if has("403") || has("404") {
        GhVerdict::NoSubscription
    } else if ["500", "502", "503", "504"].iter().any(|c| has(c)) {
        GhVerdict::Server
    } else {
        GhVerdict::Other
    }
}

/// The exact `gh` call for `host`.
pub fn gh_call(host: &str) -> GhCall {
    GhCall {
        argv: ["gh", "api", "--hostname", host, "/copilot_internal/user"]
            .map(String::from)
            .to_vec(),
        timeout: GH_TIMEOUT,
        unset_env: GH_UNSET,
    }
}

/// The Copilot reader.
pub struct Copilot<S> {
    system: S,
}

impl<S: System> Copilot<S> {
    pub fn new(system: S) -> Self {
        Self { system }
    }

    /// Its accounts, the one in use first.
    fn logins(&self, wait: bool) -> Vec<Login> {
        let config = self.system.config(wait);
        config.as_deref().map(parse_logins).unwrap_or_default()
    }

    /// What Copilot itself says; without numbers, the account it said so of, if any.
    fn asked(&self, ctx: &FetchCtx<'_>, logins: &[Login]) -> Result<Reading, (Why, Option<Login>)> {
        let others = logins.get(1..).unwrap_or_default();
        let stdout = self.system.copilot(others).map_err(|err| match err {
            RunError::NotFound => (Why::NoProgram, None),
            RunError::TooOld => (Why::TooOld, None),
            RunError::Updating => (Why::Updating, None),
            RunError::Timeout | RunError::Failed => (Why::NoAnswer, None),
        })?;
        let why = match parse(&stdout) {
            Some(Answer::Account { who, user }) => {
                let read = parse_quota(&user).ok_or(Why::NoAnswer);
                let read = read.and_then(|quota| {
                    let (quota, at) = self.dated(ctx, &who, quota);
                    live(ctx, &who, quota, Source::CopilotCli, at)
                });
                return read.map_err(|why| (why, Some(who)));
            }
            Some(Answer::SignedOut) => Why::SignedOut,
            Some(Answer::Unreadable) => Why::Unreadable,
            Some(Answer::Refused(status)) => Why::of(status),
            Some(Answer::Unreached) => Why::Unreached,
            None => Why::NoAnswer,
        };
        Err((why, None))
    }

    /// `answer`, Copilot's of `who`, and when GitHub gave it: it may be Copilot's own copy, and older than the one it has just
    /// put into its cache. One that differs from an old copy there is no copy.
    fn dated(&self, ctx: &FetchCtx<'_>, who: &Login, answer: Quota) -> (Quota, i64) {
        let held = self.system.caches().iter().find_map(|text| newest(text, who));
        match held {
            Some((held, at)) if held == answer || at >= ctx.now_ms - JUST_NOW_MS => (held, at.min(ctx.now_ms)),
            _ => (answer, ctx.now_ms),
        }
    }

    /// What GitHub says through `gh`, if that is signed in as `who`; `Err(None)`: `gh` cannot tell.
    fn by_gh(&self, ctx: &FetchCtx<'_>, who: &Login) -> Result<Reading, Option<Why>> {
        let step = |step: &str| tracing::info!(step, "usage: gh gave no Copilot usage");
        let out = self.system.gh(&gh_call(&who.host)).map_err(|err| {
            step(match err {
                RunError::NotFound => "not installed",
                RunError::Timeout => "timed out",
                RunError::TooOld | RunError::Updating | RunError::Failed => "did not run",
            });
            None
        })?;
        if out.code != Some(0) {
            let verdict = classify_stderr(&out.stderr);
            tracing::info!(?verdict, "usage: gh gave no Copilot usage");
            return Err(match verdict {
                GhVerdict::NoSubscription => Some(Why::NoSubscription),
                GhVerdict::RateLimited => Some(Why::RateLimited),
                _ => None,
            });
        }
        // A startup file of the login shell may have printed before it.
        let json = out.stdout.find('{').map(|at| &out.stdout[at..]);
        let quota = json
            .and_then(|json| serde_json::from_str::<Value>(json).ok())
            .as_ref()
            .and_then(parse_quota);
        let Some(quota) = quota else {
            step("unreadable answer");
            return Err(None);
        };
        if !quota.login.eq_ignore_ascii_case(&who.login) {
            step("signed in as someone else");
            return Err(None);
        }
        live(ctx, who, quota, Source::CopilotGh, ctx.now_ms).map_err(Some)
    }

    /// The numbers of the account in use, or why there are none.
    fn current(&self, ctx: &FetchCtx<'_>, logins: &[Login]) -> Result<Reading, FetchError> {
        let (mut why, asked) = match self.asked(ctx, logins) {
            Ok(reading) => return Ok(reading),
            Err(missing) => missing,
        };
        let who = asked.as_ref().or(logins.first());
        if why == Why::NoProgram && who.is_none() {
            return Err(FetchError::new(Failure::Unavailable, Source::CopilotCli));
        }
        tracing::info!(step = ?why, "usage: Copilot CLI told no usage");
        let Some(who) = who.filter(|_| !why.is_final()) else {
            return Err(why.error(who));
        };
        if !why.is_github() {
            match self.by_gh(ctx, who) {
                Ok(reading) => return Ok(reading),
                // It passes, and older numbers stand meanwhile.
                Err(Some(Why::RateLimited)) => why = Why::RateLimited,
                Err(Some(why)) => return Err(why.error(Some(who))),
                Err(None) => {}
            }
        }
        match cached(&self.system.caches(), who, ctx.now_ms) {
            Ok((quota, at)) => Ok(reading(ctx, who, quota, Source::CopilotCache, at)),
            Err(miss) => {
                tracing::info!(step = ?miss, "usage: Copilot's cache has nothing for its account");
                Err(why.error(Some(who)))
            }
        }
    }

    /// The others Copilot is signed in to beside `current`, as far as it has numbers of them: in its cache, where it puts its
    /// answers.
    fn others(&self, ctx: &FetchCtx<'_>, logins: &[Login], current: Option<&AccountKey>) -> Vec<OtherAccount> {
        let others: Vec<&Login> = logins.iter().filter(|who| Some(&who.account()) != current).collect();
        if others.is_empty() {
            return Vec::new();
        }
        let caches = self.system.caches();
        let read = |who: &&Login| {
            let (quota, observed_at_ms) = cached(&caches, who, ctx.now_ms).ok()?;
            Some(OtherAccount {
                account: who.account(),
                account_label: quota.login.into(),
                plan: quota.plan,
                windows: quota.windows,
                observed_at_ms,
            })
        };
        others.iter().filter_map(read).collect()
    }
}

/// The newest numbers of `who` in the first of `caches` that has any.
fn cached(caches: &[String], who: &Login, now_ms: i64) -> Result<(Quota, i64), CacheMiss> {
    let mut miss = CacheMiss::Absent;
    for text in caches {
        match pick_cache(text, who, now_ms) {
            Ok(found) => return Ok(found),
            Err(m) => miss = miss.max(m),
        }
    }
    Err(miss)
}

fn reading(ctx: &FetchCtx<'_>, who: &Login, quota: Quota, source: Source, observed_at_ms: i64) -> Reading {
    Reading {
        provider: Provider::Copilot,
        env: EnvId::clone(ctx.env),
        account: Some(who.account()),
        account_label: Some(quota.login.as_str().into()),
        plan: quota.plan,
        windows: quota.windows,
        status: Status::Ok,
        failure: None,
        message: None,
        source,
        observed_at_ms,
        checked_at_ms: ctx.now_ms,
        retry_at_ms: None,
        others: Vec::new(),
    }
}

/// GitHub's answer of `at`: a reset that is past says nothing about when these numbers end.
fn live(ctx: &FetchCtx<'_>, who: &Login, mut quota: Quota, source: Source, at: i64) -> Result<Reading, Why> {
    if quota.windows.is_empty() {
        return Err(Why::NoLimit);
    }
    for window in &mut quota.windows {
        window.resets_at_ms = window.resets_at_ms.filter(|at| *at > ctx.now_ms);
    }
    Ok(reading(ctx, who, quota, source, at))
}

impl<S: System> UsageProvider for Copilot<S> {
    fn provider(&self) -> Provider {
        Provider::Copilot
    }

    /// Who is signed in, not the file: Copilot writes `config.json` anew each time it asks GitHub, for us too.
    fn signatures(&self, _: &dyn Fn(&std::path::Path) -> Option<Signature>) -> Vec<Option<Signature>> {
        let accounts: Vec<AccountKey> = self.logins(false).iter().map(Login::account).collect();
        vec![(!accounts.is_empty()).then(|| Signature::of(&accounts))]
    }

    fn credential_files(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    fn fetch(&self, ctx: &FetchCtx<'_>) -> Result<Reading, FetchError> {
        let logins = self.logins(true);
        let mut result = self.current(ctx, &logins);
        let current = match &result {
            Ok(reading) => reading.account.clone(),
            Err(err) => err.account.clone(),
        };
        let others = self.others(ctx, &logins, current.as_ref());
        match &mut result {
            Ok(reading) => reading.others = others,
            Err(err) => err.others = others,
        }
        result
    }
}

#[cfg(test)]
#[path = "copilot_tests.rs"]
mod tests;
