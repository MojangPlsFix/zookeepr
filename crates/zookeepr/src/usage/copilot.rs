//! Copilot provider (M4.Q12; D48, PLAN §Usage): the quota of the account the Copilot CLI is logged in as.
//!
//! Order: the Copilot CLI login and host from its JSONC `config.json` (none → `unavailable`, no spawn), then
//! `gh api --hostname <host> /copilot_internal/user` when `gh` is on PATH and answers for that same login, then the
//! CLI's own `copilot-user-cache.json`. zookeepr never opens `gh`'s `hosts.yml` and never sees a token.
//!
//! Everything here is pure over two injected seams: [`Files`] (reads) and [`GhRunner`] (the one command). The real
//! ones live in `copilot_sys`.

use std::iter::Peekable;
use std::path::{Path, PathBuf};
use std::str::Chars;
use std::time::Duration;

use serde_json::Value;
use zookeepr_proto::model::EnvId;
use zookeepr_proto::usage::{AccountKey, Failure, Provider, Reading, Source, Status, WinKind, Window};

use super::provider::{FetchCtx, FetchError, UsageProvider};
use super::time::{epoch_to_ms, parse_iso_ms};

/// Deadline of the `gh` call.
pub const GH_TIMEOUT: Duration = Duration::from_secs(8);
/// A cache entry this old or older is rejected.
pub const CACHE_MAX_AGE_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// Variables removed from the `gh` child: `GH_HOST` would override `--hostname`.
pub const GH_UNSET: &[&str] = &["GH_HOST"];
/// The window length of every Copilot bucket (monthly), in minutes.
const MONTH_MIN: u32 = 30 * 24 * 60;
const DEFAULT_HOST: &str = "github.com";

/// Text file reads; `None` when the file is absent or unreadable.
pub trait Files: Send + Sync {
    fn read(&self, path: &Path) -> Option<String>;
}

/// One `gh` invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhCall {
    /// `gh` and its arguments.
    pub argv: Vec<String>,
    pub timeout: Duration,
    /// Variables the child must not inherit.
    pub unset_env: &'static [&'static str],
}

/// A finished `gh` call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhOutput {
    /// `None` when a signal ended it.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// Why `gh` gave no output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GhError {
    /// `gh` could not be started (not on PATH).
    NotFound,
    Timeout,
    Other(String),
}

/// Runs `gh`. Blocking.
pub trait GhRunner: Send + Sync {
    fn run(&self, call: &GhCall) -> Result<GhOutput, GhError>;
}

/// The Copilot CLI identity from its config.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Login {
    pub login: String,
    /// Lowercase hostname, e.g. `github.com`.
    pub host: String,
}

impl Login {
    fn account(&self) -> AccountKey {
        AccountKey(format!("{}:{}", self.host, self.login.to_ascii_lowercase()).into())
    }
}

/// Where the provider looks, in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Paths {
    pub config: Vec<PathBuf>,
    pub cache: Vec<PathBuf>,
}

/// Copies the rest of a string literal (the opening quote is already out).
fn copy_string(it: &mut Peekable<Chars<'_>>, out: &mut String) {
    while let Some(c) = it.next() {
        out.push(c);
        match c {
            '\\' => out.extend(it.next()),
            '"' => break,
            _ => {}
        }
    }
}

fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' => {
                out.push(c);
                copy_string(&mut it, &mut out);
            }
            '/' if it.peek() == Some(&'/') => while it.next_if(|&n| n != '\n').is_some() {},
            '/' if it.peek() == Some(&'*') => {
                it.next();
                let mut prev = ' ';
                for n in it.by_ref() {
                    if prev == '*' && n == '/' {
                        break;
                    }
                    prev = n;
                }
                out.push(' ');
            }
            _ => out.push(c),
        }
    }
    out
}

fn strip_trailing_commas(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' => {
                out.push(c);
                copy_string(&mut it, &mut out);
            }
            ',' if matches!(it.clone().find(|n| !n.is_whitespace()), Some(']' | '}')) => {}
            _ => out.push(c),
        }
    }
    out
}

