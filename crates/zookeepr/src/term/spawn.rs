//! The spawn plan of a new terminal (M1.T11, D22, D24, PLAN §Terminal environment): which program runs, whether
//! as a login shell, and with which environment. Pure: the caller passes the facts (daemon env, passwd shell,
//! settings, file lookups) and does the IO.
//!
//! - Default shell: on Windows pwsh 7 if found, else Windows PowerShell; on Unix the passwd login shell (never
//!   `$SHELL`). A configured `[shell]` path overrides either. A shell that does not exist is an error
//!   (`spawn_failed`), never a silent fallback.
//! - Environment: the base env minus the stale terminal variables, plus zookeepr's own, with `ZOOKEEPR_BIN_DIR`
//!   first in `PATH`. Nothing here is persisted (D22).

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::{Path, PathBuf};

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::EnvId;

use crate::core::info::BUILD;

pub const TERM: &str = "xterm-256color";
pub const COLORTERM: &str = "truecolor";
pub const TERM_PROGRAM: &str = "zookeepr";

/// The Unix shell when passwd names none.
pub const UNIX_FALLBACK_SHELL: &str = "/bin/sh";
/// PowerShell 7.
pub const PWSH: &str = "pwsh.exe";
/// Windows PowerShell 5.1.
pub const WINDOWS_POWERSHELL: &str = "powershell.exe";

/// Variables zookeepr sets; a base value is replaced. `TERM_PROGRAM` and `TERM_PROGRAM_VERSION` are stripped by
/// prefix (see [`is_stripped`]).
const SET: [&str; 6] = [
    "TERM",
    "COLORTERM",
    "ZOOKEEPR_TERMINAL_ID",
    "ZOOKEEPR_ENV",
    "ZOOKEEPR_SOCKET",
    "ZOOKEEPR_BIN_DIR",
];

/// Which OS's rules apply: shell choice, login flag, `PATH` separator and case of variable names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Unix,
    Windows,
}

impl Os {
    /// The OS this build runs on.
    pub const HOST: Os = if cfg!(windows) { Os::Windows } else { Os::Unix };

    fn path_separator(self) -> &'static str {
        match self {
            Os::Unix => ":",
            Os::Windows => ";",
        }
    }

    /// Whether the variable name `name` is `wanted` (Windows names ignore ASCII case).
    fn is(self, name: &str, wanted: &str) -> bool {
        match self {
            Os::Unix => name == wanted,
            Os::Windows => name.eq_ignore_ascii_case(wanted),
        }
    }

    fn starts_with(self, name: &str, prefix: &str) -> bool {
        name.get(..prefix.len()).is_some_and(|head| self.is(head, prefix))
    }
}

/// File-system facts the shell choice needs.
pub trait Lookup {
    /// Whether `path` names an existing file.
    fn is_file(&self, path: &Path) -> bool;
    /// Where the program file `name` is installed (on `PATH` or in its standard install dir), if anywhere.
    /// Asked on Windows only.
    fn find(&self, name: &str) -> Option<PathBuf>;
}

/// The shell settings and facts.
#[derive(Clone, Copy, Debug)]
pub struct ShellFacts<'a> {
    pub os: Os,
    /// `[shell] unix` / `[shell] windows` set to a path; `None` for `auto`.
    pub configured: Option<&'a Path>,
    /// Field 7 of the user's passwd entry (Unix); `None` when there is none.
    pub passwd_shell: Option<&'a Path>,
}

/// What to run on the new terminal.
#[derive(Clone, Copy, Debug)]
pub enum Program<'a> {
    /// No argv (`terminal.new` without one, a resumed shell): the default or configured shell, as a login shell.
    Shell,
    /// An explicit argv, run as given and never as a login shell.
    Argv(&'a [OsString]),
}

/// The program part of the plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    /// Program and arguments. A Unix login shell gets `-l` (every common shell accepts it); shell integration
    /// (M1.T12) rewrites the argv of the shells it supports from `login`.
    pub argv: Vec<OsString>,
    /// Whether this is a login shell (Unix default or configured shell).
    pub login: bool,
}

