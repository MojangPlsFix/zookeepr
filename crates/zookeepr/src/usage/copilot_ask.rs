//! Asking the Copilot CLI for its account's numbers (D48, the user's report of 2026-12-30): a request to its server mode
//! (`copilot --headless --stdio`, what its own SDK talks to), which answers with its own sign-in, whatever that is, and
//! ends when its input does. Sources: docs/research/usage.md §6. Pure.

use serde_json::{Value, json};

use super::copilot_files::{Login, normalize_host};
use crate::agent::update::version::Release;

/// The first version zookeepr asks: older ones put the token into the answer.
const FIRST: [u32; 3] = [1, 0, 82];
/// Never an update by the way: the user's own start does that.
pub const ARGS: [&str; 3] = ["--headless", "--stdio", "--no-auto-update"];
/// Where its log goes: it keeps the newest 50 of the user's, which these would push out.
pub const LOG_DIR: &str = "--log-dir";

/// Whether the installed `version` answers without its token.
pub fn may_ask(version: &Release) -> bool {
    version.numbers() >= FIRST
}

/// The requests, framed as its server mode reads them: what it knows of the account in use, then of the `others` it is signed
/// in to. Their answer has less in it than its cache, where it leaves them all; it switches no account. Never
/// `account.getAllUsers`, which hands out the tokens.
pub fn request(others: &[Login]) -> Vec<u8> {
    let current = json!({"jsonrpc": "2.0", "id": 1, "method": "account.getCurrentAuth"});
    let others = others.iter().zip(2..).map(|(who, id)| {
        let account = format!("https://{}:{}", who.host, who.login);
        json!({"jsonrpc": "2.0", "id": id, "method": "account.getQuota", "params": {"accountId": account}})
    });
    let framed = std::iter::once(current).chain(others).map(|request| {
        let body = request.to_string();
        format!("Content-Length: {}\r\n\r\n{body}", body.len())
    });
    framed.collect::<String>().into_bytes()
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

/// Its answer for the account in use in `stdout`, where a startup file of the login shell may have printed before it; `None`: there is none that
/// can be read.
pub fn parse(stdout: &str) -> Option<Answer> {
    let mut message = stdout
        .match_indices("\r\n\r\n")
        .filter_map(|(at, end)| {
            serde_json::Deserializer::from_str(&stdout[at + end.len()..])
                .into_iter::<Value>()
                .next()?
                .ok()
        })
        .find(|message| message["id"] == 1)?;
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

/// The HTTP status an error names: `Failed to fetch OAuth user login (401): …`.
fn status(error: &str) -> Option<u16> {
    error
        .split('(')
        .skip(1)
        .find_map(|part| part.split_once(')')?.0.parse().ok())
        .filter(|code| (100..600).contains(code))
}

#[cfg(test)]
#[path = "copilot_ask_tests.rs"]
mod tests;
