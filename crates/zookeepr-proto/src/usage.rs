//! Usage readings (D48–D51; PLAN §Usage): the token-free types each environment's daemon gathers and the app
//! shows, plus the `usage.*` requests. Tokens never appear here: nothing in these types can carry one.
//!
//! The app and CLI cannot depend on the `zookeepr` crate, so the types live in the shared protocol crate.

use serde::{Deserialize, Serialize};

use crate::ids::TerminalId;
use crate::model::EnvId;
use crate::unknown::Unrecognized;

/// `usage.show` `{}` → [`UsageList`]: the cached readings. From an `app` connection only (no CLI verb).
pub const USAGE_SHOW: &str = "usage.show";
/// `usage.refresh` [`UsageRefresh`] → op id, then [`RefreshResult`]: the manual reload (↻, palette). From an `app`
/// connection only (no CLI verb). Always allowed regardless of the watch; never past a provider switch (`usage_disabled`
/// when every requested provider is off), the 30 s minimum or a `Retry-After`.
pub const USAGE_REFRESH: &str = "usage.refresh";
/// `usage.claude_statusline` [`Statusline`] → `{}`: Claude's live `rate_limits`, from the statusline reporter
/// (role `reporter`) only.
pub const USAGE_CLAUDE_STATUSLINE: &str = "usage.claude_statusline";

/// A usage provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Claude,
    Codex,
    Copilot,
    /// A provider a newer build names: not one of [`Provider::ALL`], so it is neither shown nor fetched.
    #[serde(other)]
    Unknown,
}

impl Provider {
    /// Every provider, in display order.
    pub const ALL: [Provider; 3] = [Provider::Claude, Provider::Codex, Provider::Copilot];
}

/// Where a reading came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    ClaudeStatusline,
    ClaudeOauth,
    CodexHttp,
    /// Copilot itself, asked with its own sign-in.
    CopilotCli,
    CopilotGh,
    CopilotCache,
    /// A source a newer daemon names.
    #[serde(other)]
    Unknown,
}

/// A reading's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Fetching,
    Ok,
    Error,
    Unavailable,
    /// A state a newer daemon sends; its value is not shown.
    #[serde(other)]
    Unknown,
}

/// Why a reading is an error or unavailable (the tooltip explains it; the value is hidden).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    MissingCredentials,
    StaleToken,
    MissingScope,
    NoSubscription,
    RateLimited,
    Network,
    Server,
    Parse,
    CliUnavailable,
    Unavailable,
    /// A failure a newer daemon names.
    #[serde(other)]
    Unknown,
}

/// What a window measures.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WinKind {
    FiveHour,
    Weekly,
    Monthly,
    /// A per-model weekly limit (Claude `weekly_scoped`), named by the model.
    ModelWeekly(Box<str>),
    /// A named quota bucket (Copilot `AIC`, `Chat`, `Completions`).
    Bucket(Box<str>),
    /// A window a newer daemon measures.
    #[serde(untagged)]
    Unknown(Unrecognized),
}

/// One usage window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub kind: WinKind,
    /// 0–100.
    pub used_pct: f32,
    /// Length of the window in minutes; 0 when unknown.
    pub window_min: u32,
    /// Unix ms the window resets, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_ms: Option<i64>,
}

/// A provider account: Claude `accountUuid`, Codex `account_id`, Copilot `host:login`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AccountKey(pub Box<str>);

/// Another account signed in at the same provider, beside the one in use (Copilot keeps several).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OtherAccount {
    pub account: AccountKey,
    pub account_label: Box<str>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<Box<str>>,
    pub windows: Vec<Window>,
    /// Unix ms the windows were observed.
    pub observed_at_ms: i64,
}

