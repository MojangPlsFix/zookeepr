//! The errors zookeepr keeps so that they can be read and reported (`errors.json` of a core, `app-errors.json` of
//! the app): what one entry holds, how equal ones are counted, the wire shapes and the file.
//!
//! What is kept names no terminal content, prompt, argument, token, account or project. That is decided twice: only
//! an event's message and the few fields in [`REASONS`] are taken (what a program, git or the user wrote is logged
//! under another name, `detail` by convention), and [`Scrub`] cleans those. Pure: the core and the app each write
//! their own file.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::statefile::{Schema, StateFile};
use crate::text::hidden;

mod recorder;
mod report;
mod scrub;

pub use recorder::Recorder;
pub use report::{MAX_URL, issue_url};
pub use scrub::Scrub;

/// The core's file in its state dir.
pub const CORE_FILE: &str = "errors.json";
/// The app's file in its state dir. In a WSL distro it is the copy the Windows app sent ([`ERRORS_APP`]).
pub const APP_FILE: &str = "app-errors.json";
/// Held while either file is read and written back.
pub const LOCK_FILE: &str = "errors.lock";

/// `errors.list {}` → [`ErrorsList`]: the core's errors. Also the `welcome.features` entry of a core that keeps them.
pub const ERRORS_LIST: &str = "errors.list";
/// `errors.clear {}` → [`ErrorsCleared`]: empties both files of the core's environment and tells the app.
pub const ERRORS_CLEAR: &str = "errors.clear";
/// `errors.app` [`ErrorsList`] → `{}`: the Windows app's errors, kept for `zookeepr errors` inside a distro.
pub const ERRORS_APP: &str = "errors.app";

/// The most different errors a file keeps; the one seen longest ago goes first.
pub const MAX_ERRORS: usize = 100;
/// The longest kept message, in characters.
pub const MAX_MESSAGE: usize = 300;

/// The event fields whose text is kept behind the message: an OS, format or start error zookeepr put there itself.
pub const REASONS: [&str; 5] = ["err", "error", "problem", "step", "ended"];

pub const SCHEMA: Schema = Schema::new(StateFile::Errors.version());

/// One error, or a crash, however often it happened.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptError {
    pub message: String,
    /// The program ended or a thread of it did, rather than something failing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub crash: bool,
    /// Where in zookeepr's code, `crates/…/file.rs:12`; empty when unknown.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub place: String,
    pub count: u64,
    pub first_ms: u64,
    pub last_ms: u64,
    /// The build and system it last happened on.
    pub build: String,
    pub system: String,
    /// The app already said it where the user started the action, so it raises no count.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shown: bool,
}

impl KeptError {
    /// Makes an entry another process wrote safe to keep and to print: each text is one line of at most
    /// [`MAX_MESSAGE`] characters without control or hidden characters, which a terminal would act on.
    fn tidy(&mut self) {
        for text in [&mut self.message, &mut self.place, &mut self.build, &mut self.system] {
            let unprintable = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') || hidden(c);
            if text.chars().nth(MAX_MESSAGE).is_some() || text.contains(unprintable) {
                let plain: String = text.chars().map(|c| if unprintable(c) { ' ' } else { c }).collect();
                *text = cut(&plain, MAX_MESSAGE);
            }
        }
    }
}

/// `errors` as another process wrote them, safe to keep and to print, and no more than [`MAX_ERRORS`].
pub fn tidy(mut errors: Vec<KeptError>) -> Vec<KeptError> {
    errors.truncate(MAX_ERRORS);
    errors.iter_mut().for_each(KeptError::tidy);
    errors
}

/// `message` as two of them are compared: a number of six digits or more (a time, a process id) says nothing, nor does
/// the count behind it (`….corrupt-1797998374-1`: the second file of that second).
fn told(message: &str) -> Vec<&[u8]> {
    let mut parts = message
        .as_bytes()
        .chunk_by(|a, b| a.is_ascii_digit() == b.is_ascii_digit())
        .peekable();
    let mut told = Vec::new();
    while let Some(part) = parts.next() {
        if part.len() < 6 || !part[0].is_ascii_digit() {
            told.push(part);
            continue;
        }
        told.push(b"0");
        if let Some(dash) = parts.next_if_eq(&&b"-"[..])
            && parts.next().is_none()
        {
            told.push(dash);
        }
    }
    told
}

/// Adds `new` to `errors`: an equal one is counted, else it joins and the longest unseen one leaves a full list.
pub fn add(errors: &mut Vec<KeptError>, new: KeptError) {
    if let Some(old) = errors
        .iter_mut()
        .find(|e| e.crash == new.crash && told(&e.message) == told(&new.message))
    {
        *old = KeptError {
            count: old.count.saturating_add(new.count),
            first_ms: old.first_ms.min(new.first_ms),
            last_ms: old.last_ms.max(new.last_ms),
            ..new
        };
        return;
    }
    if errors.len() >= MAX_ERRORS
        && let Some(oldest) = (0..errors.len()).min_by_key(|&i| errors[i].last_ms)
    {
        errors.remove(oldest);
    }
    errors.push(new);
}

