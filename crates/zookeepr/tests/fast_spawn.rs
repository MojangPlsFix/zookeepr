//! The spawn plan (M1.T11, D22, D24) through `zookeepr::term::spawn`: default shell choice, login flag and the
//! terminal environment, from injected facts only. AC-SHELL-18, 19 and 25 at the plan level; the real-terminal
//! halves are in `term_events.rs`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use zookeepr::term::spawn::{self, EnvFacts, Launch, Lookup, Os, Program, ShellError, ShellFacts, UNIX_FALLBACK_SHELL};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::EnvId;

/// Existing files; programs are never found by name.
struct Files(&'static [&'static str]);

impl Lookup for Files {
    fn is_file(&self, path: &Path) -> bool {
        self.0.iter().any(|file| Path::new(file) == path)
    }

    fn find(&self, _: &str) -> Option<PathBuf> {
        None
    }
}

fn vars(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    pairs.iter().map(|(key, value)| (key.into(), value.into())).collect()
}

fn get<'a>(env: &'a [(OsString, OsString)], key: &str) -> Vec<&'a str> {
    env.iter()
        .filter(|(k, _)| k == key)
        .map(|(_, value)| value.to_str().unwrap())
        .collect()
}

struct Facts {
    terminal: TerminalId,
    env: EnvId,
}

impl Facts {
    fn new(env: EnvId) -> Facts {
        Facts {
            terminal: TerminalId::from_u32(0x2a),
            env,
        }
    }

    fn plan(&self, os: Os, base: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        let (socket, bin_dir) = match os {
            Os::Unix => ("/run/zk/zookeepr.sock", "/opt/zk/core/0.1.0-abcd1234"),
            Os::Windows => (r"C:\zk\zookeepr.sock", r"C:\zk\core\0.1.0-abcd1234"),
        };
        let facts = EnvFacts {
            os,
            terminal: &self.terminal,
            env: &self.env,
            socket: Path::new(socket),
            bin_dir: Path::new(bin_dir),
        };
        spawn::env(vars(base), &facts)
    }
}

/// AC-SHELL-18 (plan level): every required variable exactly once, `ZOOKEEPR_BIN_DIR` first in `PATH`, and no
/// worktree path variables.
#[test]
fn required_vars_set() {
    let facts = Facts::new(EnvId::Native);
    let env = facts.plan(
        Os::Unix,
        &[
            ("HOME", "/home/u"),
            ("PATH", "/usr/bin:/bin"),
            ("TERM", "dumb"),
            ("COLORTERM", "24bit"),
        ],
    );
    let bin = "/opt/zk/core/0.1.0-abcd1234";
    for (key, value) in [
        ("TERM", "xterm-256color"),
        ("COLORTERM", "truecolor"),
        ("TERM_PROGRAM", "zookeepr"),
        ("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION")),
        ("ZOOKEEPR_TERMINAL_ID", "t_0000002a"),
        ("ZOOKEEPR_ENV", "native"),
        ("ZOOKEEPR_SOCKET", "/run/zk/zookeepr.sock"),
        ("ZOOKEEPR_BIN_DIR", bin),
        ("PATH", "/opt/zk/core/0.1.0-abcd1234:/usr/bin:/bin"),
        ("HOME", "/home/u"),
        ("PI_FORCE_IMAGE_PROTOCOL", "kitty"),
        ("PI_KITTY_PLACEHOLDERS", "1"),
        ("PI_IMAGE_PROTOCOL", "kitty"),
        ("PI_NO_DESKTOP_NOTIFY", "1"),
    ] {
        assert_eq!(get(&env, key), [value], "{key} in {env:?}");
    }
    assert_eq!(env.len(), 14, "{env:?}");
    for cut in ["ZOOKEEPR_ROOT_PATH", "ZOOKEEPR_WORKTREE_PATH", "ZOOKEEPR_WORKTREE_NAME"] {
        assert!(get(&env, cut).is_empty());
    }
    let wsl = Facts::new(EnvId::Wsl("Ubuntu-24.04".into())).plan(Os::Unix, &[]);
    assert_eq!(get(&wsl, "ZOOKEEPR_ENV"), ["wsl:Ubuntu-24.04"]);
}