/// Why no shell could be chosen; reported as `spawn_failed` with no running record (AC-SHELL-25).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellError {
    /// The configured or passwd shell does not exist.
    Missing(PathBuf),
    /// Windows: neither PowerShell 7 nor Windows PowerShell was found.
    NoPowerShell,
}

impl fmt::Display for ShellError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ShellError::Missing(path) => write!(f, "shell {} does not exist", path.display()),
            ShellError::NoPowerShell => write!(f, "neither {PWSH} nor {WINDOWS_POWERSHELL} was found"),
        }
    }
}

impl std::error::Error for ShellError {}

/// The shell a terminal without argv runs.
pub fn shell(facts: &ShellFacts<'_>, lookup: &dyn Lookup) -> Result<PathBuf, ShellError> {
    let chosen = match (facts.configured, facts.os) {
        (Some(path), _) => path.to_path_buf(),
        (None, Os::Windows) => {
            return lookup
                .find(PWSH)
                .or_else(|| lookup.find(WINDOWS_POWERSHELL))
                .ok_or(ShellError::NoPowerShell);
        }
        (None, Os::Unix) => facts
            .passwd_shell
            .filter(|shell| !shell.as_os_str().is_empty())
            .map_or_else(|| PathBuf::from(UNIX_FALLBACK_SHELL), Path::to_path_buf),
    };
    if lookup.is_file(&chosen) {
        Ok(chosen)
    } else {
        Err(ShellError::Missing(chosen))
    }
}

/// The program part of the plan for `program`.
pub fn launch(program: Program<'_>, facts: &ShellFacts<'_>, lookup: &dyn Lookup) -> Result<Launch, ShellError> {
    match program {
        Program::Argv(argv) => Ok(Launch {
            argv: argv.to_vec(),
            login: false,
        }),
        Program::Shell => {
            let shell = shell(facts, lookup)?.into_os_string();
            let login = facts.os == Os::Unix;
            let argv = if login { vec![shell, "-l".into()] } else { vec![shell] };
            Ok(Launch { argv, login })
        }
    }
}

/// The terminal facts the environment carries.
#[derive(Clone, Copy, Debug)]
pub struct EnvFacts<'a> {
    pub os: Os,
    pub terminal: &'a TerminalId,
    pub env: &'a EnvId,
    /// The daemon's resolved socket.
    pub socket: &'a Path,
    /// The daemon's versioned dir (the `zookeepr` the terminal's CLI calls).
    pub bin_dir: &'a Path,
}

/// Whether `name` is a stale terminal variable that never reaches a terminal: `TERM_PROGRAM*`, `TMUX*`,
/// `WT_SESSION`, `WT_PROFILE_ID`, `VTE_VERSION`, `KITTY_*`, `GHOSTTY_*` (PLAN §Terminal environment).
pub fn is_stripped(os: Os, name: &str) -> bool {
    ["TERM_PROGRAM", "TMUX", "KITTY_", "GHOSTTY_"]
        .iter()
        .any(|prefix| os.starts_with(name, prefix))
        || ["WT_SESSION", "WT_PROFILE_ID", "VTE_VERSION"]
            .iter()
            .any(|wanted| os.is(name, wanted))
}

