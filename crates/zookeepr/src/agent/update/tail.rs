//! The last lines an updater printed, fit to show: bounded while it runs, without terminal sequences, and without
//! anything that looks like a secret (an npm token in a registry error, a password in a proxy address). Pure.

use std::collections::VecDeque;

use crate::exec::tree::Pipe;

/// Bytes of output kept while the updater runs.
const KEPT: usize = 8 * 1024;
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
    kept: VecDeque<u8>,
    dropped: bool,
    /// The unfinished line of each pipe: both are read at once, and a line of one never lands inside the other's.
    open: [Vec<u8>; 2],
}

impl Tail {
    pub fn push(&mut self, pipe: Pipe, chunk: &[u8]) {
        let open = &mut self.open[pipe as usize];
        open.extend_from_slice(chunk);
        let whole = match open.iter().rposition(|&b| b == b'\n') {
            // A line without an end is not held forever.
            _ if open.len() > KEPT => open.len(),
            Some(end) => end + 1,
            None => return,
        };
        let rest = open.split_off(whole);
        let lines = std::mem::replace(open, rest);
        self.keep(&lines);
    }

    fn keep(&mut self, chunk: &[u8]) {
        let chunk = if chunk.len() > KEPT {
            self.dropped = true;
            &chunk[chunk.len() - KEPT..]
        } else {
            chunk
        };
        let over = (self.kept.len() + chunk.len()).saturating_sub(KEPT);
        self.dropped |= over > 0;
        self.kept.drain(..over);
        self.kept.extend(chunk);
    }

    /// The last lines that say something, `home` shortened to `~` and every one of `secrets` hidden.
    pub fn lines(&mut self, home: &str, secrets: &[String]) -> Vec<String> {
        for mut open in std::mem::take(&mut self.open) {
            if !open.is_empty() {
                open.push(b'\n');
                self.keep(&open);
            }
        }
        let bytes: Vec<u8> = self.kept.iter().copied().collect();
        let text = String::from_utf8_lossy(&bytes);
        // What was cut off may have begun a token: its rest, up to the next space, is not shown.
        let text = if self.dropped {
            text.find(char::is_whitespace).map_or("", |at| &text[at..])
        } else {
            &text
        };
        let plain = plain(text);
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

    #[test]
    fn a_huge_line_is_cut_and_its_torn_start_never_shows() {
        let mut tail = Tail::default();
        // A token torn by the bound: its rest has no prefix to know it by.
        tail.push(Pipe::Out, b"npm_");
        tail.push(Pipe::Out, &vec![b'q'; KEPT - 10]);
        tail.push(Pipe::Out, b" then failed\n");
        assert_eq!(tail.lines("", &[]), ["then failed"]);
        assert!(tail.kept.len() <= KEPT);

        let mut tail = Tail::default();
        tail.push(Pipe::Out, &vec![b'q'; 3 * KEPT]);
        assert_eq!(tail.kept.len(), 8192);
        assert_eq!(tail.lines("", &[]), Vec::<String>::new());

        // So is one torn by later lines; a line that just fits waits for its end.
        let mut tail = Tail::default();
        tail.push(Pipe::Out, b"npm_abcdefgh123 refused\n");
        tail.push(Pipe::Out, format!("{}\n", " ".repeat(KEPT - 21)).as_bytes());
        assert_eq!(tail.lines("", &[]), ["refused"]);
        let mut tail = Tail::default();
        tail.push(Pipe::Out, &vec![b'q'; KEPT]);
        assert!(tail.kept.is_empty());
        tail.push(Pipe::Out, b"q");
        assert_eq!(tail.kept.len(), KEPT);

        // What fits is whole, from its first word.
        let mut tail = Tail::default();
        tail.push(Pipe::Out, format!("first\n{}\n", " ".repeat(KEPT - 7)).as_bytes());
        assert_eq!(tail.lines("", &[]), ["first"]);

        let wide = lines(&"word ".repeat(100));
        assert_eq!(wide[0].chars().count(), WIDTH);
        assert!(wide[0].ends_with('…'));
        assert_eq!(lines(&"x".repeat(WIDTH)), ["x".repeat(WIDTH)]);
    }
}
