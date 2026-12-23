//! Usage HTTP transport contract and its pure rules (M4.Q7, D50, D51): hard-coded endpoints, limits, `Retry-After`.
//!
//! Providers build a [`Request`] for one of the [`Endpoint`]s and hand it to a [`Transport`]. The real transport is
//! `http_sys::UreqTransport`; tests use [`Fixture`] and never touch the network.

use std::collections::VecDeque;
use std::fmt;
use std::sync::Mutex;
use std::time::Duration;
use zeroize::Zeroizing;

/// Whole-request deadline (connect, send, receive).
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// Response body cap; a larger body is [`TransportError::TooLarge`].
pub const MAX_BODY: usize = 256 * 1024;
/// Redirects are never followed: a credential only goes to the hard-coded host.
pub const MAX_REDIRECTS: u32 = 0;
/// Longest honoured `Retry-After`.
pub const RETRY_AFTER_CAP: Duration = Duration::from_secs(24 * 60 * 60);

/// The fixed destinations of every request the daemon makes; credentials go to the usage ones only (D51).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endpoint {
    /// `GET https://api.anthropic.com/api/oauth/usage`
    ClaudeUsage,
    /// `GET https://chatgpt.com/backend-api/wham/usage`
    CodexUsage,
    /// Where a harness's newest version is published, from the harness table
    /// ([`crate::agent::harness::Published`]): asked without any header of ours but the `User-Agent`.
    Published(&'static str),
}

impl Endpoint {
    #[must_use]
    pub const fn url(self) -> &'static str {
        match self {
            Self::ClaudeUsage => "https://api.anthropic.com/api/oauth/usage",
            Self::CodexUsage => "https://chatgpt.com/backend-api/wham/usage",
            Self::Published(url) => url,
        }
    }
}

/// The honest `User-Agent` of every request (D51).
#[must_use]
pub fn user_agent() -> String {
    format!("zookeepr/{}", env!("CARGO_PKG_VERSION"))
}

/// One request header. The value may hold a token: it is zeroed on drop and never printed.
#[derive(Clone)]
pub struct Header {
    pub name: &'static str,
    pub value: Zeroizing<String>,
}

impl Header {
    #[must_use]
    pub fn new(name: &'static str, value: impl Into<String>) -> Self {
        Self {
            name,
            value: Zeroizing::new(value.into()),
        }
    }
}

impl fmt::Debug for Header {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: <redacted>", self.name)
    }
}

/// A `GET` of one [`Endpoint`].
#[derive(Debug, Clone)]
pub struct Request {
    pub endpoint: Endpoint,
    pub headers: Vec<Header>,
}

impl Request {
    #[must_use]
    pub const fn new(endpoint: Endpoint) -> Self {
        Self {
            endpoint,
            headers: Vec::new(),
        }
    }

    #[must_use]
    pub fn header(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push(Header::new(name, value));
        self
    }
}

/// A completed exchange, any status (a 4xx or 5xx is a response, not an error).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
    /// The raw `Retry-After` header, if any; see [`Response::retry_after`].
    pub retry_after: Option<String>,
}

impl Response {
    #[must_use]
    pub fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            body: body.into(),
            retry_after: None,
        }
    }

    #[must_use]
    pub fn with_retry_after(mut self, raw: impl Into<String>) -> Self {
        self.retry_after = Some(raw.into());
        self
    }

    #[must_use]
    pub const fn is_success(&self) -> bool {
        self.status >= 200 && self.status < 300
    }

    /// How long to wait before the next request, from the `Retry-After` header against `now_unix_ms`.
    #[must_use]
    pub fn retry_after(&self, now_unix_ms: i64) -> Option<Duration> {
        parse_retry_after(self.retry_after.as_deref()?, now_unix_ms)
    }
}

/// Why no response arrived. Carries no URL, header or token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportError {
    Timeout,
    /// DNS, connect, TLS or protocol failure.
    Network,
    /// The body exceeded [`MAX_BODY`].
    TooLarge,
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Timeout => "request timed out",
            Self::Network => "network error",
            Self::TooLarge => "response too large",
        })
    }
}

impl std::error::Error for TransportError {}

/// Sends a request and returns the response. Implementations never follow redirects.
pub trait Transport: Send + Sync {
    /// # Errors
    /// [`TransportError`] when no complete response within the limits arrived.
    fn get(&self, req: &Request) -> Result<Response, TransportError>;
}

