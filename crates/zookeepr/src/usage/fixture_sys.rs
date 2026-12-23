//! The `test-hooks` fixture transport (`acceptance/usage-build.md` §Conventions, testing/E2E.md §2.10): it answers
//! from the script in `<h>/test/http.json` and appends every request, as the provider sent it, to
//! `<h>/test/http-requests.jsonl`. The daemon of an isolated instance uses it, instead of the network, whenever that
//! script exists; a release build has no such module and never reads the file (AC-BUILD-19).
//!
//! The script names the replies per endpoint, served in order; the last one keeps being served once reached:
//!
//! ```json
//! {"claude": [{"status": 200, "body": {"five_hour": {"utilization": 42}}},
//!             {"status": 429, "retry_after": "120"}],
//!  "codex":  [{"status": 401}, {"hang": true}, {"echo": true}],
//!  "published": {"https://pi.dev/api/latest-version": [{"body": {"version": "1.11.0"}}]}}
//! ```
//!
//! `body` is sent as is when it is a string, else as its JSON text; `echo` answers 200 with the request's headers as
//! a JSON object (the leak checks of AC-USE-22); `hang` answers nothing for the HTTP timeout
//! (`ZOOKEEPR_TEST_HTTP_TIMEOUT_MS`, default [`TIMEOUT`]) and then times out. The file is read on every request, so
//! a test may extend the script while the daemon runs. Each request is logged before its answer, and the answer
//! waits while the hold point `usage.fetch` is held (`ZOOKEEPR_TEST_HOLD`).

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::http::{Endpoint, Request, Response, TIMEOUT, Transport, TransportError, user_agent};
use crate::ipc::hold::Holds;

/// The script, relative to the instance home.
pub const SCRIPT: &str = "test/http.json";
/// The request log, relative to the instance home.
pub const REQUEST_LOG: &str = "test/http-requests.jsonl";
/// The shortened HTTP timeout of a `hang` reply, in ms.
pub const HTTP_TIMEOUT_HOOK: &str = "ZOOKEEPR_TEST_HTTP_TIMEOUT_MS";
/// The hold point every answer waits behind.
pub const USAGE_FETCH: &str = "usage.fetch";

/// The replies of each endpoint.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Script {
    #[serde(default)]
    claude: Vec<Reply>,
    #[serde(default)]
    codex: Vec<Reply>,
    /// By address: what the harnesses' publishers answer.
    #[serde(default)]
    published: BTreeMap<String, Vec<Reply>>,
}

/// One scripted answer.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    #[serde(default = "ok")]
    status: u16,
    #[serde(default)]
    body: Value,
    #[serde(default)]
    retry_after: Option<String>,
    #[serde(default)]
    echo: bool,
    #[serde(default)]
    hang: bool,
}

const fn ok() -> u16 {
    200
}

impl Script {
    /// The reply to the `n`th request (from 0) of `endpoint`: the last one once the script runs out, none when the
    /// endpoint has no script.
    fn reply(&self, endpoint: Endpoint, n: usize) -> Option<&Reply> {
        let replies = match endpoint {
            Endpoint::ClaudeUsage => &self.claude,
            Endpoint::CodexUsage => &self.codex,
            Endpoint::Published(url) => self.published.get(url)?,
        };
        replies.get(n).or_else(|| replies.last())
    }
}

/// The request's headers as the provider set them, the `User-Agent` every real request carries included.
fn headers(req: &Request) -> BTreeMap<String, String> {
    let mut map: BTreeMap<String, String> = req
        .headers
        .iter()
        .map(|h| (h.name.to_owned(), h.value.as_str().to_owned()))
        .collect();
    map.insert("User-Agent".to_owned(), user_agent());
    map
}

/// What `reply` answers to a request with `headers`.
fn answer(reply: &Reply, headers: &BTreeMap<String, String>) -> Response {
    if reply.echo {
        return Response::new(200, json!(headers).to_string());
    }
    let body = match &reply.body {
        Value::Null => Vec::new(),
        Value::String(text) => text.clone().into_bytes(),
        other => other.to_string().into_bytes(),
    };
    Response {
        status: reply.status,
        body,
        retry_after: reply.retry_after.clone(),
    }
}

/// The timeout of a `hang` reply: `ZOOKEEPR_TEST_HTTP_TIMEOUT_MS` when it is a number of ms, else [`TIMEOUT`].
fn hang_timeout(hook: Option<&str>) -> Duration {
    hook.and_then(|ms| ms.trim().parse().ok())
        .map_or(TIMEOUT, Duration::from_millis)
}

/// The fixture transport of one instance home.
pub struct FixtureFile {
    script: PathBuf,
    log: PathBuf,
    holds: Arc<Holds>,
    timeout: Duration,
    /// Requests seen per endpoint, so far.
    seen: Mutex<BTreeMap<&'static str, usize>>,
}

impl FixtureFile {
    /// The transport of the instance at `home`, when its script exists.
    pub fn of(home: &Path, holds: Arc<Holds>) -> Option<Self> {
        let script = home.join(SCRIPT);
        script.is_file().then(|| Self {
            script,
            log: home.join(REQUEST_LOG),
            holds,
            timeout: hang_timeout(std::env::var(HTTP_TIMEOUT_HOOK).ok().as_deref()),
            seen: Mutex::new(BTreeMap::new()),
        })
    }

