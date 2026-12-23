//! The last lines an updater printed, fit to show: bounded while it runs, without terminal sequences, and without
//! anything that looks like a secret (an npm token in a registry error, a password in a proxy address). Pure.

use std::collections::VecDeque;

use crate::exec::tree::Pipe;

/// Bytes of output kept while the updater runs.
const KEPT: usize = 8 * 1024;
/// Bytes kept of a line, so that a long one leaves room for others.
const LINE: usize = KEPT / 4;
/// Lines shown.
const LINES: usize = 8;
/// Characters shown of a line.
const WIDTH: usize = 200;
/// What stands for a secret.
const HIDDEN: &str = "***";

/// Words in a name (`NPM_TOKEN`, `_authToken`, `Authorization:`) whose value is hidden.
const SECRET_NAMES: [&str; 9] = [
    "token",
    "secret",
    "password",
    "passwd",
    "auth",
    "apikey",
    "api_key",
    "api-key",
    "credential",
];
/// What tokens of the services an updater talks to start with.
const SECRET_STARTS: [&str; 12] = [
    "sk-",
    "npm_",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "AKIA",
    "eyJ",
];
/// A run this long is taken for a key: one of letters and digits only, or one that mixes cases and digits as base64
/// does (`codex-aarch64-unknown-linux-musl` is neither).
const OPAQUE: usize = 32;

/// Whether the value of a setting or variable called `name` is a secret.
pub fn is_secret_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    SECRET_NAMES.iter().any(|word| name.contains(word))
}

/// The end of a program's output, whatever its length.
#[derive(Debug, Default)]
pub struct Tail {
    /// Whole lines, the oldest dropped first.
    kept: VecDeque<u8>,
    /// The unfinished line of each pipe: both are read at once, and a line of one never lands inside the other's.
    open: [Vec<u8>; 2],
}

/// Cuts an unfinished line that is too long. A progress line is drawn over with carriage returns, so its last drawing
/// stays. Of any other the beginning stays until the line ends: a secret stands after its name, and no more is shown.
fn bound(line: &mut Vec<u8>) {
    if line.len() <= LINE {
        return;
    }
    let returned = line.ends_with(b"\r");
    let drawn = &line[..line.len() - usize::from(returned)];
    if let Some(at) = drawn.iter().rposition(|&b| b == b'\r') {
        line.drain(..=at);
    }
    if line.len() > LINE {
        line.truncate(LINE);
        // What comes next is still drawn over it.
        line.extend(returned.then_some(b'\r'));
    }
}

impl Tail {
    pub fn push(&mut self, pipe: Pipe, chunk: &[u8]) {
        for part in chunk.split_inclusive(|&b| b == b'\n') {
            let line = &mut self.open[pipe as usize];
            let text = part.strip_suffix(b"\n");
            line.extend_from_slice(text.unwrap_or(part));
            bound(line);
            if text.is_some() {
                let line = std::mem::take(line);
                self.keep(&line);
            }
        }
    }

    /// Keeps a line that ended.
    fn keep(&mut self, line: &[u8]) {
        let line = if line.len() < LINE {
            line
        } else {
            // It was cut, maybe inside a token, which its last word is then too short to be known for.
            let end = line.trim_ascii_end().iter().rposition(u8::is_ascii_whitespace);
            &line[..end.unwrap_or(0)]
        };
        while self.kept.len() + line.len() >= KEPT {
            let Some(end) = self.kept.iter().position(|&b| b == b'\n') else {
                break;
            };
            self.kept.drain(..=end);
        }
        self.kept.extend(line);
        self.kept.push_back(b'\n');
    }

    /// The last lines that say something, `home` shortened to `~` and every one of `secrets` hidden.
    pub fn lines(&mut self, home: &str, secrets: &[String]) -> Vec<String> {
        for open in std::mem::take(&mut self.open) {
            if !open.is_empty() {
                self.keep(&open);
            }
        }
        let bytes: Vec<u8> = self.kept.iter().copied().collect();
        let plain = plain(&String::from_utf8_lossy(&bytes));
        let mut lines: Vec<String> = plain
            .lines()
            // A progress line is drawn over with carriage returns: what is left of it is its last drawing.
            .filter_map(|line| line.split('\r').map(str::trim).rfind(|part| !part.is_empty()))
            .map(|line| shown(line, home, secrets))
            .collect();
        lines.drain(..lines.len().saturating_sub(LINES));
        lines
    }
}

/// `text` without escape sequences and control characters (line ends and carriage returns stay).
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                // CSI: up to its final byte.
                Some('[') => {
                    chars.by_ref().find(|c| ('\x40'..='\x7e').contains(c));
                }
                // OSC, DCS, APC, PM: up to BEL or ST.
                Some(']' | 'P' | '_' | '^') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\n' | '\r' => out.push(c),
            '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// One line as it is shown.