/// AC-SHELL-19 (plan level): the stale terminal variables are gone, near misses stay, and a value inherited from
/// an outer zookeepr terminal is replaced.
#[test]
fn stale_vars_stripped() {
    let base = [
        ("TERM_PROGRAM", "vscode"),
        ("TERM_PROGRAM_VERSION", "1.0"),
        ("TMUX", "/tmp/t,1,0"),
        ("TMUX_PANE", "%1"),
        ("WT_SESSION", "x"),
        ("WT_PROFILE_ID", "y"),
        ("VTE_VERSION", "7000"),
        // An outer terminal's OSC 7577 token: a pane never reports to it (only Codex panes get one of their own).
        ("OSC7577_TOKEN", "outer-terminal-token-0123"),
        ("KITTY_WINDOW_ID", "1"),
        ("KITTY_PID", "2"),
        ("GHOSTTY_RESOURCES_DIR", "/g"),
        ("GHOSTTY_BIN_DIR", "/h"),
        ("ZOOKEEPR_TERMINAL_ID", "t_00000001"),
        ("ZOOKEEPR_ENV", "wsl:Old"),
        ("ZOOKEEPR_SOCKET", "/old.sock"),
        ("ZOOKEEPR_BIN_DIR", "/old"),
        // Near misses: not on the list.
        ("KITTY", "k"),
        ("GHOSTTY", "g"),
        ("WT_SESSION_X", "w"),
        ("VTE_VERSIONS", "v"),
        ("MY_TMUX", "m"),
        ("TERMINAL", "foot"),
        ("term_program", "lower"),
        ("PSModulePath", "/m"),
        ("ZOOKEEPR_HOME", "/zk"),
    ];
    let env = Facts::new(EnvId::Native).plan(Os::Unix, &base);
    let names: Vec<&str> = env.iter().map(|(key, _)| key.to_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "KITTY",
            "GHOSTTY",
            "WT_SESSION_X",
            "VTE_VERSIONS",
            "MY_TMUX",
            "TERMINAL",
            "term_program",
            "PSModulePath",
            "ZOOKEEPR_HOME",
            "PATH",
            "PI_FORCE_IMAGE_PROTOCOL",
            "PI_KITTY_PLACEHOLDERS",
            "PI_IMAGE_PROTOCOL",
            "PI_NO_DESKTOP_NOTIFY",
            "TERM",
            "COLORTERM",
            "TERM_PROGRAM",
            "TERM_PROGRAM_VERSION",
            "ZOOKEEPR_TERMINAL_ID",
            "ZOOKEEPR_ENV",
            "ZOOKEEPR_SOCKET",
            "ZOOKEEPR_BIN_DIR",
        ]
    );
    assert_eq!(get(&env, "TERM_PROGRAM"), ["zookeepr"]);
    assert_eq!(get(&env, "ZOOKEEPR_TERMINAL_ID"), ["t_0000002a"]);
    assert_eq!(
        get(&env, "PATH"),
        ["/opt/zk/core/0.1.0-abcd1234"],
        "no base PATH: the bin dir alone"
    );
}

/// What the user set about pictures and omp's own notifications stands.
#[test]
fn a_users_word_on_omps_variables_stands() {
    let base = [
        ("PI_FORCE_IMAGE_PROTOCOL", "none"),
        ("PI_KITTY_PLACEHOLDERS", "0"),
        ("PI_NO_DESKTOP_NOTIFY", "0"),
    ];
    let env = Facts::new(EnvId::Native).plan(Os::Unix, &base);
    assert_eq!(get(&env, "PI_FORCE_IMAGE_PROTOCOL"), ["none"]);
    assert_eq!(get(&env, "PI_KITTY_PLACEHOLDERS"), ["0"]);
    assert_eq!(get(&env, "PI_IMAGE_PROTOCOL"), ["kitty"]);
    assert_eq!(get(&env, "PI_NO_DESKTOP_NOTIFY"), ["0"]);
}

