//! The Codex provider (M4.Q9, D48, D51, RA-F19): reads `<home>/auth.json` and the Codex config, asks
//! `GET chatgpt.com/backend-api/wham/usage` once with the stored ChatGPT token, and maps the windows by duration.
//! It never spawns `codex` (no `app-server`: that may refresh tokens), never refreshes a token and never sends an
//! expired one, an API key or a token for a rerouted (profile or custom `chatgpt_base_url`) Codex.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;
use zeroize::Zeroizing;
use zookeepr_proto::usage::{AccountKey, Failure, Provider, Reading, Source, Status, WinKind, Window};

use super::cred_fs::CredFs;
use super::creds::{BACKOFF_MAX_MS, CODEX_EXPIRY_MARGIN_MS, token_usable};
use super::http::{Endpoint, Request, Response, Transport, TransportError, user_agent};
use super::provider::{FetchCtx, FetchError, UsageProvider};

const SESSION_MIN: u32 = 300;
const WEEKLY_MIN: u32 = 10_080;
const MONTHLY_MIN: u32 = 43_200;
/// Older Codex bucket lengths drift by a minute.
const DURATION_TOLERANCE_MIN: u32 = 1;
/// The `Retry-After` assumed when a 429 carries none.
const DEFAULT_RETRY_AFTER_MS: i64 = BACKOFF_MAX_MS;
/// The `chatgpt_base_url` Codex uses when none is configured.
const DEFAULT_BASE_URL: &str = "https://chatgpt.com/backend-api";

/// Reads one Codex home.
pub struct Codex {
    auth: PathBuf,
    /// `<home>/config.toml` first, then any system config files.
    configs: Vec<PathBuf>,
    fs: Arc<dyn CredFs>,
    transport: Arc<dyn Transport>,
}

impl Codex {
    /// `home` is `$CODEX_HOME` or `~/.codex`; `system_configs` are the machine-wide Codex config files.
    #[must_use]
    pub fn new(
        home: PathBuf,
        system_configs: Vec<PathBuf>,
        fs: Arc<dyn CredFs>,
        transport: Arc<dyn Transport>,
    ) -> Self {
        let mut configs = vec![home.join("config.toml")];
        configs.extend(system_configs);
        Self {
            auth: home.join("auth.json"),
            configs,
            fs,
            transport,
        }
    }
}

