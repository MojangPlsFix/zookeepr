//! What the Copilot CLI keeps on disk and what GitHub answers about an account, as text (M4.Q12, D48): who is signed in
//! (`config.json`), the quota answer, and the CLI's copy of it (`copilot-user-cache.json`). Shapes seen with 1.0.82 to
//! 1.0.129 (docs/research/usage.md §6). Pure.

use std::iter::Peekable;
use std::str::Chars;

use serde_json::Value;
use zookeepr_proto::usage::{AccountKey, WinKind, Window};

use super::time::{epoch_to_ms, parse_iso_ms};

/// A cache entry this old or older is rejected.
pub const CACHE_MAX_AGE_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// The window length of every Copilot bucket (monthly), in minutes.
const MONTH_MIN: u32 = 30 * 24 * 60;
const DEFAULT_HOST: &str = "github.com";
/// The hosts of companies whose data GitHub keeps apart.
const COMPANY_HOSTS: &str = ".ghe.com";

/// The Copilot CLI identity from its config.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Login {
    pub login: String,
    /// Lowercase hostname, e.g. `github.com`.
    pub host: String,
}

impl Login {
    pub fn account(&self) -> AccountKey {
        AccountKey(format!("{}:{}", self.host, self.login.to_ascii_lowercase()).into())
    }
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

pub fn parse_jsonc(text: &str) -> Option<Value> {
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

/// One user of a `config.json`. A missing host is `github.com`. `None` for no login or a host `gh` must not be given.
fn user(user: &Value) -> Option<Login> {
    let login = user.get("login")?.as_str()?.trim();
    let host = match user.get("host").and_then(Value::as_str) {
        Some(h) => normalize_host(h)?,
        None => DEFAULT_HOST.to_string(),
    };
    (!login.is_empty()).then(|| Login {
        login: login.to_string(),
        host,
    })
}

/// The accounts of a Copilot CLI `config.json`, the one in use (`lastLoggedInUser`, else the first) before the others of
/// `loggedInUsers`.
pub fn parse_logins(config: &str) -> Vec<Login> {
    let Some(root) = parse_jsonc(config) else {
        return Vec::new();
    };
    let list = root.get("loggedInUsers").and_then(Value::as_array);
    let all = root
        .get("lastLoggedInUser")
        .into_iter()
        .chain(list.into_iter().flatten());
    let mut logins: Vec<Login> = Vec::new();
    for login in all.filter_map(user) {
        if !logins.iter().any(|known| known.account() == login.account()) {
            logins.push(login);
        }
    }
    logins
}

/// One of the three quota buckets as a window. A bucket without a limit has none, nor has one with an entitlement of 0 (no
/// allowance, not "all used") or without usable numbers.
fn bucket(name: &str, snap: &Value, resets_at_ms: Option<i64>) -> Option<Window> {
    let number = |key: &str| snap.get(key).and_then(Value::as_f64);
    let entitlement = number("entitlement");
    // -1 stands for unlimited, too.
    if snap.get("unlimited").and_then(Value::as_bool) == Some(true) || entitlement.is_some_and(|e| e <= 0.0) {
        return None;
    }
    // GitHub takes no more requests until the reset, whatever share it names: a budget can end before the allowance does.
    let says = |key: &str| snap.get(key).and_then(Value::as_bool);
    let blocked = says("has_quota") == Some(false) && says("overage_permitted") != Some(true);
    let used_pct = match (number("percent_remaining"), entitlement, number("remaining")) {
        _ if blocked => 100.0,
        (Some(left), _, _) => 100.0 - left,
        (None, Some(ent), Some(rem)) => (ent - rem) / ent * 100.0,
        _ => return None,
    };
    Some(Window {
        kind: WinKind::Bucket(name.into()),
        #[allow(clippy::cast_possible_truncation)]
        used_pct: used_pct.clamp(0.0, 100.0) as f32,
        window_min: MONTH_MIN,
        resets_at_ms,
    })
}

/// A parsed quota answer, from GitHub or from the cache.
#[derive(Clone, Debug, PartialEq)]
pub struct Quota {
    pub login: String,
    pub plan: Option<Box<str>>,
    /// Empty when no bucket has a limit.
    pub windows: Vec<Window>,
    pub resets_at_ms: Option<i64>,
}

fn reset_ms(resp: &Value) -> Option<i64> {
    ["quota_reset_date_utc", "quota_reset_date"]
        .iter()
        .find_map(|k| resp.get(*k)?.as_str().and_then(parse_iso_ms))
}

/// The quota answer of `copilot_internal/user` (also what Copilot says of its account, and the `response` of a cache
/// entry). `None` without a login.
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

fn retrieved_at(entry: &Value) -> Option<i64> {
    let v = entry.get("retrievedAt")?;
    v.as_str()
        .and_then(parse_iso_ms)
        .or_else(|| v.as_i64().map(epoch_to_ms))
}

/// The entries of a cache file: the CLI keeps them under `copilotUserCache`, by a hash that names no account. Entries at
/// the top level, and a file that is itself one, are taken too.
fn entries(root: &Value) -> Vec<&Value> {
    if root.get("response").is_some() {
        return vec![root];
    }
    let root = root.get("copilotUserCache").unwrap_or(root);
    root.as_object().map(|o| o.values().collect()).unwrap_or_default()
}

/// Whether a cache entry can be of an account on `host`. It names its host only by the address of its API: a company with
/// its own (`acme.ghe.com`) has that below it.
fn of_host(entry: &Value, resp: &Value, host: &str) -> bool {
    if let Some(named) = entry.get("host").or_else(|| resp.get("host")).and_then(Value::as_str) {
        return normalize_host(named).is_some_and(|named| named == host);
    }
    let api = resp.get("endpoints").and_then(|e| e.get("api")).and_then(Value::as_str);
    match api.and_then(normalize_host) {
        Some(api) if host.ends_with(COMPANY_HOSTS) => api == host || api.ends_with(&format!(".{host}")),
        Some(api) => !api.ends_with(COMPANY_HOSTS),
        None => true,
    }
}

/// The newest entry for `who` in the cache file `text`, whatever its age and reset, and when it was retrieved.
pub fn newest(text: &str, who: &Login) -> Option<(Quota, i64)> {
    let root = parse_jsonc(text)?;
    let own = entries(&root).into_iter().filter_map(|entry| {
        let resp = entry.get("response").unwrap_or(entry);
        let quota = parse_quota(resp).filter(|quota| quota.login.eq_ignore_ascii_case(&who.login))?;
        of_host(entry, resp, &who.host).then_some((quota, retrieved_at(entry)?))
    });
    own.max_by_key(|(_, at)| *at)
}

/// The freshest valid cache entry for `who` at `now_ms`: same login and host ([`of_host`]), `retrievedAt` under 7 days
/// old, reset still ahead. Returns the quota and `retrievedAt`.
pub fn pick_cache(text: &str, who: &Login, now_ms: i64) -> Result<(Quota, i64), CacheMiss> {
    let root = parse_jsonc(text).ok_or(CacheMiss::Absent)?;
    let mut miss = CacheMiss::Absent;
    let mut valid: Vec<(Quota, i64)> = Vec::new();
    for entry in entries(&root) {
        let resp = entry.get("response").unwrap_or(entry);
        let Some(quota) = parse_quota(resp) else { continue };
        if !quota.login.eq_ignore_ascii_case(&who.login) || !of_host(entry, resp, &who.host) {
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

#[cfg(test)]
#[path = "copilot_files_tests.rs"]
mod tests;