/// Windows names ignore case: `Path` keeps its name and gets `;`, `wt_session` is stripped, `Term` replaced.
#[test]
fn windows_env_names_ignore_case() {
    let env = Facts::new(EnvId::Native).plan(
        Os::Windows,
        &[
            ("Path", r"C:\Windows;C:\Tools"),
            ("wt_session", "x"),
            ("Kitty_Pid", "1"),
            // What a PowerShell 7 that started zookeepr leaves behind.
            ("PSMODULEPATH", r"C:\Program Files\PowerShell\Modules"),
            ("Term", "cygwin"),
            ("zookeepr_socket", "old"),
            ("SystemRoot", r"C:\Windows"),
            ("pi_image_protocol", "none"),
        ],
    );
    assert_eq!(
        env[..3],
        vars(&[
            ("SystemRoot", r"C:\Windows"),
            ("pi_image_protocol", "none"),
            ("Path", r"C:\zk\core\0.1.0-abcd1234;C:\Windows;C:\Tools"),
        ])
    );
    assert_eq!(env.len(), 14, "{env:?}");
    assert!(get(&env, "PATH").is_empty());
    assert_eq!(get(&env, "TERM"), ["xterm-256color"]);
    assert_eq!(get(&env, "ZOOKEEPR_SOCKET"), [r"C:\zk\zookeepr.sock"]);
}

/// A duplicate `PATH` (possible in a Unix environ) keeps the first, as `getenv` does; an empty one gets no
/// trailing separator.
#[test]
fn path_edge_cases() {
    let facts = Facts::new(EnvId::Native);
    let env = facts.plan(Os::Unix, &[("PATH", "/first"), ("PATH", "/second")]);
    assert_eq!(get(&env, "PATH"), ["/opt/zk/core/0.1.0-abcd1234:/first"]);
    let env = facts.plan(Os::Unix, &[("PATH", "")]);
    assert_eq!(get(&env, "PATH"), ["/opt/zk/core/0.1.0-abcd1234"]);
    let env = facts.plan(Os::Unix, &[("path", "/lower")]);
    assert_eq!(get(&env, "path"), ["/lower"], "Unix names are case-sensitive");
}

#[cfg(unix)]
#[test]
fn non_utf8_names_pass_through() {
    use std::os::unix::ffi::OsStringExt;
    let key = OsString::from_vec(b"TMUX\xff".to_vec());
    let facts = Facts::new(EnvId::Native);
    let env = spawn::env(
        [(key.clone(), OsString::from("v"))],
        &EnvFacts {
            os: Os::Unix,
            terminal: &facts.terminal,
            env: &facts.env,
            socket: Path::new("/s"),
            bin_dir: Path::new("/b"),
        },
    );
    assert_eq!(env[0], (key, OsString::from("v")));
}

/// A harness's updater runs for the user, in no terminal: the same `PATH`, and nothing that names a tab.
#[test]
fn a_tool_outside_a_terminal_carries_no_terminal() {
    let base = [
        ("HOME", "/home/u"),
        ("PATH", "/usr/bin"),
        ("TERM", "xterm"),
        ("TMUX", "x"),
        ("ZOOKEEPR_SOCKET", "/outer.sock"),
        ("ZOOKEEPR_TERMINAL_ID", "t_1"),
    ];
    let env = spawn::tool_env(vars(&base), Os::Unix, Path::new("/zk/bin"));
    let mut names: Vec<_> = env
        .iter()
        .map(|(key, value)| format!("{}={}", key.to_string_lossy(), value.to_string_lossy()))
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "HOME=/home/u",
            "PATH=/zk/bin:/usr/bin",
            "TERM=dumb",
            "ZOOKEEPR_BIN_DIR=/zk/bin"
        ]
    );
}

