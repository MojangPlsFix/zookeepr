//! `zookeepr errors`: the kept errors of this environment with the log around each. It reads the files itself rather
//! than ask the core, so it also answers when no core runs or none can start.

use std::fmt::Write as _;
use std::fs;

use serde::Serialize;
use serde_json::{Value, json};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::errors::{APP_FILE, CORE_FILE, ErrorsCleared, KeptError};
use zookeepr_proto::layout::Layout;

use crate::errors::{Files, log_lines};
use crate::ipc::client;
use crate::usage::time::fmt_utc;

/// One error as it is printed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Shown {
    /// `core` or `app`.
    pub program: &'static str,
    #[serde(flatten)]
    pub error: KeptError,
    /// The log around the last time it happened.
    pub log: Vec<String>,
}

fn failed(why: String) -> ErrorBody {
    ErrorBody::new(ErrorCode::Internal, why)
}

/// Every kept error, the latest first.
fn list(layout: &Layout) -> Result<Vec<Shown>, ErrorBody> {
    let files = Files::new(&layout.state);
    let scrub = crate::errors::scrub(layout);
    let mut shown = Vec::new();
    for (program, file) in [("core", CORE_FILE), ("app", APP_FILE)] {
        let errors = files.read(file).map_err(failed)?.errors;
        if errors.is_empty() {
            continue;
        }
        // The rotated part first, so that the lines are in order across both. A log may be missing.
        let log = [format!("{program}.log.1"), format!("{program}.log")]
            .map(|name| fs::read(layout.state.join(name)).unwrap_or_default())
            .concat();
        let log = String::from_utf8_lossy(&log);
        shown.extend(errors.into_iter().map(|error| Shown {
            program,
            log: log_lines::around(&log, error.last_ms, &scrub),
            error,
        }));
    }
    shown.sort_by_key(|shown| std::cmp::Reverse(shown.error.last_ms));
    Ok(shown)
}

/// Empties the list, through the running core so that it tells the app, else in the files.
fn clear(layout: &Layout) -> Result<ErrorsCleared, ErrorBody> {
    if let Some(cleared) = client::clear_errors(layout) {
        return Ok(cleared);
    }
    let cleared = Files::new(&layout.state).clear().map_err(failed)?;
    Ok(ErrorsCleared { cleared })
}

/// `count` things called `name`.
fn many(count: usize, name: &str) -> String {
    format!("{count} {name}{}", if count == 1 { "" } else { "s" })
}

/// The list for a person.
fn text(shown: &[Shown]) -> String {
    if shown.is_empty() {
        return "No errors.\n".to_owned();
    }
    let mut out = format!(
        "{}, the latest first. They are kept on this computer only; `zookeepr errors --clear` empties the list.\n",
        many(shown.len(), "error")
    );
    for (i, Shown { program, error, log }) in shown.iter().enumerate() {
        let what = if error.crash { "crash: " } else { "" };
        let _ = writeln!(out, "\n{}. {what}{}", i + 1, error.message);
        let last = fmt_utc(error.last_ms);
        let _ = match error.count {
            1 => writeln!(out, "   {program}, once: {last}"),
            n => writeln!(out, "   {program}, {n} times: {} to {last}", fmt_utc(error.first_ms)),
        };
        let _ = writeln!(out, "   build {}, {}", error.build, error.system);
        if !error.place.is_empty() {
            let _ = writeln!(out, "   at {}", error.place);
        }
        if !log.is_empty() {
            let _ = writeln!(out, "   log:");
            for line in log {
                let _ = writeln!(out, "     {line}");
            }
        }
    }
    out
}

/// What the command prints: a text, or the `result` of its JSON envelope.
pub enum Printed {
    Text(String),
    Json(Value),
}

/// Runs `zookeepr errors [--json] [--clear]` on the instance at `layout`.
pub fn run(layout: &Layout, json: bool, clears: bool) -> Result<Printed, ErrorBody> {
    if clears {
        let done = clear(layout)?;
        return Ok(if json {
            Printed::Json(json!(done))
        } else {
            Printed::Text(format!("Cleared {}.\n", many(done.cleared, "error")))
        });
    }
    let shown = list(layout)?;
    Ok(if json {
        Printed::Json(json!({ "errors": shown }))
    } else {
        Printed::Text(text(&shown))
    })
}

#[cfg(test)]
#[path = "errors_tests.rs"]
mod tests;
