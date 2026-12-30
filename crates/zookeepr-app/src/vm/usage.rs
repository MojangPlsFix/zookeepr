//! Usage as the app shows it (M4.U2, M4.U3, M4.U6; D49–D51, PLAN §Usage display spec).
//!
//! [`UsageStore`] mirrors one environment's readings: the `usage` field of its `events.subscribe` snapshot, then
//! every `usage.changed`, plus what the last manual reload (`usage.refresh`) skipped. The rail shows only the
//! selected environment's store, so another environment's reading is never shown (D49, AC-RAIL-09).
//!
//! From a store this builds the rail buttons ([`rail_inputs`]: icon, most-constrained percentage, tooltip), the
//! short window line (`5h 42% · wk 18%`, shown instead of the percentage where it fits) and one provider's detail
//! popover ([`popover`]: its account, last update and every window with its value, bar and reset text). Rules:
//! - A provider has a button when its reading has windows, or is an error the user can act on. Nothing is shown
//!   while a provider is not there or signed out: first run shows nothing (AC-RAIL-10, `s-usage-none`). Copilot's core
//!   says in a sentence why one that is there has no usage, and that is shown (AC-USAGE-16).
//! - An error hides every value: icon only in the rail, the reason in its tooltip and on its popover line
//!   (D51, AC-RAIL-11, AC-USAGE-10).
//! - Values round to whole percent; ≥ 80 % warns, ≥ 90 % is critical (D51, [`crate::vm::rail::usage_tone`]).
//!   With `[usage] show_remaining` every number and bar shows what is left; the tone stays that of the used share.
//! - Times are injected: `now_ms` from the app's clock, the local UTC offset at an instant from `ui::clock`.
//!
//! No `gpui` import: `ui/rail.rs` and `ui/usage_popover.rs` paint these.

use zookeepr_proto::usage::{self, Failure, Provider, Reading, RefreshResult, Status, Throttled, WinKind, Window};

use crate::icons::Icon;

use super::new_worktree::age;
use super::rail::{Tooltip, USAGE_BUTTON_WIDTH, UsageInput, UsageReading, WIDTH as RAIL_WIDTH};

/// Average advance of a rail value character (`type.roles.rail_usage_value`, 11 px Geist, tabular digits), for
/// deciding whether the short line fits.
pub const RAIL_CHAR_PX: f32 = 6.5;

const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const DAY_MS: i64 = 24 * HOUR_MS;
/// Resets closer than this read as a countdown (`resets in 2h 13m`); later ones as a weekday and time.
const COUNTDOWN_MS: i64 = 12 * HOUR_MS;
/// Resets closer than this read as a weekday and time (`resets Thu 09:00`); later ones as a date (`resets Jan 1`).
const WEEKDAY_MS: i64 = 7 * DAY_MS;
/// Copilot's premium-requests bucket, the one its icon shows.
const PREMIUM_BUCKET: &str = "AIC";

/// The key in element ids (`rail.usage:claude`).
pub const fn provider_id(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "claude",
        Provider::Codex => "codex",
        Provider::Copilot => "copilot",
        Provider::Unknown => "unknown",
    }
}

/// The name in tooltips and the popover.
pub const fn provider_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Claude",
        Provider::Codex => "Codex",
        Provider::Copilot => "Copilot",
        Provider::Unknown => "Unknown",
    }
}

/// `ui-spec [icons] claude|openai|copilot`.
pub const fn provider_icon(provider: Provider) -> Icon {
    match provider {
        Provider::Claude => Icon::ClaudeUsage,
        Provider::Codex => Icon::OpenAi,
        // Only the providers of `Provider::ALL` are drawn.
        Provider::Copilot | Provider::Unknown => Icon::CopilotUsage,
    }
}

/// One environment's readings as its core last reported them, and the last manual reload's answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsageStore {
    readings: Vec<Reading>,
    /// What the last answered `usage.refresh` did not fetch (the 30 s minimum, a `Retry-After`, an auth hold).
    throttled: Vec<Throttled>,
    /// `usage.refresh` answers received, refusals included.
    answers: u64,
}

impl UsageStore {
    /// The readings of a snapshot's `usage` field or a `usage.changed` event; true when they changed.
    pub fn set(&mut self, readings: Vec<Reading>) -> bool {
        if readings == self.readings {
            return false;
        }
        self.readings = readings;
        true
    }

    pub fn readings(&self) -> &[Reading] {
        &self.readings
    }

