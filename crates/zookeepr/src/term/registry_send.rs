//! `terminal.send`, `terminal.send_key`, `terminal.wait` and the guarded `terminal.close` (M3.C2): the registry's
//! side; the decisions are `term::control`'s, `term::keys`' and `term::waiting`'s.

use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{Shown, TermState};
use zookeepr_proto::msg::{RejectReason, TerminalClosed};
use zookeepr_proto::terminal::{TerminalClose, TerminalSend, TerminalSendKey, TerminalWait};

use super::{Entry, Info, PROC, Terminals, lock, not_running, report};
use crate::agent::harness::{self, Harness};
use crate::agent::options;
use crate::pty::Exit;
use crate::status;
use crate::term::queue::{Guard, May, send_error};
use crate::term::signals::{Early, Fate, Reads, Sender, Signals, Watching};
use crate::term::waiting::{self, Over};
use crate::term::{Drawer, control, keys};

/// A message that waits for the user's line, as its terminal's record names it.
pub struct Holding<'a> {
    terminals: &'a Terminals,
    entry: Arc<Entry>,
    name: String,
}

impl Drop for Holding<'_> {
    fn drop(&mut self) {
        let mut info = lock(&self.entry.info);
        if let Some(at) = info.held.iter().position(|name| *name == self.name) {
            info.held.remove(at);
        }
        if !info.removed && info.exit.is_none() {
            report::publish(&*self.terminals.host, &self.entry.id, &info, &self.terminals.facts);
        }
    }
}

/// A `terminal.wait` under way.
pub struct Wait {
    over: Option<Over>,
    /// The terminal, while it runs.
    entry: Option<Arc<Entry>>,
    watching: Option<Watching>,
    /// The commands that had ended when it began.
    base: u64,
    /// It waits for a text.
    text: bool,
    /// The shell was still starting when it began.
    starting: bool,
}

impl Wait {
    /// Why it is over at `now`, `None` while it goes on; and when a prompt that stands may make it so.
    pub fn over(&self, now: u64) -> (Option<Over>, Option<u64>) {
        if self.over.is_some() {
            return (self.over, None);
        }
        let Some(watching) = self.watching.as_ref() else {
            return (None, None);
        };
        watching.signals().lock().commands.settle(now);
        if let Some(entry) = self.entry.as_ref().filter(|_| self.text) {
            let put_off = watching.is_put_off();
            let again = put_off.then(|| watching.look(&entry.session.vt(), now)).flatten();
            if watching.found() {
                return (Some(Over::Text), None);
            }
            return (watching.signals().lock().exit.map(Over::Exit), again);
        }
        let state = watching.signals().lock();
        let over = waiting::command_over(&state.commands, self.base, state.exit)
            .or_else(|| waiting::idle(&state.commands).filter(|_| self.starting));
        (over, state.commands.due())
    }
}

/// The agent state terminal `entry` shows, and who reads what is typed there.
fn shown_agent(entry: &Entry) -> (Option<Shown>, Reads) {
    let info = lock(&entry.info);
    (status::shown(&info.status), reads(&info))
}

/// For how long an agent that starts is watched for a line of the user's, and how often.
const EARLY_FOR: Duration = Duration::from_secs(60);
const EARLY_LOOK: Duration = Duration::from_millis(50);

/// How long what a command entered in a shell may take until its process is in front: who is there before that is not who reads
/// the next text.
const COMES: Duration = Duration::from_millis(500);

/// The program in front in `entry` that has the name of an agent, where no report has named one, and its process
/// ([`State::in_front`](crate::term::signals::State::in_front)).
fn in_front(entry: &Entry) -> Option<(Harness, u32)> {
    if lock(&entry.info).harness.is_some() {
        return None;
    }
    let front = entry.session.program_in_front(Path::new(PROC))?;
    let is = |harness: &Harness| {
        harness.is_program(&front.comm)
            || options::arguments(*harness, &front.cmdline).is_some()
            || options::overwritten(*harness, &front.cmdline)
    };
    harness::supported().find(is).map(|harness| (harness, front.pid))
}

/// What a message `text` is typed as into an agent: with a blank behind it Enter sends it off, and neither picks what the agent
/// offers for its last word (`@file`, `$skill`, `:smile`) nor is taken for a new line (`\`). A command (`/model`) stays as it is.
fn ended(text: &str) -> String {
    let command = text.starts_with('/') || text.ends_with(char::is_whitespace) || text.is_empty();
    format!("{text}{}", if command { "" } else { " " })
}

