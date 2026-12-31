//! A command the user started in a shell, for the notice of its end (AC-NOTIF-23): what of it may be told, and when. The
//! marks it follows are those of [`super::waiting::Commands`].

use zookeepr_vt::Terminal;

use crate::agent::options::looks_secret;

/// How long a command runs at least for its end to be worth a notice (`limits.command_notice_s`).
pub const LONG_MS: u64 = 30_000;
/// The most characters read of what was typed.
const READ: usize = 400;
/// The most characters told of it.
const TOLD: usize = 80;
/// The exit codes of what the user stopped with Ctrl+C: in a shell, and of a Windows program (`STATUS_CONTROL_C_EXIT`).
const STOPPED: [i32; 2] = [130, -1_073_741_510];

/// A command that runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runs {
    since: u64,
    /// `None` until the screen was looked at.
    command: Option<Option<String>>,
    /// The shell said the command itself.
    said: bool,
}

/// One that ran for long and ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ran {
    pub command: Option<String>,
    pub ms: u64,
    pub code: Option<i32>,
}

impl Runs {
    pub fn since(now: u64) -> Runs {
        Runs {
            since: now,
            command: None,
            said: false,
        }
    }

    /// The shell says which command it runs. That counts before what the screen shows, where a prompt may be drawn anew or
    /// stand on the right.
    pub fn says(&mut self, line: &str) {
        if !self.said {
            self.command = Some(told(line));
            self.said = true;
        }
    }

    /// Reads what was typed from `vt`, once: right after the command began it still stands above what that prints.
    pub fn look(&mut self, vt: &Terminal) {
        self.command
            .get_or_insert_with(|| vt.typed_line(READ).ok().flatten().and_then(|line| told(&line)));
    }

    pub fn began(&self) -> u64 {
        self.since
    }

    /// The command, when it is known.
    pub fn command(&self) -> Option<&str> {
        self.command.as_ref()?.as_deref()
    }

    /// It ended with `code` at `now`: what is to tell of it.
    pub fn ended(self, code: Option<i32>, now: u64) -> Option<Ran> {
        let ms = now.saturating_sub(self.since);
        let tells = ms >= LONG_MS && !code.is_some_and(|code| STOPPED.contains(&code));
        tells.then(|| Ran {
            command: self.command.flatten(),
            ms,
            code,
        })
    }
}

impl Ran {
    /// The name of the program it started.
    pub fn program(&self) -> Option<&str> {
        let first = self.command.as_deref()?.split(' ').next()?;
        first.trim_matches(['"', '\'']).rsplit(['/', '\\']).next()
    }
}

/// `line` as a notice shows it: without the variables set in front of the command, which are often keys, a word that reads
/// like one as `…`, and cut.
fn told(line: &str) -> Option<String> {
    let mut rest = line.trim();
    while let Some(after) = assignment(rest) {
        rest = after.trim_start();
    }
    let words = rest
        .split_whitespace()
        .map(|word| if looks_secret(word) { "…" } else { word });
    let mut text = words.collect::<Vec<_>>().join(" ");
    if text.chars().count() > TOLD {
        text = text.chars().take(TOLD - 1).collect();
        text.truncate(text.trim_end().len());
        text.push('…');
    }
    (!text.is_empty()).then_some(text)
}

/// What stands behind the `NAME=value` that `text` begins with.
fn assignment(text: &str) -> Option<&str> {
    let (name, value) = text.split_once('=')?;
    let named = !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if !named {
        return None;
    }
    let mut quote = None;
    let mut escaped = false;
    let end = value.find(|c: char| {
        match quote {
            _ if std::mem::take(&mut escaped) => {}
            _ if c == '\\' && quote != Some('\'') => escaped = true,
            Some(open) if c == open => quote = None,
            Some(_) => {}
            None if matches!(c, '"' | '\'') => quote = Some(c),
            None => return c.is_whitespace(),
        }
        false
    });
    Some(end.map_or("", |end| &value[end..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notice_shows_the_command_without_its_secrets() {
        for (typed, shows) in [
            ("npm run build", Some("npm run build")),
            ("  cargo   test \n --all ", Some("cargo test --all")),
            ("TOKEN=abc A_1='x y' B=\"a \\\" b\" make all", Some("make all")),
            ("curl -H sk-ant-api03-AbCdEf https://x", Some("curl -H … https://x")),
            ("A=b", None),
            ("A='open and never closed", None),
            ("", None),
            ("./x=1 y", Some("./x=1 y")),
            ("1A=2 y", Some("1A=2 y")),
        ] {
            assert_eq!(told(typed).as_deref(), shows, "{typed}");
        }
        let long = format!("echo {}", "wörd ".repeat(30));
        let cut = told(&long).expect("text");
        assert!(cut.chars().count() <= TOLD && cut.ends_with("wörd…"), "{cut}");
    }

    #[test]
    fn only_a_long_command_that_the_user_did_not_stop_tells_its_end() {
        let ended = |ms, code| Runs::since(1_000).ended(code, 1_000 + ms);
        let ran = |code| Ran {
            command: None,
            ms: LONG_MS,
            code,
        };
        for code in [None, Some(0), Some(101)] {
            assert_eq!(ended(LONG_MS, code), Some(ran(code)));
            assert_eq!(ended(LONG_MS - 1, code), None);
        }
        for stopped in [130, -1_073_741_510] {
            assert_eq!(ended(LONG_MS * 9, Some(stopped)), None);
        }
        // A clock set back.
        assert_eq!(Runs::since(9_000_000).ended(None, 0), None);
    }

    #[test]
    fn its_program_is_the_name_alone() {
        for (command, program) in [
            ("claude --resume", "claude"),
            ("/u/bin/codex", "codex"),
            ("'C:\\n\\pi.exe' x", "pi.exe"),
        ] {
            let command = Some(command.to_owned());
            let ran = Ran {
                command,
                ms: 0,
                code: None,
            };
            assert_eq!(ran.program(), Some(program));
        }
    }
}
