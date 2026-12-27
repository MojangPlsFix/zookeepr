//! The lines of a log around a kept error, cleaned like the error itself. Pure.

use zookeepr_proto::errors::Scrub;

use crate::usage::time::parse_iso_ms;

/// Records shown before and after the error's own.
const BEFORE: usize = 8;
const AFTER: usize = 3;
/// The lines of a crash's backtrace that are shown.
const BACKTRACE: usize = 30;
/// How far the log's time of an event may be from the kept one: they are read one after the other.
const NEAR_MS: u64 = 1000;
/// The longest shown line, in characters.
const MAX_LINE: usize = 400;

/// One record of a log and the lines that go on from it.
pub(super) struct Record<'a> {
    pub(super) at_ms: Option<u64>,
    pub(super) line: &'a str,
    more: Vec<&'a str>,
}

impl Record<'_> {
    fn word(&self, n: usize) -> Option<&str> {
        self.line.split_whitespace().nth(n)
    }

    pub(super) fn is_error(&self) -> bool {
        self.word(1) == Some("ERROR")
    }

    /// Whether the panic hook wrote it: only then are the lines that go on from it zookeepr's own.
    fn is_panic(&self) -> bool {
        self.line.contains(" panic: panicked: ")
    }
}

pub(super) fn records(log: &str) -> Vec<Record<'_>> {
    let mut records: Vec<Record<'_>> = Vec::new();
    for line in log.lines() {
        let at = line.split_whitespace().next().filter(|stamp| stamp.ends_with('Z'));
        let at = at.and_then(parse_iso_ms).and_then(|ms| u64::try_from(ms).ok());
        match (at, records.last_mut()) {
            (None, Some(last)) => last.more.push(line),
            _ => records.push(Record {
                at_ms: at,
                line,
                more: Vec::new(),
            }),
        }
    }
    records
}

/// The lines of `log` around the error of `at_ms`; none when the log does not reach back to it. One that was judged an
/// error only later (a lost PTY holder) is a warning there.
pub fn around(log: &str, at_ms: u64, scrub: &Scrub) -> Vec<String> {
    let records = records(log);
    let nearest = |level: &str| {
        records
            .iter()
            .enumerate()
            .filter(|(_, record)| record.word(1) == Some(level))
            .filter_map(|(i, record)| record.at_ms.map(|at| (at.abs_diff(at_ms), i)))
            .filter(|&(off, _)| off <= NEAR_MS)
            .min()
    };
    let Some((_, i)) = nearest("ERROR").or_else(|| nearest("WARN")) else {
        return Vec::new();
    };
    let shown = |line: &str| {
        let line = scrub.log_line(line);
        match line.char_indices().nth(MAX_LINE) {
            Some((end, _)) => format!("{}…", &line[..end]),
            None => line,
        }
    };
    let mut lines = Vec::new();
    for record in &records[i.saturating_sub(BEFORE)..records.len().min(i + AFTER + 1)] {
        lines.push(shown(record.line));
        if record.is_panic() {
            lines.extend(record.more.iter().take(BACKTRACE).map(|line| shown(line)));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: u64 = 1_738_324_800_000;

    /// A log line `s` seconds after noon.
    fn line(s: u64, level: &str, text: &str) -> String {
        format!("2025-01-31T12:00:{s:02}.000000Z {level:>5} main zookeepr::x: {text}\n")
    }

    fn at(s: u64) -> u64 {
        START + s * 1000
    }

    fn texts(lines: &[String]) -> Vec<&str> {
        lines.iter().map(|line| line.rsplit(": ").next().unwrap()).collect()
    }

    /// AC-ERR-03: the lines around the error, in order, and not the whole log.
    #[test]
    fn the_records_around_the_error_are_shown() {
        let mut log: String = (0..20).map(|s| line(s, "INFO", &format!("n{s}"))).collect();
        log += &line(20, "ERROR", "failed");
        log.extend((21..30).map(|s| line(s, "INFO", &format!("n{s}"))));
        let lines = around(&log, at(20) + 900, &Scrub::default());
        assert_eq!(
            texts(&lines),
            [
                "n12", "n13", "n14", "n15", "n16", "n17", "n18", "n19", "failed", "n21", "n22", "n23"
            ]
        );
        assert_eq!(around(&log, at(20) + 1000, &Scrub::default()).len(), 12);
        assert!(around(&log, at(20) + 1001, &Scrub::default()).is_empty());
        assert!(around(&log, at(5), &Scrub::default()).is_empty(), "no error then");
        // At the log's ends there are fewer.
        let ends = line(1, "ERROR", "a") + &line(3, "INFO", "ERROR") + &line(3, "ERROR", "b");
        assert_eq!(texts(&around(&ends, at(3), &Scrub::default())), ["a", "ERROR", "b"]);
        assert!(around("", at(3), &Scrub::default()).is_empty());
        // Judged an error later: its line is a warning. An error as near is meant first.
        let late = line(1, "INFO", "a") + &line(3, "WARN", "lost") + &line(9, "WARN", "judged");
        assert_eq!(texts(&around(&late, at(3), &Scrub::default())), ["a", "lost", "judged"]);
        assert!(around(&late, at(1), &Scrub::default()).is_empty(), "no warning then");
        let both =
            (0..9).map(|_| line(1, "INFO", "a")).collect::<String>() + &line(3, "WARN", "w") + &line(4, "ERROR", "e");
        assert_eq!(
            texts(&around(&both, at(3), &Scrub::default())).len(),
            9,
            "8 before the error"
        );
    }

    /// AC-ERR-04: what git or a program wrote over several lines is not shown; a crash's own backtrace is.
    #[test]
    fn only_a_crash_goes_on_over_more_lines() {
        let log = String::from("torn line\n")
            + &line(1, "ERROR", "request failed detail=error on")
            + "acme-secret\n  and more\n"
            + "2025-01-31T12:00:02.000000Z ERROR main panic: panicked: oh at=1\n   0: zookeepr::main\n"
            + &"   1: at /srv/acme/x.rs\n".repeat(40);
        let lines = around(&log, at(2), &Scrub::default());
        assert_eq!(lines[0], "torn line");
        assert!(lines[1].ends_with("request failed detail=…"), "{}", lines[1]);
        assert!(lines[2].ends_with("panicked: oh at=1"), "{}", lines[2]);
        assert_eq!(lines[3], "0: zookeepr::main");
        assert_eq!(lines[4], "1: at <path>");
        assert_eq!(lines.len(), 3 + BACKTRACE);
    }

    #[test]
    fn a_long_line_is_cut() {
        let scrub = Scrub::default();
        let log = line(1, "ERROR", &"é ".repeat(MAX_LINE));
        let shown = &around(&log, at(1), &scrub)[0];
        assert_eq!(shown.chars().count(), MAX_LINE + 1);
        assert!(shown.ends_with('…'));
        let head = line(1, "ERROR", "").trim_end().chars().count() + 1;
        let log = line(1, "ERROR", &"é".repeat(MAX_LINE - head));
        assert_eq!(around(&log, at(1), &scrub)[0].chars().count(), MAX_LINE);
    }
}
