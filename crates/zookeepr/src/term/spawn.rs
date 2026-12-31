//! The spawn plan of a new terminal (M1.T11, D22, D24, PLAN §Terminal environment): which program runs, whether
//! as a login shell, and with which environment. Pure: the caller passes the facts (daemon env, passwd shell,
//! settings, file lookups) and does the IO.
//!
//! - Default shell: on Windows pwsh 7 if found, else Windows PowerShell; on Unix the passwd login shell (never
//!   `$SHELL`). A configured `[shell]` path overrides either. A shell that does not exist is an error
//!   (`spawn_failed`), never a silent fallback.
//! - Environment: the base env minus the stale terminal variables, plus zookeepr's own, with `ZOOKEEPR_BIN_DIR`
//!   (`<state>/terminal-bin`, [`crate::serving`]) first in `PATH`. Nothing here is persisted (D22).

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::{Path, PathBuf};

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::EnvId;
use zookeepr_proto::variables::{Named, Place, Variables};

use crate::agent::harness::{folder_var, folders};
use crate::core::info::VERSION;
use crate::env::shell_integration;
use crate::pty::win_plan;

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

/// omp and Pi go by the names of the terminals they know to show pictures, not by asking: this tells them that this one
/// does, omp also in the way that stays with the text. A value the user has set stands (DECISIONS,
/// "Pictures in the terminals").
const PICTURES: [(&str, &str); 3] = [
    ("PI_FORCE_IMAGE_PROTOCOL", "kitty"),
    ("PI_KITTY_PLACEHOLDERS", "1"),
    ("PI_IMAGE_PROTOCOL", "kitty"),
];

/// omp would tell the Linux desktop of its turns itself, beside zookeepr and whatever the user chose there. His own value
/// stands.
const NOTICES: (&str, &str) = ("PI_NO_DESKTOP_NOTIFY", "1");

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
    pub(crate) fn is(self, name: &str, wanted: &str) -> bool {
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

/// [`launch`] with shell integration (M1.T12): when `shell_dir` is set (the switch is on and the scripts were
/// written, [`shell_integration::ensure`]) and the terminal runs the default or configured shell of a kind that
/// has an integration, the argv is rewritten and `env` (the [`env`] result) gets the variables it needs. An
/// explicit argv and every other shell run unchanged.
pub fn launch_integrated(
    program: Program<'_>,
    facts: &ShellFacts<'_>,
    lookup: &dyn Lookup,
    shell_dir: Option<&Path>,
    env: &mut Vec<(OsString, OsString)>,
) -> Result<Launch, ShellError> {
    let mut launch = launch(program, facts, lookup)?;
    if let (Program::Shell, Some(dir)) = (program, shell_dir)
        && let Some(kind) = launch
            .argv
            .first()
            .and_then(|shell| shell_integration::kind_of(facts.os, shell))
    {
        launch.argv =
            shell_integration::inject(kind, facts.os, launch.login, dir, std::mem::take(&mut launch.argv), env);
    }
    Ok(launch)
}

/// The terminal facts the environment carries.
#[derive(Clone, Copy, Debug)]
pub struct EnvFacts<'a> {
    pub os: Os,
    pub terminal: &'a TerminalId,
    pub env: &'a EnvId,
    /// The daemon's resolved socket.
    pub socket: &'a Path,
    /// The dir of the `zookeepr` the terminal's CLI calls.
    pub bin_dir: &'a Path,
}

