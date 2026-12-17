//! The Claude OAuth provider (M4.Q8, D48, D51): reads `<root>/.credentials.json` and `.claude.json`, asks
//! `GET api.anthropic.com/api/oauth/usage` once, and maps the answer. The token is never refreshed, stored or
//! logged, and an expired one is never sent. The statusline source lives in `statusline.rs`.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;
use zeroize::Zeroizing;
use zookeepr_proto::usage::{AccountKey, Failure, Provider, Reading, Source, Status, WinKind, Window};

use super::cred_fs::CredFs;
use super::creds::{BACKOFF_MAX_MS, CLAUDE_EXPIRY_MARGIN_MS, token_usable};
use super::http::{Endpoint, Request, Response, Transport, TransportError, user_agent};
use super::provider::{FetchCtx, FetchError, UsageProvider};
use super::time::{epoch_to_ms, parse_iso_ms};

/// Minutes in Claude's session window.
const FIVE_HOUR_MIN: u32 = 300;
/// Minutes in Claude's weekly windows.
const WEEKLY_MIN: u32 = 10_080;
/// The `Retry-After` assumed when a 429 carries none: the endpoint is per-IP throttled, so wait the full backoff.
const DEFAULT_RETRY_AFTER_MS: i64 = BACKOFF_MAX_MS;

/// Reads one Claude config directory.
pub struct Claude {
    credentials: PathBuf,
    claude_json: PathBuf,
    fs: Arc<dyn CredFs>,
    transport: Arc<dyn Transport>,
}

impl Claude {
    /// `root` is the config directory (`$CLAUDE_CONFIG_DIR` or `~/.claude`); `claude_json` is the account file
    /// (`~/.claude.json`, or `<root>/.claude.json` when `CLAUDE_CONFIG_DIR` is set).
    #[must_use]
    pub fn new(root: PathBuf, claude_json: PathBuf, fs: Arc<dyn CredFs>, transport: Arc<dyn Transport>) -> Self {
        Self {
            credentials: root.join(".credentials.json"),
            claude_json,
            fs,
            transport,
        }
    }
}

/// What the credentials file yields. The token is zeroed on drop.
struct OauthCreds {
    token: Zeroizing<String>,
    expires_at_ms: Option<i64>,
    plan: Option<Box<str>>,
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key)?.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// The plan Claude wrote beside the token: the subscription type, refined to `max_5x`/`max_20x` by the tier.
fn plan_of(subscription: Option<&str>, tier: Option<&str>) -> Option<Box<str>> {
    let plan = subscription?;
    let multiplier = tier
        .and_then(|t| t.rsplit_once("max_"))
        .map(|(_, rest)| rest)
        .filter(|m| {
            m.strip_suffix('x')
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        });
    Some(match multiplier {
        Some(m) if plan.eq_ignore_ascii_case("max") => format!("max_{m}").to_ascii_lowercase().into(),
        _ => plan.into(),
    })
}

fn parse_creds(raw: &str) -> Option<OauthCreds> {
    let root: Value = serde_json::from_str(raw).ok()?;
    let oauth = root.get("claudeAiOauth")?;
    let token = Zeroizing::new(text(oauth, "accessToken")?.to_owned());
    let expires_at_ms = oauth
        .get("expiresAt")
        .and_then(Value::as_f64)
        .filter(|f| f.is_finite())
        .map(|f| f as i64);
    Some(OauthCreds {
        token,
        expires_at_ms,
        plan: plan_of(text(oauth, "subscriptionType"), text(oauth, "rateLimitTier")),
    })
}

/// `oauthAccount` of `.claude.json`: the account id and the email shown as its label.
fn parse_identity(raw: &str) -> (Option<AccountKey>, Option<Box<str>>) {
    let Ok(root) = serde_json::from_str::<Value>(raw) else {
        return (None, None);
    };
    let Some(account) = root.get("oauthAccount") else {
        return (None, None);
    };
    (
        text(account, "accountUuid").map(|id| AccountKey(id.into())),
        text(account, "emailAddress").map(Into::into),
    )
}

fn percent(value: Option<&Value>) -> Option<f32> {
    let f = value?.as_f64().filter(|f| f.is_finite())?;
    Some(f.clamp(0.0, 100.0) as f32)
}

fn reset_ms(value: Option<&Value>) -> Option<i64> {
    let ms = match value? {
        Value::Number(n) => epoch_to_ms(n.as_f64().filter(|f| f.is_finite())?.round() as i64),
        Value::String(s) => match s.trim().parse::<f64>() {
            Ok(f) if f.is_finite() => epoch_to_ms(f.round() as i64),
            _ => parse_iso_ms(s)?,
        },
        _ => return None,
    };
    (ms > 0).then_some(ms)
}

fn window(kind: WinKind, used_pct: f32, window_min: u32, resets: Option<&Value>) -> Window {
    Window {
        kind,
        used_pct,
        window_min,
        resets_at_ms: reset_ms(resets),
    }
}