/// `text` without `//` and `/* */` comments, trailing commas and a BOM: the JSONC the Copilot CLI writes.
pub fn strip_jsonc(text: &str) -> String {
    strip_trailing_commas(&strip_comments(text.strip_prefix('\u{feff}').unwrap_or(text)))
}

fn parse_jsonc(text: &str) -> Option<Value> {
    serde_json::from_str(&strip_jsonc(text)).ok()
}

/// A hostname fit for `gh --hostname`: no scheme or path, never an option.
pub fn normalize_host(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let raw = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
        .unwrap_or(raw);
    let host = raw.trim_end_matches('/').to_ascii_lowercase();
    let ok = !host.is_empty()
        && !host.starts_with(['-', '.'])
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'));
    ok.then_some(host)
}

/// The login of a Copilot CLI `config.json`: `lastLoggedInUser`, else the first of `loggedInUsers`. A missing host
/// is `github.com`. `None` for no login or a host `gh` must not be given.
pub fn parse_login(config: &str) -> Option<Login> {
    let root = parse_jsonc(config)?;
    let user = root
        .get("lastLoggedInUser")
        .filter(|u| u.get("login").is_some())
        .or_else(|| root.get("loggedInUsers")?.as_array()?.first())?;
    let login = user.get("login")?.as_str()?.trim();
    if login.is_empty() {
        return None;
    }
    let host = match user.get("host").and_then(Value::as_str) {
        Some(h) => normalize_host(h)?,
        None => DEFAULT_HOST.to_string(),
    };
    Some(Login {
        login: login.to_string(),
        host,
    })
}

/// One of the three quota buckets as a window: unlimited is 0 %; an entitlement of 0 (no allowance, not "all used")
/// or no usable numbers gives `None`.
fn bucket(name: &str, snap: &Value, resets_at_ms: Option<i64>) -> Option<Window> {
    let used_pct = if snap.get("unlimited").and_then(Value::as_bool) == Some(true) {
        0.0
    } else {
        let entitlement = snap.get("entitlement").and_then(Value::as_f64);
        if entitlement == Some(0.0) {
            return None;
        }
        let pct_left = snap.get("percent_remaining").and_then(Value::as_f64);
        let remaining = snap.get("remaining").and_then(Value::as_f64);
        match (pct_left, entitlement, remaining) {
            (Some(left), _, _) => 100.0 - left,
            (None, Some(ent), Some(rem)) => (ent - rem) / ent * 100.0,
            _ => return None,
        }
    };
    Some(Window {
        kind: WinKind::Bucket(name.into()),
        #[allow(clippy::cast_possible_truncation)]
        used_pct: used_pct.clamp(0.0, 100.0) as f32,
        window_min: MONTH_MIN,
        resets_at_ms,
    })
}

/// A parsed quota answer, from `gh` or from the cache.
#[derive(Clone, Debug, PartialEq)]
pub struct Quota {
    pub login: String,
    pub plan: Option<Box<str>>,
    pub windows: Vec<Window>,
    pub resets_at_ms: Option<i64>,
}

fn reset_ms(resp: &Value) -> Option<i64> {
    ["quota_reset_date_utc", "quota_reset_date"]
        .iter()
        .find_map(|k| resp.get(*k)?.as_str().and_then(parse_iso_ms))
}

/// The quota answer of `copilot_internal/user` (also the `response` of a cache entry). `None` without a login.
pub fn parse_quota(resp: &Value) -> Option<Quota> {
    let login = resp.get("login")?.as_str()?.to_string();
    let resets_at_ms = reset_ms(resp);
    let snaps = resp.get("quota_snapshots");
    let windows = [
        ("AIC", "premium_interactions"),
        ("Chat", "chat"),
        ("Completions", "completions"),
    ]
    .iter()
    .filter_map(|(name, key)| bucket(name, snaps?.get(*key)?, resets_at_ms))
    .collect();
    let plan = resp
        .get("copilot_plan")
        .and_then(Value::as_str)
        .filter(|p| !p.is_empty())
        .map(Box::from);
    Some(Quota {
        login,
        plan,
        windows,
        resets_at_ms,
    })
}

