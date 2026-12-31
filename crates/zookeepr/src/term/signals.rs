//! What one terminal's session knows besides its screen, for the commands of agents: the user's unfinished line,
//! the commands its shell marked, its end, and the texts `terminal wait --for` looks for. The IO shell of
//! `term::line` and `term::waiting`.
//!
//! Lock order: VT → this state → the input queue. The state is never held while a VT is locked.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use zookeepr_proto::terminal::CommandState;
use zookeepr_vt::Terminal;

use super::line::{Line, Typed};
use super::look::{self, Around, Composer, Look, Place};
use super::queue::May;
use super::ran::{Ran, Runs};
use super::session::Mark;
use super::waiting::{Commands, Finder};
use crate::pty::Exit;

/// How long no key (and, where no agent reads, no output either) must have come until an input that the screen shows
/// empty is believed.
pub const QUIET_MS: u64 = 2_000;
/// How long an agent whose composer zookeepr does not know must have been still until it counts as started: before that it
/// may be about to ask something. What it writes before its first text, as queries to the terminal, does not count: on a
/// loaded machine it can be longer than this on its way to that.
const START_MS: u64 = 5_000;
/// How long the first composer must have stood until its agent counts as started. Codex shows one and asks whether it may
/// trust the folder 50 ms later, on a loaded machine up to 3 s later. No time is long enough for all, so this only makes it
/// rare that a message has to be stopped on its way ([`State::may`]); a second is what one that spawns an agent hardly minds.
pub const STOOD_MS: u64 = 1_000;
/// How soon after Enter an agent's turn has to begin to be taken for its answer to it.
const TURN_MS: u64 = 5_000;

/// By how many of its first characters a message is looked for on the screen.
const SEEN: usize = 24;

/// Who reads what is typed.
#[derive(Clone, Copy, Debug, Default)]
pub enum Reads {
    /// A shell, or any program that is no agent.
    #[default]
    Program,
    /// An agent, with how its composer looks when that is known.
    Agent(Option<Composer>),
}

/// Whose text or key goes in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sender {
    /// The user's own, by a click: he types no more.
    User,
    /// A command's message.
    Message,
    /// A command's keys.
    Keys,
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

/// What can be said of a [`Message`] by the screen of its agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    /// The agent took it.
    Taken,
    /// Its text stands in the composer.
    Stands,
    /// It was in the composer, which is not there any more.
    Gone,
    /// It is nowhere to be seen.
    Unseen,
    /// It is on the screen, and was never seen in the composer.
    Elsewhere,
    /// The agent asks its first question: one that queued the message before that may have it back in its composer after.
    Asked,
}

/// See the module's doc.
#[derive(Default)]
pub struct State {
    pub line: Line,
    pub commands: Commands,
    pub exit: Option<Exit>,
    /// The text `terminal.send` entered last.
    sent: String,
    /// The screen remembers where that went: what stands above is from before.
    anchored: bool,
    /// `None`: none that anything can be said about.
    pub message: Option<Message>,
    /// A command typed there, and the agent has not taken it yet, as one that was still starting: the text that stands in
    /// the composer is no line of the user's.
    pub typed_for: bool,
    reads: Reads,
    /// The agent there was seen to show its composer as zookeepr knows it: where it shows none, something else reads.
    known: bool,
    /// It is past its start: its composer stood for a while, it took a turn, or was there before this core.
    started: bool,
    /// Since when its first composer stands.
    stood_ms: Option<u64>,
    /// What looks like a question on its screen is none that a message could answer: it took a turn, or the user said that a
    /// message may go there.
    past_questions: bool,
    /// A message to it was followed for as long as one is.
    pub followed: bool,
    /// The prompt that stands marked where its input starts (`OSC 133;B`), so the screen shows what is in the line. A
    /// screen rebuilt from history does not.
    input_marked: bool,
    /// When a key of the user's and output came last (daemon wall ms).
    keys_ms: u64,
    output_ms: u64,
    finders: Vec<Arc<Mutex<Finder>>>,
    /// The output being parsed drew the shell's prompt.
    prompted: bool,
    /// The last key was the Ctrl+C of [`State::line_empty`].
    ended: bool,
    /// The command of the user's that runs in the shell.
    runs: Option<Runs>,
    /// One of those that ended, until it is told.
    ran: Option<Ran>,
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
    /// Who reads there now.
    pub fn reads(&mut self, reads: Reads) {
        self.known &= matches!(reads, Reads::Agent(_));
        self.reads = reads;
    }

