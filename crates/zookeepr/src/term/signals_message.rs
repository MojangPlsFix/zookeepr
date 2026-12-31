//! A message of a command on its way into an agent: whether each part of it may still go, and what became of it.

use std::time::Duration;

use zookeepr_proto::error::ErrorBody;
use zookeepr_vt::Terminal;

use super::{Reads, Sender, State};
use crate::term::control;
use crate::term::look::{self, Around, Look};
use crate::term::queue::May;

/// By how many of its first characters a message is looked for on the screen, and by how many of its last at the cursor.
const SEEN: usize = 24;
const END: usize = 8;
/// How long an agent has to take a message that was typed into its input.
pub const TAKEN_MS: u64 = 3_000;
/// How long one that shows it in its input and does nothing has until it gets a second Enter.
pub const AGAIN_MS: u64 = 1_500;
/// How long it has to show anything of it, and one that has just started to begin its first turn or to ask something: on a
/// loaded machine that takes long.
pub const SEEN_MS: u64 = 8_000;
/// How long a part waits for a screen that says whether it may go.
const LATE: Duration = Duration::from_secs(1);
/// How long the Enter waits for the text to be seen.
const UNREAD: Duration = Duration::from_secs(8);
/// How long one of which nothing is to be seen keeps the next one back: as long as its Enter may wait for the text, and
/// twice as long as the agent then has to show anything.
const UNSEEN_MS: u64 = 20_000;

/// What became of the message `terminal.send` typed into an agent's empty composer last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// Not seen yet.
    Typed,
    /// Its text stands in the composer.
    Shown,
    /// The composer is empty again, or the agent began a turn.
    Taken,
    /// Typed under an earlier core, whose word is all that is known of it.
    Left,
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

impl Fate {
    /// What the sender hears `waited_ms` after the message was typed: whether the agent took it, `Ok(false)` where nobody can
    /// say; `None` while that is still to be seen. `first`: the agent never took a turn, so it may have queued the message
    /// while it still starts, and ask something yet.
    pub fn verdict(self, first: bool, waited_ms: u64) -> Option<Result<bool, ErrorBody>> {
        if waited_ms < SEEN_MS && (first || self == Fate::Unseen) && self != Fate::Asked {
            return None;
        }
        match self {
            Fate::Asked => Some(Err(control::asked_since())),
            Fate::Taken => Some(Ok(true)),
            Fate::Unseen => Some(Err(control::unseen())),
            _ if waited_ms < TAKEN_MS => None,
            Fate::Stands => Some(Err(control::not_taken())),
            Fate::Gone if first => Some(Err(control::asked_since())),
            // Gone from the screen with the composer, or never seen in it.
            Fate::Gone | Fate::Elsewhere => Some(Ok(false)),
        }
    }
}

fn squeezed(text: &str) -> String {
    text.split_whitespace().collect()
}

impl State {
    /// Whether the next part of a message may be written to the agent whose screen is `vt`: the text at first, with `typed`
    /// what follows it. It was looked at when the message was sent, but a question may have come since, and an Enter would
    /// answer that. `waited`: for how long this part has been asked for.
    pub fn may(&mut self, vt: &Terminal, typed: bool, waited: Duration) -> May {
        let late = waited >= LATE;
        let Reads::Agent(composer) = self.reads else {
            return May::Go;
        };
        if look::drawing(vt) && !late {
            return May::Later;
        }
        match Self::composer(composer, vt) {
            // The agent reads slowly, and one that gets both at once may take the Enter for a part of the text (Codex): once
            // that is there the Enter is sure to go with it. An empty composer takes an Enter for nothing.
            Look::Empty if typed && waited < UNREAD && !self.sent.trim().is_empty() => May::Later,
            Look::Empty | Look::Text | Look::Hint => May::Go,
            Look::Unknown if !self.past_questions && look::asks(vt) => May::Stop,
            // A long text leaves no room for the rest of the composer in a low window.
            Look::Unknown if typed && self.ends_at_cursor(vt) => May::Go,
            // It may be drawing it anew.
            Look::Unknown if self.known && !late => May::Later,
            Look::Unknown if self.known => May::Stop,
            Look::Unknown => May::Go,
        }
    }

    /// A message ends before its next part, with `typed` before its Enter. That its agent reported the question counted as its
    /// turn, but its text comes back with the composer.
    pub fn stopped(&mut self, typed: bool) {
        self.message = typed.then_some(Message::Shown);
        self.typed_for = typed;
        self.told = true;
    }

    /// The sender of the message followed last heard what became of it.
    pub fn was_told(&mut self) {
        self.followed = true;
        self.told = true;
    }

    /// A command pressed keys at `now`. Where a text stands, they are to send it off or take it away: the next message waits for
    /// that as for a message.
    pub fn keyed(&mut self, now: u64) {
        if matches!(self.message, Some(Message::Shown | Message::Left)) {
            self.told = false;
            self.typed_ms = now;
        }
    }

    /// Whether the text at the cursor is the end of what was sent.
    fn ends_at_cursor(&self, vt: &Terminal) -> bool {
        let sent = squeezed(&self.sent);
        let end = sent
            .char_indices()
            .rev()
            .nth(END - 1)
            .map_or(sent.as_str(), |(at, _)| &sent[at..]);
        // It may have been wrapped inside of that.
        let shown = Around::of(vt).map(|around| around.above(1).unwrap_or_default() + &around.before);
        !end.is_empty() && shown.is_some_and(|shown| squeezed(&shown).ends_with(end))
    }

    /// Until when the message followed last keeps the next one back at most, while its own sender has not heard what became of
    /// it: an agent that reads slowly would get both at once and take them for one.
    pub(super) fn pending_until(&mut self, vt: &Terminal) -> Option<u64> {
        let open = !self.told && matches!(self.fate(vt, false)?, Fate::Stands | Fate::Unseen);
        open.then(|| self.typed_ms.saturating_add(UNSEEN_MS))
    }

    /// Whether the text of the last message, and nothing of the user's, stands in the composer though its Enter went: that may
    /// have picked a completion, or was read as a part of the text.
    pub fn stands_alone(&mut self, vt: &Terminal) -> bool {
        !self.line.begun() && self.fate(vt, false) == Some(Fate::Stands) && self.ends_at_cursor(vt)
    }

    /// Why a message may not go in at `now`, as `vt` shows it. `guarded`: an agent reads it, which may ask something at first.
    /// `line`: whose it is, where a line of the user's or the message before keeps it back.
    pub fn refuses(&mut self, vt: &Terminal, now: u64, guarded: bool, line: Option<Sender>) -> Option<ErrorBody> {
        if guarded && self.asks(vt) {
            return Some(control::question_refusal());
        }
        if guarded && self.starts(vt, now) {
            return Some(control::starting_refusal());
        }
        let sender = line?;
        if self.line_in_the_way(vt, sender, now) {
            return Some(if sender == Sender::User {
                control::typing_refusal()
            } else {
                control::held_refusal()
            });
        }
        if sender != Sender::Message {
            return None;
        }
        if self.pending_until(vt).is_some_and(|until| now < until) {
            return Some(control::pending_refusal());
        }
        (self.fate(vt, false) == Some(Fate::Stands)).then(|| control::standing_refusal(&self.sent))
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
            Message::Shown | Message::Left if self.look(vt) == Look::Text => Fate::Stands,
            Message::Left => Fate::Unseen,
            Message::Shown => Fate::Gone,
            Message::Typed => {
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
}

#[cfg(test)]
#[path = "signals_model_tests.rs"]
mod tests;
