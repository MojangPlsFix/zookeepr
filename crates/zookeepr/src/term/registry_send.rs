//! `terminal.send`, `terminal.send_key`, `terminal.wait` and the guarded `terminal.close` (M3.C2): the registry's
//! side; the decisions are `term::control`'s, `term::keys`' and `term::waiting`'s.

use std::sync::Arc;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{Shown, TermState};
use zookeepr_proto::msg::{RejectReason, TerminalClosed};
use zookeepr_proto::terminal::{TerminalClose, TerminalSend, TerminalSendKey, TerminalWait};

use super::{Entry, Terminals, lock, not_running, report};
use crate::pty::Exit;
use crate::status;
use crate::term::queue::send_error;
use crate::term::signals::{Signals, Watching};
use crate::term::waiting::{self, Over};
use crate::term::{control, keys};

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
        if watching.found() {
            return (Some(Over::Text), None);
        }
        let mut state = watching.signals().lock();
        state.commands.settle(now);
        if self.text {
            return (state.exit.map(Over::Exit), None);
        }
        let over = waiting::command_over(&state.commands, self.base, state.exit)
            .or_else(|| waiting::idle(&state.commands).filter(|_| self.starting));
        (over, state.commands.due())
    }
}

/// The agent state terminal `entry` shows, and whether an agent runs in it.
fn shown_agent(entry: &Entry) -> (Option<Shown>, bool) {
    let info = lock(&entry.info);
    (status::shown(&info.status), info.harness.is_some())
}

fn refused_input(entry: &Entry, reason: RejectReason) -> ErrorBody {
    ErrorBody::new(send_error(reason), format!("terminal {} refused the input", entry.id))
}

impl Terminals {
    /// `terminal.send` by command: refused for a terminal that is not running and (unless `force`) a program
    /// (agent) displaying `blocked`, or, with `enter`, while the user has an unfinished line there
    /// ([`control::held_refusal`]); else the text is typed (a bracketed paste in mode 2004) as one logical input,
    /// admitted whole or refused whole (`input_overflow`). With `enter`, Enter follows [`control::ENTER_DELAY`]
    /// after the text reached the PTY, in the same admission: the terminal's writer writes both in order with no
    /// other input (send, keystroke) between them. Returns once admitted, with the bytes it writes.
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
        let vt = entry.session.vt();
        let bracketed = vt
            .mode(zookeepr_vt::input::BRACKETED_PASTE)
            .map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string()))?;
        let bytes = control::paste(&params.text, bracketed)?;
        let (shown, agent) = shown_agent(&entry);
        if let Some(refused) = control::send_refusal(shown, params.force) {
            return Err(refused);
        }
        if whole && !bracketed && params.text.trim_end().contains(['\n', '\r']) {
            return Err(ErrorBody::new(
                ErrorCode::PromptUnencodable,
                "this terminal does not take several lines as one message now: each would be submitted by itself",
            )
            .with_hint("send it when the agent is at its prompt"));
        }
        checked(&entry);
        let len = bytes.len();
        let signals = entry.session.signals();
        let has_line = signals.has_line(agent);
        let mut state = signals.lock();
        // What the app itself types is the user's own, but a message of his must not join what he is writing.
        if params.enter
            && !params.force
            && (!app || whole)
            && signals.line_in_the_way(&mut state, &vt, agent, self.host.wall_ms())
        {
            return Err(if app {
                control::typing_refusal()
            } else {
                control::held_refusal()
            });
        }
        let sent = if params.enter {
            entry.session.send_then(bytes, control::ENTER, control::ENTER_DELAY)
        } else {
            entry.session.send(bytes)
        };
        if sent.is_ok() {
            if params.enter {
                let text = !params.text.is_empty() || state.line.unfinished();
                state.line.clear();
                state.commands.submitted(self.host.wall_ms(), text);
                state.sent.clone_from(&params.text);
            } else if app && has_line {
                state.line.text(params.text.chars().count());
            } else if !params.text.is_empty() {
                state.commands.text();
            }
        }
        drop(state);
        drop(vt);
        sent.map_err(|reason| refused_input(&entry, reason))?;
        if params.enter {
            entry.session.poke();
        }
        Ok(len)
    }

    /// `terminal.send_key`: the named keys as the terminal's modes encode them. Refused like [`Terminals::send`];
    /// an Enter waits for the user's line as a message does.
    pub fn send_key(&self, params: &TerminalSendKey, app: bool) -> Result<usize, ErrorBody> {
        let presses = keys::parse_all(&params.keys)?;
        let effect = keys::effect(&presses);
        let entry = self.running_entry(&params.id)?;
        let vt = entry.session.vt();
        let parts = keys::encode(&vt, &presses)?;
        let (shown, agent) = shown_agent(&entry);
        if let Some(refused) = control::send_refusal(shown, params.force) {
            return Err(refused);
        }
        let len = parts.iter().map(Vec::len).sum();
        let signals = entry.session.signals();
        let mut state = signals.lock();
        if effect.submits
            && !params.force
            && !app
            && signals.line_in_the_way(&mut state, &vt, agent, self.host.wall_ms())
        {
            return Err(control::held_refusal());
        }
        let sent = entry.session.send_parts(parts, control::ENTER_DELAY);
        if sent.is_ok() {
            // Keys before the Enter may have typed into the line.
            let text = state.line.unfinished() || presses.len() > 1;
            if effect.submits || effect.clears {
                state.line.clear();
            }
            if effect.submits {
                state.commands.submitted(self.host.wall_ms(), text);
            }
        }
        drop(state);
        drop(vt);
        sent.map_err(|reason| refused_input(&entry, reason))?;
        entry.session.poke();
        Ok(len)
    }

    /// The terminal `id` whose program runs.
    fn running_entry(&self, id: &TerminalId) -> Result<Arc<Entry>, ErrorBody> {
        let entry = match self.find(id) {
            Ok(entry) => entry,
            Err(err) => return Err(self.persisted(id).map_or(err, |_| not_running(id))),
        };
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
        let (signals, agent) = (entry.session.signals(), shown_agent(&entry).1);
        let vt = entry.session.vt();
        signals.line_due(&signals.lock(), &vt, agent, self.host.wall_ms())
    }

    /// Whether the user has an unfinished line in terminal `id`; `false` when it does not run.
    pub fn unfinished_line(&self, id: &TerminalId) -> bool {
        self.running_entry(id)
            .is_ok_and(|entry| entry.session.signals().unfinished(shown_agent(&entry).1))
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
        let watching = signals.watch(text.map(|text| (&*vt, text)));
        drop(vt);
        let mut state = signals.lock();
        state.commands.settle(self.host.wall_ms());
        let base = state.commands.ended();
        let starting = state.commands.starting();
        let over = match text {
            Some(_) => None,
            None => state.exit.map(Over::Exit).or_else(|| waiting::idle(&state.commands)),
        };
        drop(state);
        Ok(Wait {
            over,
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