/// Whether `name` is a stale terminal variable that never reaches a terminal: `TERM_PROGRAM*`, `TMUX*`,
/// `WT_SESSION`, `WT_PROFILE_ID`, `VTE_VERSION`, `KITTY_*`, `GHOSTTY_*`, and an outer terminal's `OSC7577_TOKEN`
/// (every terminal gets its own, User decisions 2026-12-20) (PLAN §Terminal environment). On Windows also
/// `PSModulePath`: a PowerShell 7 that started zookeepr puts its own modules first there, which Windows PowerShell
/// cannot load; without it every PowerShell finds its own.
pub fn is_stripped(os: Os, name: &str) -> bool {
    ["TERM_PROGRAM", "TMUX", "KITTY_", "GHOSTTY_"]
        .iter()
        .any(|prefix| os.starts_with(name, prefix))
        || ["WT_SESSION", "WT_PROFILE_ID", "VTE_VERSION", "OSC7577_TOKEN"]
            .iter()
            .any(|wanted| os.is(name, wanted))
        || os == Os::Windows && os.is(name, "PSModulePath")
}

/// `base` with its `PATH` replaced by `login_path`, the PATH the user's login shell reported (probed once per
/// daemon start), when there is one: a terminal finds what the user's own shell would (D22). [`env`] then puts
/// `ZOOKEEPR_BIN_DIR` in front of it.
pub fn with_login_path(
    os: Os,
    base: impl IntoIterator<Item = (OsString, OsString)>,
    login_path: Option<&OsStr>,
) -> Vec<(OsString, OsString)> {
    let Some(login_path) = login_path else {
        return base.into_iter().collect();
    };
    let mut out: Vec<_> = base
        .into_iter()
        .filter(|(key, _)| key.to_str().is_none_or(|name| !os.is(name, "PATH")))
        .collect();
    out.push(("PATH".into(), login_path.to_owned()));
    out
}

/// Puts the user's `variables` for `place` into `base`, in the place of what has their name there. [`env`] still sets and
/// strips what is zookeepr's. Those that move a harness's folder ([`folders`]) are `kept` instead, if given: a program that
/// comes back to a conversation needs the ones it had, as they were. `home` is the user's ([`Variables::given`]). Returns the ones of them that it set.
pub fn set_variables(
    base: &mut Vec<(OsString, OsString)>,
    variables: &Variables,
    place: &Place,
    kept: Option<&Named>,
    (home, os): (&str, Os),
) -> Named {
    let windows = os == Os::Windows;
    let mut set = |name: &str, value: &str| {
        base.retain(|(key, _)| key.to_str().is_none_or(|key| !os.is(key, name)));
        base.push((name.into(), value.into()));
    };
    for (name, value) in variables.given(place, home, windows) {
        if kept.is_none() || folder_var(name, windows).is_none() {
            set(name, value.reveal());
        }
    }
    for (name, value) in kept.into_iter().flatten() {
        set(name, value.reveal());
    }
    kept.cloned()
        .unwrap_or_else(|| folders(variables, place, home, windows))
}

/// The file `program` runs from in the child environment `env`: a name with a directory part as given, a bare
/// name the first `executable` match along `env`'s `PATH` (so `ZOOKEEPR_BIN_DIR` wins, D22). On Windows each
/// candidate also gets `env`'s `PATHEXT` extensions ([`win_plan::resolve`]: `claude` is npm's `claude.cmd`), and a
/// name with a directory part is taken as the match it finds, else as given. `None` when a bare name is found
/// nowhere.
pub fn resolve(
    os: Os,
    program: &OsStr,
    env: &[(OsString, OsString)],
    executable: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if os == Os::Windows {
        return resolve_windows(program, env, executable);
    }
    let name = Path::new(program);
    let separators: &[char] = match os {
        Os::Unix => &['/'],
        Os::Windows => &['/', '\\'],
    };
    if program.to_string_lossy().contains(separators) {
        return Some(name.to_path_buf());
    }
    let path = env
        .iter()
        .find(|(key, _)| key.to_str().is_some_and(|key| os.is(key, "PATH")))
        .map(|(_, value)| value.to_string_lossy().into_owned())?;
    path.split(os.path_separator())
        .filter(|dir| !dir.is_empty())
        .map(|dir| Path::new(dir).join(name))
        .find(|candidate| executable(candidate))
}