    /// Whether the marks say what is in the input: a shell that drew them reads there.
    fn marked(&self, vt: &Terminal) -> Option<bool> {
        let reads = matches!(self.reads, Reads::Program) && self.input_marked && self.commands.shell_reads();
        reads.then(|| vt.prompt_input_empty().ok().flatten()).flatten()
    }

    /// What the input shows on `vt`.
    fn look(&mut self, vt: &Terminal) -> Look {
        if look::drawing(vt) {
            return Look::Unknown;
        }
        match self.reads {
            Reads::Agent(composer) => {
                let look = Self::composer(composer, vt);
                if look == Look::Unknown {
                    self.stood_ms = None;
                } else if self.started {
                    self.known = true;
                } else {
                    self.stood_ms.get_or_insert(self.output_ms);
                }
                look
            }
            Reads::Program => match (self.marked(vt), self.at_place(vt)) {
                (Some(true), _) => Look::Empty,
                (Some(false), Look::Unknown) => Look::Text,
                (_, look) => look,
            },
        }
    }

    fn composer(composer: Option<Composer>, vt: &Terminal) -> Look {
        let look = composer.and_then(|composer| Some(composer(&Around::of(vt)?)));
        look.unwrap_or_default()
    }

    fn at_place(&self, vt: &Terminal) -> Look {
        let place = self.line.place();
        place
            .and_then(|place| Some(place.look(&Around::of(vt)?)))
            .unwrap_or_default()
    }

    /// Where a line that the user begins now stands. Nothing of his is there yet, whatever a shell that drew its prompt
    /// anew without its marks (bash, after a resize) makes of it.
    fn place(&self, vt: &Terminal) -> Option<Place> {
        matches!(self.reads, Reads::Program)
            .then(|| Place::of(Around::of(vt)?))
            .flatten()
    }

    /// From when on it is proven that the line is over, by what `vt` shows; `None` while it is not.
    fn over_at(&mut self, vt: &Terminal) -> Option<u64> {
        let quiet = self.keys_ms.saturating_add(QUIET_MS);
        if matches!(self.reads, Reads::Agent(_)) {
            let read = self.line.read_at()?;
            return (self.look(vt) == Look::Empty).then_some(quiet.max(read));
        }
        // A shell reads the message as the rest of the key that Esc began.
        if self.line.escape() || look::drawing(vt) {
            return None;
        }
        let over = match self.marked(vt) {
            Some(empty) => empty && self.line.read_at().is_some(),
            None => {
                // A program may write while it reads nothing and hide what he types (a password): its input is empty where
                // the same prompt was seen with his text, or where his Enter brought another one.
                !self.line.unseen() && self.at_place(vt) == Look::Empty
                    || self.line.answered_enter()
                        && Around::of(vt).is_some_and(|around| look::next_prompt(&around, self.line.place()))
            }
        };
        over.then(|| quiet.max(self.output_ms.saturating_add(QUIET_MS)))
    }

    /// Whether a line of the user's stands in the way of what `sender` types with Enter at `now`, as `vt` shows it.
    pub fn line_in_the_way(&mut self, vt: &Terminal, sender: Sender, now: u64) -> bool {
        if !self.line.begun() {
            // An agent puts text back by itself, as after a queued message that was taken back. Where no composer is
            // there that was before, a menu or a pager would read the message.
            return matches!(self.reads, Reads::Agent(_))
                && match self.look(vt) {
                    Look::Text => !self.typed_for,
                    // Keys are what answers a menu.
                    Look::Unknown => self.known && sender != Sender::Keys,
                    Look::Empty | Look::Hint => false,
                };
        }
        let over = self.over_at(vt).is_some_and(|at| sender == Sender::User || now >= at);
        if over {
            self.line.clear();
        }
        !over
    }

    /// Whether the agent has a question for the user on `vt` before its first turn: a message would answer it. A menu that he
    /// opened from its composer is none.
    pub fn asks(&mut self, vt: &Terminal) -> bool {
        matches!(self.reads, Reads::Agent(_))
            && !(self.past_questions || self.known && self.line.begun() || look::drawing(vt))
            && self.look(vt) == Look::Unknown
            && look::asks(vt)
    }

