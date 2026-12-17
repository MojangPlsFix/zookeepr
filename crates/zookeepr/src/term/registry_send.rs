//! `terminal.send` and the guarded `terminal.close` (M3.C2): the registry's side; the decisions are
//! `term::control`'s.

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::msg::{TerminalClosed, TerminalTarget};
use zookeepr_proto::terminal::{TerminalClose, TerminalSend};

use super::{Terminals, lock, not_running};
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
        let entry = match self.find(&params.id) {
            Ok(entry) => entry,
            Err(err) => return Err(self.persisted(&params.id).map_or(err, |_| not_running(&params.id))),
        };
        if entry.session.exit().is_some() {
            return Err(not_running(&entry.id));
        }
        let shown = status::shown(&lock(&entry.info).status);
        if let Some(refused) = control::send_refusal(shown, params.force) {
            return Err(refused);
        }
        let bracketed = entry
            .session
            .vt()
            .mode(zookeepr_vt::input::BRACKETED_PASTE)
            .map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string()))?;
        let bytes = control::paste(&params.text, bracketed)?;
        let len = bytes.len();
        let sent = if params.enter {
            entry.session.send_then(bytes, control::ENTER, control::ENTER_DELAY)
        } else {
            entry.session.send(bytes)
        };
        sent.map_err(|reason| ErrorBody::new(send_error(reason), format!("terminal {} refused the input", entry.id)))?;
        Ok(len)
    }

    /// The guard of a removal that stops `ids` (`worktree.hide`, `worktree.remove`): `busy` while one of them runs
    /// an agent displaying `working` or `blocked`, unless `force`.
    pub fn removal_guard(&self, ids: &[TerminalId], force: bool) -> Result<(), ErrorBody> {
        if force {
            return Ok(());
        }
        let shown = ids
            .iter()
            .filter_map(|id| self.find(id).ok())
            .map(|entry| status::shown(&lock(&entry.info).status));
        control::removal_refusal(shown, false).map_or(Ok(()), Err)
    }

    /// `terminal.close` with its guard: a program (agent) displaying `working` or `blocked` is `busy` unless `force`.
    pub fn close_guarded(&self, params: &TerminalClose) -> Result<TerminalClosed, ErrorBody> {
        // A terminal of an earlier run is not running: its working or blocked status ended with it.
        let shown = self
            .find(&params.id)
            .ok()
            .and_then(|entry| status::shown(&lock(&entry.info).status));
        if let Some(busy) = control::close_refusal(shown, params.force) {
            return Err(busy);
        }
        self.close(&TerminalTarget { id: params.id.clone() })
    }
}