/// Unpadded or padded base64url; `None` for any other character or an impossible length.
fn b64url(text: &str) -> Option<Vec<u8>> {
    let text = text.trim_end_matches('=');
    if text.len() % 4 == 1 {
        return None;
    }
    let (mut out, mut acc, mut bits) = (Vec::with_capacity(text.len() * 3 / 4), 0_u32, 0_u32);
    for b in text.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// The claims of a JWT, unverified (the server decides validity).
fn jwt_claims(jwt: &str) -> Option<Value> {
    serde_json::from_slice(&b64url(jwt.split('.').nth(1)?)?).ok()
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key)?.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// What `auth.json` allows.
enum Login {
    /// An API-key login: no subscription usage exists.
    ApiKey,
    /// No token in the file (keyring-only login, or signed out).
    NoToken,
    ChatGpt(Box<ChatGpt>),
}

struct ChatGpt {
    token: Zeroizing<String>,
    account_id: Option<String>,
    /// JWT `exp` of the access token, Unix ms; `None` when it cannot be read.
    expires_at_ms: Option<i64>,
    email: Option<Box<str>>,
    plan: Option<Box<str>>,
}

fn parse_auth(raw: &str) -> Option<Login> {
    let root: Value = serde_json::from_str(raw).ok()?;
    let mode = text(&root, "auth_mode").map(str::to_ascii_lowercase);
    let tokens = root.get("tokens").filter(|t| t.is_object());
    let token = tokens.and_then(|t| text(t, "access_token"));
    let api_key_mode = mode
        .as_deref()
        .is_some_and(|m| m.contains("apikey") || m.contains("api_key"));
    let api_key_only = mode.is_none() && token.is_none() && text(&root, "OPENAI_API_KEY").is_some();
    if api_key_mode || api_key_only {
        return Some(Login::ApiKey);
    }
    let (Some(tokens), Some(token)) = (tokens, token) else {
        return Some(Login::NoToken);
    };
    let expires_at_ms = jwt_claims(token)
        .and_then(|c| c.get("exp").and_then(Value::as_i64))
        .map(|secs| secs.saturating_mul(1000));
    let id_claims = text(tokens, "id_token").and_then(jwt_claims);
    let email = id_claims.as_ref().and_then(|c| text(c, "email")).map(Into::into);
    let plan = id_claims
        .as_ref()
        .and_then(|c| c.get("https://api.openai.com/auth"))
        .and_then(|a| text(a, "chatgpt_plan_type"))
        .map(Into::into);
    Some(Login::ChatGpt(Box::new(ChatGpt {
        token: Zeroizing::new(token.to_owned()),
        account_id: text(tokens, "account_id").map(str::to_owned),
        expires_at_ms,
        email,
        plan,
    })))
}

/// A TOML scalar's text: the quoted string, or the bare value up to a comment.
fn toml_value(raw: &str) -> &str {
    let raw = raw.trim();
    match raw.chars().next() {
        Some(q @ ('"' | '\'')) => raw[1..].split(q).next().unwrap_or(""),
        _ => raw.split('#').next().unwrap_or("").trim(),
    }
}

/// `true` when the top-level keys of a Codex `config.toml` select a `profile` or a non-default
/// `chatgpt_base_url`: usage then belongs to somewhere other than chatgpt.com.
fn config_reroutes(config: &str) -> bool {
    for line in config.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            break;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = toml_value(value);
        match key.trim() {
            "profile" if !value.is_empty() => return true,
            "chatgpt_base_url"
                if !value.is_empty() && !value.trim_end_matches('/').eq_ignore_ascii_case(DEFAULT_BASE_URL) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// One window of the answer: `(used percent, length in minutes, reset in Unix ms)`.
struct Raw {
    used_pct: f32,
    minutes: Option<u32>,
    resets_at_ms: Option<i64>,
}

fn secs_ms(value: Option<&Value>) -> Option<i64> {
    let secs = value?.as_f64().filter(|f| f.is_finite() && *f > 0.0)?;
    Some((secs * 1000.0).round() as i64)
}

fn pct(value: Option<&Value>) -> Option<f32> {
    Some(value?.as_f64().filter(|f| f.is_finite())?.clamp(0.0, 100.0) as f32)
}

fn raw_window(value: Option<&Value>) -> Option<Raw> {
    let value = value?;
    let minutes = value
        .get("limit_window_seconds")
        .and_then(Value::as_f64)
        .filter(|s| s.is_finite() && *s > 0.0)
        .map(|s| (s / 60.0).ceil() as u32);
    Some(Raw {
        used_pct: pct(value.get("used_percent"))?,
        minutes,
        resets_at_ms: secs_ms(value.get("reset_at")),
    })
}

fn near(minutes: Option<u32>, target: u32) -> bool {
    minutes.is_some_and(|m| m.abs_diff(target) <= DURATION_TOLERANCE_MIN)
}

/// The window when its length is neither the session's nor the week's.
fn unclassified(raw: Option<&Raw>) -> Option<&Raw> {
    raw.filter(|r| !near(r.minutes, SESSION_MIN) && !near(r.minutes, WEEKLY_MIN))
}

fn to_window(kind: WinKind, raw: &Raw, expected_min: u32) -> Window {
    Window {
        kind,
        used_pct: raw.used_pct,
        // A window of the expected length (within the drift) reports exactly that length.
        window_min: raw
            .minutes
            .filter(|_| !near(raw.minutes, expected_min))
            .unwrap_or(expected_min),
        resets_at_ms: raw.resets_at_ms,
    }
}

/// Windows by duration, not by slot: 300 min is the session, 10080 the week. A window of any other (or no)
/// duration keeps its legacy slot: primary is the session, secondary the week. The monthly `individual_limit`
/// (a seat's spend cap) shows only when there is neither.
fn map_windows(body: &[u8]) -> Option<(Vec<Window>, Option<Box<str>>)> {
    let root: Value = serde_json::from_slice(body).ok()?;
    let limit = root.get("rate_limit");
    let primary = raw_window(limit.and_then(|l| l.get("primary_window")));
    let secondary = raw_window(limit.and_then(|l| l.get("secondary_window")));
    let (mut session, mut weekly) = (None, None);
    for raw in [&primary, &secondary].into_iter().flatten() {
        if near(raw.minutes, SESSION_MIN) && session.is_none() {
            session = Some(raw);
        } else if near(raw.minutes, WEEKLY_MIN) && weekly.is_none() {
            weekly = Some(raw);
        }
    }
    session = session.or(unclassified(primary.as_ref()));
    weekly = weekly.or(unclassified(secondary.as_ref()));
    let mut windows = Vec::new();
    windows.extend(session.map(|r| to_window(WinKind::FiveHour, r, SESSION_MIN)));
    windows.extend(weekly.map(|r| to_window(WinKind::Weekly, r, WEEKLY_MIN)));
    if windows.is_empty() {
        let individual = root.get("spend_control").and_then(|s| s.get("individual_limit"));
        if let Some(remaining) = pct(individual.and_then(|i| i.get("remaining_percent"))) {
            windows.push(Window {
                kind: WinKind::Monthly,
                used_pct: 100.0 - remaining,
                window_min: MONTHLY_MIN,
                resets_at_ms: secs_ms(individual.and_then(|i| i.get("reset_at"))),
            });
        }
    }
    let plan = text(&root, "plan_type").map(Into::into);
    (!windows.is_empty()).then_some((windows, plan))
}

fn fail(failure: Failure, message: &str) -> FetchError {
    let mut err = FetchError::new(failure, Source::CodexHttp);
    err.message = Some(message.into());
    err
}

fn classify(resp: &Response, now_ms: i64) -> FetchError {
    match resp.status {
        429 => FetchError {
            retry_after_ms: Some(resp.retry_after(now_ms).map_or(DEFAULT_RETRY_AFTER_MS, |d| {
                i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
            })),
            ..fail(Failure::RateLimited, "Codex usage is temporarily rate limited.")
        },
        401 | 403 => FetchError {
            auth: true,
            ..fail(
                Failure::StaleToken,
                "Codex rejected the sign-in; usage updates the next time Codex runs.",
            )
        },
        status => fail(Failure::Server, &format!("Codex usage answered HTTP {status}.")),
    }
}

fn transport_failure(err: TransportError) -> FetchError {
    match err {
        TransportError::Timeout | TransportError::Network => fail(Failure::Network, &err.to_string()),
        TransportError::TooLarge => fail(Failure::Parse, &err.to_string()),
    }
}

impl UsageProvider for Codex {
    fn provider(&self) -> Provider {
        Provider::Codex
    }

    fn credential_files(&self) -> Vec<PathBuf> {
        vec![self.auth.clone()]
    }

    fn fetch(&self, ctx: &FetchCtx<'_>) -> Result<Reading, FetchError> {
        let login = self
            .fs
            .read(&self.auth)
            .and_then(|raw| parse_auth(&raw))
            .ok_or_else(|| fail(Failure::MissingCredentials, "No Codex sign-in found."))?;
        let login = match login {
            Login::ApiKey => {
                return Err(fail(
                    Failure::Unavailable,
                    "Codex is signed in with an API key; it has no subscription usage.",
                ));
            }
            Login::NoToken => {
                return Err(fail(
                    Failure::Unavailable,
                    "The Codex sign-in is not stored in auth.json.",
                ));
            }
            Login::ChatGpt(login) => login,
        };
        if self
            .configs
            .iter()
            .any(|p| self.fs.read(p).is_some_and(|c| config_reroutes(&c)))
        {
            return Err(fail(
                Failure::Unavailable,
                "Codex uses a profile or a custom chatgpt_base_url.",
            ));
        }
        let account = login.account_id.clone().map(|id| AccountKey(id.into()));
        let with_account = |mut err: FetchError| {
            err.account.clone_from(&account);
            err
        };
        let account_id = login.account_id.as_deref().ok_or_else(|| {
            with_account(fail(
                Failure::MissingCredentials,
                "The Codex sign-in has no account id.",
            ))
        })?;
        if !token_usable(login.expires_at_ms, ctx.now_ms, CODEX_EXPIRY_MARGIN_MS) {
            return Err(with_account(fail(
                Failure::StaleToken,
                "The Codex sign-in expired; usage updates the next time Codex runs.",
            )));
        }
        let request = Request::new(Endpoint::CodexUsage)
            .header("Authorization", format!("Bearer {}", login.token.as_str()))
            .header("ChatGPT-Account-Id", account_id)
            .header("OpenAI-Beta", "codex-1")
            .header("originator", "zookeepr")
            .header("User-Agent", user_agent());
        let resp = self
            .transport
            .get(&request)
            .map_err(|e| with_account(transport_failure(e)))?;
        if !resp.is_success() {
            return Err(with_account(classify(&resp, ctx.now_ms)));
        }
        let (windows, plan) = map_windows(&resp.body)
            .ok_or_else(|| with_account(fail(Failure::Parse, "Codex usage had no readable windows.")))?;
        Ok(Reading {
            provider: Provider::Codex,
            env: ctx.env.clone(),
            account,
            account_label: login.email.clone(),
            plan: plan.or_else(|| login.plan.clone()),
            windows,
            status: Status::Ok,
            failure: None,
            message: None,
            source: Source::CodexHttp,
            observed_at_ms: ctx.now_ms,
            checked_at_ms: ctx.now_ms,
            retry_at_ms: None,
        })
    }
}

#[cfg(test)]
#[path = "codex_tests.rs"]
mod tests;
