//! "Report on GitHub": a new issue filled in for the user, who reads, changes and sends it with their own account.

use std::fmt::Write as _;

use super::{KeptError, cut};

const NEW_ISSUE: &str = "https://github.com/MojangPlsFix/zookeepr/issues/new";

/// The longest address handed to the browser. GitHub refuses about 8,000 characters, and Windows cuts the address of a
/// program it opens at about 2,080.
pub const MAX_URL: usize = 2000;

/// The longest issue title.
const MAX_TITLE: usize = 80;

/// The longest program, build, system or place in the address, in characters and as encoded there. Together they leave
/// room for a message.
const MAX_FACT: usize = 120;
const MAX_FACT_ENCODED: usize = 300;

/// The address of a new issue about `error`, which `program` (`app` or `core`) had; at most [`MAX_URL`] bytes, with the
/// message cut when it must be.
pub fn issue_url(program: &str, error: &KeptError) -> String {
    let mut room = error.message.chars().count();
    loop {
        let url = url(program, error, &cut(&error.message, room));
        if url.len() <= MAX_URL || room == 0 {
            return url;
        }
        room = room * 3 / 4;
    }
}

fn url(program: &str, error: &KeptError, message: &str) -> String {
    let times = match error.count {
        1 => "once".to_owned(),
        n => format!("{n} times"),
    };
    let what = if error.crash { "Crash" } else { "Error" };
    let mut body = format!("**What were you doing?**\n\n\n**{what}** (seen {times})\n\n```\n{message}\n```\n\n");
    for (name, value) in [
        ("Program", program),
        ("Build", &error.build),
        ("System", &error.system),
        ("Place in the code", &error.place),
    ] {
        if !value.is_empty() {
            let _ = writeln!(body, "- {name}: {}", fact(value));
        }
    }
    format!(
        "{NEW_ISSUE}?title={}&body={}",
        encode(&cut(message, MAX_TITLE)),
        encode(&body)
    )
}

/// `value` as long as [`MAX_FACT`] and [`MAX_FACT_ENCODED`] let it be.
fn fact(value: &str) -> String {
    let mut room = MAX_FACT;
    loop {
        let text = cut(value, room);
        if encode(&text).len() <= MAX_FACT_ENCODED {
            return text;
        }
        room -= 1;
    }
}

/// `text` as the value of a query parameter.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}
