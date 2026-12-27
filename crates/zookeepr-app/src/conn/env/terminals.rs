//! The list of an environment's terminals: as its core lists them, and as its events change them.

use serde_json::Value;
use zookeepr_proto::msg::TerminalInfo;

use super::{EnvConn, Update};

impl EnvConn {
    /// Lists `info`: nothing to tell for a record that arrives equal. A terminal that was not running and now is, under
    /// the same id (a retried or resumed program), is relaunched: the daemon dropped the old program's streams, so
    /// nothing is attached to it.
    pub(super) fn upsert_terminal(&mut self, mut info: TerminalInfo) -> Vec<Update> {
        // The record is whole and newer than any status held for it.
        self.pace.forget(info.id.as_str());
        let mut updates = vec![Update::Terminals];
        let known = self.terminals.iter_mut().find(|t| t.id == info.id);
        // An event does not tell the program in front: what the last list said of it holds until the next one.
        if let Some(slot) = known.as_ref().filter(|slot| slot.running && info.running) {
            info.foreground = info.foreground.or_else(|| slot.foreground.clone());
            if info.jobs.is_empty() {
                info.jobs.clone_from(&slot.jobs);
            }
            info.resumable |= slot.resumable;
        }
        match known {
            Some(slot) if *slot == info => return Vec::new(),
            Some(slot) => {
                if !slot.running && info.running {
                    updates.push(Update::Relaunched(info.id.as_str().to_owned()));
                }
                *slot = info;
            }
            None => self.terminals.push(info),
        }
        updates
    }

    /// The terminals as the core listed them: nothing held for the old list applies any more.
    pub(super) fn set_terminals(&mut self, list: Value) {
        self.pace.clear();
        if let Some(terminals) = self.records("terminal", list) {
            self.terminals = terminals;
            self.terminals_listed = true;
            self.reads_programs = false;
        }
    }
}