/// `five_hour`, `seven_day` and every `weekly_scoped` limit with a finite percent. `None` when none map.
fn map_windows(body: &[u8]) -> Option<Vec<Window>> {
    let root: Value = serde_json::from_slice(body).ok()?;
    let mut windows = Vec::new();
    for (key, kind, minutes) in [
        ("five_hour", WinKind::FiveHour, FIVE_HOUR_MIN),
        ("seven_day", WinKind::Weekly, WEEKLY_MIN),
    ] {
        let Some(raw) = root.get(key).filter(|v| v.is_object()) else {
            continue;
        };
        if let Some(pct) = percent(raw.get("utilization")).or_else(|| percent(raw.get("used_percentage"))) {
            windows.push(window(kind, pct, minutes, raw.get("resets_at")));
        }
    }
    for limit in root.get("limits").and_then(Value::as_array).into_iter().flatten() {
        if limit.get("kind").and_then(Value::as_str) != Some("weekly_scoped") {
            continue;
        }
        let model = limit
            .get("scope")
            .and_then(|s| s.get("model"))
            .and_then(|m| text(m, "display_name"));
        if let (Some(pct), Some(model)) = (percent(limit.get("percent")), model) {
            windows.push(window(
                WinKind::ModelWeekly(model.into()),
                pct,
                WEEKLY_MIN,
                limit.get("resets_at"),
            ));
        }
    }
    (!windows.is_empty()).then_some(windows)
}

fn fail(failure: Failure, message: &str) -> FetchError {
    let mut err = FetchError::new(failure, Source::ClaudeOauth);
    err.message = Some(message.into());
    err
}

/// The failure an unsuccessful answer means.
fn classify(resp: &Response, now_ms: i64) -> FetchError {
    let auth = |failure, message| FetchError {
        auth: true,
        ..fail(failure, message)
    };
    match resp.status {
        429 => FetchError {
            retry_after_ms: Some(resp.retry_after(now_ms).map_or(DEFAULT_RETRY_AFTER_MS, |d| {
                i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
            })),
            ..fail(Failure::RateLimited, "Claude usage is temporarily rate limited.")
        },
        401 => auth(
            Failure::StaleToken,
            "Claude rejected the sign-in; usage updates the next time Claude runs.",
        ),
        403 if String::from_utf8_lossy(&resp.body).contains("user:profile") => auth(
            Failure::MissingScope,
            "The Claude sign-in lacks the user:profile scope; sign in again with `claude login`.",
        ),
        403 => auth(
            Failure::StaleToken,
            "Claude rejected the sign-in; usage updates the next time Claude runs.",
        ),
        status => fail(Failure::Server, &format!("Claude usage answered HTTP {status}.")),
    }
}

fn transport_failure(err: TransportError) -> FetchError {
    match err {
        TransportError::Timeout | TransportError::Network => fail(Failure::Network, &err.to_string()),
        TransportError::TooLarge => fail(Failure::Parse, &err.to_string()),
    }
}

impl UsageProvider for Claude {
    fn provider(&self) -> Provider {
        Provider::Claude
    }

    fn credential_files(&self) -> Vec<PathBuf> {
        vec![self.credentials.clone()]
    }

    fn fetch(&self, ctx: &FetchCtx<'_>) -> Result<Reading, FetchError> {
        if !ctx.switches.claude.poll {
            return Err(fail(Failure::Unavailable, "Claude usage polling is off."));
        }
        let (account, label) = self
            .fs
            .read(&self.claude_json)
            .map_or((None, None), |raw| parse_identity(&raw));
        let with_account = |mut err: FetchError| {
            err.account.clone_from(&account);
            err
        };
        let creds = self
            .fs
            .read(&self.credentials)
            .and_then(|raw| parse_creds(&raw))
            .ok_or_else(|| with_account(fail(Failure::MissingCredentials, "No Claude sign-in found.")))?;
        if !token_usable(creds.expires_at_ms, ctx.now_ms, CLAUDE_EXPIRY_MARGIN_MS) {
            return Err(with_account(fail(
                Failure::StaleToken,
                "The Claude sign-in expired; usage updates the next time Claude runs.",
            )));
        }
        let request = Request::new(Endpoint::ClaudeUsage)
            .header("Authorization", format!("Bearer {}", creds.token.as_str()))
            .header("anthropic-beta", "oauth-2025-04-20")
            .header("User-Agent", user_agent());
        let resp = self
            .transport
            .get(&request)
            .map_err(|e| with_account(transport_failure(e)))?;
        if !resp.is_success() {
            return Err(with_account(classify(&resp, ctx.now_ms)));
        }
        let windows = map_windows(&resp.body)
            .ok_or_else(|| with_account(fail(Failure::Parse, "Claude usage had no readable windows.")))?;
        Ok(Reading {
            provider: Provider::Claude,
            env: ctx.env.clone(),
            account,
            account_label: label,
            plan: creds.plan,
            windows,
            status: Status::Ok,
            failure: None,
            message: None,
            source: Source::ClaudeOauth,
            observed_at_ms: ctx.now_ms,
            checked_at_ms: ctx.now_ms,
            retry_at_ms: None,
        })
    }
}

#[cfg(test)]
#[path = "claude_tests.rs"]
mod tests;
