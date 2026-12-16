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
    /// `terminal.send` without its Enter: refused for a terminal that is not running and (unless `force`) a program
    /// (agent) displaying `blocked`; else the text is typed (a bracketed paste in mode 2004) as one logical input, admitted
    /// whole or refused whole (`input_overflow`). Returns the bytes written.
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
        entry
            .session
            .send(bytes)
            .map_err(|reason| ErrorBody::new(send_error(reason), format!("terminal {} refused the input", entry.id)))?;
        Ok(len)
    }

    /// Waits up to `within` until terminal `id`'s admitted input has been written to its PTY.
    pub fn wait_written(&self, id: &TerminalId, within: std::time::Duration) -> Result<bool, ErrorBody> {
        Ok(self.find(id)?.session.wait_written(within))
    }

    /// The Enter that follows a `terminal.send`.
    pub fn enter(&self, id: &TerminalId) -> Result<(), ErrorBody> {
        let entry = self.find(id)?;
        entry
            .session
            .send(control::ENTER.to_vec())
            .map_err(|reason| ErrorBody::new(send_error(reason), format!("terminal {id} refused the Enter")))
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
