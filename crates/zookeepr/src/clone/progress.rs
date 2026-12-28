//! What git's progress lines say, and how long it may say nothing (pure). Git draws a line over with a carriage return.

use std::time::Duration;

use zookeepr_proto::clone::CloneStep;

use super::failure::{Why, why};

/// Until the server has answered: it may prepare a big repository without a word, and a sign-in window waits for a person.
pub const QUIET_START: Duration = Duration::from_secs(15 * 60);
/// Once something came.
pub const QUIET: Duration = Duration::from_secs(5 * 60);
/// Between two events about one step.
pub const EVENT_EVERY_MS: u64 = 100;
/// The longest line that is read; git's own are short.
const LINE: usize = 1024;

const STEPS: [(&str, CloneStep); 3] = [
    ("Receiving objects:", CloneStep::Receiving),
    ("Resolving deltas:", CloneStep::Unpacking),
    ("Updating files:", CloneStep::Writing),
];

/// How far git is.
#[derive(Debug, Default)]
pub struct Progress {
    line: Vec<u8>,
    /// The server or git's work said something.
    begun: bool,
    pub step: CloneStep,
    pub percent: Option<u8>,
    /// What it said of a failure.
    pub why: Why,
}

impl Progress {
    /// Takes what git wrote; whether the step or its percentage moved.
    pub fn push(&mut self, chunk: &[u8]) -> bool {
        let before = (self.step, self.percent);
        for &byte in chunk {
            if matches!(byte, b'\r' | b'\n') {
                let line = std::mem::take(&mut self.line);
                self.read(&String::from_utf8_lossy(&line));
            } else if self.line.len() < LINE {
                self.line.push(byte);
            }
        }
        (self.step, self.percent) != before
    }

    fn read(&mut self, line: &str) {
        let line = line.trim();
        self.why = self.why.min(why(line));
        // Said before git connects.
        if line.is_empty() || line.starts_with("Cloning into") || line.starts_with("warning:") {
            return;
        }
        self.begun = true;
        let step = STEPS
            .iter()
            .find_map(|(name, step)| Some((line.strip_prefix(name)?, *step)));
        if let Some((rest, step)) = step {
            self.step = step;
            let percent = rest.split('%').next().and_then(|number| number.trim().parse().ok());
            self.percent = percent.filter(|percent| *percent <= 100);
        }
    }

    /// How long it may stay silent from now on.
    #[must_use]
    pub fn quiet_limit(&self) -> Duration {
        if self.begun { QUIET } else { QUIET_START }
    }
}

/// Whether the window is told now of a clone it heard of at `told_ms`; a new `step` never waits.
#[must_use]
pub fn tells(told_ms: u64, now_ms: u64, new_step: bool) -> bool {
    new_step || now_ms.saturating_sub(told_ms) >= EVENT_EVERY_MS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentages_are_read_from_lines_drawn_over() {
        let mut p = Progress::default();
        assert!(!p.push(b"Cloning into '/home/u/100%'...\n"));
        let minutes = |p: &Progress| p.quiet_limit().as_secs() / 60;
        assert_eq!(minutes(&p), 15, "git has not even connected");
        assert!(!p.push(b"remote: Counting objects:  50% (1/2)\r"));
        assert_eq!((p.step, p.percent), (CloneStep::Connecting, None));
        assert_eq!(minutes(&p), 5);
        assert!(!p.push(b"Receiving obj"), "half a line");
        assert!(p.push(b"ects:   4% (4/100)\rReceiving objects:  45% (45/100), 1.2 MiB | 3 MiB/s\r"));
        assert_eq!((p.step, p.percent), (CloneStep::Receiving, Some(45)));
        assert!(!p.push(b"Receiving objects:  45% (46/100), 1.3 MiB | 3 MiB/s\r"));
        assert!(p.push(b"Receiving objects: 100% (100/100), done.\nResolving deltas:   0% (0/7)\r"));
        assert_eq!((p.step, p.percent), (CloneStep::Unpacking, Some(0)));
        assert!(p.push(b"Updating files:  7% (7/100)\r"));
        assert_eq!((p.step, p.percent), (CloneStep::Writing, Some(7)));
        assert!(p.push(b"Receiving objects: 7, done.\n"), "without a percentage");
        assert_eq!((p.step, p.percent), (CloneStep::Receiving, None));
    }

    #[test]
    fn the_first_reason_stays_among_what_follows_it() {
        let mut p = Progress::default();
        p.push(b"Cloning into 'zoo'...\nReceiving objects: 9% (9/100)\rfatal: write error: No space left on device\n");
        p.push(b"fatal: early EOF\nfatal: fetch-pack: invalid index-pack output\n");
        assert_eq!(p.why, Why::DiskFull);
        assert_eq!(Progress::default().why, Why::Other);
    }

    #[test]
    fn a_line_without_an_end_is_not_kept() {
        let mut p = Progress::default();
        p.push(&vec![b'x'; 10 * LINE]);
        assert_eq!(p.line.len(), LINE);
        assert!(p.push(b"\rReceiving objects: 9% (9/100)\r"));
    }

    #[test]
    fn events_are_few_but_a_new_step_is_told_at_once() {
        assert!(!tells(1_000, 1_099, false));
        assert!(tells(1_000, 1_100, false));
        assert!(tells(1_000, 1_000, true));
    }
}
