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

/// How long neither a key nor output must have come until an input the screen shows empty is believed.
pub const QUIET_MS: u64 = 2_000;

/// See the module's doc.
#[derive(Default)]
pub struct State {
    pub line: Line,
    pub commands: Commands,
    pub exit: Option<Exit>,
    /// The text `terminal.send` entered last.
    pub sent: String,
    /// The shell marked where its input starts (`OSC 133;B`) since this core watches it: its screen shows what is in
    /// the line. A screen rebuilt from history does not.
    input_marked: bool,
    /// When a key of the user's or output came last (daemon wall ms).
    pub touched_ms: u64,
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
    /// Messages that wait for the user's line: they are woken by output too, which shows what became of the line.
    holding: AtomicUsize,
}

/// While it lives, changes wake the waits, and its text is looked for.
pub struct Watching {
    signals: Arc<Signals>,
    holds: bool,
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

    /// Whether the user's line stands in the way of a message at `now`, `state` being this terminal's and `vt` its
    /// screen (DECISIONS "The user's line and a command's end"). The keys counted say so, until a marked prompt has
    /// been left alone for [`QUIET_MS`] and shows an empty input. The screen never begins a line.
    pub fn line_in_the_way(&self, state: &mut State, vt: &Terminal, agent: bool, now: u64) -> bool {
        if !self.has_line(agent) || !state.line.unfinished() {
            return false;
        }
        let quiet = now.saturating_sub(state.touched_ms) >= QUIET_MS;
        if quiet && !agent && state.input_marked && matches!(vt.prompt_input_empty(), Ok(Some(true))) {
            state.line.clear();
            return false;
        }
        true
    }

    /// When a line that stands in the way may be found gone without another key or output: its screen is empty and
    /// not yet left alone long enough.
    pub fn line_due(&self, state: &State, vt: &Terminal, agent: bool, now: u64) -> Option<u64> {
        let due = state.touched_ms.saturating_add(QUIET_MS);
        (!agent
            && state.input_marked
            && state.line.unfinished()
            && due > now
            && matches!(vt.prompt_input_empty(), Ok(Some(true))))
        .then_some(due)
    }

    /// Whether the line is to be carried to the next core. At a handover nothing has been left alone yet.
    pub fn line_left(&self, vt: &Terminal, agent: bool) -> bool {
        self.line_in_the_way(&mut self.lock(), vt, agent, 0)
    }

    /// A terminal taken over from an earlier core: `unfinished` as that one left the line; the screen's `vt`, whose rows
    /// keep their prompt marks, tells a shell at its prompt from one that runs a command. A core that crashed left no
    /// word: text in the marked input area says the same.
    pub(crate) fn restore(&self, vt: &Terminal, unfinished: bool) {
        let empty = vt.prompt_input_empty().ok().flatten();
        let at_prompt = empty.is_some();
        let marked = at_prompt || vt.has_prompts().unwrap_or(false);
        let mut state = self.lock();
        if unfinished || empty == Some(false) {
            state.line.unknown();
        }
        if marked {
            state.commands.restored(!at_prompt);
        }
    }

    /// A shell's mark at `now`. A command starting has taken the line.
    pub(crate) fn mark(&self, mark: Mark, now: u64) {
        let mut state = self.lock();
        state.input_marked |= mark == Mark::InputStart;
        state.commands.mark(mark, now);
        if mark == Mark::OutputStart {
            state.line.clear();
        }
    }

    /// `bytes` were parsed into `vt`, which the caller holds. Returns whether a waited text appeared.
    pub(crate) fn output(&self, vt: &Terminal, bytes: &[u8], now: u64) -> bool {
        if let Ok(full_screen) = vt.is_alt_screen() {
            self.full_screen.store(full_screen, Ordering::Release);
        }
        self.lock().touched_ms = now;
        if !self.waited() {
            return false;
        }
        let finders = self.lock().finders.clone();
        let mut screen = None;
        let mut found = self.holding.load(Ordering::SeqCst) > 0;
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
            holds: false,
            finder,
        }
    }

    /// [`Signals::watch`] for a message that waits for the user's line.
    pub fn watch_line(self: &Arc<Signals>) -> Watching {
        self.holding.fetch_add(1, Ordering::SeqCst);
        let mut watching = self.watch(None);
        watching.holds = true;
        watching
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
        if self.holds {
            self.signals.holding.fetch_sub(1, Ordering::SeqCst);
        }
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
