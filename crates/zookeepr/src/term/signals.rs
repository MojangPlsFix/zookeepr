//! What one terminal's session knows besides its screen, for the commands of agents: the user's unfinished line,
//! the commands its shell marked, its end, and the texts `terminal wait --for` looks for. The IO shell of
//! `term::line` and `term::waiting`.
//!
//! Lock order: VT → this state → the input queue. The state is never held while a VT is locked.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use zookeepr_vt::{Color, Terminal};

use super::line::{Line, Typed};
use super::look::{Around, Composer, Look, Place};
use super::session::Mark;
use super::waiting::{Commands, Finder};
use crate::pty::Exit;

/// How long no key (and, where no agent reads, no output either) must have come until an input that the screen shows
/// empty is believed.
pub const QUIET_MS: u64 = 2_000;
/// How soon after Enter an agent's turn has to begin to be taken for its answer to it.
const TURN_MS: u64 = 5_000;

/// Who reads what is typed.
#[derive(Clone, Copy, Debug, Default)]
pub enum Reads {
    /// A shell, or any program that is no agent.
    #[default]
    Program,
    /// An agent, with how its composer looks when that is known.
    Agent(Option<Composer>),
}

/// What became of the message `terminal.send` typed into an agent's empty composer last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// Not seen yet.
    Typed,
    /// Its text stands in the composer.
    Shown,
    /// The composer is empty again, or the agent began a turn.
    Taken,
}

/// See the module's doc.
#[derive(Default)]
pub struct State {
    pub line: Line,
    pub commands: Commands,
    pub exit: Option<Exit>,
    /// The text `terminal.send` entered last.
    pub sent: String,
    /// `None`: none that anything can be said about.
    pub message: Option<Message>,
    /// A command typed text without Enter: what stands in the composer is no line of the user's.
    pub typed_for: bool,
    pub reads: Reads,
    /// The prompt that stands marked where its input starts (`OSC 133;B`), so the screen shows what is in the line. A
    /// screen rebuilt from history does not.
    input_marked: bool,
    /// When a key of the user's and output came last (daemon wall ms).
    keys_ms: u64,
    output_ms: u64,
    finders: Vec<Arc<Mutex<Finder>>>,
    /// The last key was the Ctrl+C of [`State::line_empty`].
    ended: bool,
}

/// Ends a begun key in bash, zsh and fish, in their vi modes too (tried: Ctrl+G does not in bash's), and leaves an empty
/// input empty.
const CTRL_C: &[u8] = b"\x03";

/// A session's [`State`] and who waits on it.
#[derive(Default)]
pub struct Signals {
    state: Mutex<State>,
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

impl State {
    /// Whether the marks say what is in the input: a shell that drew them reads there.
    fn marked(&self, vt: &Terminal) -> Option<bool> {
        let reads = matches!(self.reads, Reads::Program) && self.input_marked && self.commands.shell_reads();
        reads.then(|| vt.prompt_input_empty().ok().flatten()).flatten()
    }

    fn around(&self, vt: &Terminal) -> Option<Around> {
        Around::of(vt, self.line.color())
    }

    /// What the input shows on `vt`, and the colour of what stands before the cursor.
    fn look(&self, vt: &Terminal) -> (Look, Option<Color>) {
        match (self.reads, self.marked(vt)) {
            (Reads::Agent(Some(composer)), _) => self
                .around(vt)
                .map(|around| (composer(&around), around.color))
                .unwrap_or_default(),
            (Reads::Agent(None), _) => Default::default(),
            (Reads::Program, Some(true)) => (Look::Empty, None),
            (Reads::Program, marked) => match self.at_place(vt) {
                Look::Unknown if marked == Some(false) => (Look::Text, None),
                look => (look, None),
            },
        }
    }

    fn at_place(&self, vt: &Terminal) -> Look {
        let place = self.line.place();
        place
            .and_then(|place| Some(place.look(&self.around(vt)?)))
            .unwrap_or_default()
    }

    /// Where a line that the user begins now stands. Nothing of his is there yet, whatever a shell that drew its prompt
    /// anew without its marks (bash, after a resize) makes of it.
    fn place(&self, vt: &Terminal) -> Option<Place> {
        matches!(self.reads, Reads::Program)
            .then(|| Place::of(self.around(vt)?))
            .flatten()
    }

    /// From when on it is proven that the line is over, by what `vt` shows; `None` while it is not.
    fn over_at(&self, vt: &Terminal) -> Option<u64> {
        let quiet = self.keys_ms.saturating_add(QUIET_MS);
        // Text the program has not shown it may not have read yet.
        let read = !self.line.unseen();
        match self.reads {
            Reads::Agent(_) => (read && self.look(vt).0 == Look::Empty).then_some(quiet),
            // A shell reads the message as the rest of the key that Esc began.
            Reads::Program => (!self.line.escape()
                && (self.marked(vt) == Some(true) || (read && self.at_place(vt) == Look::Empty)))
                .then(|| quiet.max(self.output_ms.saturating_add(QUIET_MS))),
        }
    }

    /// Whether a line of the user's stands in the way of a message at `now`, as `vt` shows it. `own`: the message is
    /// his, sent by a click, so he types no more.
    pub fn line_in_the_way(&mut self, vt: &Terminal, own: bool, now: u64) -> bool {
        if !self.line.begun() {
            // An agent puts text back by itself, as after a queued message that was taken back.
            return matches!(self.reads, Reads::Agent(_)) && !self.typed_for && self.look(vt).0 == Look::Text;
        }
        let over = self.over_at(vt).is_some_and(|at| own || now >= at);
        if over {
            self.line.clear();
        }
        !over
    }

