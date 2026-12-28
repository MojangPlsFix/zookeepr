//! The prompt marks (OSC 133) that an agent writes around the messages of its own transcript, each time it draws them:
//! they are no shell's, so they end neither the user's line nor the command that the agent is, nor the agent. Pure.

use super::session::Mark;

/// Which marks a harness writes around a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zones {
    /// `A`, `B`, `C`.
    Open,
    /// `A`, `B`, `C`, `D`, the last two behind each other.
    Closed,
}

/// Where the agent is in a zone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Place {
    #[default]
    Outside,
    Prompt,
    Input,
    Output,
}

/// Tells an agent's own marks from those of the shell it runs in, which says `D` before its next prompt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OwnMarks {
    /// The shell said that it started the agent, so it will say `D`. It says neither of one it resumes while it starts.
    command: bool,
    place: Place,
    /// The agent ended.
    ended: bool,
}

impl OwnMarks {
    /// For a terminal taken over from an earlier core, which knew how its agent was started.
    pub fn adopted() -> OwnMarks {
        OwnMarks {
            command: true,
            ..OwnMarks::default()
        }
    }

    /// Whether `mark` is the shell's while an agent runs in it that writes `zones`.
    pub fn is_shells(&mut self, mark: Mark, zones: Option<Zones>) -> bool {
        let Some(zones) = zones else {
            *self = OwnMarks {
                command: mark == Mark::OutputStart,
                ..OwnMarks::default()
            };
            return true;
        };
        let before = std::mem::take(&mut self.place);
        match mark {
            Mark::PromptStart => self.place = Place::Prompt,
            Mark::InputStart => self.place = Place::Input,
            Mark::OutputStart => self.place = Place::Output,
            Mark::CommandEnd { .. } => self.ended |= !(before == Place::Output && zones == Zones::Closed),
        }
        self.ended
    }

    /// A piece of output is over. Whether a prompt stands at its end that is the shell's though it said no `D`: an agent
    /// writes a message with all its marks at once.
    pub fn prompt_stands(&mut self) -> bool {
        let stands = !self.command && !self.ended && self.place == Place::Input;
        self.ended |= stands;
        stands
    }
}

#[cfg(test)]
#[path = "own_marks_tests.rs"]
mod tests;
