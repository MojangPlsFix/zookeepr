//! What `terminal wait` waits for: the end of the command running in a terminal (OSC 133, else the program's
//! end), or a text in the output. Pure.

use zookeepr_proto::terminal::CommandState;

use super::session::Mark;
use crate::pty::Exit;

/// How long a prompt has to stand, with no command starting behind it, until it counts.
pub const SETTLE_MS: u64 = 400;
/// The same behind an Enter that sent text: such a prompt is nearly always the one drawn anew before the command runs,
/// and a loaded machine takes its time with `C`.
pub const SETTLE_SENT_MS: u64 = 3_000;

/// How long after an Enter a shell that has not said yet when a command starts may still show what it suggests.
const START_MS: u64 = 1_000;

/// The commands a terminal's shell marked (DECISIONS "The user's line and a command's end").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Commands {
    /// A prompt takes input: a `B`, or a prompt that stood, since the last command began or ended.
    ready: bool,
    /// One has at some time.
    shown: bool,
    /// Between `C` and the next `D` or prompt.
    running: bool,
    /// Enter was pressed and nothing ended since: whether it sent text.
    submitted: Option<bool>,
    /// When that was.
    submitted_ms: u64,
    /// The shell says when a command starts; cmd does not.
    starts: bool,
    /// A command put text into the line without Enter.
    waiting_text: bool,
    /// When a prompt started that no `C` followed yet: it may be one drawn anew.
    prompted: Option<u64>,
    /// Commands that ended.
    ended: u64,
    /// The exit code of the last one, when the shell said it.
    code: Option<i32>,
    /// A command began and its end was not told.
    told: bool,
}

impl Commands {
    /// The shell of a terminal taken over from an earlier core marks its prompts; `running`: it is not at one.
    pub fn restored(&mut self, running: bool) {
        self.ready = !running;
        self.shown = true;
        self.running = running;
        self.told = running;
    }

    /// Whether a command of the shell's runs.
    pub fn running(&self) -> bool {
        self.running
    }

    /// Text went into the terminal without Enter: the next Enter sends it.
    pub fn text(&mut self) {
        self.waiting_text = true;
    }

    /// Enter went into the terminal at `now`, with `text` in the line: a command may be about to run, though the shell
    /// has not said so yet.
    pub fn submitted(&mut self, now: u64, text: bool) {
        self.settle(now);
        // A prompt drawn before the Enter ends nothing of it.
        self.prompted = None;
        let sent = text || std::mem::take(&mut self.waiting_text);
        self.submitted = Some(sent || self.submitted == Some(true));
        self.submitted_ms = now;
    }

    /// The shell said `mark` at `now`. Returns what clients are told of its command: only what the shell itself said, not what
    /// an Enter or a prompt that stands lets guess.
    pub fn mark(&mut self, mark: Mark, now: u64) -> Option<CommandState> {
        let told = match mark {
            Mark::OutputStart => Some(CommandState::Running),
            Mark::CommandEnd { exit_code } if self.told => Some(CommandState::Ended { code: exit_code }),
            Mark::PromptStart if self.told => Some(CommandState::Ended { code: None }),
            _ => None,
        };
        if let Some(told) = told {
            self.told = told == CommandState::Running;
        }
        self.settle(now);
        match mark {
            // A shell that says no `D`: the prompt behind the command ends it.
            Mark::PromptStart if self.running => self.end(None),
            Mark::PromptStart => self.prompted = Some(now),
            Mark::InputStart => self.takes_input(),
            Mark::OutputStart => {
                self.starts = true;
                self.running = true;
                self.ready = false;
                self.prompted = None;
                self.waiting_text = false;
            }
            Mark::CommandEnd { exit_code } => self.end(exit_code),
        }
        told
    }

    /// What has stood long enough by `now` counts: a prompt with no command behind it takes input, and an Enter
    /// before it ran nothing.
    pub fn settle(&mut self, now: u64) {
        if self.due().is_some_and(|due| now >= due) {
            self.prompted = None;
            self.takes_input();
            if self.submitted.is_some() {
                self.end(None);
                self.ready = true;
            }
        }
    }

    /// When [`Commands::settle`] has something to do next.
    pub fn due(&self) -> Option<u64> {
        let stands = if self.submitted == Some(true) {
            SETTLE_SENT_MS
        } else {
            SETTLE_MS
        };
        self.prompted.map(|at| at.saturating_add(stands))
    }

    fn takes_input(&mut self) {
        self.ready = true;
        self.shown = true;
    }

    fn end(&mut self, code: Option<i32>) {
        self.ready = false;
        self.ended += 1;
        self.code = code;
        self.running = false;
        self.submitted = None;
        self.prompted = None;
    }

