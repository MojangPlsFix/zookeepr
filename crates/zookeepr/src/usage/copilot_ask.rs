//! Asking the Copilot CLI for its account's numbers (D48, the user's report of 2026-12-30): a request to its server mode
//! (`copilot --headless --stdio`, what its own SDK talks to), which answers with its own sign-in, whatever that is, and
//! ends when its input does. Sources: docs/research/usage.md §6. Pure.

use serde_json::{Value, json};

use super::copilot_files::{Login, normalize_host};
use crate::agent::update::version::Release;

/// The first version zookeepr asks: older ones put the token into the answer.
const FIRST: [u32; 3] = [1, 0, 82];
/// Never an update by the way: the user's own start does that. Alone this runs the version it was installed as, so the one
/// the user gets is named with it.
pub const ARGS: [&str; 4] = ["--headless", "--stdio", "--no-auto-update", "--prefer-version"];
/// Where its log goes: it keeps the newest 50 of the user's, which these would push out.
pub const LOG_DIR: &str = "--log-dir";
/// The number of the request for the account in use.
const AUTH: u32 = 1;

/// Whether the installed `version` answers without its token.
pub fn may_ask(version: &Release) -> bool {
    version.numbers() >= FIRST
}

/// The requests, framed as its server mode reads them, and their numbers: the numbers of the account in use and of the `others`
/// it is signed in to, then what it knows of the one in use. Only the first kind asks GitHub again when the last answer is some
/// minutes old, and leaves the whole answer in its cache with its time; the last one alone answers from there for an hour. It
/// switches no account. Never `account.getAllUsers`, which hands out the tokens.
pub fn requests(others: &[Login]) -> Vec<(u32, Vec<u8>)> {
    let others = others
        .iter()
        .map(|who| json!({"accountId": format!("https://{}:{}", who.host, who.login)}));
    let quotas = std::iter::once(json!({})).chain(others);
    let quotas = (AUTH + 1..).zip(quotas).map(|(id, params)| {
        (
            id,
            json!({"jsonrpc": "2.0", "id": id, "method": "account.getQuota", "params": params}),
        )
    });
    let current = json!({"jsonrpc": "2.0", "id": AUTH, "method": "account.getCurrentAuth"});
    let framed = quotas.chain([(AUTH, current)]).map(|(id, request)| {
        let body = request.to_string();
        (id, format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes())
    });
    framed.collect()
}

/// The messages in `stdout`, where a startup file of the login shell may have printed before them.
fn messages(stdout: &str) -> impl Iterator<Item = Value> {
    stdout.match_indices("\r\n\r\n").filter_map(|(at, end)| {
        serde_json::Deserializer::from_str(&stdout[at + end.len()..])
            .into_iter::<Value>()
            .next()?
            .ok()
    })
}

/// Whether `stdout` has the whole answer to request `id`, an error too.
pub fn answered(stdout: &str, id: u32) -> bool {
    messages(stdout).any(|message| message["id"] == id && message.get("method").is_none())
}

/// What it said.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// Its account, and what GitHub says of it (`copilot_internal/user`).
    Account { who: Login, user: Value },
    /// It has no sign-in here.
    SignedOut,
    /// It has one and could not read it: the credential store of the desktop is not there or locked.
    Unreadable,
    /// GitHub refused with this HTTP status.
    Refused(u16),
    /// GitHub could not be asked.
    Unreached,
}

/// Its answer for the account in use in `stdout`; `None`: there is none that can be read.
pub fn parse(stdout: &str) -> Option<Answer> {
    let mut message = messages(stdout).find(|message| message["id"] == AUTH)?;
    let result = message.get_mut("result")?.take();
    if let Some(auth) = result.get("authInfo") {
        let user = auth.get("copilotUser")?.clone();
        let who = Login {
            login: user.get("login")?.as_str()?.to_owned(),
            host: normalize_host(auth.get("host")?.as_str()?)?,
        };
        return Some(Answer::Account { who, user });
    }
    let errors = result.get("authErrors").and_then(Value::as_array);
    let Some(error) = errors.and_then(|errors| errors.first()?.as_str()) else {
        return Some(Answer::SignedOut);
    };
    Some(match status(error) {
        Some(code) => Answer::Refused(code),
        None if error.contains("credential storage") => Answer::Unreadable,
        None => Answer::Unreached,
    })
}

/// Whether GitHub refused because of its rate limit: it does so with 403 too, as if the account had no right to ask.
pub fn rate_limited(text: &str) -> bool {
    text.to_ascii_lowercase().contains("rate limit")
}

/// The HTTP status an error names: `Failed to fetch OAuth user login (401): …`; 429 for a rate limit.
fn status(error: &str) -> Option<u16> {
    if rate_limited(error) {
        return Some(429);
    }
    error
        .split('(')
        .skip(1)
        .find_map(|part| part.split_once(')')?.0.parse().ok())
        .filter(|code| (100..600).contains(code))
}

#[cfg(test)]
#[path = "copilot_ask_tests.rs"]
mod tests;
