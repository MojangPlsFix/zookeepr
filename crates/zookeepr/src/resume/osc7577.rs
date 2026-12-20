//! Derived from herdr-core crates/herdr-core/src/resume/protocol.rs, Apache-2.0; modified.
//!
//! The Program Resume Protocol (OSC 7577, rev 0.6, superlogical.com/rex/docs/build/program-resume): a program
//! reports the command that brings it back, `pid=<owner>:time=<unix s>:argv=<b64>,<b64>…[:cwd=<b64>]:mac=<hex>` or
//! `…:clear=1:…`, where `mac` is the SHA-256 of the body before `:mac=`, a `:` and the terminal's token. A report is
//! authenticated by its `mac` and a `time` within [`WINDOW_SECS`] of the daemon's clock before anything else is
//! read; one that fails either is ignored. An authenticated one is then parsed strictly: a malformed pair, a repeated
//! key, a value that does not fit, an unknown `need`, base64 that does not decode or text with a control character
//! rejects it ([`Report::action`] `None`), which removes its owner's records. Pure; libghostty frames the sequence
//! (`zookeepr_vt::Hooks::on_unknown_osc`), so only its payload arrives here.

use std::collections::HashSet;

use sha2::{Digest, Sha256};

use crate::term::spawn::Os;

/// The variable that carries a terminal's token.
pub const TOKEN_VAR: &str = "OSC7577_TOKEN";
/// The OSC number of a report.
pub const OSC: u32 = 7577;
/// How far a report's `time` may be from the daemon's clock (the spec's SHOULD).
pub const WINDOW_SECS: u64 = 60;
/// The longest whole sequence taken, `ESC ] 7577 ;` and `ESC \` included (the spec's minimum is 2048).
pub const LIMIT: usize = 8192;
/// At most this many `argv` elements (the spec's minimum).
pub const MAX_ARGS: usize = 64;
/// `ESC ] 7577 ;` and the longer terminator `ESC \`.
const FRAME: usize = 7 + 2;

/// What an accepted report asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Remove the owner's record.
    Clear,
    /// Resume the owner with `argv` (program first), in `cwd` when one was sent.
    Set { argv: Vec<String>, cwd: Option<String> },
}

/// An authenticated report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// The owning process.
    pub pid: u32,
    pub time: u64,
    /// `None` when the report is rejected.
    pub action: Option<Action>,
}

/// A terminal's token from 16 random bytes: 32 lowercase hex digits (the spec takes 22 to 64 of `[A-Za-z0-9_-]`).
pub fn token(bytes: [u8; 16]) -> String {
    hex(&bytes)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The `mac` of `body` under `token`.
pub fn mac(body: &[u8], token: &str) -> String {
    hex(&Sha256::new()
        .chain_update(body)
        .chain_update(b":")
        .chain_update(token)
        .finalize())
}

/// A decimal number without a leading zero.
fn number<T: std::str::FromStr>(text: &[u8]) -> Option<T> {
    if !text.first().is_some_and(|b| matches!(b, b'1'..=b'9')) || !text.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(text).ok()?.parse().ok()
}

/// The value of `key` (with its `=`) in the envelope: present, and the same every time it repeats (a repeat
/// rejects the report later, in [`parse`]).
fn envelope<'a>(body: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let mut values = body.split(|b| *b == b':').filter_map(|pair| pair.strip_prefix(key));
    let first = values.next()?;
    values.all(|value| value == first).then_some(first)
}