#[test]
fn stripped_names() {
    for name in [
        "TERM_PROGRAM",
        "TERM_PROGRAM_X",
        "TMUX",
        "TMUXX",
        "WT_SESSION",
        "WT_PROFILE_ID",
        "VTE_VERSION",
        "KITTY_X",
        "GHOSTTY_X",
    ] {
        assert!(spawn::is_stripped(Os::Unix, name), "{name}");
    }
    for name in [
        "TERM",
        "TM",
        "KITTY",
        "GHOSTTY",
        "WT_SESSIONS",
        "XTMUX",
        "kitty_pid",
        "",
    ] {
        assert!(!spawn::is_stripped(Os::Unix, name), "{name}");
    }
    assert!(spawn::is_stripped(Os::Windows, "kitty_pid"));
    assert!(spawn::is_stripped(Os::Windows, "Vte_Version"));
}

fn unix(configured: Option<&'static str>, passwd: Option<&'static str>) -> ShellFacts<'static> {
    ShellFacts {
        os: Os::Unix,
        configured: configured.map(Path::new),
        passwd_shell: passwd.map(Path::new),
    }
}

/// AC-SHELL-25 (plan level): a configured or passwd shell that does not exist is an error, not a fallback.
#[test]
fn missing_shell_spawn_failed() {
    let files = Files(&["/bin/sh", "/usr/bin/zsh"]);
    assert_eq!(
        spawn::shell(&unix(Some("/nonexistent/zsh"), Some("/usr/bin/zsh")), &files),
        Err(ShellError::Missing("/nonexistent/zsh".into()))
    );
    assert_eq!(
        spawn::shell(&unix(None, Some("/usr/bin/fish")), &files),
        Err(ShellError::Missing("/usr/bin/fish".into()))
    );
    let windows = ShellFacts {
        os: Os::Windows,
        configured: Some(Path::new(r"C:\nope\pwsh.exe")),
        passwd_shell: None,
    };
    assert_eq!(
        spawn::launch(Program::Shell, &windows, &files),
        Err(ShellError::Missing(r"C:\nope\pwsh.exe".into()))
    );
    assert_eq!(
        ShellError::Missing("/nonexistent/zsh".into()).to_string(),
        "shell /nonexistent/zsh does not exist"
    );
    assert_eq!(
        ShellError::NoPowerShell.to_string(),
        "neither pwsh.exe nor powershell.exe was found"
    );
}

#[test]
fn unix_without_passwd_shell_uses_bin_sh() {
    let files = Files(&[UNIX_FALLBACK_SHELL]);
    assert_eq!(spawn::shell(&unix(None, None), &files), Ok("/bin/sh".into()));
    assert_eq!(spawn::shell(&unix(None, Some("")), &files), Ok("/bin/sh".into()));
    assert_eq!(
        spawn::shell(&unix(None, None), &Files(&[])),
        Err(ShellError::Missing("/bin/sh".into()))
    );
}

/// Login vs non-login: the shell is a login shell (`-l`), an explicit argv runs as given.
#[test]
fn login_only_for_the_shell() {
    let files = Files(&["/usr/bin/zsh"]);
    let facts = unix(None, Some("/usr/bin/zsh"));
    assert_eq!(
        spawn::launch(Program::Shell, &facts, &files),
        Ok(Launch {
            argv: vec!["/usr/bin/zsh".into(), "-l".into()],
            login: true,
        })
    );
    let argv: Vec<OsString> = vec!["bash".into(), "--norc".into()];
    assert_eq!(
        spawn::launch(Program::Argv(&argv), &facts, &Files(&[])),
        Ok(Launch { argv, login: false }),
        "an explicit argv needs no shell and is not checked"
    );
}

#[test]
fn host_os() {
    assert_eq!(Os::HOST, if cfg!(windows) { Os::Windows } else { Os::Unix });
}