    /// A `usage.refresh` was answered: its result, or `None` when the core refused it. Its readings count although they look
    /// like the last ones, for which the core sends no `usage.changed`: their age is new.
    pub fn answered(&mut self, result: Option<RefreshResult>) {
        self.answers += 1;
        let Some(result) = result else {
            self.throttled.clear();
            return;
        };
        self.throttled = result.throttled;
        for reading in result.readings {
            let mut held = self.readings.iter_mut();
            match held.find(|held| held.provider == reading.provider) {
                Some(held) => *held = reading,
                None => self.readings.push(reading),
            }
        }
    }

    pub fn throttled(&self) -> &[Throttled] {
        &self.throttled
    }

    pub fn answers(&self) -> u64 {
        self.answers
    }
}

/// How a reading shows, if at all.
enum Shown<'a> {
    /// Its windows, `windows` non-empty.
    Values(&'a Reading),
    /// The error's reason; no value.
    Error(&'a Reading),
}

/// Failures that mean the provider is not set up here: nothing to show and nothing the user is asked to do.
const fn absent(failure: Option<Failure>) -> bool {
    matches!(
        failure,
        Some(Failure::MissingCredentials | Failure::NoSubscription | Failure::CliUnavailable | Failure::Unavailable)
    )
}

/// The sentence in which the core says what a provider that is there lacks: Copilot's alone does, whose sign-in has many
/// forms.
fn told(reading: &Reading) -> Option<&str> {
    let told = reading.provider == Provider::Copilot && absent(reading.failure);
    reading.message.as_deref().filter(|_| told)
}

fn shown(reading: &Reading) -> Option<Shown<'_>> {
    match reading.status {
        Status::Unavailable | Status::Unknown => None,
        Status::Error if absent(reading.failure) && told(reading).is_none() => None,
        Status::Error => Some(Shown::Error(reading)),
        Status::Ok | Status::Fetching if reading.windows.is_empty() => None,
        Status::Ok | Status::Fetching => Some(Shown::Values(reading)),
    }
}

/// The readings that show, one per provider in rail order (claude, codex, copilot).
fn shown_readings(readings: &[Reading]) -> Vec<Shown<'_>> {
    Provider::ALL
        .iter()
        .filter_map(|p| readings.iter().filter(|r| r.provider == *p).find_map(shown))
        .collect()
}

/// A window's value in whole percent, 0–100.
pub fn percent(window: &Window) -> u8 {
    window.used_pct.round().clamp(0.0, 100.0) as u8
}

/// The percentage a surface shows for `used`: with `[usage] show_remaining`, what is left of it.
pub fn shown_percent(used: u8, remaining: bool) -> u8 {
    if remaining { 100u8.saturating_sub(used) } else { used }
}

/// The popover label (`copy.usage_rows`): `5-hour`, `Weekly`, `Weekly · Sonnet`, `Premium requests`.
pub fn window_label(kind: &WinKind) -> String {
    match kind {
        WinKind::FiveHour => "5-hour".to_owned(),
        WinKind::Weekly => "Weekly".to_owned(),
        WinKind::Monthly => "Monthly".to_owned(),
        WinKind::ModelWeekly(model) => format!("Weekly · {}", capitalized(model)),
        WinKind::Bucket(bucket) if &**bucket == PREMIUM_BUCKET => "Premium requests".to_owned(),
        WinKind::Bucket(bucket) => bucket.to_string(),
        WinKind::Unknown(_) => "Other limit".to_owned(),
    }
}

/// The short-line label: `5h`, `wk`, `mo`, `premium`.
fn short_label(kind: &WinKind) -> String {
    match kind {
        WinKind::FiveHour => "5h".to_owned(),
        WinKind::Weekly => "wk".to_owned(),
        WinKind::Monthly => "mo".to_owned(),
        WinKind::ModelWeekly(model) => format!("wk {}", model.to_lowercase()),
        WinKind::Bucket(bucket) if &**bucket == PREMIUM_BUCKET => "premium".to_owned(),
        WinKind::Bucket(bucket) => bucket.to_lowercase(),
        WinKind::Unknown(_) => "other".to_owned(),
    }
}

fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// `Weekly` → `weekly`: a label inside a sentence (the tooltip).
fn in_sentence(label: &str) -> String {
    let mut chars = label.chars();
    chars
        .next()
        .map(|first| first.to_lowercase().chain(chars).collect())
        .unwrap_or_default()
}