    /// Whether a shell's marked prompt takes what is typed.
    pub fn at_prompt(&self) -> bool {
        self.ready && !self.running
    }

    /// Whether what is typed goes to a shell that marks its prompts, now or once its next one is drawn: no program
    /// runs that would read it.
    pub fn shell_reads(&self) -> bool {
        self.shown && !self.running
    }

    /// Until when what was entered at the shell's prompt has not begun to run, as far as is known at `now`; `None` when it
    /// has. A shell that never said when a command starts gets [`START_MS`].
    pub fn entering(&self, now: u64) -> Option<u64> {
        let until = if self.starts {
            self.due().unwrap_or(u64::MAX)
        } else {
            self.submitted_ms.saturating_add(START_MS)
        };
        (self.shell_reads() && self.submitted.is_some() && now < until).then_some(until)
    }

    /// Whether no prompt of the shell took input yet: a wait that began so is over with the first one, when nothing
    /// was entered.
    pub fn starting(&self) -> bool {
        !self.shown
    }

    /// How many commands ended so far.
    pub fn ended(&self) -> u64 {
        self.ended
    }
}

/// Why a wait is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// The command running there ended.
    Command(Option<i32>),
    /// The shell is at its prompt and nothing was entered: the code of the last command.
    Idle(Option<i32>),
    /// The terminal's program ended.
    Exit(Exit),
    /// The text appeared.
    Text,
}

/// Whether a wait for the command is over at once: at a prompt with nothing entered. `None` while one runs or
/// where the shell marks nothing.
pub fn idle(commands: &Commands) -> Option<Over> {
    (commands.at_prompt() && commands.submitted.is_none()).then_some(Over::Idle(commands.code))
}

/// Whether a wait for the command that began when `base` commands had ended is over.
pub fn command_over(commands: &Commands, base: u64, exit: Option<Exit>) -> Option<Over> {
    if commands.ended > base {
        Some(Over::Command(commands.code))
    } else {
        exit.map(Over::Exit)
    }
}

/// Where the output stripper is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Strip {
    #[default]
    Text,
    Escape,
    /// The number of its first parameter.
    Csi(u16),
    /// Only its final byte counts now.
    CsiRest(u16),
    /// OSC, DCS, APC, PM: up to BEL or ST.
    String,
    StringEscape,
}

/// Looks for a text in a program's output as it comes, across chunks, with escape sequences taken out. Cursor
/// moves to the right count as spaces and jumps as new lines, as terminals and the console host write them.
#[derive(Debug)]
pub struct Finder {
    needle: Vec<u8>,
    /// Knuth-Morris-Pratt: the longest proper prefix of the needle that ends each of its prefixes.
    back: Vec<usize>,
    matched: usize,
    strip: Strip,
    found: bool,
    /// The lines of what was sent last that hold the needle: the terminal shows them back, which is not the program
    /// saying it. With any, only the screen is looked at, without them.
    echo: Vec<String>,
    /// The last line of what was sent last: what the screen shows above it is from before.
    after: String,
    /// The place where that was sent is known: what is looked at begins there or below.
    since: bool,
    /// It was not looked for while what was sent had not begun to run: what stands there then the shell may suggest.
    put_off: bool,
}

impl Finder {
    /// `needle` is not empty.
    pub fn new(needle: &str) -> Finder {
        let needle = needle.as_bytes().to_vec();
        let mut back = vec![0; needle.len()];
        let mut len = 0;
        for at in 1..needle.len() {
            while len > 0 && needle[at] != needle[len] {
                len = back[len - 1];
            }
            len += usize::from(needle[at] == needle[len]);
            back[at] = len;
        }
        Finder {
            needle,
            back,
            matched: 0,
            strip: Strip::Text,
            found: false,
            echo: Vec::new(),
            after: String::new(),
            since: false,
            put_off: false,
        }
    }

    /// `sent` was typed into the terminal before this wait: where it shows, its text does not count. `since`: what is
    /// looked at begins with the row it was typed in, or below.
    pub fn typed(&mut self, sent: &str, since: bool) {
        self.since = since;
        let holding = sent.lines().map(str::trim_end).filter(|line| self.contains(line));
        self.echo = holding.map(str::to_owned).collect();
        let last = sent.lines().map(str::trim_end).rfind(|line| !line.trim().is_empty());
        self.after = last.unwrap_or_default().to_owned();
    }

    fn contains(&self, text: &str) -> bool {
        text.as_bytes()
            .windows(self.needle.len())
            .any(|part| part == self.needle)
    }