/// Why the cache gave nothing; the later variant is the more informative one when several entries miss.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CacheMiss {
    Absent,
    /// Entries exist, none for this login and host.
    Account,
    Empty,
    /// Past its reset.
    Reset,
    Stale,
}

impl CacheMiss {
    fn text(self) -> &'static str {
        match self {
            Self::Absent => "no Copilot CLI cache",
            Self::Account => "the Copilot CLI cache is for another account",
            Self::Stale => "the Copilot CLI cache is 7 days old or older",
            Self::Reset => "the Copilot CLI cache is past its reset",
            Self::Empty => "the Copilot CLI cache has no quota buckets",
        }
    }
}

fn retrieved_at(entry: &Value) -> Option<i64> {
    let v = entry.get("retrievedAt")?;
    v.as_str()
        .and_then(parse_iso_ms)
        .or_else(|| v.as_i64().map(epoch_to_ms))
}

/// The freshest valid cache entry for `who` at `now_ms`: same login and host (an entry without a host field
/// counts), `retrievedAt` under 7 days old, reset still ahead. Entries are the file's values (the CLI keys them
/// `copilotUserCache.v1:<hash>`); a file that is itself one entry works too. Returns the quota and `retrievedAt`.
pub fn pick_cache(text: &str, who: &Login, now_ms: i64) -> Result<(Quota, i64), CacheMiss> {
    let root = parse_jsonc(text).ok_or(CacheMiss::Absent)?;
    let single = root.get("response").is_some();
    let entries: Vec<&Value> = if single {
        vec![&root]
    } else {
        root.as_object().map(|o| o.values().collect()).unwrap_or_default()
    };
    let mut miss = CacheMiss::Absent;
    let mut valid: Vec<(Quota, i64)> = Vec::new();
    for entry in entries {
        let resp = entry.get("response").unwrap_or(entry);
        let Some(quota) = parse_quota(resp) else { continue };
        let host = entry
            .get("host")
            .or_else(|| resp.get("host"))
            .and_then(Value::as_str)
            .and_then(normalize_host);
        let host_ok = host.is_none_or(|h| h == who.host);
        if !quota.login.eq_ignore_ascii_case(&who.login) || !host_ok {
            miss = miss.max(CacheMiss::Account);
            continue;
        }
        let Some(at) = retrieved_at(entry) else { continue };
        if now_ms.saturating_sub(at) >= CACHE_MAX_AGE_MS {
            miss = miss.max(CacheMiss::Stale);
        } else if quota.resets_at_ms.is_some_and(|r| r <= now_ms) {
            miss = miss.max(CacheMiss::Reset);
        } else if quota.windows.is_empty() {
            miss = miss.max(CacheMiss::Empty);
        } else {
            valid.push((quota, at));
        }
    }
    valid.into_iter().max_by_key(|(_, at)| *at).ok_or(miss)
}