/// Display order of windows: 5-hour, weekly, per-model weekly, monthly, premium requests, other buckets.
fn rank(kind: &WinKind) -> u8 {
    match kind {
        WinKind::FiveHour => 0,
        WinKind::Weekly => 1,
        WinKind::ModelWeekly(_) => 2,
        WinKind::Monthly => 3,
        WinKind::Bucket(bucket) if &**bucket == PREMIUM_BUCKET => 4,
        WinKind::Bucket(_) => 5,
        WinKind::Unknown(_) => 6,
    }
}

fn ordered(windows: &[Window]) -> Vec<&Window> {
    let mut windows: Vec<&Window> = windows.iter().collect();
    windows.sort_by_key(|w| rank(&w.kind));
    windows
}

/// The windows a one-line summary names (tooltip, short line): the account-wide ones (5-hour, weekly, monthly,
/// premium requests); per-model limits and other buckets are popover-only. Without any, the headline window.
fn summary(reading: &Reading) -> Vec<&Window> {
    let main: Vec<&Window> = ordered(&reading.windows)
        .into_iter()
        .filter(|w| match &w.kind {
            WinKind::FiveHour | WinKind::Weekly | WinKind::Monthly => true,
            WinKind::Bucket(bucket) => &**bucket == PREMIUM_BUCKET,
            WinKind::ModelWeekly(_) | WinKind::Unknown(_) => false,
        })
        .collect();
    if main.is_empty() {
        usage::headline(reading).into_iter().collect()
    } else {
        main
    }
}

/// The short window line (D51): `5h 42% · wk 18%`.
pub fn short_line(reading: &Reading, remaining: bool) -> String {
    summary(reading)
        .iter()
        .map(|w| format!("{} {}%", short_label(&w.kind), shown_percent(percent(w), remaining)))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Each provider's rail percentage in one line (`copy.tray_usage`): `Claude 42 % · Codex 82 %`. A provider in error has
/// none; `None` when no provider has a value.
pub fn tightest_line(readings: &[Reading], remaining: bool) -> Option<String> {
    let values: Vec<String> = shown_readings(readings)
        .into_iter()
        .filter_map(|shown| match shown {
            Shown::Values(reading) => Some((reading.provider, usage::headline(reading)?)),
            Shown::Error(_) => None,
        })
        .map(|(provider, window)| {
            let value = shown_percent(percent(window), remaining);
            format!("{} {value}%", provider_name(provider))
        })
        .collect();
    (!values.is_empty()).then(|| values.join(" · "))
}

/// Whether `text` fits `room` logical px at the rail's value size (the short line replaces the percentage only
/// where it fits; the 32 px rail button never has the room, AC-USAGE-11).
pub fn fits(text: &str, room: f32) -> bool {
    text.chars().count() as f32 * RAIL_CHAR_PX <= room
}

/// The tooltip line of a reading with values (AC-RAIL-18): `Claude: 5-hour 42% · weekly 18%`.
fn summary_tooltip(reading: &Reading, remaining: bool) -> String {
    let windows: Vec<String> = summary(reading)
        .iter()
        .map(|w| {
            let value = shown_percent(percent(w), remaining);
            format!("{} {value}%", in_sentence(&window_label(&w.kind)))
        })
        .collect();
    format!("{}: {}", provider_name(reading.provider), windows.join(" · "))
}

/// Why a provider shows no value (accepted defaults, DECISIONS 2026-12-16 delegation).
pub fn reason(reading: &Reading) -> String {
    if let Some(told) = told(reading) {
        return told.to_owned();
    }
    let name = provider_name(reading.provider);
    match reading.failure {
        Some(Failure::StaleToken) => format!("updates the next time {name} runs"),
        Some(Failure::MissingScope) => format!("sign in to {name} again to allow usage reads"),
        Some(Failure::RateLimited) => format!("{name} is rate limiting requests; trying again later"),
        Some(Failure::Network) => format!("{name} could not be reached"),
        Some(Failure::Server) => format!("{name}'s server failed to answer"),
        Some(Failure::Parse) => format!("{name} sent an answer zookeepr does not understand"),
        Some(
            Failure::MissingCredentials
            | Failure::NoSubscription
            | Failure::CliUnavailable
            | Failure::Unavailable
            | Failure::Unknown,
        )
        | None => "usage is unavailable".to_owned(),
    }
}

/// The rail's usage buttons for one environment's readings (claude, codex, copilot); `open` is the provider
/// whose popover is open (AC-RAIL-12), `remaining` is `[usage] show_remaining`.
pub fn rail_inputs(readings: &[Reading], open: Option<Provider>, remaining: bool) -> Vec<UsageInput> {
    shown_readings(readings)
        .into_iter()
        .map(|shown| match shown {
            Shown::Values(reading) => UsageInput {
                provider: reading.provider,
                reading: UsageReading::Percent(usage::headline(reading).map_or(0, percent)),
                short: Some(short_line(reading, remaining)),
                tooltip: Tooltip {
                    title: summary_tooltip(reading, remaining),
                    note: None,
                },
                remaining,
                open: open == Some(reading.provider),
            },
            Shown::Error(reading) => UsageInput {
                provider: reading.provider,
                reading: UsageReading::Error,
                short: None,
                tooltip: Tooltip {
                    title: format!("{}: {}", provider_name(reading.provider), reason(reading)),
                    note: reading
                        .message
                        .as_deref()
                        .filter(|_| told(reading).is_none())
                        .map(str::to_owned),
                },
                remaining,
                open: open == Some(reading.provider),
            },
        })
        .collect()
}

/// One provider's detail popover (R12, D51, AC-USAGE-02/04/06/10).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Popover {
    pub provider: Provider,
    /// The account name (email, login), on its own line under the head.
    pub account: Option<String>,
    /// `3m ago`: the age of what is shown.
    pub ago: String,
    pub body: Body,
    /// The other accounts of the provider, each below the one before.
    pub others: Vec<Other>,
}

