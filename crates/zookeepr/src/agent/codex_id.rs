//! Codex's session id (M3.A7, D40): the thread UUID from Codex's own OSC 7577 saved-chat registration
//! (openai/codex#66383; the Program Resume Protocol, control-codes.page/proposals/osc-7577).
//!
//! zookeepr gives each Codex pane a token of its own in `OSC7577_TOKEN`. Codex reports
//! `pid=<pid>:time=<unix s>:argv=<b64 exe>,<b64 "resume">,<b64 uuid>[,…][:cwd=<b64>]:mac=<hex>`, or `…:clear=1:…`,
//! where `mac` is the SHA-256 of the body before `:mac=`, a `:`, and the token. A report is authenticated by its
//! `mac` and a `time` within [`WINDOW_SECS`] of the daemon's clock, and only then read: only the `resume` UUID is
//! taken, validated as a canonical lowercase UUID. The reported executable, the other arguments and `cwd` are never
//! kept, so nothing reported can ever run; resume argv is rebuilt from the harness table.

use sha2::{Digest, Sha256};

/// The variable that carries a pane's token.
pub const TOKEN_VAR: &str = "OSC7577_TOKEN";
/// The OSC number of the registration.
pub const OSC: u32 = 7577;
/// How far a report's `time` may be from the daemon's clock.
pub const WINDOW_SECS: u64 = 60;
/// How many parents a reporting process may be below the pane's direct program (the npm `codex` wrapper runs the
/// native binary as its child).
pub const MAX_DEPTH: usize = 8;

/// An authenticated report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// The process the report is for.
    pub pid: u32,
    pub time: u64,
    /// The saved chat it registers: `None` for `clear` and for any other command.
    pub thread: Option<String>,
}

/// A pane's token from 16 random bytes: 32 lowercase hex digits (the protocol takes 22 to 64 of `[A-Za-z0-9_-]`).
pub fn token(bytes: [u8; 16]) -> String {
    hex(&bytes)
}

/// Lowercase hex digits of `bytes`.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `payload` (the bytes after `7577;`) if it is authenticated by `token` at `now` (Unix seconds); a forged,
/// stale or malformed one is `None`.
pub fn authenticate(payload: &[u8], token: &str, now: u64) -> Option<Report> {
    const MAC: &[u8] = b":mac=";
    let at = payload.len().checked_sub(MAC.len() + 64)?;
    let (body, mac) = payload.split_at(at);
    let mac = mac.strip_prefix(MAC)?;
    let expected = hex(&Sha256::new()
        .chain_update(body)
        .chain_update(b":")
        .chain_update(token)
        .finalize());
    // Every byte is compared, so the time taken says nothing about where a forged `mac` differs.
    let diff = mac
        .iter()
        .zip(expected.as_bytes())
        .fold(0, |diff, (a, b)| diff | (a ^ b));
    if diff != 0 {
        return None;
    }
    let mut pid = None;
    let mut time = None;
    let mut argv = None;
    for pair in std::str::from_utf8(body).ok()?.split(':') {
        let (key, value) = pair.split_once('=')?;
        let slot = match key {
            "pid" => &mut pid,
            "time" => &mut time,
            "argv" => &mut argv,
            _ => continue,
        };
        if slot.replace(value).is_some() {
            return None;
        }
    }
    let (pid, time) = (number(pid?)?, number(time?)?);
    if now.abs_diff(time) > WINDOW_SECS {
        return None;
    }
    Some(Report {
        pid: u32::try_from(pid).ok()?,
        time,
        thread: argv.and_then(thread),
    })
}

/// A decimal number without a leading zero.
fn number(text: &str) -> Option<u64> {
    if text.starts_with('0') || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// The UUID of an `argv` value whose second and third elements are `resume` and a canonical UUID.
fn thread(argv: &str) -> Option<String> {
    let mut args = argv.split(',').skip(1);
    if unbase64(args.next()?)? != b"resume" {
        return None;
    }
    let id = String::from_utf8(unbase64(args.next()?)?).ok()?;
    is_uuid(&id).then_some(id)
}

/// Unpadded standard base64 (a whole number of 4-character groups); `None` for anything else.
fn unbase64(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    for group in text.as_bytes().chunks(4) {
        let mut bits = 0u32;
        for &c in group {
            // `+` into the cleared low bits: `|` and `^` would be equivalent there.
            bits = (bits << 6) + sextet(c)?;
        }
        out.extend_from_slice(&bits.to_be_bytes()[1..]);
    }
    Some(out)
}

fn sextet(c: u8) -> Option<u32> {
    let value = match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => return None,
    };
    Some(u32::from(value))
}

/// A canonical lowercase UUID: `8-4-4-4-12` hex digits.
pub fn is_uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => matches!(b, b'0'..=b'9' | b'a'..=b'f'),
        })
}

/// Whether `pid` is `root` or runs below it, at most [`MAX_DEPTH`] parents down; `parent` reads a process's parent.
pub fn descends(pid: u32, root: u32, parent: impl Fn(u32) -> Option<u32>) -> bool {
    let mut at = pid;
    for _ in 0..=MAX_DEPTH {
        if at == root {
            return true;
        }
        match parent(at) {
            Some(up) => at = up,
            None => return false,
        }
    }
    false
}

/// The parent pid in a Linux `/proc/<pid>/stat` line (`pid (comm) state ppid …`; `comm` may hold `)`).
pub fn stat_parent(stat: &str) -> Option<u32> {
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// One pane's registrations.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pane {
    /// The `time` of the last report taken: an older one is a replay.
    last: Option<u64>,
    /// The pid of the pane's program, once spawned.
    root: Option<u32>,
    /// The newest report that arrived before the program's pid was known (the PTY is read from the spawn on).
    early: Option<Report>,
}

impl Pane {
    /// The thread an authenticated `report` registers, if taken; `descends(pid, root)` says whether `pid` is the
    /// pane's program or runs below it. Before [`Pane::started`] the newest report is held for it instead.
    pub fn report(&mut self, report: Report, descends: impl Fn(u32, u32) -> bool) -> Option<String> {
        let Some(root) = self.root else {
            if self.early.as_ref().is_none_or(|held| report.time >= held.time) {
                self.early = Some(report);
            }
            return None;
        };
        let from_pane = descends(report.pid, root);
        self.take(report, from_pane)
    }

    /// The pane's program runs as `root`: the thread of the report held until now, if it is taken.
    pub fn started(&mut self, root: u32, descends: impl Fn(u32, u32) -> bool) -> Option<String> {
        self.root = Some(root);
        let report = self.early.take()?;
        let from_pane = descends(report.pid, root);
        self.take(report, from_pane)
    }

    /// The report's thread if it is newer than the last one taken from this pane, which it then becomes.
    /// `from_pane` says whether its `pid` is the pane's program or runs below it.
    fn take(&mut self, report: Report, from_pane: bool) -> Option<String> {
        if !from_pane || self.last.is_some_and(|last| report.time < last) {
            return None;
        }
        self.last = Some(report.time);
        report.thread
    }
}

#[cfg(test)]
#[path = "codex_id_tests.rs"]
mod tests;