/// Outbound usage calls are off in isolated mode (`ZOOKEEPR_HOME` set) unless `ZOOKEEPR_ALLOW_NETWORK=1` (D52).
#[must_use]
pub fn network_allowed(isolated: bool, allow_network: Option<&str>) -> bool {
    !isolated || allow_network == Some("1")
}

/// Parse a `Retry-After` value: delta seconds or an HTTP-date (IMF-fixdate, RFC 850 or asctime), capped at
/// [`RETRY_AFTER_CAP`]. A date in the past is zero. Anything else is `None`.
#[must_use]
pub fn parse_retry_after(raw: &str, now_unix_ms: i64) -> Option<Duration> {
    let raw = raw.trim();
    let wait = if !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit()) {
        Duration::from_secs(raw.parse::<u64>().unwrap_or(u64::MAX))
    } else {
        let at_ms = parse_http_date(raw)?.checked_mul(1000)?;
        Duration::from_millis(u64::try_from(at_ms.saturating_sub(now_unix_ms)).unwrap_or(0))
    };
    Some(wait.min(RETRY_AFTER_CAP))
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn month(name: &str) -> Option<i64> {
    MONTHS.iter().position(|m| *m == name).map(|i| i as i64 + 1)
}

fn parse_clock(s: &str) -> Option<i64> {
    let mut it = s.split(':');
    let (h, m, sec) = (it.next()?, it.next()?, it.next()?);
    if it.next().is_some()
        || [h, m, sec]
            .iter()
            .any(|p| p.len() != 2 || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let (h, m, sec) = (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?, sec.parse::<i64>().ok()?);
    (h < 24 && m < 60 && sec <= 60).then_some(h * 3600 + m * 60 + sec)
}

fn num(s: &str, digits: usize) -> Option<i64> {
    (s.len() == digits && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok())?
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn unix_secs(y: i64, mon: i64, d: i64, clock: i64) -> Option<i64> {
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let dim =
        [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][usize::try_from(mon - 1).ok()?];
    (1..=dim)
        .contains(&d)
        .then(|| days_from_civil(y, mon, d) * 86_400 + clock)
}

/// An HTTP-date as Unix seconds. Weekday names are ignored (RFC 9110 recipients need not check them).
fn parse_http_date(s: &str) -> Option<i64> {
    let parts: Vec<&str> = s.split_ascii_whitespace().collect();
    match parts.as_slice() {
        // Sun, 06 Nov 1994 08:49:37 GMT
        [wd, d, mon, y, clock, "GMT"] if wd.ends_with(',') => {
            unix_secs(num(y, 4)?, month(mon)?, num(d, 2)?, parse_clock(clock)?)
        }
        // Sunday, 06-Nov-94 08:49:37 GMT
        [wd, dmy, clock, "GMT"] if wd.ends_with(',') => {
            let mut it = dmy.split('-');
            let (d, mon, yy) = (it.next()?, it.next()?, it.next()?);
            if it.next().is_some() {
                return None;
            }
            let yy = num(yy, 2)?;
            let y = if yy < 70 { 2000 + yy } else { 1900 + yy };
            unix_secs(y, month(mon)?, num(d, 2)?, parse_clock(clock)?)
        }
        // Sun Nov  6 08:49:37 1994
        [_, mon, d, clock, y] => {
            let d = d.parse::<i64>().ok().filter(|_| d.len() <= 2)?;
            unix_secs(num(y, 4)?, month(mon)?, d, parse_clock(clock)?)
        }
        _ => None,
    }
}

/// Scripted [`Transport`] for tests: answers in order, records every request, never touches the network.
#[derive(Default)]
pub struct Fixture {
    inner: Mutex<FixtureState>,
}

#[derive(Default)]
struct FixtureState {
    replies: VecDeque<Result<Response, TransportError>>,
    seen: Vec<Request>,
}

impl Fixture {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Queue the next reply.
    #[must_use]
    pub fn reply(self, reply: Result<Response, TransportError>) -> Self {
        if let Ok(mut st) = self.inner.lock() {
            st.replies.push_back(reply);
        }
        self
    }

    /// Requests received so far.
    #[must_use]
    pub fn requests(&self) -> Vec<Request> {
        self.inner.lock().map(|st| st.seen.clone()).unwrap_or_default()
    }
}

impl Transport for Fixture {
    /// An exhausted script answers [`TransportError::Network`].
    fn get(&self, req: &Request) -> Result<Response, TransportError> {
        let mut st = self.inner.lock().map_err(|_| TransportError::Network)?;
        st.seen.push(req.clone());
        st.replies.pop_front().unwrap_or(Err(TransportError::Network))
    }
}
