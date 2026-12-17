//! `terminal.send` and the guarded `terminal.close` (M3.C2): the registry's side; the decisions are
//! `term::control`'s.

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::msg::TerminalClosed;
use zookeepr_proto::terminal::{TerminalClose, TerminalSend};

use super::{Entry, Terminals, lock, not_running};
use crate::status;
use crate::term::control;
use crate::term::queue::send_error;

impl Terminals {
    /// `terminal.send`: refused for a terminal that is not running and (unless `force`) a program
    /// (agent) displaying `blocked`; else the text is typed (a bracketed paste in mode 2004) as one logical input, admitted
    /// whole or refused whole (`input_overflow`). With `enter`, Enter follows [`control::ENTER_DELAY`] after the
    /// text reached the PTY, in the same admission: the terminal's writer writes both in order with no other input
    /// (send, keystroke) between them. Returns once admitted, with the bytes it writes.
    pub fn send(&self, params: &TerminalSend) -> Result<usize, ErrorBody> {
        self.send_checked(params, |_| ())
    }

    /// [`Terminals::send`], running `checked` between the status check and the admission (a test seam). Both
    /// happen under the VT lock, taken before the status like the reader takes it before it applies a report
    /// (VT → info): a report lands before the check or after the admission, never in between.
    pub(super) fn send_checked(&self, params: &TerminalSend, checked: impl FnOnce(&Entry)) -> Result<usize, ErrorBody> {
        let entry = match self.find(&params.id) {
            Ok(entry) => entry,
            Err(err) => return Err(self.persisted(&params.id).map_or(err, |_| not_running(&params.id))),
        };
        if entry.session.exit().is_some() {
            return Err(not_running(&entry.id));
        }
        let vt = entry.session.vt();
        let bracketed = vt
            .mode(zookeepr_vt::input::BRACKETED_PASTE)
            .map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string()))?;
        let bytes = control::paste(&params.text, bracketed)?;
        let shown = status::shown(&lock(&entry.info).status);
        if let Some(refused) = control::send_refusal(shown, params.force) {
            return Err(refused);
        }
        checked(&entry);
        let len = bytes.len();
        let sent = if params.enter {
            entry.session.send_then(bytes, control::ENTER, control::ENTER_DELAY)
        } else {
            entry.session.send(bytes)
        };
        drop(vt);
        sent.map_err(|reason| ErrorBody::new(send_error(reason), format!("terminal {} refused the input", entry.id)))?;
        Ok(len)
    }

    /// `terminal.close` with its guard: a program (agent) displaying `working` or `blocked` is `busy` unless `force`,
    /// decided in the close's transaction ([`Terminals::close_unless`]).
    pub fn close_guarded(&self, params: &TerminalClose) -> Result<TerminalClosed, ErrorBody> {
        self.close_unless(&params.id, |shown| control::close_refusal(shown, params.force))
    }
}