/// An account beside the one in use: its name, the age of its numbers and its windows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Other {
    pub account: String,
    pub ago: String,
    pub lines: Vec<Line>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Body {
    /// One line per window.
    Lines(Vec<Line>),
    /// The error's reason instead of any value.
    Reason(String),
}

/// One window line: label, value, reset text and bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub label: String,
    /// `42%`.
    pub value: String,
    /// The bar's width, 0–100: the number in `value`.
    pub fill: u8,
    /// The tone of the used share, for the value and the bar.
    pub tone: usage::Tone,
    /// `resets in 2h 13m`; `None` when the provider gives no reset time.
    pub reset: Option<String>,
}

/// The account a popover names: the label the core read (email), else Copilot's login (`host:login` key).
fn account(reading: &Reading) -> Option<String> {
    if let Some(label) = &reading.account_label {
        return Some(label.to_string());
    }
    let key = reading.account.as_ref()?;
    (reading.provider == Provider::Copilot).then(|| key.0.rsplit(':').next().unwrap_or(&key.0).to_owned())
}

/// When what a reading shows was true: at its last check, but for Copilot's, whose answer can be a copy it kept.
fn as_of(reading: &Reading) -> i64 {
    if reading.provider == Provider::Copilot {
        reading.observed_at_ms
    } else {
        reading.checked_at_ms
    }
}

/// The reading `provider`'s button shows, if it has one.
fn shown_of(readings: &[Reading], provider: Provider) -> Option<Shown<'_>> {
    readings.iter().filter(|r| r.provider == provider).find_map(shown)
}

/// `provider`'s popover at `now_ms`; `offset_s` gives the local UTC offset (seconds) at a unix ms, `remaining` is
/// `[usage] show_remaining`. `None` when the provider does not show.
pub fn popover(
    readings: &[Reading],
    provider: Provider,
    now_ms: i64,
    offset_s: &dyn Fn(i64) -> i32,
    remaining: bool,
) -> Option<Popover> {
    let line = |w: &Window| {
        let used = percent(w);
        let value = shown_percent(used, remaining);
        Line {
            label: window_label(&w.kind),
            value: format!("{value}%"),
            fill: value,
            tone: usage::tone(f32::from(used)),
            reset: w.resets_at_ms.map(|at| reset_text(now_ms, at, offset_s(at))),
        }
    };
    let lines = |windows: &[Window]| ordered(windows).into_iter().map(line).collect::<Vec<_>>();
    let (reading, body) = match shown_of(readings, provider)? {
        Shown::Values(reading) => (reading, Body::Lines(lines(&reading.windows))),
        Shown::Error(reading) => (reading, Body::Reason(reason(reading))),
    };
    let others = reading.others.iter().map(|other| Other {
        account: other.account_label.to_string(),
        ago: ago_text(now_ms, other.observed_at_ms),
        lines: lines(&other.windows),
    });
    Some(Popover {
        provider,
        account: account(reading),
        ago: ago_text(now_ms, as_of(reading)),
        body,
        others: others.collect(),
    })
}

