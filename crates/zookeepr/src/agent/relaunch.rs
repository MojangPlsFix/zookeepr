//! How a lost shell brings its hand-typed agent back (D41, User decisions 2026-12-19; like herdr-core's
//! `resume/launch.rs`, Apache-2.0, re-derived): the daemon writes a private launch file `{argv, cwd}` and starts the
//! user's shell so its startup files run; the shell runs `zookeepr __resume`, which claims the file once, changes
//! to its cwd and becomes the agent (Windows: runs it and waits); when the agent ends the user is in an ordinary
//! interactive shell with shell integration, and a failed resume prints one line and leaves the shell. The file
//! is named by the terminal's environment (`ZOOKEEPR_RESUME`), so no shell ever quotes its path. Pure: the
//! registry writes the file and spawns the argv, `relaunch_sys` is the helper.

use std::ffi::{OsStr, OsString};

use serde::{Deserialize, Serialize};

use crate::env::shell_integration;
use crate::term::spawn::Os;

/// The terminal variable naming the launch file.
pub const ENV: &str = "ZOOKEEPR_RESUME";
/// The helper's hidden verb.
pub const VERB: &str = "__resume";
/// At most this many arguments.
const MAX_ARGS: usize = 64;

/// A launch file's content.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchFile {
    /// Program first, as the harness table and lookup made it.
    pub argv: Vec<String>,
    pub cwd: String,
}

impl LaunchFile {
    /// Whether the helper may run it: a program, at most [`MAX_ARGS`] arguments, no control character, a cwd.
    pub fn runnable(&self) -> bool {
        let clean = |s: &String| !s.chars().any(char::is_control);
        !self.argv.first().is_none_or(String::is_empty)
            && self.argv.len() <= MAX_ARGS
            && self.argv.iter().all(clean)
            && !self.cwd.is_empty()
            && clean(&self.cwd)
    }
}

/// The command language of the shell a terminal runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shell {
    /// bash, zsh, sh and dash: login and interactive flags with `-c` (`-lic`).
    Posix,
    Fish,
    /// PowerShell 7 and Windows PowerShell.
    Pwsh,
    Cmd,
    /// Any other Unix shell: the helper runs from `/bin/sh -c`, without startup files, then the shell.
    Other,
}

impl Shell {
    /// The shell `program` (its file name, case and `.exe` ignored) on `os`; `None` for an unknown Windows program.
    pub fn of(os: Os, program: &OsStr) -> Option<Shell> {
        let program = program.to_string_lossy();
        let name = program
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let name = name.strip_suffix(".exe").unwrap_or(&name);
        Some(match (os, name) {
            (Os::Unix, "bash" | "zsh" | "sh" | "dash") => Shell::Posix,
            (Os::Unix, "fish") => Shell::Fish,
            (_, "pwsh") | (Os::Windows, "powershell") => Shell::Pwsh,
            (Os::Windows, "cmd") => Shell::Cmd,
            (Os::Unix, _) => Shell::Other,
            (Os::Windows, _) => return None,
        })
    }
}

/// `s` as one POSIX shell word.
fn posix_word(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// `s` as one fish word.
fn fish_word(s: &str) -> String {
    format!("'{}'", s.replace('\\', r"\\").replace('\'', r"\'"))
}

/// `s` as one PowerShell single-quoted string (it also ends at the typographic single quotes).
pub fn pwsh_word(s: &str) -> String {
    let mut quoted = String::from("'");
    for c in s.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
            quoted.push(c);
        }
        quoted.push(c);
    }
    quoted.push('\'');
    quoted
}

/// A variable name every shell takes as one.
fn identifier(name: &str) -> bool {
    name.bytes()
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// How `with` differs from `plain`: the variables it sets (or sets to another value) and the ones it removes.
type Delta = (Vec<(String, String)>, Vec<String>);

fn delta(os: Os, plain: &[(OsString, OsString)], with: &[(OsString, OsString)]) -> Delta {
    let find = |env: &[(OsString, OsString)], key: &str| {
        env.iter()
            .find(|(k, _)| k.to_str().is_some_and(|k| os.is(k, key)))
            .map(|(_, v)| v.clone())
    };
    let set = with
        .iter()
        .filter_map(|(k, v)| Some((k.to_str()?, v)))
        .filter(|(k, v)| identifier(k) && find(plain, k).as_ref() != Some(*v))
        .map(|(k, v)| (k.to_owned(), v.to_string_lossy().into_owned()))
        .collect();
    let unset = plain
        .iter()
        .filter_map(|(k, _)| k.to_str())
        .filter(|k| identifier(k) && find(with, k).is_none())
        .map(str::to_owned)
        .collect();
    (set, unset)
}

/// What a resumed shell runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wrapped {
    pub argv: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
}