    /// Whether the agent is still starting at `now`: what is typed may answer a question it has yet to draw, as whether it
    /// may trust the folder.
    pub fn starts(&mut self, vt: &Terminal, now: u64) -> bool {
        if self.started || !matches!(self.reads, Reads::Agent(Some(_))) {
            return false;
        }
        self.started = self.started_at(vt).is_some_and(|at| now >= at);
        if self.started {
            // Known from now on, when it is.
            self.look(vt);
        }
        !self.started
    }

    /// When an agent counts as started if nothing on `vt` changes.
    fn started_at(&mut self, vt: &Terminal) -> Option<u64> {
        if self.look(vt) != Look::Unknown {
            return self.stood_ms.map(|since| since.saturating_add(STOOD_MS));
        }
        let text = vt.size().and_then(|(_, rows)| vt.read_text(usize::from(rows)));
        let drawn = text.is_ok_and(|text| !text.trim().is_empty());
        drawn.then(|| self.output_ms.saturating_add(START_MS))
    }

    /// When a line that stands in the way may be found gone, or an agent started, without another key or output. It may be
    /// past: then what was asked a moment ago is to be asked again.
    pub fn line_due(&mut self, vt: &Terminal) -> Option<u64> {
        if !self.started && matches!(self.reads, Reads::Agent(Some(_))) {
            return self.started_at(vt);
        }
        self.line.begun().then(|| self.over_at(vt)).flatten()
    }

    /// Whether the next part of a message may be written to the agent whose screen is `vt`: the text at first, with `typed`
    /// what follows it. It was looked at when the message was sent, but a question may have come since, and an Enter would
    /// answer that. `late`: it has been asked for so long that something has to be said.
    pub fn may(&mut self, vt: &Terminal, typed: bool, late: bool) -> May {
        let Reads::Agent(composer) = self.reads else {
            return May::Go;
        };
        if look::drawing(vt) && !late {
            return May::Later;
        }
        match Self::composer(composer, vt) {
            // The agent reads slowly: once the text is there the Enter is sure to go with it. An empty composer takes an Enter
            // for nothing.
            Look::Empty if typed && !late && !self.sent.trim().is_empty() => May::Later,
            Look::Empty | Look::Text | Look::Hint => May::Go,
            Look::Unknown if !self.past_questions && look::asks(vt) => May::Stop,
            // It may be drawing it anew.
            Look::Unknown if self.known && !late => May::Later,
            Look::Unknown if self.known => May::Stop,
            Look::Unknown => May::Go,
        }
    }

    /// The agent is at work: it is past its start and its first questions. That it only asks something says nothing of this:
    /// one question may follow another.
    pub fn works(&mut self) {
        self.started = true;
        self.past_questions = true;
    }

    /// What to follow of a message that is typed now: only one into an empty composer can be told from what was there.
    pub fn message(&mut self, vt: &Terminal) -> Option<Message> {
        (matches!(self.reads, Reads::Agent(_)) && self.look(vt) == Look::Empty).then_some(Message::Typed)
    }

    /// Whether the agent has taken no turn yet and no message was followed to its end: it may still ask its first question.
    pub fn is_first(&self) -> bool {
        !(self.past_questions || self.followed)
    }

    /// What became of the message followed last, as `vt` shows it; `blocked`: the agent says that it asks something.
    pub fn fate(&mut self, vt: &Terminal, blocked: bool) -> Option<Fate> {
        let message = self.message?;
        if !self.past_questions && (blocked || self.asks(vt)) {
            return Some(Fate::Asked);
        }
        Some(match message {
            Message::Taken => Fate::Taken,
            Message::Shown if self.look(vt) == Look::Text => Fate::Stands,
            Message::Shown => Fate::Gone,
            Message::Typed => {
                let squeezed = |text: &str| text.split_whitespace().collect::<String>();
                let start: String = squeezed(&self.sent).chars().take(SEEN).collect();
                let shown = vt.size().and_then(|(_, rows)| vt.read_text(usize::from(rows)));
                if shown.is_ok_and(|shown| !start.is_empty() && !squeezed(&shown).contains(&start)) {
                    Fate::Unseen
                } else {
                    Fate::Elsewhere
                }
            }
        })
    }