/// `payload` (the bytes after `7577;`) if it is authenticated by `token` at `now` (Unix seconds) on `os`; a
/// forged, stale, cut or oversized one is `None` and changes nothing.
pub fn authenticate(payload: &[u8], token: &str, now: u64, os: Os) -> Option<Report> {
    if payload.len() + FRAME > LIMIT {
        return None;
    }
    let end = payload.len().checked_sub(b":mac=".len() + 64)?;
    let (body, suffix) = payload.split_at(end);
    let sent = suffix.strip_prefix(b":mac=")?;
    let expected = mac(body, token);
    // Every byte is compared, so the time taken says nothing about where a forged `mac` differs.
    let diff = sent
        .iter()
        .zip(expected.as_bytes())
        .fold(0, |diff, (a, b)| diff | (a ^ b));
    if diff != 0 {
        return None;
    }
    let time: u64 = number(envelope(body, b"time=")?)?;
    if now.abs_diff(time) > WINDOW_SECS {
        return None;
    }
    let pid = number(envelope(body, b"pid=")?)?;
    let action = std::str::from_utf8(body).ok().and_then(|body| parse(body, os));
    Some(Report { pid, time, action })
}

/// Standard base64 of UTF-8 text without control characters, padded correctly or not at all.
fn decode(text: &str) -> Option<String> {
    let padded = match text.len() % 4 {
        0 => text.to_owned(),
        // Two more characters hold at most one byte: any `=` among them is misplaced padding, which decode refuses.
        2 => format!("{text}=="),
        3 if !text.contains('=') => format!("{text}="),
        _ => return None,
    };
    let text = String::from_utf8(zookeepr_proto::base64::decode(&padded)?).ok()?;
    (!text.chars().any(char::is_control)).then_some(text)
}

/// Whether `path` is absolute on `os`: `/…` on Unix; a drive (`C:\…`, `C:/…`) or a share (`\\server\…`) on
/// Windows, where `\code`, `/code`, `C:code` and `/C:/…` are not.
pub fn absolute(path: &str, os: Os) -> bool {
    let bytes = path.as_bytes();
    match os {
        Os::Unix => bytes.first() == Some(&b'/'),
        Os::Windows => {
            path.starts_with(r"\\")
                || (bytes.len() > 2
                    && bytes[0].is_ascii_alphabetic()
                    && bytes[1] == b':'
                    && matches!(bytes[2], b'\\' | b'/'))
        }
    }
}

/// Whether `program` may start a resume command: an absolute path, or a bare name (no separator, no drive letter
/// on Windows, not `-…`, `.` or `..`) that is looked up on `PATH` when it resumes.
pub fn command(program: &str, os: Os) -> bool {
    if absolute(program, os) {
        return true;
    }
    let separators: &[char] = match os {
        Os::Unix => &['/'],
        Os::Windows => &['/', '\\', ':'],
    };
    !program.is_empty()
        && !program.starts_with('-')
        && !program.contains(separators)
        && program != "."
        && program != ".."
}

/// The action of an authenticated `body` (the payload before `:mac=`); `None` rejects the report.
fn parse(body: &str, os: Os) -> Option<Action> {
    const KEYS: &[&str] = &["pid", "time", "mac", "argv", "cwd", "clear", "need"];
    let mut keys = HashSet::from(["mac"]);
    let (mut argv, mut cwd, mut clear) = (None, None, false);
    for pair in body.split(':') {
        let (key, value) = pair.split_once('=')?;
        if key.is_empty()
            || !key.bytes().all(|b| b.is_ascii_lowercase())
            || !keys.insert(key)
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.,+/=-".contains(&b))
        {
            return None;
        }
        match key {
            "argv" => {
                let args = value
                    .split(',')
                    .take(MAX_ARGS + 1)
                    .map(decode)
                    .collect::<Option<Vec<_>>>()?;
                if args.len() > MAX_ARGS || !command(&args[0], os) {
                    return None;
                }
                argv = Some(args);
            }
            "cwd" => {
                let dir = decode(value)?;
                if !absolute(&dir, os) {
                    return None;
                }
                cwd = Some(dir);
            }
            "clear" if value == "1" => clear = true,
            "clear" => return None,
            "need" if !value.split(',').all(|key| KEYS.contains(&key)) => return None,
            _ => {}
        }
    }
    match (clear, argv) {
        (true, None) => Some(Action::Clear),
        (false, Some(argv)) => Some(Action::Set { argv, cwd }),
        _ => None,
    }
}

#[cfg(test)]
#[path = "osc7577_tests.rs"]
mod tests;