    fn load(&self) -> Script {
        let parsed = std::fs::read_to_string(&self.script)
            .map_err(|err| err.to_string())
            .and_then(|text| serde_json::from_str(&text).map_err(|err| err.to_string()));
        parsed.unwrap_or_else(|err| {
            tracing::error!(%err, "test fixture: {} is unusable; every request fails", SCRIPT);
            Script::default()
        })
    }

    /// Takes the request's turn, logs it and returns its scripted reply.
    fn record(&self, req: &Request, headers: &BTreeMap<String, String>) -> Option<Reply> {
        let url = req.endpoint.url();
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let n = seen.entry(url).or_default();
        let reply = self.load().reply(req.endpoint, *n).cloned();
        *n += 1;
        // One append per line: `writeln!` may split it into several writes a reader can see half of.
        let line = format!("{}\n", json!({"url": url, "headers": headers}));
        let logged = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log)
            .and_then(|mut file| file.write_all(line.as_bytes()));
        if let Err(err) = logged {
            tracing::error!(%err, "test fixture: cannot append to {}", REQUEST_LOG);
        }
        reply
    }
}

impl Transport for FixtureFile {
    fn get(&self, req: &Request) -> Result<Response, TransportError> {
        let headers = headers(req);
        let reply = self.record(req, &headers);
        self.holds.wait(USAGE_FETCH);
        let reply = reply.ok_or(TransportError::Network)?;
        if reply.hang {
            std::thread::sleep(self.timeout);
            return Err(TransportError::Timeout);
        }
        Ok(answer(&reply, &headers))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(text: &str) -> Script {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn replies_run_in_order_then_the_last_repeats() {
        let s = script(r#"{"claude": [{"status": 200}, {"status": 429, "retry_after": "120"}]}"#);
        let status = |n| s.reply(Endpoint::ClaudeUsage, n).map(|r| r.status);
        assert_eq!(status(0), Some(200));
        assert_eq!(status(1), Some(429));
        assert_eq!(status(5), Some(429));
        assert_eq!(
            s.reply(Endpoint::ClaudeUsage, 1).unwrap().retry_after.as_deref(),
            Some("120")
        );
        assert_eq!(s.reply(Endpoint::CodexUsage, 0), None, "no script: no reply");
        assert!(
            serde_json::from_str::<Script>(r#"{"claude": [{"stauts": 200}]}"#).is_err(),
            "typos are refused"
        );
    }

    #[test]
    fn bodies_and_echo() {
        let headers = headers(&Request::new(Endpoint::CodexUsage).header("Authorization", "Bearer x"));
        assert_eq!(headers["User-Agent"], user_agent());
        let s = script(r#"{"codex": [{"body": "raw"}, {"status": 500, "body": {"a": 1}}, {}, {"echo": true}]}"#);
        let at = |n| answer(s.reply(Endpoint::CodexUsage, n).unwrap(), &headers);
        assert_eq!(at(0), Response::new(200, "raw"));
        assert_eq!(at(1), Response::new(500, r#"{"a":1}"#));
        assert_eq!(at(2), Response::new(200, Vec::new()));
        let echoed: BTreeMap<String, String> = serde_json::from_slice(&at(3).body).unwrap();
        assert_eq!(echoed, headers);
    }

    #[test]
    fn hang_timeout_hook() {
        assert_eq!(hang_timeout(None), TIMEOUT);
        assert_eq!(hang_timeout(Some("50")), Duration::from_millis(50));
        assert_eq!(hang_timeout(Some("soon")), TIMEOUT);
    }

    #[test]
    fn requests_are_logged_and_counted_per_endpoint() {
        let dir = std::env::temp_dir().join(format!("zk-fixture-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("test")).unwrap();
        assert!(
            FixtureFile::of(&dir, Arc::new(Holds::default())).is_none(),
            "no script, no transport"
        );
        std::fs::write(
            dir.join(SCRIPT),
            r#"{"claude": [{"status": 401}, {"status": 200}], "codex": [{"hang": true}]}"#,
        )
        .unwrap();
        let mut t = FixtureFile::of(&dir, Arc::new(Holds::default())).unwrap();
        t.timeout = Duration::from_millis(1);
        let claude = Request::new(Endpoint::ClaudeUsage).header("Authorization", "Bearer s");
        assert_eq!(t.get(&claude).map(|r| r.status), Ok(401));
        assert_eq!(t.get(&Request::new(Endpoint::CodexUsage)), Err(TransportError::Timeout));
        assert_eq!(t.get(&claude).map(|r| r.status), Ok(200));
        let log = std::fs::read_to_string(dir.join(REQUEST_LOG)).unwrap();
        let lines: Vec<Value> = log.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0]["url"], Endpoint::ClaudeUsage.url());
        assert_eq!(lines[0]["headers"]["Authorization"], "Bearer s");
        assert_eq!(lines[1]["url"], Endpoint::CodexUsage.url());
        std::fs::write(dir.join(SCRIPT), "not json").unwrap();
        assert_eq!(
            t.get(&claude),
            Err(TransportError::Network),
            "an unusable script answers nothing"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