    /// The program at the screen `vt` gets `text` with Enter.
    pub fn enters(&mut self, vt: &Terminal, text: &str) {
        text.clone_into(&mut self.sent);
        // Programs that draw their whole screen, and agents, show what was sent anywhere.
        self.anchored = matches!(self.reads, Reads::Program) && vt.anchor_input().unwrap_or(false);
    }

    /// What may have been written since the last send, when `rows` rows of output came (all of it for `None`), and whether
    /// what was sent stands there. Nothing where it cannot be read.
    fn since(&self, vt: &Terminal, rows: Option<usize>) -> (String, bool) {
        let text = || {
            if !self.anchored {
                return Ok((vt.read_text(usize::from(vt.size()?.1))?, true));
            }
            if vt.is_alt_screen()? {
                return Ok((vt.read_text(usize::from(vt.size()?.1))?, false));
            }
            let sent = vt.anchor()?.map_or(0, |row| row as usize);
            let history = vt.scrollback_rows()?;
            let new = rows.map_or(0, |rows| history.saturating_sub(rows));
            Ok::<_, zookeepr_vt::Error>((vt.text_from(sent.max(new))?, new <= sent))
        };
        text().unwrap_or_default()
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
        // Also where a menu stands: he says that a message may go there.
        self.known = false;
        self.started = true;
        self.past_questions = true;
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
        let any = typed.any();
        self.line.take(typed, now, place);
        if any {
            self.line.at_prompt(self.input_marked && self.commands.at_prompt());
        }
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
    pub(crate) fn restore(&self, vt: &Terminal, reads: Reads, unfinished: Option<bool>, shell_waits: bool) {
        let empty = vt.prompt_input_empty().ok().flatten();
        let at_prompt = empty.is_some();
        let marked = at_prompt || vt.has_prompts().unwrap_or(false);
        let mut state = self.lock();
        state.reads(reads);
        state.started = true;
        let look = state.look(vt);
        let agent = matches!(reads, Reads::Agent(_));
        let left = if agent {
            look != Look::Empty
        } else {
            empty == Some(false)
        };
        if unfinished.unwrap_or(left) {
            state.line.restored(look);
        }
        if marked || shell_waits {
            state.commands.restored(marked && !at_prompt);
        }
    }

    /// A shell's mark at `now`. Returns what it says of the shell's command.
    pub(crate) fn mark(&self, mark: Mark, now: u64) -> Option<CommandState> {
        let mut state = self.lock();
        match mark {
            // The prompt of another shell (one inside this one, over ssh) may mark no input.
            Mark::PromptStart => state.input_marked = false,
            Mark::InputStart => {
                state.input_marked = true;
                state.prompted = true;
            }
            // An agent typed by hand may be another one than the last.
            Mark::OutputStart => {
                state.line.sent();
                state.known = false;
                state.started = false;
                state.stood_ms = None;
                state.past_questions = false;
                state.followed = false;
            }
            Mark::CommandEnd { .. } => {}
        }
        let told = state.commands.mark(mark, now);
        match told {
            // One that another agent had typed there is waited for by that agent.
            // A second mark of the same start (a prompt theme writes its own) begins none.
            Some(CommandState::Running) => {
                state.runs = (!state.typed_for).then(|| state.runs.take().unwrap_or_else(|| Runs::since(now)));
            }
            Some(CommandState::Ended { code }) => state.ran = state.runs.take().and_then(|runs| runs.ended(code, now)),
            _ => {}
        }
        told
    }

    /// The shell said with its last mark that it runs `line`.
    pub(crate) fn runs(&self, line: &str) {
        if let Some(runs) = &mut self.lock().runs {
            runs.says(line);
        }
    }

    /// The long command that the last mark ended.
    pub(crate) fn ran(&self) -> Option<Ran> {
        self.lock().ran.take()
    }

    /// The agent there began a turn at `now`: it took what Enter sent. Returns whether that ends anything.
    pub fn turn_began(&self, now: u64) -> bool {
        let mut state = self.lock();
        let message = state.message.as_mut().map(|message| *message = Message::Taken);
        state.typed_for = false;
        let line = state.line.entered(now, TURN_MS);
        if line {
            state.line.clear();
        }
        line || message.is_some()
    }

    /// `bytes` were parsed into `vt`, which the caller holds. Returns whether a waited text appeared.
    pub(crate) fn output(&self, vt: &Terminal, bytes: &[u8], now: u64) -> bool {
        let (told, entering) = {
            let mut state = self.lock();
            state.output_ms = now;
            if state.anchored {
                // Without it the wait looks at more.
                let _ = vt.follow_anchor(bytes);
            }
            if let Some(runs) = &mut state.runs {
                runs.look(vt);
            }
            if !state.started && matches!(state.reads, Reads::Agent(Some(_))) {
                // Since when its composer stands.
                state.look(vt);
            }
            let entering = state.commands.entering(now).is_some();
            let prompted = std::mem::take(&mut state.prompted);
            state.line.answered(now, prompted);
            let message = state.message.filter(|message| *message != Message::Taken);
            if (message.is_some() || state.line.unseen()) && !look::drawing(vt) {
                let look = state.look(vt);
                state.line.shows(look);
                match (message, look) {
                    (Some(_), Look::Text) => state.message = Some(Message::Shown),
                    (Some(Message::Shown), Look::Empty) => {
                        state.message = Some(Message::Taken);
                        state.typed_for = false;
                    }
                    _ => {}
                }
            }
            // Behind the first message a question may come.
            let first = state.message.is_some() && state.is_first();
            let taken = message.is_some() && state.message == Some(Message::Taken);
            (taken || first, entering)
        };
        if !self.waited() {
            return false;
        }
        let finders = self.lock().finders.clone();
        let mut screen = None;
        let mut found = told || self.holding.load(Ordering::SeqCst) > 0;
        for finder in &finders {
            let mut finder = lock(finder);
            if finder.found() {
                continue;
            }
            if entering {
                finder.put_off();
                continue;
            }
            if finder.is_put_off() {
                finder.look(&self.lock().since(vt, None));
            } else {
                finder.output(bytes);
                // A program that draws with cursor moves writes no such run of bytes: the screen shows it.
                if !finder.found() {
                    let text = screen.get_or_insert_with(|| self.lock().since(vt, Some(rows_of(vt, bytes))));
                    finder.look(text);
                }
            }
            found |= finder.found();
        }
        found
    }

    /// Starts a wait: from now on changes wake it.
    pub fn watch(self: &Arc<Signals>) -> Watching {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        Watching {
            signals: Arc::clone(self),
            holds: false,
            finder: None,
        }
    }

    /// [`Signals::watch`] for `text`: it is looked for on the screen of `vt` now (which the caller holds, so no output
    /// slips in between) and in the output from here on.
    pub fn watch_text(self: &Arc<Signals>, vt: &Terminal, text: &str, now: u64) -> Watching {
        let mut watching = self.watch();
        let mut state = self.lock();
        let mut finder = Finder::new(text);
        finder.typed(&state.sent, state.anchored);
        if state.commands.entering(now).is_some() {
            finder.put_off();
        } else {
            finder.look(&state.since(vt, None));
        }
        let finder = Arc::new(Mutex::new(finder));
        state.finders.push(Arc::clone(&finder));
        watching.finder = Some(finder);
        watching
    }

    /// [`Signals::watch`] for a message that waits for the user's line.
    pub fn watch_line(self: &Arc<Signals>) -> Watching {
        self.holding.fetch_add(1, Ordering::SeqCst);
        let mut watching = self.watch();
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

    /// Whether the screen is still to be looked at for it ([`Finder::put_off`]).
    pub fn is_put_off(&self) -> bool {
        self.finder.as_ref().is_some_and(|finder| lock(finder).is_put_off())
    }

    /// Looks for it on `vt` where that was put off, unless what was sent has not begun to run by `now`: then it returns
    /// when to ask again, if anything but output tells.
    pub fn look(&self, vt: &Terminal, now: u64) -> Option<u64> {
        let finder = self.finder.as_ref()?;
        let state = self.signals.lock();
        if let Some(until) = state.commands.entering(now) {
            return (until != u64::MAX).then_some(until);
        }
        lock(finder).look(&state.since(vt, None));
        None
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

/// The most rows `bytes` can have written on `vt`.
fn rows_of(vt: &Terminal, bytes: &[u8]) -> usize {
    let cols = vt.size().map_or(1, |(cols, _)| usize::from(cols).max(1));
    bytes.iter().filter(|&&byte| byte == b'\n').count() + bytes.len() / cols
}

#[cfg(test)]
#[path = "signals_tests.rs"]
mod tests;
