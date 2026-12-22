//! Exit 0 closes the tab (AC-STATE-16).

use super::EnvConn;
use crate::vm::close::{ExitOutcome, on_exit};

impl EnvConn {
    /// `terminal.close` once per exited terminal whose exit closes its tab. One that could not be sent is tried
    /// again at the next call.
    pub fn close_exited(&mut self) {
        let exited: Vec<String> = self
            .terminals
            .iter()
            .filter(|t| !t.running && on_exit(t.exit_code) == ExitOutcome::CloseTab)
            .map(|t| t.id.as_str().to_owned())
            .filter(|id| !self.closing.contains(id))
            .collect();
        for id in exited {
            if self.close_terminal(&id) {
                self.closing.push(id);
            }
        }
        let listed = &self.terminals;
        self.closing.retain(|c| listed.iter().any(|t| t.id.as_str() == c));
    }
}