/// One provider's reading in one environment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    pub provider: Provider,
    pub env: EnvId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AccountKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_label: Option<Box<str>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<Box<str>>,
    #[serde(default)]
    pub windows: Vec<Window>,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<Box<str>>,
    pub source: Source,
    /// Unix ms the windows were observed.
    pub observed_at_ms: i64,
    /// Unix ms of the last attempt.
    pub checked_at_ms: i64,
    /// Unix ms before which no automatic attempt happens (`Retry-After`, backoff).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_at_ms: Option<i64>,
    /// The other accounts with numbers of their own: the popover alone shows them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub others: Vec<OtherAccount>,
}

/// How alarming a percentage is (D51).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Normal,
    /// From 80 %.
    Warn,
    /// From 90 %.
    Critical,
}

/// The tone of `used_pct`. Always the used percentage, even when the app shows the remaining one.
pub fn tone(used_pct: f32) -> Tone {
    if used_pct >= 90.0 {
        Tone::Critical
    } else if used_pct >= 80.0 {
        Tone::Warn
    } else {
        Tone::Normal
    }
}

/// The window a provider's icon shows: Copilot's `AIC` bucket, else (and for the other providers) the most
/// constrained window. `None` for a reading without windows.
pub fn headline(reading: &Reading) -> Option<&Window> {
    let most_used = || reading.windows.iter().max_by(|a, b| a.used_pct.total_cmp(&b.used_pct));
    if reading.provider == Provider::Copilot
        && let Some(aic) = reading.windows.iter().find(|w| w.kind == WinKind::Bucket("AIC".into()))
    {
        return Some(aic);
    }
    most_used()
}

/// The `usage.show` result.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageList {
    pub readings: Vec<Reading>,
}

/// `usage.refresh` params: one provider, or every provider when omitted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageRefresh {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<Provider>,
}

/// Why a manual reload was not sent for a provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThrottleReason {
    /// A manual request went out less than 30 s ago.
    MinInterval,
    /// The provider answered with a `Retry-After` that has not passed.
    RetryAfter,
    /// Three authentication failures with the same credentials; one manual retry is allowed, then this.
    AuthHold,
    /// A reason a newer daemon sends.
    #[serde(other)]
    Unknown,
}

/// A provider a manual reload did not fetch, and until when.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Throttled {
    pub provider: Provider,
    pub until_ms: i64,
    pub reason: ThrottleReason,
}

/// The `usage.refresh` final result: the readings after the reload, and what it skipped.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RefreshResult {
    pub readings: Vec<Reading>,
    #[serde(default)]
    pub throttled: Vec<Throttled>,
    /// Requested providers whose `usage.<p>.enabled` is off.
    #[serde(default)]
    pub disabled: Vec<Provider>,
}

/// One Claude `rate_limits` window as the statusline sends it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RateWindow {
    /// 0–100.
    pub used_percentage: f64,
    /// Epoch seconds (milliseconds are tolerated).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<f64>,
}