/// `errors.json` and `app-errors.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorsFile {
    pub version: u32,
    #[serde(default)]
    pub errors: Vec<KeptError>,
    /// The app's running run; still there at the next start when it ended without closing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<Run>,
    /// Per environment (the app itself as `app`), the newest error the user has seen in the app's list.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub seen: BTreeMap<String, u64>,
}

impl Default for ErrorsFile {
    fn default() -> Self {
        ErrorsFile {
            version: SCHEMA.current,
            errors: Vec::new(),
            run: None,
            seen: BTreeMap::new(),
        }
    }
}

/// One run of the app.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub since_ms: u64,
    pub build: String,
    /// The login or boot it ran in: one that is over ended the app too, which is no crash.
    pub session: String,
}

impl ErrorsFile {
    /// `now` starts: the end of the run before it, when that one neither closed nor recorded why it crashed.
    pub fn begin(&mut self, now: Run) -> Option<Run> {
        let last = self.run.replace(now)?;
        let run = self.run.as_ref()?;
        // Another build took its place: the update or uninstall ended it.
        let ended_with_it = last.session != run.session || last.build != run.build;
        // What that run said of the one before it is not its own end.
        let own = |e: &KeptError| e.crash && e.message != UNCLEAN_END && e.last_ms >= last.since_ms;
        let told = self.errors.iter().any(own);
        (!ended_with_it && !told).then_some(last)
    }
}

/// What a run tells of the one before it when [`ErrorsFile::begin`] returns that one.
pub const UNCLEAN_END: &str = "zookeepr-app did not close normally the last time: it crashed or was ended";

/// `errors.list`'s answer and `errors.app`'s params.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorsList {
    pub errors: Vec<KeptError>,
}

/// `errors.clear`'s answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorsCleared {
    pub cleared: usize,
}

/// The `errors` event: the core's errors changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorsChanged {
    /// They were cleared from the command line, the app's own with them.
    #[serde(default)]
    pub cleared: bool,
}

/// What one error event of the log said.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Raw {
    message: String,
    reasons: Vec<String>,
    place: String,
    crash: bool,
    shown: bool,
}

impl Raw {
    /// An event at `file`:`line`; `target` is `panic` for the panic hook's.
    pub fn at(target: &str, file: Option<&str>, line: Option<u32>) -> Raw {
        let crash = target == "panic";
        Raw {
            crash,
            place: match (file, line) {
                // The hook's own position says nothing; it names the crash's in `location`.
                _ if crash => String::new(),
                (Some(file), Some(line)) => code_place(&format!("{file}:{line}")),
                (Some(file), None) => code_place(file),
                _ => String::new(),
            },
            ..Raw::default()
        }
    }

    /// Takes the event's field `name`, unless it is one that is not kept.
    pub fn field(&mut self, name: &str, value: String) {
        match name {
            "message" => self.message = value,
            "location" if self.crash => self.place = code_place(&value),
            "shown" => self.shown = value == "true",
            name if REASONS.contains(&name) => self.reasons.push(value),
            _ => {}
        }
    }
}

/// What every error of this process is kept with.
#[derive(Clone, Debug)]
pub struct Keeper {
    pub scrub: Scrub,
    pub build: String,
    pub system: String,
}

impl Keeper {
    /// `raw`, which happened at `now_ms`, as it is kept.
    pub fn keep(&self, raw: &Raw, now_ms: u64) -> KeptError {
        let mut message = self.scrub.text(&raw.message);
        if raw.crash && !raw.place.is_empty() {
            // The place first: two crashes that say the same differ in it.
            message = format!("{} {message}", raw.place);
        }
        for reason in &raw.reasons {
            message = format!("{message}: {}", self.scrub.text(reason));
        }
        KeptError {
            message: cut(&message, MAX_MESSAGE),
            crash: raw.crash,
            place: raw.place.clone(),
            count: 1,
            first_ms: now_ms,
            last_ms: now_ms,
            build: self.build.clone(),
            system: self.system.clone(),
            shown: raw.shown,
        }
    }
}

/// `text` in at most `max` characters, the last an ellipsis when it was longer.
pub(crate) fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// A source position without the build machine's folders: a dependency's from its own folder, the standard library's
/// from `library/`, another absolute one as its file name.
fn code_place(at: &str) -> String {
    let at = at.replace('\\', "/");
    if let Some((_, crates)) = at.split_once("/registry/src/")
        && let Some((_, own)) = crates.split_once('/')
    {
        return own.to_owned();
    }
    if let Some((_, rest)) = at.split_once("/library/") {
        return format!("library/{rest}");
    }
    if let Some(i) = at.find("crates/zookeepr") {
        return at[i..].to_owned();
    }
    at.rsplit('/').next().unwrap_or_default().to_owned()
}

#[cfg(test)]
#[path = "errors/tests.rs"]
mod tests;
