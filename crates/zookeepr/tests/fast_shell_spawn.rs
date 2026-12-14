//! The spawn plan with shell integration (M1.T12): which terminals get their argv and environment rewritten
//! (AC-SHELL-01 … 04 and 14 plan halves, AC-SHELL-16).
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use zookeepr::env::shell_integration::CMD_PROMPT;
#[cfg(unix)]
use zookeepr::env::shell_integration::pwsh_command;
use zookeepr::term::spawn::{self, Launch, Lookup, Os, Program, ShellFacts};

/// Every file exists; nothing is found by name.
struct Everything;

impl Lookup for Everything {
    fn is_file(&self, _: &Path) -> bool {
        true
    }

    fn find(&self, name: &str) -> Option<PathBuf> {
        Some(PathBuf::from(format!(r"C:\bin\{name}")))
    }
}

const DIR: &str = "/core/0.1.0-abcd1234/shell";

fn plan(os: Os, shell: &str, dir: Option<&str>, env: &[(&str, &str)]) -> (Launch, Vec<(OsString, OsString)>) {
    let configured = Path::new(shell);
    let facts = ShellFacts {
        os,
        configured: Some(configured),
        passwd_shell: None,
    };
    let mut env: Vec<(OsString, OsString)> = env.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect();
    let launch = spawn::launch_integrated(Program::Shell, &facts, &Everything, dir.map(Path::new), &mut env).unwrap();
    (launch, env)
}

fn args(launch: &Launch) -> Vec<&str> {
    launch.argv.iter().map(|a| a.to_str().unwrap()).collect()
}

fn var<'a>(env: &'a [(OsString, OsString)], name: &str) -> Option<&'a str> {
    env.iter().find(|(k, _)| k == name).map(|(_, v)| v.to_str().unwrap())
}

/// The plan joins paths with the host's separator, and bash/zsh/fish only run on Unix hosts.
#[test]
#[cfg(unix)]
fn unix_shells_with_an_integration_are_rewritten_and_stay_login_shells() {
    let (launch, env) = plan(Os::Unix, "/usr/bin/bash", Some(DIR), &[]);
    assert_eq!(
        args(&launch),
        [
            "/usr/bin/bash",
            "--rcfile",
            "/core/0.1.0-abcd1234/shell/zookeepr.bash",
            "-i"
        ]
    );
    assert!(launch.login);
    assert_eq!(var(&env, "ZOOKEEPR_SHELL_LOGIN"), Some("1"));

    let (launch, env) = plan(Os::Unix, "/usr/bin/zsh", Some(DIR), &[("ZDOTDIR", "/u")]);
    assert_eq!(args(&launch), ["/usr/bin/zsh", "-l"]);
    assert!(launch.login);
    assert_eq!(var(&env, "ZDOTDIR"), Some("/core/0.1.0-abcd1234/shell/zsh"));
    assert_eq!(var(&env, "ZOOKEEPR_USER_ZDOTDIR"), Some("/u"));

    let (launch, env) = plan(Os::Unix, "/usr/bin/fish", Some(DIR), &[("XDG_DATA_DIRS", "/a")]);
    assert_eq!(args(&launch), ["/usr/bin/fish", "-l"]);
    assert_eq!(var(&env, "XDG_DATA_DIRS"), Some("/core/0.1.0-abcd1234/shell:/a"));

    let (launch, _) = plan(Os::Unix, "/usr/bin/pwsh", Some(DIR), &[]);
    let command = pwsh_command();
    assert_eq!(
        args(&launch),
        [
            "/usr/bin/pwsh",
            "-NoLogo",
            "-NoExit",
            "-EncodedCommand",
            command.as_str()
        ]
    );
}

#[test]
fn windows_pwsh_and_cmd() {
    let (launch, env) = plan(Os::Windows, r"C:\Program Files\PowerShell\7\pwsh.exe", Some(DIR), &[]);
    assert_eq!(
        launch.argv[1..4],
        ["-NoLogo", "-NoExit", "-EncodedCommand"].map(OsString::from)
    );
    assert!(!launch.login);
    assert!(env.is_empty());
    let (launch, env) = plan(
        Os::Windows,
        r"C:\Windows\System32\cmd.exe",
        Some(DIR),
        &[("Prompt", "x")],
    );
    assert_eq!(args(&launch), [r"C:\Windows\System32\cmd.exe"]);
    assert_eq!(var(&env, "Prompt"), Some(CMD_PROMPT));
    assert_eq!(env.len(), 1);
}

/// AC-SHELL-14 (plan half): with the switch off (`shell_dir` is `None`) nothing is injected for any shell.
#[test]
fn switch_off_injects_nothing() {
    for (os, shell) in [
        (Os::Unix, "/usr/bin/bash"),
        (Os::Unix, "/usr/bin/zsh"),
        (Os::Unix, "/usr/bin/fish"),
        (Os::Unix, "/usr/bin/pwsh"),
        (Os::Windows, r"C:\x\pwsh.exe"),
        (Os::Windows, r"C:\x\cmd.exe"),
    ] {
        let env = [("XDG_DATA_DIRS", "/a"), ("ZDOTDIR", "/u")];
        let (launch, out) = plan(os, shell, None, &env);
        assert_eq!(
            launch.argv.len(),
            if os == Os::Unix { 2 } else { 1 },
            "{shell}: {:?}",
            launch.argv
        );
        assert!(
            !args(&launch).contains(&"--rcfile") && !args(&launch).contains(&"-EncodedCommand"),
            "{shell}"
        );
        let same: Vec<(OsString, OsString)> = env.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect();
        assert_eq!(out, same, "{shell}");
    }
}

/// AC-SHELL-16 (plan half), and explicit argv: run as given.
#[test]
fn shells_without_an_integration_and_explicit_argv_are_untouched() {
    let (launch, env) = plan(Os::Unix, "/bin/sh", Some(DIR), &[("A", "1")]);
    assert_eq!(args(&launch), ["/bin/sh", "-l"]);
    assert!(launch.login);
    assert_eq!(env.len(), 1);

    let argv: Vec<OsString> = ["/usr/bin/bash", "-c", "true"].map(OsString::from).to_vec();
    let facts = ShellFacts {
        os: Os::Unix,
        configured: None,
        passwd_shell: None,
    };
    let mut env = Vec::new();
    let launch = spawn::launch_integrated(
        Program::Argv(&argv),
        &facts,
        &Everything,
        Some(Path::new(DIR)),
        &mut env,
    )
    .unwrap();
    assert_eq!(launch.argv, argv);
    assert!(!launch.login);
    assert!(env.is_empty());
}

#[test]
fn a_missing_shell_is_still_an_error() {
    struct Nothing;
    impl Lookup for Nothing {
        fn is_file(&self, _: &Path) -> bool {
            false
        }
        fn find(&self, _: &str) -> Option<PathBuf> {
            None
        }
    }
    let facts = ShellFacts {
        os: Os::Unix,
        configured: Some(Path::new("/nonexistent/bash")),
        passwd_shell: None,
    };
    let mut env = Vec::new();
    assert!(spawn::launch_integrated(Program::Shell, &facts, &Nothing, Some(Path::new(DIR)), &mut env).is_err());
}