/// Whether the point `at` (window px) is on one of the rail's usage buttons, given each button's distance from the
/// bottom of a `window_height` window and their height. A press there is the button's own: it switches or closes
/// the popover, so it is no outside click.
pub fn on_trigger(at: (f32, f32), window_height: f32, insets: impl IntoIterator<Item = f32>, height: f32) -> bool {
    let left = (RAIL_WIDTH - USAGE_BUTTON_WIDTH) / 2.0;
    let from_bottom = window_height - at.1;
    (left..left + USAGE_BUTTON_WIDTH).contains(&at.0)
        && insets
            .into_iter()
            .any(|inset| from_bottom > inset && from_bottom <= inset + height)
}

/// `3m ago`; `just now` under a minute (AC-COPY-13).
pub fn ago_text(now_ms: i64, then_ms: i64) -> String {
    if now_ms.saturating_sub(then_ms) < MINUTE_MS {
        return "just now".to_owned();
    }
    let ms = |t: i64| u64::try_from(t).unwrap_or(0);
    format!("{} ago", age(ms(now_ms), ms(then_ms)))
}

/// The time left until a reset, rounded down: `<1m`, `38m`, `3h`, `2h 13m` (shorter than [`COUNTDOWN_MS`]).
fn countdown(left_ms: i64) -> String {
    let minutes = left_ms / MINUTE_MS;
    match (minutes / 60, minutes % 60) {
        (0, 0) => "<1m".to_owned(),
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Month (1–12) and day of the civil date `days` after 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn month_day(days: i64) -> (usize, i64) {
    let z = days + 719_468;
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (month as usize, day)
}

/// `14:05` at the local second `local_s`.
fn time_of_day(local_s: i64) -> String {
    let minute = local_s.rem_euclid(86_400) / 60;
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

/// The moment `at_ms` read at `now_ms`, with the local offset `offset_s`: `14:05` on the same day, else `Dec 22 14:05`.
pub fn moment_text(now_ms: i64, at_ms: i64, offset_s: i32) -> String {
    let local_s = |ms: i64| ms.div_euclid(1000) + i64::from(offset_s);
    let day = |ms| local_s(ms).div_euclid(86_400);
    let time = time_of_day(local_s(at_ms));
    if day(at_ms) == day(now_ms) {
        return time;
    }
    let (month, date) = month_day(day(at_ms));
    format!("{} {date} {time}", MONTHS[month - 1])
}

/// A reset as the popover reads it at `now_ms`, with the local offset `offset_s` at the reset: `resets in 2h 13m`
/// within 12 hours, `resets Thu 09:00` within a week, else `resets Jan 1`; `resets now` once due.
pub fn reset_text(now_ms: i64, at_ms: i64, offset_s: i32) -> String {
    let left = at_ms.saturating_sub(now_ms);
    if left <= 0 {
        return "resets now".to_owned();
    }
    if left < COUNTDOWN_MS {
        return format!("resets in {}", countdown(left));
    }
    let local_s = at_ms.div_euclid(1000) + i64::from(offset_s);
    let days = local_s.div_euclid(86_400);
    if left < WEEKDAY_MS {
        let weekday = WEEKDAYS[days.rem_euclid(7) as usize];
        return format!("resets {weekday} {}", time_of_day(local_s));
    }
    let (month, day) = month_day(days);
    format!("resets {} {day}", MONTHS[month - 1])
}

/// Milliseconds from `now_ms` until a text of `provider`'s popover next changes (the last-update age or a reset
/// countdown crossing a minute); the popover's tick waits this long (AC-USAGE-08).
pub fn next_change_ms(readings: &[Reading], provider: Provider, now_ms: i64) -> u64 {
    let to_next_minute = |elapsed: i64| MINUTE_MS - elapsed.rem_euclid(MINUTE_MS);
    let Some(shown) = shown_of(readings, provider) else {
        return MINUTE_MS.unsigned_abs();
    };
    let (reading, windows) = match shown {
        Shown::Values(reading) => (reading, &reading.windows[..]),
        Shown::Error(reading) => (reading, &[][..]),
    };
    let others = reading.others.iter();
    let ages = others.clone().map(|other| other.observed_at_ms);
    let next = windows
        .iter()
        .chain(others.flat_map(|other| &other.windows))
        .filter_map(|w| w.resets_at_ms)
        .chain(ages)
        .map(|at| to_next_minute(now_ms.saturating_sub(at)))
        .fold(to_next_minute(now_ms.saturating_sub(as_of(reading))), i64::min);
    u64::try_from(next).unwrap_or(0)
}

#[cfg(test)]
#[path = "usage_tests.rs"]
mod tests;