/// The child's whole environment: `base` (the daemon's env; on Windows the user's freshly built block) without
/// the stripped and the zookeepr-set variables, its `PATH` (first one, original name) with `facts.bin_dir` in
/// front, then zookeepr's variables. Names that are not UTF-8 pass through.
pub fn env(base: impl IntoIterator<Item = (OsString, OsString)>, facts: &EnvFacts<'_>) -> Vec<(OsString, OsString)> {
    let os = facts.os;
    let mut out = Vec::new();
    let mut path = None;
    for (key, value) in base {
        if let Some(name) = key.to_str() {
            if os.is(name, "PATH") {
                path.get_or_insert((key, value));
                continue;
            }
            if is_stripped(os, name) || SET.iter().any(|set| os.is(name, set)) {
                continue;
            }
        }
        out.push((key, value));
    }
    let (path_key, old) = path.unwrap_or_else(|| ("PATH".into(), OsString::new()));
    let mut path = facts.bin_dir.as_os_str().to_owned();
    if !old.is_empty() {
        path.push(os.path_separator());
        path.push(old);
    }
    out.push((path_key, path));
    let env_id = facts.env.to_string();
    let set: [(&str, &OsStr); 8] = [
        ("TERM", TERM.as_ref()),
        ("COLORTERM", COLORTERM.as_ref()),
        ("TERM_PROGRAM", TERM_PROGRAM.as_ref()),
        ("TERM_PROGRAM_VERSION", BUILD.as_ref()),
        ("ZOOKEEPR_TERMINAL_ID", facts.terminal.as_str().as_ref()),
        ("ZOOKEEPR_ENV", env_id.as_ref()),
        ("ZOOKEEPR_SOCKET", facts.socket.as_os_str()),
        ("ZOOKEEPR_BIN_DIR", facts.bin_dir.as_os_str()),
    ];
    out.extend(set.into_iter().map(|(key, value)| (key.into(), value.to_owned())));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Files that exist, and programs found by name.
    struct Files {
        files: &'static [&'static str],
        found: &'static [(&'static str, &'static str)],
    }

    impl Lookup for Files {
        fn is_file(&self, path: &Path) -> bool {
            self.files.iter().any(|file| Path::new(file) == path)
        }

        fn find(&self, name: &str) -> Option<PathBuf> {
            self.found
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, path)| PathBuf::from(path))
        }
    }

    const PWSH7: &str = r"C:\Program Files\PowerShell\7\pwsh.exe";
    const PS51: &str = r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe";
    const CMD: &str = r"C:\Windows\System32\cmd.exe";

    fn windows(configured: Option<&Path>) -> ShellFacts<'_> {
        ShellFacts {
            os: Os::Windows,
            configured,
            passwd_shell: None,
        }
    }

    /// AC-SHELL-23 (unit half).
    #[test]
    fn windows_default_pwsh7_then_windows_powershell() {
        let both = Files {
            files: &[],
            found: &[(PWSH, PWSH7), (WINDOWS_POWERSHELL, PS51)],
        };
        assert_eq!(shell(&windows(None), &both), Ok(PathBuf::from(PWSH7)));
        let ps51 = Files {
            files: &[],
            found: &[(WINDOWS_POWERSHELL, PS51)],
        };
        assert_eq!(shell(&windows(None), &ps51), Ok(PathBuf::from(PS51)));
        let none = Files { files: &[], found: &[] };
        assert_eq!(shell(&windows(None), &none), Err(ShellError::NoPowerShell));
        let cmd = Files {
            files: &[CMD],
            found: &[(PWSH, PWSH7)],
        };
        assert_eq!(shell(&windows(Some(Path::new(CMD))), &cmd), Ok(PathBuf::from(CMD)));
        let launch = launch(Program::Shell, &windows(None), &both).unwrap();
        assert_eq!(launch.argv, [OsString::from(PWSH7)], "no Unix login flag on Windows");
        assert!(!launch.login);
    }

    /// AC-SHELL-24 (unit half): the passwd shell, as a login shell; `$SHELL` is not an input at all.
    #[test]
    fn unix_default_from_passwd_not_env() {
        let files = Files {
            files: &["/usr/bin/zsh", "/bin/sh"],
            found: &[],
        };
        let facts = ShellFacts {
            os: Os::Unix,
            configured: None,
            passwd_shell: Some(Path::new("/usr/bin/zsh")),
        };
        assert_eq!(shell(&facts, &files), Ok(PathBuf::from("/usr/bin/zsh")));
        let launch = launch(Program::Shell, &facts, &files).unwrap();
        assert_eq!(launch.argv, [OsString::from("/usr/bin/zsh"), OsString::from("-l")]);
        assert!(launch.login);
        let configured = ShellFacts {
            configured: Some(Path::new("/bin/sh")),
            ..facts
        };
        assert_eq!(shell(&configured, &files), Ok(PathBuf::from("/bin/sh")));
    }
}
