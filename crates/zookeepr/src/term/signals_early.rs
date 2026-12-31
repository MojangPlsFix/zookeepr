//! A line the user sent while his agent was still starting: Claude Code and Codex read it in one piece with its Enter
//! then, take that for part of the text, and it stands there unsent (tried, 2026-12-31).

use super::*;

/// How long nothing may have come from him or the agent until the text that stands there is his unsent line.
const STILL_MS: u64 = 500;

/// What is to be done about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Early {
    /// The agent is not that far yet.
    Wait,
    /// It stands there: Enter is to be pressed once more.
    Enter,
    /// It went, or it is not for anybody but him to say what becomes of it.
    Over,
}

impl State {
    /// Whether what he typed last sent a line, and the agent may not have come to reading it.
    pub fn sent_early(&self) -> bool {
        self.early
    }

    /// He typed; `sent`: an Enter in it sent something. Any other key than that Enter takes the line back into his hands.
    pub(super) fn note_early(&mut self, sent: bool) {
        self.early = sent && self.line.enter_last() && !self.started && matches!(self.reads, Reads::Agent(Some(_)));
    }

    /// What is to be done at `now`, as `vt` shows it.
    pub fn early(&mut self, vt: &Terminal, now: u64) -> Early {
        if !self.early || self.past_questions || self.asks(vt) {
            self.early = false;
            return Early::Over;
        }
        if self.starts(vt, now) {
            return Early::Wait;
        }
        let still = now >= self.output_ms.max(self.keys_ms).saturating_add(STILL_MS);
        let next = match self.look(vt) {
            Look::Text if still => Early::Enter,
            Look::Text | Look::Unknown => Early::Wait,
            Look::Empty | Look::Hint => Early::Over,
        };
        self.early = next == Early::Wait;
        next
    }
}