    /// When a line that stands in the way may be found gone without another key or output. It may be past: then what
    /// was asked a moment ago is to be asked again.
    pub fn line_due(&self, vt: &Terminal) -> Option<u64> {
        self.line.begun().then(|| self.over_at(vt)).flatten()
    }

    /// What to follow of a message that is typed now: only one into an empty composer can be told from what was there.
    pub fn message(&self, vt: &Terminal) -> Option<Message> {
        (matches!(self.reads, Reads::Agent(_)) && self.look(vt).0 == Look::Empty).then_some(Message::Typed)
    }

    /// The user says that nothing of his is there. Behind a bare Esc a message would be read as the rest of that key: what
    /// is returned ends it, typed for him at a shell that shows an empty input. That goes before the message, which waits
    /// until the shell has taken it. `None` where nobody can say what would end it.
    ///
    /// Bash in vi mode swallows a Ctrl+C that comes while it waits for the rest of the key (`control::KEY_WAIT`), and still
    /// takes a message for commands. A slow one may do so all the same: until the screen shows an empty input his word does not do, and he can have it
    /// pressed again.
    pub fn line_empty(&mut self, vt: &Terminal, now: u64) -> Option<&'static [u8]> {
        let again = self.ended && self.line.begun();
        if matches!(self.reads, Reads::Program) && (again || self.line.escape()) {
            let empty = self.marked(vt)?;
            if !(empty || again) {
                return None;
            }
            self.typed(self.line.read(CTRL_C), None, now);
            self.ended = true;
            return Some(CTRL_C);
        }
        self.line.clear();
        self.typed_for = true;
        Some(b"")
    }

    /// The program got `typed` from the user at `now`; `vt` is its screen, for a line that begins now.
    pub fn typed(&mut self, typed: Typed, vt: Option<&Terminal>, now: u64) {
        if typed.any() {
            self.keys_ms = now;
            self.typed_for = false;
            self.ended = false;
        }
        let place = vt.and_then(|vt| self.place(vt));
        self.line.take(typed, now, place);
    }
}

impl Signals {
    pub fn lock(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// Whether someone waits for a change.
    pub fn waited(&self) -> bool {
        self.waiting.load(Ordering::SeqCst) > 0
    }

    /// Whether the user may have text there that he has neither sent nor thrown away.
    pub fn begun(&self) -> bool {
        self.lock().line.begun()
    }

    /// A terminal taken over from an earlier core: `unfinished` as that one left the line; the screen's `vt`, whose rows
    /// keep their prompt marks, tells a shell at its prompt from one that runs a command. A core that crashed left no
    /// word: text in the marked input area says the same. Alpha 6 left rows without marks: there `shell_waits`, that no
    /// program runs in the shell, has to say it. `reads`: who reads there.
    pub(crate) fn restore(&self, vt: &Terminal, reads: Reads, unfinished: bool, shell_waits: bool) {
        let empty = vt.prompt_input_empty().ok().flatten();
        let at_prompt = empty.is_some();
        let marked = at_prompt || vt.has_prompts().unwrap_or(false);
        let mut state = self.lock();
        if unfinished || empty == Some(false) {
            state.reads = reads;
            // Where the composer looks empty with his line in it, the look is not to be trusted.
            state.line.text();
            let (look, color) = state.look(vt);
            state.line.shows(look, color);
        }
        if marked || shell_waits {
            state.commands.restored(marked && !at_prompt);
        }
    }

    /// A shell's mark at `now`.
    pub(crate) fn mark(&self, mark: Mark, now: u64) {
        let mut state = self.lock();
        match mark {
            // The prompt of another shell (one inside this one, over ssh) may mark no input.
            Mark::PromptStart => state.input_marked = false,
            Mark::InputStart => state.input_marked = true,
            Mark::OutputStart => state.line.sent(),
            Mark::CommandEnd { .. } => {}
        }
        state.commands.mark(mark, now);
    }

    /// The agent there began a turn at `now`: it took what Enter sent. Returns whether that ends anything.
    pub fn turn_began(&self, now: u64) -> bool {
        let mut state = self.lock();
        let message = state.message.as_mut().map(|message| *message = Message::Taken);
        let line = state.line.entered(now, TURN_MS);
        if line {
            state.line.clear();
        }
        line || message.is_some()
    }

    /// `bytes` were parsed into `vt`, which the caller holds. Returns whether a waited text appeared.
    pub(crate) fn output(&self, vt: &Terminal, bytes: &[u8], now: u64) -> bool {
        let taken = {
            let mut state = self.lock();
            state.output_ms = now;
            let message = state.message.filter(|message| *message != Message::Taken);
            if message.is_some() || state.line.unseen() {
                let (look, color) = state.look(vt);
                state.line.shows(look, color);
                match (message, look) {
                    (Some(_), Look::Text) => state.message = Some(Message::Shown),
                    (Some(Message::Shown), Look::Empty) => state.message = Some(Message::Taken),
                    _ => {}
                }
            }
            message.is_some() && state.message == Some(Message::Taken)
        };
        if !self.waited() {
            return false;
        }
        let finders = self.lock().finders.clone();
        let mut screen = None;
        let mut found = taken || self.holding.load(Ordering::SeqCst) > 0;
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

#[cfg(test)]
#[path = "signals_tests.rs"]
mod tests;
