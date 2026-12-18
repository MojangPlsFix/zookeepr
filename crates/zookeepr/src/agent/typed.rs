//! A harness agent the user typed into a shell tab (D41, PLAN §Persistence and auto-resume): which session it runs,
//! read from the harness's own per-process record ([`super::harness::SessionSource`]), what the terminal's record
//! keeps of it, and the resume line its shell runs when the lost terminal comes back. Best effort: a missing or
//! unreadable record, an unknown format or a session id that is not a canonical UUID leaves a plain shell. Pure:
//! the terminal registry reads the files and types the line.

use serde::Deserialize;
use zookeepr_proto::model::TypedAgent;

use super::harness::Harness;
use crate::env::shell_integration::Kind;
use crate::resume::plan::is_uuid;
use crate::term::spawn::Os;

/// The fields of Claude Code's `<config dir>/sessions/<pid>.json` that are read.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PidFile {
    pid: u32,
    session_id: String,
    /// The process start Claude recorded (Linux: clock ticks after boot, `/proc/<pid>/stat` field 22).
    #[serde(default)]
    proc_start: Option<String>,
}

/// The session id in the per-process file `text` of process `pid`, which started at `start` (when the daemon can
/// tell): `None` unless the file is that process's (same pid and, when both are known, same start: a file left by
/// an earlier process with a reused pid is not) and its id is a canonical UUID.
pub fn pid_file_session(text: &str, pid: u32, start: Option<u64>) -> Option<String> {
    let file: PidFile = serde_json::from_str(text).ok()?;
    let recorded = file.proc_start.and_then(|s| s.parse::<u64>().ok());
    let same_start = match (recorded, start) {
        (Some(recorded), Some(start)) => recorded == start,
        _ => true,
    };
    (file.pid == pid && same_start && is_uuid(&file.session_id)).then_some(file.session_id)
}

/// What a shell tab's record keeps after a report or prompt, given the one it holds (`current`), the hand-typed
/// harness the tab shows now (`None` once the agent ended) and the session just read for it (`None` when none
/// could be read): a read session is kept with its harness; a failed read keeps the session the same harness
/// reported before; an ended agent, or another harness, keeps nothing.
pub fn after(current: Option<&TypedAgent>, harness: Option<Harness>, read: Option<String>) -> Option<TypedAgent> {
    let harness = harness?;
    match read {
        Some(session_id) => Some(TypedAgent {
            harness: harness.key().to_owned(),
            session_id,
        }),
        None => current.filter(|typed| typed.harness == harness.key()).cloned(),
    }
}

/// The command language of a shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Syntax {
    /// bash, zsh, sh and every other Unix shell.
    Posix,
    Fish,
    /// PowerShell 7 and Windows PowerShell.
    Pwsh,
    Cmd,
}

impl Syntax {
    /// The language of a shell of integration kind `kind` (`None`: a shell without one) on `os`: an unknown shell
    /// is taken for a POSIX one on Unix and for PowerShell, the default, on Windows.
    pub fn of(kind: Option<Kind>, os: Os) -> Syntax {
        match (kind, os) {
            (Some(Kind::Bash | Kind::Zsh), _) | (None, Os::Unix) => Syntax::Posix,
            (Some(Kind::Fish), _) => Syntax::Fish,
            (Some(Kind::Pwsh), _) | (None, Os::Windows) => Syntax::Pwsh,
            (Some(Kind::Cmd), _) => Syntax::Cmd,
        }
    }
}

/// Characters a POSIX or fish word may hold unquoted.
fn plain(arg: &str) -> bool {
    !arg.is_empty()
        && arg.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/' | b':' | b'=' | b'@' | b'+' | b',')
        })
}

/// `argv` as one command line in `syntax`, each argument quoted so the shell passes it unchanged (no expansion,
/// no word splitting); PowerShell runs it with the call operator.
pub fn line(syntax: Syntax, argv: &[String]) -> String {
    let words: Vec<String> = argv
        .iter()
        .map(|arg| match syntax {
            Syntax::Posix if plain(arg) => arg.clone(),
            Syntax::Posix => format!("'{}'", arg.replace('\'', r"'\''")),
            Syntax::Fish if plain(arg) => arg.clone(),
            Syntax::Fish => format!("'{}'", arg.replace('\\', r"\\").replace('\'', r"\'")),
            // PowerShell also closes a single-quoted string at the typographic single quotes.
            Syntax::Pwsh => {
                let mut quoted = String::from("'");
                for c in arg.chars() {
                    if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
                        quoted.push(c);
                    }
                    quoted.push(c);
                }
                quoted.push('\'');
                quoted
            }
            Syntax::Cmd => format!("\"{arg}\""),
        })
        .collect();
    let line = words.join(" ");
    match syntax {
        Syntax::Pwsh => format!("& {line}"),
        Syntax::Posix | Syntax::Fish | Syntax::Cmd => line,
    }
}

#[cfg(test)]
#[path = "typed_tests.rs"]
mod tests;