fn refused_input(entry: &Entry, reason: RejectReason) -> ErrorBody {
    ErrorBody::new(send_error(reason), format!("terminal {} refused the input", entry.id))
}

/// Who reads what is typed into the terminal of `info`.
pub(super) fn reads(info: &Info) -> Reads {
    match &info.harness {
        Some(name) => Reads::Agent(Harness::from_key(name).and_then(|harness| harness.spec().composer)),
        None => Reads::Program,
    }
}

/// The record of terminal `id` says that it runs, and this core has let go of it: the next one takes it over.
pub(super) fn restarts(id: &TerminalId) -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Unavailable,
        format!("the core restarts, and terminal {id} with it"),
    )
    .with_hint("try again in a moment")
}

/// How long a send waits for what became of its parts, behind other input or a program that reads slowly.
const FATE: Duration = Duration::from_secs(12);

/// Looks at the screen of agent `entry` once more before each of the `parts` of a message ([`State::may`]), and what tells
/// the sender why it was stopped, or that all of it went.
///
/// [`State::may`]: crate::term::signals::State::may
fn watched(entry: &Arc<Entry>, reads: Reads, parts: usize) -> (Guard, mpsc::Receiver<Option<ErrorBody>>) {
    let (tell, told) = mpsc::channel();
    let entry = Arc::downgrade(entry);
    let asked = Mutex::new((0, None));
    let guard = Guard::new(move |part| {
        let Some(entry) = entry.upgrade() else {
            return May::Stop;
        };
        let waited = {
            let mut asked = lock(&asked);
            if asked.0 != part {
                *asked = (part, None);
            }
            asked.1.get_or_insert_with(Instant::now).elapsed()
        };
        let typed = part > 0;
        let vt = entry.session.vt();
        let blocked = shown_agent(&entry).0 == Some(Shown::Blocked);
        let mut state = entry.session.signals().lock();
        // A key of the user's in between names who reads by the reports alone.
        state.reads(reads);
        let may = if blocked {
            May::Stop
        } else {
            state.may(&vt, typed, waited)
        };
        match may {
            May::Go if part + 1 == parts => _ = tell.send(None),
            May::Go | May::Later => {}
            May::Stop => {
                state.stopped(typed);
                let why = if typed {
                    control::stopped()
                } else {
                    control::question_refusal()
                };
                _ = tell.send(Some(why));
            }
        }
        may
    });
    (guard, told)
}

impl Terminals {
    /// `terminal.send` by command: refused for a terminal that is not running and (unless `force`) a program
    /// (agent) displaying `blocked` or a question before its first composer ([`control::question_refusal`]), or, with `enter`, while the user has an unfinished line there
    /// ([`control::held_refusal`]); else the text is typed (a bracketed paste in mode 2004) as one logical input,
    /// admitted whole or refused whole (`input_overflow`). With `enter`, Enter follows [`control::ENTER_DELAY`]
    /// after the text reached the PTY, in the same admission: the terminal's writer writes both in order with no
    /// other input (send, keystroke) between them. Returns once admitted, with the bytes it writes; for an agent once the
    /// Enter went too, since that is not pressed when something else than its input is there by then
    /// ([`control::stopped`]).
    pub fn send(&self, params: &TerminalSend) -> Result<usize, ErrorBody> {
        self.send_from(params, false)
    }

    /// [`Terminals::send`], `app` when the app itself sends: that text is the user's, so it never waits for his
    /// line and, without Enter, is part of it.
    pub fn send_from(&self, params: &TerminalSend, app: bool) -> Result<usize, ErrorBody> {
        self.send_checked(params, app, false, |_| ())
    }

    /// The app's message that has to arrive as one: refused where its lines would each be submitted by themselves,
    /// the program not having bracketed paste on.
    pub fn send_whole(&self, params: &TerminalSend) -> Result<usize, ErrorBody> {
        self.send_checked(params, true, true, |_| ())
    }