fn resolve_windows(
    program: &OsStr,
    env: &[(OsString, OsString)],
    executable: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let var = |wanted: &str| {
        env.iter()
            .find(|(key, _)| key.to_str().is_some_and(|key| Os::Windows.is(key, wanted)))
            .map(|(_, value)| value.to_string_lossy())
    };
    let name = program.to_str()?;
    let path = var("PATH").unwrap_or_default();
    let pathext = var("PATHEXT").filter(|exts| !exts.trim().is_empty());
    let pathext = pathext.as_deref().unwrap_or(win_plan::DEFAULT_PATHEXT);
    win_plan::resolve(name, &path, pathext, |candidate| executable(Path::new(candidate)))
        .map(PathBuf::from)
        .or_else(|| name.contains(['\\', '/', ':']).then(|| PathBuf::from(name)))
}

/// Where Windows installs `name` when it is not on `PATH` (`var` reads the daemon's environment): PowerShell 7 in
/// `%ProgramFiles%\PowerShell\7`, Windows PowerShell in `%SystemRoot%\System32\WindowsPowerShell\v1.0`. `None`
/// for any other program or without the variable.
pub fn standard_install(name: &str, var: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let (root, dir) = match name {
        PWSH => ("ProgramFiles", r"PowerShell\7"),
        WINDOWS_POWERSHELL => ("SystemRoot", r"System32\WindowsPowerShell\v1.0"),
        _ => return None,
    };
    let root = var(root).filter(|root| !root.is_empty())?;
    let root = root.to_string_lossy();
    Some(PathBuf::from(format!(r"{}\{dir}\{name}", root.trim_end_matches('\\'))))
}

/// `base` (the daemon's env; on Windows the user's freshly built block) without the stripped and the zookeepr-set
/// variables, its `PATH` (first one, original name) with `bin_dir` in front. Names that are not UTF-8 pass through.
fn cleaned(base: impl IntoIterator<Item = (OsString, OsString)>, os: Os, bin_dir: &Path) -> Vec<(OsString, OsString)> {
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
    let mut path = bin_dir.as_os_str().to_owned();
    if !old.is_empty() {
        path.push(os.path_separator());
        path.push(old);
    }
    out.push((path_key, path));
    out
}

/// The environment of a program that runs for the user outside a terminal (a harness's updater): what a terminal's
/// program gets from `base`, without the terminal's own variables, so nothing in it takes itself for a tab.
pub fn tool_env(
    base: impl IntoIterator<Item = (OsString, OsString)>,
    os: Os,
    bin_dir: &Path,
) -> Vec<(OsString, OsString)> {
    let mut out = cleaned(base, os, bin_dir);
    out.push(("TERM".into(), "dumb".into()));
    // The launch script puts it in front of the login shell's `PATH` again.
    out.push(("ZOOKEEPR_BIN_DIR".into(), bin_dir.as_os_str().to_owned()));
    out
}

