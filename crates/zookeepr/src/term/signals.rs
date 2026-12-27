//! What one terminal's session knows besides its screen, for the commands of agents: the user's unfinished line,
//! the commands its shell marked, its end, and the texts `terminal wait --for` looks for. The IO shell of
//! `term::line` and `term::waiting`.
//!
//! Lock order: VT → this state → the input queue. The state is never held while a VT is locked.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use zookeepr_vt::Terminal;

use super::line::Line;
use super::session::Mark;
use super::waiting::{Commands, Finder};
use crate::pty::Exit;

/// See the module's doc.
#[derive(Default)]
pub struct State {
    pub line: Line,
    pub commands: Commands,
    pub exit: Option<Exit>,
    /// The text `terminal.send` entered last.
    pub sent: String,
    finders: Vec<Arc<Mutex<Finder>>>,
}

/// A session's [`State`] and who waits on it.
#[derive(Default)]
pub struct Signals {
    state: Mutex<State>,
    /// The program shows its alternate screen.
    full_screen: AtomicBool,
    /// Waits that are to be woken on a change.
    waiting: AtomicUsize,
}

/// While it lives, changes wake the waits, and its text is looked for.
pub struct Watching {
    signals: Arc<Signals>,
    finder: Option<Arc<Mutex<Finder>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Signals {
    pub fn lock(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// Whether someone waits for a change.
    pub fn waited(&self) -> bool {
        self.waiting.load(Ordering::SeqCst) > 0
    }

    /// Whether a line can be in the terminal at all: a full-screen program has none, unless it is an agent, whose
    /// composer is one.
    pub fn has_line(&self, agent: bool) -> bool {
        agent || !self.full_screen.load(Ordering::Acquire)
    }

    /// Whether the user has typed something there that he has neither sent nor thrown away.
    pub fn unfinished(&self, agent: bool) -> bool {
        self.has_line(agent) && self.lock().line.unfinished()
    }

    /// A shell's mark: a command that ended leaves no line behind (a key a pager read, say).
    pub(crate) fn mark(&self, mark: Mark) {
        let mut state = self.lock();
        state.commands.mark(mark);
        if matches!(mark, Mark::CommandEnd { .. }) {
            state.line.clear();
        }
    }

    /// `bytes` were parsed into `vt`, which the caller holds. Returns whether a waited text appeared.
    pub(crate) fn output(&self, vt: &Terminal, bytes: &[u8]) -> bool {
        if let Ok(full_screen) = vt.is_alt_screen() {
            self.full_screen.store(full_screen, Ordering::Release);
        }
        if !self.waited() {
            return false;
        }
        let finders = self.lock().finders.clone();
        let mut screen = None;
        let mut found = false;
        for finder in &finders {
            let mut finder = lock(finder);
            if finder.found() {
                continue;
            }
            finder.output(bytes);
            // A program that draws with cursor moves writes no such run of bytes: the screen shows it.
            if !finder.found()
                && screen
                    .get_or_insert_with(|| screen_text(vt))
                    .as_deref()
                    .is_some_and(|text| finder.in_text(text))
            {
                finder.set_found();
            }
            found |= finder.found();
        }
        found
    }

    /// Starts a wait: from now on changes wake it, and with `text` that one is looked for, on the screen of `vt`
    /// now (which the caller holds, so no output slips in between) and in the output from here on.
    pub fn watch(self: &Arc<Signals>, vt: Option<(&Terminal, &str)>) -> Watching {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let finder = vt.map(|(vt, text)| {
            let mut finder = Finder::new(text);
            finder.typed(&self.lock().sent);
            if screen_text(vt).is_some_and(|screen| finder.in_text(&screen)) {
                finder.set_found();
            }
            let finder = Arc::new(Mutex::new(finder));
            self.lock().finders.push(Arc::clone(&finder));
            finder
        });
        Watching {
            signals: Arc::clone(self),
            finder,
        }
    }
}

impl Watching {
    pub fn signals(&self) -> &Signals {
        &self.signals
    }

    /// Whether the text of this wait appeared.
    pub fn found(&self) -> bool {
        self.finder.as_ref().is_some_and(|finder| lock(finder).found())
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        self.signals.waiting.fetch_sub(1, Ordering::SeqCst);
        if let Some(finder) = &self.finder {
            self.signals.lock().finders.retain(|other| !Arc::ptr_eq(other, finder));
        }
    }
}

/// The visible screen as text.
fn screen_text(vt: &Terminal) -> Option<String> {
    let (_, rows) = vt.size().ok()?;
    vt.read_text(usize::from(rows)).ok()
}
