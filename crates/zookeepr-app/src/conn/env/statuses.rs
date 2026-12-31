//! The agents' statuses held back by the status pace (AC-STAT-13), and when they show.

use serde_json::Value;
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::StatusView;

use super::{EnvConn, Update};
use crate::vm::status_pace::Offer;

impl EnvConn {
    /// The core tells of a new `status` of the agent in `terminal`: shown now, or held for a moment ([`StatusPacer`]).
    pub(super) fn status_told(&mut self, terminal: &TerminalId, status: Value, now: u64) -> Vec<Update> {
        let view = self.skipped.row("status", status);
        if view
            .as_ref()
            .is_some_and(|view| self.said_before(terminal.as_str(), view))
        {
            return Vec::new();
        }
        match (self.terminals.iter_mut().find(|t| t.id == *terminal), view) {
            (Some(info), Some(view)) => match self.pace.offer(terminal.as_str(), now, view) {
                Offer::Apply(view) => {
                    info.status = Some(view);
                    vec![Update::Terminals]
                }
                Offer::Hold { due_ms } => vec![Update::StatusDue(due_ms)],
                Offer::Held => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// Whether the tabs and their statuses are what the core says now: it listed them on the current link. Its projects
    /// say nothing about that: they come in a list of their own.
    pub fn terminals_live(&self) -> bool {
        self.terminals_listed
    }

    /// How many terminals run in its core, as far as it listed them.
    pub fn running(&self) -> usize {
        self.terminals.iter().filter(|t| t.running).count() + self.unlisted()
    }

    /// The held statuses whose window ended by `now` (after an [`Update::StatusDue`]), and the arcs of commands that run
    /// long enough: the terminals' glyphs change.
    pub fn release_statuses(&mut self, now: u64) -> Vec<Update> {
        let released = self.pace.release(now);
        let arcs = self.commands.release(now);
        let mut updates = self.show_statuses(released);
        if arcs && updates.is_empty() {
            updates.push(Update::Terminals);
        }
        updates
    }

    /// Every held status at once: no window paints the glyphs (tray-only).
    pub fn release_all_statuses(&mut self, now: u64) -> Vec<Update> {
        let released = self.pace.release_all(now);
        self.show_statuses(released)
    }

    fn show_statuses(&mut self, released: Vec<(String, StatusView)>) -> Vec<Update> {
        let mut shown = false;
        for (id, view) in released {
            if let Some(info) = self.terminals.iter_mut().find(|t| t.id.as_str() == id)
                && !info.status.as_ref().is_some_and(|shown| same(shown, &view))
            {
                info.status = Some(view);
                shown = true;
            }
        }
        if shown { vec![Update::Terminals] } else { Vec::new() }
    }

    /// Terminal `id`'s latest status, held or shown: what the agent says now. The terminals' records show the
    /// paced one (AC-STAT-13), which may still be the status before it.
    pub fn status_now(&self, id: &str) -> Option<&StatusView> {
        self.pace.held(id).or_else(|| {
            self.terminals
                .iter()
                .find(|t| t.id.as_str() == id)
                .and_then(|t| t.status.as_ref())
        })
    }

    /// Whether `view` says what terminal `id`'s latest status said, held or shown.
    pub(super) fn said_before(&self, id: &str, view: &StatusView) -> bool {
        self.status_now(id).is_some_and(|now| same(now, view))
    }

    /// When the earliest held status or arc is due (ms), if there is one.
    pub fn next_status_due(&self) -> Option<u64> {
        self.pace.next_due().into_iter().chain(self.commands.next_due()).min()
    }
}

/// Whether both say the same. A program that draws its screen again (after a resize) reports its status once more, and only
/// the count of its reports is another: nothing shows that.
fn same(a: &StatusView, b: &StatusView) -> bool {
    let mut b = b.clone();
    b.status.seq = a.status.seq;
    *a == b
}