/// The child's whole environment: `base` [`cleaned`], then zookeepr's variables.
pub fn env(base: impl IntoIterator<Item = (OsString, OsString)>, facts: &EnvFacts<'_>) -> Vec<(OsString, OsString)> {
    let mut out = cleaned(base, facts.os, facts.bin_dir);
    for (key, value) in PICTURES.into_iter().chain([NOTICES]) {
        if !out
            .iter()
            .any(|(name, _)| name.to_str().is_some_and(|name| facts.os.is(name, key)))
        {
            out.push((key.into(), value.into()));
        }
    }
    let env_id = facts.env.to_string();
    let set: [(&str, &OsStr); 8] = [
        ("TERM", TERM.as_ref()),
        ("COLORTERM", COLORTERM.as_ref()),
        ("TERM_PROGRAM", TERM_PROGRAM.as_ref()),
        ("TERM_PROGRAM_VERSION", VERSION.as_ref()),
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

    fn os(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs
            .iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v)))
            .collect()
    }

    #[test]
    fn the_login_path_replaces_every_path_of_the_base() {
        let base = os(&[("HOME", "/h"), ("PATH", "/usr/bin"), ("Path", "/w")]);
        assert_eq!(with_login_path(Os::Unix, base.clone(), None), base);
        assert_eq!(
            with_login_path(Os::Unix, base.clone(), Some(OsStr::new("/opt/bin:/usr/bin"))),
            os(&[("HOME", "/h"), ("Path", "/w"), ("PATH", "/opt/bin:/usr/bin")])
        );
        assert_eq!(
            with_login_path(Os::Windows, base, Some(OsStr::new(r"C:\x"))),
            os(&[("HOME", "/h"), ("PATH", r"C:\x")])
        );
    }

    #[test]
    fn a_bare_program_is_found_along_the_child_path_in_order() {
        let env = os(&[("HOME", "/h"), ("PATH", ":/zk/bin:/usr/bin:/bin")]);
        let exists = |path: &Path| {
            ["/usr/bin/cat", "/bin/cat", "/bin/ls", "/zk/bin/zookeepr"]
                .iter()
                .any(|f| Path::new(f) == path)
        };
        let find = |program: &str| resolve(Os::Unix, OsStr::new(program), &env, &exists);
        assert_eq!(find("cat"), Some(PathBuf::from("/usr/bin/cat")));
        assert_eq!(find("ls"), Some(PathBuf::from("/bin/ls")));
        assert_eq!(find("zookeepr"), Some(PathBuf::from("/zk/bin/zookeepr")));
        assert_eq!(find("nope"), None);
        // A name with a directory part is taken as given, found or not.
        assert_eq!(find("./run"), Some(PathBuf::from("./run")));
        assert_eq!(find("/no/such"), Some(PathBuf::from("/no/such")));
        assert_eq!(find("sub/cat"), Some(PathBuf::from("sub/cat")));
        // A backslash is part of a Unix file name, a directory separator on Windows.
        assert_eq!(find(r"a\cat"), None);
        assert_eq!(
            resolve(Os::Windows, OsStr::new(r"a\cat"), &env, &exists),
            Some(PathBuf::from(r"a\cat"))
        );
        assert_eq!(
            resolve(Os::Unix, OsStr::new("cat"), &os(&[("HOME", "/h")]), &exists),
            None
        );
        let windows = os(&[("Path", r"C:\bin;D:\tools")]);
        let tool = |path: &Path| path == Path::new(r"D:\tools\tool.exe");
        assert_eq!(
            resolve(Os::Windows, OsStr::new("tool.exe"), &windows, &tool),
            Some(PathBuf::from(r"D:\tools\tool.exe"))
        );
    }

    #[test]
    fn windows_names_get_pathext_from_the_child_env() {
        // Windows file names ignore case.
        let on_disk = |path: &Path| {
            [
                r"C:\npm\claude",
                r"C:\npm\claude.cmd",
                r"C:\tools\run.BAT",
                r"D:\x\tool.exe",
            ]
            .iter()
            .any(|file| file.eq_ignore_ascii_case(&path.to_string_lossy()))
        };
        let find =
            |program: &str, env: &[(OsString, OsString)]| resolve(Os::Windows, OsStr::new(program), env, &on_disk);
        let env = os(&[("Path", r"C:\bin;C:\npm"), ("PathExt", ".EXE;.cmd")]);
        assert_eq!(find("claude", &env), Some(PathBuf::from(r"C:\npm\claude.cmd")));
        assert_eq!(find("nope", &env), None);
        // Without PATHEXT, or a blank one, the Windows default applies.
        let bare = os(&[("PATH", r"C:\npm")]);
        assert_eq!(find("claude", &bare), Some(PathBuf::from(r"C:\npm\claude.CMD")));
        let blank = os(&[("PATHEXT", " "), ("PATH", r"C:\npm")]);
        assert_eq!(find("claude", &blank), Some(PathBuf::from(r"C:\npm\claude.CMD")));
        // A directory part is searched too, else kept as given.
        assert_eq!(find(r"C:\tools\run", &bare), Some(PathBuf::from(r"C:\tools\run.BAT")));
        assert_eq!(find(r"D:\x\tool.exe", &bare), Some(PathBuf::from(r"D:\x\tool.exe")));
        assert_eq!(find(r"D:\x\gone", &bare), Some(PathBuf::from(r"D:\x\gone")));
        assert_eq!(find("gone", &bare), None);
    }

    #[test]
    fn powershell_has_standard_install_dirs() {
        let vars = |key: &str| match key {
            "ProgramFiles" => Some(OsString::from(r"C:\Program Files\")),
            "SystemRoot" => Some(OsString::from(r"C:\Windows")),
            _ => None,
        };
        assert_eq!(standard_install(PWSH, &vars), Some(PathBuf::from(PWSH7)));
        assert_eq!(standard_install(WINDOWS_POWERSHELL, &vars), Some(PathBuf::from(PS51)));
        assert_eq!(standard_install("cmd.exe", &vars), None);
        assert_eq!(standard_install(PWSH, &|_| Some(OsString::new())), None);
        assert_eq!(standard_install(PWSH, &|_| None), None);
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

#[cfg(test)]
mod variables_tests {
    use zookeepr_proto::variables::{Secret, refused};

    use super::*;

    #[test]
    fn a_variable_takes_the_place_of_the_computers_own() {
        // AC-CONFIG-24
        let mut variables = Variables::default();
        for (name, value) in [
            ("EDITOR", "nvim"),
            ("ZOOKEEPR_SOCKET", "/x"),
            ("BAD", "a\0b"),
            ("new", ""),
            ("CODEX_HOME", "~/codex"),
        ] {
            variables.everywhere.insert(name.to_owned(), Secret::new(value));
        }
        let set = |os: Os| -> Vec<String> {
            let base = [("Editor", "vi"), ("EDITOR", "vim"), ("HOME", "/h")];
            let mut base: Vec<(OsString, OsString)> = base.map(|(name, value)| (name.into(), value.into())).into();
            let folders = set_variables(&mut base, &variables, &Place::default(), None, ("/h", os));
            assert_eq!(
                folders["CODEX_HOME"].reveal(),
                "/h/codex",
                "where its conversations are looked for"
            );
            // One from before a `~` was read keeps the folder it made.
            let kept = Named::from([("CODEX_HOME".to_owned(), Secret::new("~/codex"))]);
            let again = set_variables(
                &mut base.clone(),
                &variables,
                &Place::default(),
                Some(&kept),
                ("/h", os),
            );
            assert_eq!(again, kept);
            let all = base.iter();
            all.map(|(name, value)| format!("{}={}", name.to_string_lossy(), value.to_string_lossy()))
                .collect()
        };
        assert_eq!(
            set(Os::Unix),
            ["Editor=vi", "HOME=/h", "CODEX_HOME=/h/codex", "EDITOR=nvim", "new="]
        );
        assert_eq!(
            set(Os::Windows),
            ["HOME=/h", "CODEX_HOME=/h/codex", "EDITOR=nvim", "new="]
        );
    }

    /// What a terminal's environment never takes from outside is refused where the user sets it, too.
    #[test]
    fn zookeeprs_own_names_are_refused() {
        for name in SET {
            assert!(refused(name).is_some(), "{name}");
        }
        let stripped = [
            "TERM_PROGRAM",
            "TMUX",
            "KITTY_X",
            "GHOSTTY_X",
            "WT_SESSION",
            "WT_PROFILE_ID",
            "VTE_VERSION",
        ];
        for name in stripped.into_iter().chain(["OSC7577_TOKEN", "PSModulePath"]) {
            assert!(is_stripped(Os::Windows, name) && refused(name).is_some(), "{name}");
        }
    }
}