/// `usage.claude_statusline` params.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Statusline {
    pub terminal: TerminalId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub five_hour: Option<RateWindow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seven_day: Option<RateWindow>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reading_wire_shape_is_snake_case_and_token_free() {
        let reading = Reading {
            provider: Provider::Claude,
            env: EnvId::Wsl("Ubuntu".into()),
            account: Some(AccountKey("acc-1".into())),
            account_label: None,
            plan: Some("max".into()),
            windows: vec![
                Window {
                    kind: WinKind::FiveHour,
                    used_pct: 42.5,
                    window_min: 300,
                    resets_at_ms: Some(1_700_000_000_000),
                },
                Window {
                    kind: WinKind::ModelWeekly("opus".into()),
                    used_pct: 1.0,
                    window_min: 10_080,
                    resets_at_ms: None,
                },
            ],
            status: Status::Ok,
            failure: None,
            message: None,
            source: Source::ClaudeOauth,
            observed_at_ms: 5,
            checked_at_ms: 6,
            retry_at_ms: None,
            others: Vec::new(),
        };
        let value = serde_json::to_value(&reading).unwrap();
        assert_eq!(
            value,
            json!({
                "provider": "claude", "env": "wsl:Ubuntu", "account": "acc-1", "plan": "max",
                "windows": [
                    {"kind": "five_hour", "used_pct": 42.5, "window_min": 300, "resets_at_ms": 1_700_000_000_000_i64},
                    {"kind": {"model_weekly": "opus"}, "used_pct": 1.0, "window_min": 10080}
                ],
                "status": "ok", "source": "claude_oauth", "observed_at_ms": 5, "checked_at_ms": 6
            })
        );
        assert_eq!(serde_json::from_value::<Reading>(value).unwrap(), reading);
    }

    fn win(kind: WinKind, used_pct: f32) -> Window {
        Window {
            kind,
            used_pct,
            window_min: 0,
            resets_at_ms: None,
        }
    }

    fn reading_of(provider: Provider, windows: Vec<Window>) -> Reading {
        Reading {
            provider,
            env: EnvId::Native,
            account: None,
            account_label: None,
            plan: None,
            windows,
            status: Status::Ok,
            failure: None,
            message: None,
            source: Source::CodexHttp,
            observed_at_ms: 0,
            checked_at_ms: 0,
            retry_at_ms: None,
            others: Vec::new(),
        }
    }

    #[test]
    fn tone_thresholds_and_headline() {
        assert_eq!(tone(0.0), Tone::Normal);
        assert_eq!(tone(79.99), Tone::Normal);
        assert_eq!(tone(80.0), Tone::Warn);
        assert_eq!(tone(89.99), Tone::Warn);
        assert_eq!(tone(90.0), Tone::Critical);
        assert_eq!(tone(100.0), Tone::Critical);

        let codex = reading_of(
            Provider::Codex,
            vec![
                win(WinKind::FiveHour, 20.0),
                win(WinKind::Weekly, 61.0),
                win(WinKind::Monthly, 5.0),
            ],
        );
        assert_eq!(headline(&codex).map(|w| &w.kind), Some(&WinKind::Weekly));
        let copilot = reading_of(
            Provider::Copilot,
            vec![
                win(WinKind::Bucket("Chat".into()), 95.0),
                win(WinKind::Bucket("AIC".into()), 10.0),
                win(WinKind::Bucket("Completions".into()), 0.0),
            ],
        );
        assert_eq!(
            headline(&copilot).map(|w| w.used_pct),
            Some(10.0),
            "the AIC bucket, not the highest"
        );
        let no_aic = reading_of(Provider::Copilot, vec![win(WinKind::Bucket("Chat".into()), 30.0)]);
        assert_eq!(headline(&no_aic).map(|w| w.used_pct), Some(30.0));
        // The AIC rule is Copilot's only.
        let claude = reading_of(
            Provider::Claude,
            vec![win(WinKind::Bucket("AIC".into()), 1.0), win(WinKind::Weekly, 2.0)],
        );
        assert_eq!(headline(&claude).map(|w| w.used_pct), Some(2.0));
        assert_eq!(headline(&reading_of(Provider::Claude, Vec::new())), None);
    }

    #[test]
    fn throttle_reasons_use_the_wire_names() {
        for (reason, name) in [
            (ThrottleReason::MinInterval, "min_interval"),
            (ThrottleReason::RetryAfter, "retry_after"),
            (ThrottleReason::AuthHold, "auth_hold"),
        ] {
            assert_eq!(serde_json::to_value(reason).unwrap(), json!(name));
        }
    }

    #[test]
    fn statusline_params_accept_integer_and_float_windows() {
        let post: Statusline = serde_json::from_value(json!({
            "terminal": "t_0000000a",
            "five_hour": {"used_percentage": 23, "resets_at": 1_738_425_600},
            "seven_day": {"used_percentage": 41.2}
        }))
        .unwrap();
        assert_eq!(post.five_hour.unwrap().resets_at, Some(1_738_425_600.0));
        assert_eq!(post.seven_day.unwrap().resets_at, None);
        assert_eq!(post.config_dir, None);
    }
}