/// What a failed `gh` call means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GhVerdict {
    /// 401 / not logged in: try the cache.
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
    if has("401") || lower.contains("bad credentials") || lower.contains("gh auth login") {
        GhVerdict::Auth
    } else if has("403") || has("404") {
        GhVerdict::NoSubscription
    } else if has("429") || lower.contains("rate limit") {
        GhVerdict::RateLimited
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
pub struct Copilot {
    paths: Paths,
    files: Box<dyn Files>,
    gh: Box<dyn GhRunner>,
}

impl Copilot {
    pub fn new(paths: Paths, files: Box<dyn Files>, gh: Box<dyn GhRunner>) -> Self {
        Self { paths, files, gh }
    }

    fn login(&self) -> Option<Login> {
        self.paths
            .config
            .iter()
            .find_map(|p| self.files.read(p).and_then(|t| parse_login(&t)))
    }

    fn reading(env: &EnvId, who: &Login, quota: Quota, source: Source, observed_at_ms: i64, now_ms: i64) -> Reading {
        Reading {
            provider: Provider::Copilot,
            env: env.clone(),
            account: Some(who.account()),
            account_label: Some(quota.login.as_str().into()),
            plan: quota.plan,
            windows: quota.windows,
            status: Status::Ok,
            failure: None,
            message: None,
            source,
            observed_at_ms,
            checked_at_ms: now_ms,
            retry_at_ms: None,
        }
    }

    fn cached(&self, env: &EnvId, who: &Login, now_ms: i64, why: &str) -> Result<Reading, FetchError> {
        let mut miss = CacheMiss::Absent;
        for path in &self.paths.cache {
            let Some(text) = self.files.read(path) else { continue };
            match pick_cache(&text, who, now_ms) {
                Ok((quota, at)) => return Ok(Self::reading(env, who, quota, Source::CopilotCache, at, now_ms)),
                Err(m) => miss = miss.max(m),
            }
        }
        let mut err = FetchError::new(Failure::Unavailable, Source::CopilotCache);
        err.account = Some(who.account());
        err.message = Some(format!("{why}; {}", miss.text()).into());
        Err(err)
    }
}

impl UsageProvider for Copilot {
    fn provider(&self) -> Provider {
        Provider::Copilot
    }

    fn credential_files(&self) -> Vec<PathBuf> {
        self.paths.config.clone()
    }

    fn fetch(&self, ctx: &FetchCtx<'_>) -> Result<Reading, FetchError> {
        let Some(who) = self.login() else {
            let mut err = FetchError::new(Failure::Unavailable, Source::CopilotGh);
            err.message = Some("Sign in with the Copilot CLI to see Copilot usage.".into());
            return Err(err);
        };
        let now = ctx.now_ms;
        let gh_err = |failure, message: String| {
            let mut err = FetchError::new(failure, Source::CopilotGh);
            err.account = Some(who.account());
            err.message = Some(message.into());
            err
        };
        let out = match self.gh.run(&gh_call(&who.host)) {
            Ok(out) => out,
            Err(GhError::NotFound) => return self.cached(ctx.env, &who, now, "gh is not installed"),
            Err(GhError::Timeout) => return Err(gh_err(Failure::Network, "gh timed out".into())),
            Err(GhError::Other(e)) => return Err(gh_err(Failure::CliUnavailable, format!("gh failed: {e}"))),
        };
        if out.code != Some(0) {
            return match classify_stderr(&out.stderr) {
                GhVerdict::Auth => self.cached(ctx.env, &who, now, "gh is not signed in (run gh auth login)"),
                GhVerdict::NoSubscription => Err(gh_err(
                    Failure::NoSubscription,
                    "This account has no Copilot subscription.".into(),
                )),
                GhVerdict::RateLimited => Err(gh_err(Failure::RateLimited, "GitHub rate-limited the request.".into())),
                GhVerdict::Server => Err(gh_err(Failure::Server, "GitHub is not answering.".into())),
                GhVerdict::Other => Err(gh_err(Failure::CliUnavailable, format!("gh failed: {}", out.stderr))),
            };
        }
        let Some(quota) = serde_json::from_str::<Value>(&out.stdout)
            .ok()
            .as_ref()
            .and_then(parse_quota)
        else {
            return Err(gh_err(Failure::Parse, "Unreadable answer from gh.".into()));
        };
        if !quota.login.eq_ignore_ascii_case(&who.login) {
            let why = format!("gh is signed in as {}, the Copilot CLI as {}", quota.login, who.login);
            return self.cached(ctx.env, &who, now, &why);
        }
        if quota.windows.is_empty() {
            return Err(gh_err(
                Failure::NoSubscription,
                "No Copilot quota for this account.".into(),
            ));
        }
        Ok(Self::reading(ctx.env, &who, quota, Source::CopilotGh, now, now))
    }
}

#[cfg(test)]
#[path = "copilot_tests.rs"]
mod tests;