fn shown(line: &str, home: &str, secrets: &[String]) -> String {
    let mut line = line.to_owned();
    for secret in secrets {
        line = line.replace(secret.as_str(), HIDDEN);
    }
    if home.len() > 1 {
        line = line.replace(home, "~");
    }
    let line = without_secrets(&line);
    if line.chars().count() <= WIDTH {
        return line;
    }
    line.chars().take(WIDTH - 1).chain(['…']).collect()
}

/// `line` with what looks like a secret hidden: everything after a secret's name, the word after `Bearer` or `Basic`,
/// the user and query parts of an address, known token forms and long unbroken keys.
fn without_secrets(line: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut scheme = false;
    for word in line.split(' ') {
        let bare = word
            .trim_matches(|c: char| !c.is_ascii_alphanumeric())
            .to_ascii_lowercase();
        if std::mem::replace(&mut scheme, matches!(bare.as_str(), "bearer" | "basic")) && !word.is_empty() {
            out.push(HIDDEN.to_owned());
            continue;
        }
        let word = address(word);
        // `name=value`, `name: value`: the rest of the line belongs to the name.
        let named = word
            .match_indices(['=', ':'])
            .find(|(at, _)| is_secret_name(&word[..*at]));
        if let Some((at, _)) = named {
            out.push(format!("{}{HIDDEN}", &word[..=at]));
            break;
        }
        out.push(keys(&word));
    }
    out.join(" ")
}

/// An address in `word` without its user part and its query.
fn address(word: &str) -> String {
    let Some(at) = word.find("://") else {
        return word.to_owned();
    };
    let (scheme, rest) = word.split_at(at + 3);
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let rest = match rest[..host_end].rfind('@') {
        Some(user) => format!("{HIDDEN}{}", &rest[user..]),
        None => rest.to_owned(),
    };
    match rest.find('?') {
        Some(query) => format!("{scheme}{}?{HIDDEN}", &rest[..query]),
        None => format!("{scheme}{rest}"),
    }
}

/// `word` with every run of key characters that is a token hidden.
fn keys(word: &str) -> String {
    let in_key = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+');
    let mut out = String::with_capacity(word.len());
    let mut rest = word;
    while !rest.is_empty() {
        let end = rest.find(|c: char| !in_key(c)).unwrap_or(rest.len());
        let (run, tail) = rest.split_at(end);
        out.push_str(if is_key(run) { HIDDEN } else { run });
        let next = tail.chars().next().map_or(0, char::len_utf8);
        out.push_str(&tail[..next]);
        rest = &tail[next..];
    }
    out
}