    /// [`Terminals::send_from`]. `checked` runs between the status check and the admission (a test
    /// seam). Both happen under the VT lock, taken before the status like the reader takes it before it applies a
    /// report (VT → info): a report lands before the check or after the admission, never in between.
    pub(super) fn send_checked(
        &self,
        params: &TerminalSend,
        app: bool,
        whole: bool,
        checked: impl FnOnce(&Entry),
    ) -> Result<usize, ErrorBody> {
        let entry = self.running_entry(&params.id)?;
        // Read before the screen is held. What the app types is the user's own.
        let front = if app {
            None
        } else {
            let rest = entry
                .session
                .signals()
                .lock()
                .entered_since()
                .map(|since| COMES.saturating_sub(since));
            thread::sleep(rest.unwrap_or_default());
            in_front(&entry)
        };
        let vt = entry.session.vt();
        let bracketed = vt
            .mode(zookeepr_vt::input::BRACKETED_PASTE)
            .map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string()))?;
        let (shown, reads) = shown_agent(&entry);
        if let Some(refused) = control::send_refusal(shown, params.force) {
            return Err(refused);
        }
        let split = !bracketed && params.text.trim_end().contains(['\n', '\r']);
        if whole && split {
            return Err(control::split_refusal());
        }
        checked(&entry);
        let signals = entry.session.signals();
        let now = self.host.wall_ms();
        let mut state = signals.lock();
        // A report may have named it meanwhile.
        let named = lock(&entry.info).harness.as_deref().and_then(Harness::from_key);
        let front = front.filter(|_| named.is_none());
        if let Some((harness, process)) = front {
            state.in_front(&vt, process, harness.spec().composer, now);
        } else {
            state.named();
            state.reads(reads);
        }
        let reads = state.who();
        let agent = matches!(reads, Reads::Agent(_));
        let harness = named.or(front.map(|(harness, _)| harness)).filter(|_| agent);
        let bytes = if agent && params.enter {
            control::paste(&ended(&params.text), bracketed)?
        } else {
            control::paste(&params.text, bracketed)?
        };
        let len = bytes.len();
        // What the app itself types is the user's own, but a message of his must not join what he is writing.
        let sender = if app { Sender::User } else { Sender::Message };
        // An agent that writes to another may not know that this is no text there. The user does.
        if !app && !params.force && harness.is_some_and(|harness| harness.runs(&params.text)) {
            return Err(control::runs_refusal());
        }
        // Not even `force` answers the first question of an agent: `send-key` is for menus.
        let mut guarded = agent && (params.enter || !app);
        let line = params.enter && !params.force && (!app || whole);
        if let Some(refused) = state.refuses(&vt, now, guarded, line.then_some(sender)) {
            return Err(refused);
        }
        if agent && params.enter && !app && split {
            return Err(control::split_refusal());
        }
        // A later question of its is answered by `force`.
        guarded &= shown != Some(Shown::Blocked);
        let message = (params.enter && !app).then(|| state.message(&vt)).flatten();
        let mut parts = vec![bytes];
        parts.extend(params.enter.then(|| control::ENTER.to_vec()));
        let mut fate = None;
        let sent = if guarded {
            let (guard, told) = watched(&entry, reads, parts.len());
            fate = Some(told);
            entry.session.send_guarded(parts, control::ENTER_DELAY, guard)
        } else {
            entry.session.send_parts(parts, control::ENTER_DELAY)
        };
        if sent.is_ok() {
            state.message = message;
            if params.enter {
                let text = !params.text.is_empty() || state.line.typed();
                state.line.clear();
                state.typed_for = true;
                state.commands.submitted(now, text);
                state.enters(&vt, &params.text, now);
            } else if app {
                state.line.text();
            } else if !params.text.is_empty() {
                state.typed_for = true;
                state.commands.text();
            }
        }
        drop(state);
        drop(vt);
        sent.map_err(|reason| refused_input(&entry, reason))?;
        if params.enter {
            entry.session.poke();
        }
        match fate.map(|fate| fate.recv_timeout(FATE)) {
            Some(Ok(Some(refused))) => Err(refused),
            // It went, the program ended, or it reads nothing: then it stands in line.
            _ => Ok(len),
        }
    }

    /// `terminal.send_key`: the named keys as the terminal's modes encode them. Refused like [`Terminals::send`];
    /// an Enter waits for the user's line as a message does.
    pub fn send_key(&self, params: &TerminalSendKey, app: bool) -> Result<usize, ErrorBody> {
        let presses = keys::parse_all(&params.keys)?;
        let effect = keys::effect(&presses);
        let entry = self.running_entry(&params.id)?;
        let vt = entry.session.vt();
        let parts = keys::encode(&vt, &presses)?;
        let (shown, reads) = shown_agent(&entry);
        if let Some(refused) = control::send_refusal(shown, params.force) {
            return Err(refused);
        }
        let len = parts.iter().map(Vec::len).sum();
        let signals = entry.session.signals();
        let now = self.host.wall_ms();
        let mut state = signals.lock();
        state.reads(reads);
        if effect.submits && !params.force && !app && state.line_in_the_way(&vt, Sender::Keys, now) {
            return Err(control::held_refusal());
        }
        let sent = entry.session.send_parts(parts, control::ENTER_DELAY);
        if sent.is_ok() {
            // Keys before the Enter may have typed into the line.
            let text = state.line.typed() || presses.len() > 1;
            state.typed_for = true;
            state.keyed(now);
            if effect.submits {
                state.line.clear();
                state.commands.submitted(now, text);
            }
        }
        drop(state);
        drop(vt);
        sent.map_err(|reason| refused_input(&entry, reason))?;
        entry.session.poke();
        Ok(len)
    }

    /// The terminal `id` with its screen, which one that this core did not start has none of.
    pub(super) fn shown_entry(&self, id: &TerminalId) -> Result<Arc<Entry>, ErrorBody> {
        self.find(id).map_err(|err| match self.persisted(id) {
            Some(rec) if rec.state == TermState::Running => restarts(id),
            Some(_) => not_running(id),
            None => err,
        })
    }

    /// The terminal `id` whose program runs.
    fn running_entry(&self, id: &TerminalId) -> Result<Arc<Entry>, ErrorBody> {
        let entry = self.shown_entry(id)?;
        if entry.session.exit().is_some() {
            return Err(not_running(&entry.id));
        }
        Ok(entry)
    }

    /// A message of `from`'s terminal waits for the line in terminal `id`: its record says so until the returned
    /// value is dropped.
    pub fn holding(&self, id: &TerminalId, from: Option<&TerminalId>) -> Result<Holding<'_>, ErrorBody> {
        let entry = self.running_entry(id)?;
        let name = from
            .and_then(|from| self.current(from))
            .map_or_else(|| "a command".to_owned(), |sender| sender.title);
        let mut info = lock(&entry.info);
        info.held.push(name.clone());
        report::publish(&*self.host, &entry.id, &info, &self.facts);
        drop(info);
        Ok(Holding {
            terminals: self,
            entry,
            name,
        })
    }

    /// When the line that holds a message back in terminal `id` may be found gone though nothing happens there.
    pub fn line_due(&self, id: &TerminalId) -> Option<u64> {
        let entry = self.running_entry(id).ok()?;
        let vt = entry.session.vt();
        entry.session.signals().lock().line_due(&vt)
    }

    /// `terminal.line_empty`: the user says that nothing of his is in terminal `id`; the messages that wait go in.
    pub fn line_empty(&self, id: &TerminalId) -> Result<(), ErrorBody> {
        let entry = self.running_entry(id)?;
        let vt = entry.session.vt();
        let (_, reads) = shown_agent(&entry);
        let mut state = entry.session.signals().lock();
        state.reads(reads);
        let Some(end) = state.line_empty(&vt, self.host.wall_ms()) else {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                "your last key there was Esc, and the message would be read as the rest of it: press Ctrl+C there first",
            ));
        };
        // Nothing passes it on the way, so the message comes behind it.
        let sent = entry.session.send_then(Vec::new(), end, control::KEY_WAIT);
        drop(state);
        drop(vt);
        sent.map_err(|reason| refused_input(&entry, reason))?;
        entry.session.poke();
        Ok(())
    }

    /// `terminal.clear`: the history of terminal `id` and what stands above its prompt go. An agent keeps its screen, which
    /// it counts the rows of.
    pub fn clear(&self, id: &TerminalId) -> Result<(), ErrorBody> {
        let entry = self.running_entry(id)?;
        let (_, reads) = shown_agent(&entry);
        let drawer = match reads {
            Reads::Agent(_) => Drawer::Agent,
            _ => Drawer::of(&lock(&entry.info).program),
        };
        entry.session.clear(drawer)
    }

    /// What became of the message sent into terminal `id` last ([`Fate`]), and whether its agent may still ask its first
    /// question.
    pub fn fate(&self, id: &TerminalId) -> Option<(Fate, bool)> {
        let entry = self.running_entry(id).ok()?;
        let vt = entry.session.vt();
        let blocked = shown_agent(&entry).0 == Some(Shown::Blocked);
        let mut state = entry.session.signals().lock();
        let first = state.is_first();
        state.fate(&vt, blocked).map(|fate| (fate, first))
    }

    /// The message sent into terminal `id` last was followed to its end: the next one need not wait for that any more.
    pub fn followed(&self, id: &TerminalId) {
        if let Ok(entry) = self.running_entry(id) {
            {
                let mut state = entry.session.signals().lock();
                state.was_told();
            }
            entry.session.poke();
        }
    }

    /// Presses Enter once more behind the message sent into terminal `id` last, where its text alone stands in the agent's
    /// input.
    pub fn enter_again(&self, id: &TerminalId) {
        let Ok(entry) = self.running_entry(id) else { return };
        let of = Arc::downgrade(&entry);
        let guard = Guard::new(move |_| {
            let stands = of.upgrade().is_some_and(|entry| {
                let vt = entry.session.vt();
                shown_agent(&entry).0 != Some(Shown::Blocked) && entry.session.signals().lock().stands_alone(&vt)
            });
            if stands { May::Go } else { May::Stop }
        });
        // Refused only where the terminal is full or ends, and then the message stands.
        _ = entry
            .session
            .send_guarded(vec![control::ENTER.to_vec()], control::ENTER_DELAY, guard);
    }

    /// The user may just have sent a line to an agent that still starts: once it reads, and the line stands there, Enter is
    /// pressed for him again ([`Early`]).
    pub(super) fn follow_early(&self, entry: &Arc<Entry>) {
        if !entry.session.signals().lock().sent_early() {
            return;
        }
        let (of, host) = (Arc::downgrade(entry), Arc::clone(&self.host));
        let since = Instant::now();
        let follow = move || {
            while since.elapsed() < EARLY_FOR {
                let Some(entry) = of.upgrade().filter(|entry| entry.session.exit().is_none()) else {
                    return;
                };
                if shown_agent(&entry).0 == Some(Shown::Blocked) {
                    return;
                }
                {
                    let vt = entry.session.vt();
                    // Held over the admission: no key of his comes between.
                    let mut state = entry.session.signals().lock();
                    match state.early(&vt, host.wall_ms()) {
                        Early::Wait => {}
                        Early::Over => return,
                        Early::Enter => {
                            // Refused only where the terminal is full or ends, and then the line stands.
                            _ = entry.session.send(control::ENTER.to_vec());
                            return;
                        }
                    }
                }
                drop(entry);
                thread::sleep(EARLY_LOOK);
            }
        };
        // Without the thread the line stands, and he sees it.
        _ = thread::Builder::new().name("zk-early".to_owned()).spawn(follow);
    }

    /// The signals of running terminal `id`, to wait on.
    pub fn signals(&self, id: &TerminalId) -> Result<Arc<Signals>, ErrorBody> {
        self.running_entry(id).map(|entry| Arc::clone(entry.session.signals()))
    }

    /// Begins a `terminal.wait`: what it is over with already, else what tells when it is. A terminal of an earlier
    /// run that exited is over with that exit.
    pub fn start_wait(&self, params: &TerminalWait) -> Result<Wait, ErrorBody> {
        let text = params.text.as_deref();
        if text == Some("") {
            return Err(ErrorBody::bad_request("the text to wait for is empty"));
        }
        let entry = match self.find(&params.id) {
            Ok(entry) => entry,
            Err(err) => {
                return match self.persisted(&params.id).map(|rec| rec.state) {
                    Some(TermState::Exited { code }) => Ok(Wait {
                        over: Some(Over::Exit(Exit { code, signal: None })),
                        entry: None,
                        watching: None,
                        base: 0,
                        text: false,
                        starting: false,
                    }),
                    Some(_) => Err(not_running(&params.id)),
                    None => Err(err),
                };
            }
        };
        let signals = entry.session.signals();
        let vt = entry.session.vt();
        let now = self.host.wall_ms();
        let watching = match text {
            Some(text) => signals.watch_text(&vt, text, now),
            None => signals.watch(),
        };
        drop(vt);
        let mut state = signals.lock();
        state.commands.settle(now);
        let base = state.commands.ended();
        let starting = state.commands.starting();
        let over = match text {
            Some(_) => None,
            None => state.exit.map(Over::Exit).or_else(|| waiting::idle(&state.commands)),
        };
        drop(state);
        Ok(Wait {
            over,
            entry: Some(Arc::clone(&entry)),
            watching: Some(watching),
            base,
            text: text.is_some(),
            starting,
        })
    }

    /// `terminal.close` with its guard: a program (agent) displaying `working` or `blocked` is `busy` unless `force`,
    /// decided in the close's transaction ([`Terminals::close_unless`]).
    pub fn close_guarded(&self, params: &TerminalClose) -> Result<TerminalClosed, ErrorBody> {
        self.close_unless(&params.id, |shown| control::close_refusal(shown, params.force))
    }
}