    /// Whether `text`, plain screen text (wrapped rows joined), holds the needle. `sent`: what was sent stands in it.
    pub fn in_text(&self, text: &str, sent: bool) -> bool {
        let mut left = std::borrow::Cow::Borrowed(match (self.since, sent) {
            (false, _) => below(text, &self.after, &self.needle),
            (true, true) => behind_prompt(text, &self.after),
            (true, false) => text,
        });
        for line in &self.echo {
            // A line that is only the text waited for is shown back once; the program may say it again.
            left = if line.as_bytes() != self.needle {
                left.replace(line.as_str(), "\n").into()
            } else if sent {
                left.replacen(line.as_str(), "\n", 1).into()
            } else {
                left
            };
        }
        self.contains(&left)
    }

    /// The text was found, in the output or on the screen.
    pub fn found(&self) -> bool {
        self.found
    }

    /// What was sent has not begun to run.
    pub fn put_off(&mut self) {
        self.put_off = true;
    }

    /// Whether all of what stands there is still to be looked at.
    pub fn is_put_off(&self) -> bool {
        self.put_off
    }

    /// The screen shows `text` ([`Finder::in_text`]).
    pub fn look(&mut self, (text, sent): &(String, bool)) {
        self.put_off = false;
        self.found |= self.in_text(text, *sent);
    }

    pub fn output(&mut self, bytes: &[u8]) {
        // The stream cannot tell the echo from the answer.
        if !self.echo.is_empty() {
            return;
        }
        for &byte in bytes {
            if self.found {
                return;
            }
            self.strip = match self.strip {
                Strip::Text => match byte {
                    0x1b => Strip::Escape,
                    b'\r' => Strip::Text,
                    _ => {
                        self.plain(byte);
                        Strip::Text
                    }
                },
                Strip::Escape => match byte {
                    b'[' => Strip::Csi(0),
                    b']' | b'P' | b'_' | b'^' => Strip::String,
                    // An intermediate, as of a character set designation: its final byte follows.
                    0x20..=0x2f => Strip::Escape,
                    _ => Strip::Text,
                },
                Strip::Csi(n) | Strip::CsiRest(n) => match byte {
                    b'0'..=b'9' if matches!(self.strip, Strip::Csi(_)) => {
                        Strip::Csi(n.saturating_mul(10).saturating_add(u16::from(byte - b'0')))
                    }
                    0x40..=0x7e => {
                        self.csi(byte, n);
                        Strip::Text
                    }
                    _ => Strip::CsiRest(n),
                },
                Strip::String => match byte {
                    0x07 => Strip::Text,
                    0x1b => Strip::StringEscape,
                    _ => Strip::String,
                },
                Strip::StringEscape if byte == b'\\' => Strip::Text,
                Strip::StringEscape => Strip::String,
            };
        }
    }

    fn csi(&mut self, last: u8, n: u16) {
        match last {
            b'C' => (0..n.clamp(1, 500)).for_each(|_| self.plain(b' ')),
            b'H' | b'f' | b'E' | b'B' => self.plain(b'\n'),
            _ => {}
        }
    }

    fn plain(&mut self, byte: u8) {
        if self.found {
            return;
        }
        while self.matched > 0 && self.needle[self.matched] != byte {
            self.matched = self.back[self.matched - 1];
        }
        self.matched += usize::from(self.needle[self.matched] == byte);
        self.found = self.matched == self.needle.len();
    }
}

/// `text` from the last place on where the line `sent` stands as it was entered, with nothing but punctuation behind
/// it in its row; all of `text` where it does not (scrolled away, or the program redrew it), and where `sent` is the
/// `needle` itself, which the program may repeat.
fn below<'a>(text: &'a str, sent: &str, needle: &[u8]) -> &'a str {
    if sent.is_empty() || sent.as_bytes() == needle {
        return text;
    }
    let entered = |&(at, _): &(usize, &str)| {
        // Not the end of a longer word.
        if text[..at].chars().next_back().is_some_and(char::is_alphanumeric) {
            return false;
        }
        let rest = text[at + sent.len()..].split('\n').next().unwrap_or_default();
        !rest.chars().any(char::is_alphanumeric)
    };
    // From the line's start, so that what holds the needle is still left out below.
    text.rmatch_indices(sent)
        .find(entered)
        .map_or(text, |(at, _)| &text[at..])
}

/// `text`, which begins with the row `sent` was typed in, without the prompt before it.
fn behind_prompt<'a>(text: &'a str, sent: &str) -> &'a str {
    /// The most rows of a prompt.
    const PROMPT: usize = 4;
    let first: usize = text.split_inclusive('\n').take(PROMPT).map(str::len).sum();
    text[..first].find(sent).map_or(text, |at| &text[at..])
}

#[cfg(test)]
#[path = "waiting_tests.rs"]
mod tests;