/// The facts of a resumed shell's start.
pub struct Start<'a> {
    pub os: Os,
    /// The shell's argv as it would start without a resume, shell integration applied (`argv[0]` the shell).
    pub launch: &'a [OsString],
    /// Whether it is a login shell.
    pub login: bool,
    /// Whether shell integration rewrote it.
    pub integrated: bool,
    /// Its environment before shell integration changed it, and after.
    pub plain_env: Vec<(OsString, OsString)>,
    pub env: Vec<(OsString, OsString)>,
    /// The `zookeepr` that runs the helper (absolute).
    pub helper: &'a str,
    /// The launch file.
    pub file: &'a OsStr,
}

/// The argv and environment that run the helper inside the shell of `start` and then leave that shell, as it
/// would have started, running; `None` when the shell is unknown (Windows) or cannot name the helper (cmd), which
/// then starts without its agent.
///
/// - bash, zsh, sh, dash: `<shell> -lic '"$1" __resume; …; exec "$@"' <shell> <helper> <launch…>` in the shell's
///   integrated environment (zsh's integration hands `ZDOTDIR` back to the user's startup files, and keeps zsh's
///   new-user menu away), whose shell-integration changes the script exports again just before the `exec`: the
///   startup files may have undone them.
/// - fish: the same with `$argv`.
/// - other Unix shells: `/bin/sh -c` without startup files.
/// - PowerShell: `-NoExit` with the helper call after the integration script (or as `-Command`).
/// - cmd: `cmd /K pushd <dir> && <helper> __resume & popd & set ZOOKEEPR_RESUME=`: cmd looks a program up in the
///   current directory (the worktree) before `PATH`, and a quoted program cannot reach it (the command line's
///   quoting escapes inner quotes), so the helper runs from its own dir, which `pushd` takes unquoted. A helper
///   path holding a character cmd would read as syntax (`% & | < > ^ "`) resumes without its agent.
pub fn wrap(start: Start<'_>) -> Option<Wrapped> {
    let shell = start.launch.first()?;
    let kind = Shell::of(start.os, shell)?;
    let resume = (OsString::from(ENV), start.file.to_owned());
    let flags = if start.login { "-lic" } else { "-ic" };
    let (set, unset) = delta(start.os, &start.plain_env, &start.env);
    let wrapped = |argv: Vec<OsString>, mut env: Vec<(OsString, OsString)>| {
        env.retain(|(k, _)| !k.to_str().is_some_and(|k| start.os.is(k, ENV)));
        env.push(resume.clone());
        Some(Wrapped { argv, env })
    };
    match kind {
        Shell::Posix | Shell::Other => {
            let mut script = format!("\"$1\" {VERB}; unset {ENV}; shift; ");
            for name in &unset {
                script.push_str(&format!("unset {name}; "));
            }
            for (name, value) in &set {
                script.push_str(&format!("export {name}={}; ", posix_word(value)));
            }
            script.push_str("exec \"$@\"");
            let mut argv: Vec<OsString> = match kind {
                Shell::Posix => vec![shell.clone(), flags.into(), script.into(), shell.clone()],
                _ => vec!["/bin/sh".into(), "-c".into(), script.into(), "sh".into()],
            };
            argv.push(start.helper.into());
            argv.extend(start.launch.iter().cloned());
            wrapped(argv, start.env)
        }
        Shell::Fish => {
            let mut script = format!("\"$argv[1]\" {VERB}; set -e {ENV}; ");
            for name in &unset {
                script.push_str(&format!("set -e {name}; "));
            }
            for (name, value) in &set {
                script.push_str(&format!("set -gx {name} {}; ", fish_word(value)));
            }
            script.push_str("exec $argv[2..-1]");
            let mut argv = vec![shell.clone(), flags.into(), script.into(), start.helper.into()];
            argv.extend(start.launch.iter().cloned());
            wrapped(argv, start.env)
        }
        Shell::Pwsh => {
            let call = format!(
                "& {} {VERB}; Remove-Item Env:{ENV} -ErrorAction Ignore",
                pwsh_word(start.helper)
            );
            let argv = if start.integrated {
                vec![
                    shell.clone(),
                    "-NoLogo".into(),
                    "-NoExit".into(),
                    "-EncodedCommand".into(),
                    shell_integration::pwsh_command_then(&call).into(),
                ]
            } else {
                let mut argv = start.launch.to_vec();
                argv.extend(["-NoExit".into(), "-Command".into(), call.into()]);
                argv
            };
            wrapped(argv, start.env)
        }
        Shell::Cmd => {
            if start.helper.contains(['%', '&', '|', '<', '>', '^', '"']) {
                return None;
            }
            let (dir, name) = start.helper.rsplit_once(['\\', '/'])?;
            let argv = vec![
                shell.clone(),
                "/K".into(),
                format!("pushd {dir} && {name} {VERB} & popd & set {ENV}=").into(),
            ];
            wrapped(argv, start.env)
        }
    }
}

#[cfg(test)]
#[path = "relaunch_tests.rs"]
mod tests;
