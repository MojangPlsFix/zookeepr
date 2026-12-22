//! The list of kept errors (AC-ERR-05 to 07): the app's own and every environment's, which of them the user has not
//! seen yet (the count at the rail's gear), what a row says and what its buttons do. Pure; the root reads the app's
//! file, asks the cores and opens the browser.

use std::collections::BTreeMap;

use zookeepr_proto::errors::{ErrorsFile, KeptError, issue_url};

use crate::vm::skills::PageKey;
use crate::vm::usage::ago_text;

pub const TITLE: &str = "Errors";
pub const ABOUT: &str =
    "Kept on this computer. Nothing is sent by itself: a report opens in your browser, for you to read and send.";
pub const NONE: &str = "No errors.";
pub const REPORT: &str = "Report on GitHub";
pub const CLEAR: &str = "Clear list";
pub const LOGS: &str = "Open logs folder";

/// The app's own errors, beside the environments' ids.
pub const APP: &str = "app";
const DOT: &str = " · ";

/// The errors of one program: the app, or an environment's core.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Source {
    /// `Windows`, `WSL · Ubuntu`; empty for the app.
    env: String,
    errors: Vec<KeptError>,
}

/// What the app knows of the kept errors.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    sources: BTreeMap<String, Source>,
    /// Per source, the newest error the user has seen.
    seen: BTreeMap<String, u64>,
}

impl Kept {
    /// The app's own file was read.
    pub fn set_app(&mut self, file: ErrorsFile) {
        self.seen = file.seen;
        self.set_env(APP, "", file.errors);
    }

    /// The core of environment `id`, called `env`, listed its errors.
    pub fn set_env(&mut self, id: &str, env: &str, errors: Vec<KeptError>) {
        let env = env.to_owned();
        self.sources.insert(id.to_owned(), Source { env, errors });
    }

    /// The app's own errors.
    pub fn app(&self) -> &[KeptError] {
        self.sources.get(APP).map_or(&[], |source| &source.errors)
    }

    /// How many errors happened in the background since the user last looked.
    pub fn unseen(&self) -> usize {
        self.sources
            .iter()
            .map(|(id, source)| {
                let seen = self.seen.get(id).copied().unwrap_or(0);
                source.errors.iter().filter(|e| !e.shown && e.last_ms > seen).count()
            })
            .sum()
    }

    /// The user sees the list as it is now; what is to be stored of that, when it changed.
    pub fn see(&mut self) -> Option<BTreeMap<String, u64>> {
        let mut seen = self.seen.clone();
        for (id, source) in &self.sources {
            if let Some(last) = source.errors.iter().map(|e| e.last_ms).max() {
                let at = seen.entry(id.clone()).or_default();
                *at = last.max(*at);
            }
        }
        (seen != self.seen).then(|| {
            self.seen.clone_from(&seen);
            seen
        })
    }

    /// Every list was emptied.
    pub fn clear(&mut self) {
        for source in self.sources.values_mut() {
            source.errors.clear();
        }
    }

    /// The rows at `now_ms`, the latest first.
    pub fn rows(&self, now_ms: u64) -> Vec<Row> {
        let mut all: Vec<(&str, &Source, &KeptError)> = self
            .sources
            .iter()
            .flat_map(|(id, source)| source.errors.iter().map(move |e| (id.as_str(), source, e)))
            .collect();
        all.sort_by_key(|(.., e)| std::cmp::Reverse(e.last_ms));
        all.into_iter()
            .map(|(id, source, error)| Row::new(id == APP, source, error, now_ms))
            .collect()
    }
}

/// One error as the list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub message: String,
    pub crash: bool,
    /// `Core · Windows · 3 times, last 5m ago · 0.1.0 · Windows (x86_64)`.
    pub detail: String,
    /// The new issue filled in with it.
    pub report: String,
}

impl Row {
    fn new(app: bool, source: &Source, error: &KeptError, now_ms: u64) -> Row {
        let ms = |t: u64| i64::try_from(t).unwrap_or(i64::MAX);
        let last = ago_text(ms(now_ms), ms(error.last_ms));
        let times = match error.count {
            1 => last,
            n => format!("{n} times, last {last}"),
        };
        let program = if app {
            "App".to_owned()
        } else {
            format!("Core{DOT}{}", source.env)
        };
        Row {
            message: error.message.clone(),
            crash: error.crash,
            detail: [program.as_str(), &times, &error.build, &error.system].join(DOT),
            report: issue_url(if app { "app" } else { "core" }, error),
        }
    }
}

/// A keyboard stop of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// A row's report button.
    Report(usize),
    Clear,
    Logs,
}

impl Stop {
    pub fn id(self) -> String {
        match self {
            Stop::Report(row) => format!("errors.report:{row}"),
            Stop::Clear => "errors.clear".to_owned(),
            Stop::Logs => "errors.logs".to_owned(),
        }
    }
}

/// What the root does after a click, Enter or Escape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Open this address in the browser.
    Report(String),
    Clear,
    Logs,
    Close,
}

/// The open list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    rows: Vec<Row>,
    focus: Stop,
}

impl Page {
    pub fn new(rows: Vec<Row>) -> Page {
        let mut page = Page {
            rows,
            focus: Stop::Logs,
        };
        page.focus = page.stops()[0];
        page
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The errors changed while the list is open. The focus stays where it is, on the last row when its own left.
    pub fn set_rows(&mut self, rows: Vec<Row>) {
        self.rows = rows;
        self.focus = match (self.focus, self.rows.len()) {
            (Stop::Report(_) | Stop::Clear, 0) => Stop::Logs,
            (Stop::Report(row), count) => Stop::Report(row.min(count - 1)),
            (stop, _) => stop,
        };
    }

    /// The stops in order: each row's report, then the list's own buttons; an empty list has nothing to clear.
    pub fn stops(&self) -> Vec<Stop> {
        let clear = (!self.rows.is_empty()).then_some(Stop::Clear);
        (0..self.rows.len())
            .map(Stop::Report)
            .chain(clear)
            .chain([Stop::Logs])
            .collect()
    }

    pub fn focused(&self) -> Stop {
        self.focus
    }

    fn step(&mut self, forward: bool) {
        let stops = self.stops();
        let at = stops.iter().position(|stop| *stop == self.focus).unwrap_or(0);
        let next = if forward { at + 1 } else { at + stops.len() - 1 };
        self.focus = stops[next % stops.len()];
    }

    /// A click on `stop`, or Enter while it has the focus.
    pub fn activate(&mut self, stop: Stop) -> Option<Command> {
        self.focus = stop;
        match stop {
            Stop::Report(row) => self.rows.get(row).map(|row| Command::Report(row.report.clone())),
            Stop::Clear => Some(Command::Clear),
            Stop::Logs => Some(Command::Logs),
        }
    }

    pub fn key(&mut self, key: PageKey) -> Option<Command> {
        match key {
            PageKey::Next => self.step(true),
            PageKey::Prev => self.step(false),
            PageKey::Activate => return self.activate(self.focus),
            PageKey::Close => return Some(Command::Close),
        }
        None
    }
}

/// The tooltip of the count at the gear.
pub fn count_tooltip(count: usize) -> String {
    match count {
        1 => "1 new error".to_owned(),
        n => format!("{n} new errors"),
    }
}

#[cfg(test)]
#[path = "errors_tests.rs"]
mod tests;