fn is_key(run: &str) -> bool {
    SECRET_STARTS
        .iter()
        .any(|start| run.len() >= start.len() + 8 && run.starts_with(start))
        || (run.len() >= OPAQUE
            && run.bytes().any(|b| b.is_ascii_digit())
            && (run.bytes().all(|b| b.is_ascii_alphanumeric())
                || (run.bytes().any(|b| b.is_ascii_lowercase()) && run.bytes().any(|b| b.is_ascii_uppercase()))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(output: &str) -> Vec<String> {
        let mut tail = Tail::default();
        tail.push(Pipe::Out, output.as_bytes());
        tail.lines("/home/ada", &["hunter2hunter2".to_owned()])
    }

    #[test]
    fn the_last_lines_are_plain_text() {
        let many: String = (0..20).map(|n| format!("line {n}\n\n")).collect();
        let last = lines(&many);
        assert_eq!(
            (last.len(), last[0].as_str(), last[7].as_str()),
            (8, "line 12", "line 19")
        );
        assert_eq!(
            lines("\x1b[2K\x1b[31mnpm ERR!\x1b[0m\tEACCES\x1b]0;title\x07 x\x1b]8;;u\x1b\\y\x08\n 10%\r 55%\r\n"),
            ["npm ERR! EACCES xy", "55%"]
        );
        assert_eq!(lines("open /home/ada/.npmrc"), ["open ~/.npmrc"]);
        assert_eq!(lines(""), Vec::<String>::new());
        // A home of `/` (a container's root) is no prefix to shorten.
        let mut tail = Tail::default();
        tail.push(Pipe::Out, b"open /etc/npmrc");
        assert_eq!(tail.lines("/", &[]), ["open /etc/npmrc"]);
    }

    #[test]
    fn a_line_of_one_pipe_never_lands_inside_the_others() {
        let mut tail = Tail::default();
        for (pipe, chunk) in [
            (Pipe::Err, "npm ERR! "),
            (Pipe::Out, "Continue?\nfetching "),
            (Pipe::Err, "NPM_TOKEN="),
            (Pipe::Out, "2 of 3"),
            (Pipe::Err, "abc\nend"),
        ] {
            tail.push(pipe, chunk.as_bytes());
        }
        assert_eq!(
            tail.lines("", &[]),
            ["Continue?", "npm ERR! NPM_TOKEN=***", "fetching 2 of 3", "end"]
        );
    }

    #[test]
    fn secrets_never_show() {
        for (line, want) in [
            (
                "//registry.npmjs.org/:_authToken=abc",
                "//registry.npmjs.org/:_authToken=***",
            ),
            ("NPM_TOKEN=abc def", "NPM_TOKEN=***"),
            ("Authorization: Bearer abc.def", "Authorization:***"),
            ("sent bearer abcdef now", "sent bearer *** now"),
            ("proxy http://bob:pw@proxy:3128/x", "proxy http://***@proxy:3128/x"),
            ("GET https://h/x?sig=abc failed", "GET https://h/x?*** failed"),
            ("key npm_abcdefgh123 refused", "key *** refused"),
            ("(sk-ant-REDACTED)", "(***)"),
            ("id 0123456789abcdef0123456789abcdef!", "id ***!"),
            ("cookie Ab3-Ab3_Ab3-Ab3_Ab3-Ab3_Ab3-Ab3_", "cookie ***"),
            ("password hunter2hunter2 wrong", "password *** wrong"),
        ] {
            assert_eq!(lines(line), [want], "{line}");
        }
        for harmless in [
            "npm ERR! code EACCES: permission denied, mkdir '/usr/lib/node_modules/@openai'",
            "Error: https://registry.npmjs.org/@openai/codex/latest returned 503",
            "codex-aarch64-unknown-linux-musl.tar.gz",
            "sk-short",
        ] {
            assert_eq!(lines(harmless), [harmless]);
        }
    }

    /// The value of a secret is hidden by the name before it, so a line that is too long loses its end and never its
    /// beginning, whatever the other pipe prints meanwhile.
    #[test]
    fn a_huge_line_hides_its_secret_until_it_ends() {
        let filler = "x ".repeat(KEPT);
        for (name, before) in [("NPM_TOKEN=", ""), ("NPM_TOKEN=", "a "), ("Authorization: Bearer ", "")] {
            let mut tail = Tail::default();
            for (pipe, chunk) in [
                (Pipe::Err, before),
                (Pipe::Err, name),
                (Pipe::Err, filler.as_str()),
                (Pipe::Out, "fetching\n"),
                (Pipe::Err, "hunter2 hunter3"),
                (Pipe::Out, "done\n"),
                (Pipe::Err, " hunter4\nfailed\n"),
            ] {
                tail.push(pipe, chunk.as_bytes());
            }
            let lines = tail.lines("", &[]);
            assert_eq!((lines[0].as_str(), lines[1].as_str()), ("fetching", "done"));
            assert_eq!((lines.len(), lines[3].as_str()), (4, "failed"));
            assert!(lines[2].contains("***"), "{lines:?}");
            assert!(!lines.concat().contains("hunter"), "{lines:?}");
        }
    }

    #[test]
    fn what_is_kept_is_bounded_and_never_begins_or_ends_inside_a_word() {
        // The cut word has no rest to know it for a token by; the words before it stay.
        let mut tail = Tail::default();
        tail.push(Pipe::Out, format!("refused{}npm_abc", " ".repeat(LINE - 10)).as_bytes());
        assert!(tail.kept.is_empty(), "it waits for its end");
        assert_eq!(tail.open[0].len(), LINE);
        tail.push(Pipe::Out, b"defgh123\n");
        assert_eq!(tail.lines("", &[]), ["refused"]);
        let mut tail = Tail::default();
        tail.push(Pipe::Out, &vec![b'q'; 3 * KEPT]);
        assert_eq!(tail.lines("", &[]), Vec::<String>::new());

        // Later lines drop whole ones; what fits is whole, from its first word.
        for (size, want) in [(KEPT - 6, &["first"][..]), (KEPT - 5, &[])] {
            let mut tail = Tail::default();
            tail.push(Pipe::Out, b"first\n");
            let blank = " ".repeat(LINE / 2 - 1) + "\n";
            let rest = size - 7 * blank.len();
            tail.push(Pipe::Out, blank.repeat(7).as_bytes());
            tail.push(Pipe::Out, format!("{}\n", " ".repeat(rest - 1)).as_bytes());
            assert!(tail.kept.len() <= KEPT);
            assert_eq!(tail.lines("", &[]), want);
        }

        let wide = lines(&"word ".repeat(100));
        assert_eq!(wide[0].chars().count(), WIDTH);
        assert!(wide[0].ends_with('…'));
        assert_eq!(lines(&"x".repeat(WIDTH)), ["x".repeat(WIDTH)]);
    }

    /// A progress line that never ends shows its last drawing, wherever a chunk ends.
    #[test]
    fn a_long_progress_line_shows_its_last_drawing() {
        let drawn: String = (0..KEPT).map(|n| format!("{n} of many\r")).collect();
        for (chunks, want) in [
            (vec![drawn.as_str()], "8191 of many"),
            (vec![&drawn, "\n"], "8191 of many"),
            (vec![&drawn, "do", "ne\r\n"], "done"),
            (vec![&"w ".repeat(KEPT), "\r", "done"], "done"),
        ] {
            let mut tail = Tail::default();
            for chunk in chunks {
                tail.push(Pipe::Out, chunk.as_bytes());
                assert!(tail.open[0].len() <= LINE + 1);
            }
            assert_eq!(tail.lines("", &[]), [want]);
        }
    }
}
