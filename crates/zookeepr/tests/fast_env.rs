use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(unix)]
use std::time::Duration;

use zookeepr::env::probe::{self, MARKER};
#[cfg(unix)]
use zookeepr::env::sys;
use zookeepr::env::{GitFacts, Probe};

#[test]
fn marker_output_ignores_motd_junk() {
    let out = format!("Welcome!\nmotd $PATH\n{MARKER}/usr/bin:/bin{MARKER}\ntrailing\n");
    assert_eq!(probe::parse_marker_output(&out).as_deref(), Some("/usr/bin:/bin"));
    assert_eq!(probe::parse_marker_output("no marker"), None);
    assert_eq!(probe::parse_marker_output(&format!("{MARKER}/a")), None);
    assert_eq!(probe::parse_marker_output(&format!("{MARKER}{MARKER}")), None);
}

/// bash, zsh and fish run interactive first (their rc files extend PATH), then plain login; other shells plain only.
#[test]
fn login_runs_start_interactive_for_rc_shells() {
    for shell in ["/bin/bash", "/usr/bin/zsh", "/opt/shells/bin/fish", "zsh"] {
        assert_eq!(
            probe::login_runs(shell),
            [probe::INTERACTIVE_LOGIN, probe::LOGIN],
            "{shell}"
        );
    }
    for shell in ["/bin/sh", "/usr/bin/dash", "/x/recsh", "/usr/bin/nu", "/bin/bash5", ""] {
        assert_eq!(probe::login_runs(shell), [probe::LOGIN], "{shell}");
    }
    assert_eq!(probe::INTERACTIVE_LOGIN, ["-i", "-l", "-c"]);
    assert_eq!(probe::LOGIN, ["-l", "-c"]);
}

/// The first output holding a PATH answers; a failed run (`None`) or one with no marker (an rc that `exec`ed
/// something else) falls through, and no run after the answer is pulled.
#[test]
fn first_answer_falls_back_and_stops_at_the_answer() {
    let marked = |path: &str| Some(format!("motd {MARKER}{path}{MARKER}"));
    assert_eq!(
        probe::first_answer([None, marked("/b")]),
        marked("/b"),
        "a timed-out interactive run falls back"
    );
    assert_eq!(
        probe::first_answer([Some("tmux: not a terminal".to_owned()), marked("/b")]),
        marked("/b")
    );
    assert_eq!(
        probe::first_answer([Some(format!("{MARKER}{MARKER}")), marked("/b")]),
        marked("/b"),
        "an empty PATH is no answer"
    );
    assert_eq!(probe::first_answer([marked("/a"), marked("/b")]), marked("/a"));
    assert_eq!(probe::first_answer([None, Some("junk".to_owned())]), None);
    assert_eq!(probe::first_answer(std::iter::empty()), None);
    let pulled = AtomicUsize::new(0);
    let runs = [marked("/a"), marked("/b")].into_iter().inspect(|_| {
        pulled.fetch_add(1, Ordering::SeqCst);
    });
    assert_eq!(probe::first_answer(runs), marked("/a"));
    assert_eq!(
        pulled.load(Ordering::SeqCst),
        1,
        "the fallback run never starts after an answer"
    );
}

#[test]
fn path_script_contains_marker() {
    assert!(probe::path_script().contains(MARKER));
    assert!(probe::path_script().contains(probe::VARS_MARKER));
}

#[test]
fn vars_are_read_between_their_markers() {
    let m = probe::VARS_MARKER;
    let out = format!(
        "motd{MARKER}/bin{MARKER}{m}CLAUDE_CONFIG_DIR=/c\u{1f}CODEX_HOME=\u{1f}OTHER=x\u{1f}junk\u{1f}{m}PI_CONFIG_DIR=late"
    );
    assert_eq!(
        probe::parse_vars(&out),
        [("CLAUDE_CONFIG_DIR".to_owned(), "/c".to_owned())]
    );
    assert!(probe::parse_vars("no markers").is_empty());
    let open = format!("{m}PI_CONFIG_DIR=.omp2\u{1f}");
    assert_eq!(
        probe::parse_vars(&open),
        [("PI_CONFIG_DIR".to_owned(), ".omp2".to_owned())]
    );
}

#[test]
fn wsl_conf_variants() {
    let p = probe::parse_wsl_conf_root;
    assert_eq!(p(""), "/mnt/");
    assert_eq!(p("[automount]\nenabled=true\n"), "/mnt/");
    assert_eq!(p("[automount]\nroot = /c/\n"), "/c/");
    assert_eq!(p("[automount]\nroot=/win\n"), "/win/");
    assert_eq!(p("[Automount]\nRoot = \"/x/\"\n"), "/x/");
    assert_eq!(p("[interop]\nroot=/no/\n[automount]\n# root=/c/\n"), "/mnt/");
    assert_eq!(p("[automount]\n; c\nroot=/m/ # note\n[boot]\nroot=/b/\n"), "/m/");
    assert_eq!(p("[automount]\nroot=\n"), "/mnt/");
}

#[test]
fn passwd_and_git_version() {
    let pw = "root:x:0:0:r:/root:/bin/bash\nme:x:1000:1000::/home/me:/usr/bin/zsh\nn:x:5:5::/:\n";
    assert_eq!(probe::parse_passwd_shell(pw, 1000).as_deref(), Some("/usr/bin/zsh"));
    assert_eq!(probe::parse_passwd_shell(pw, 0).as_deref(), Some("/bin/bash"));
    assert_eq!(probe::parse_passwd_shell(pw, 5), None);
    assert_eq!(probe::parse_passwd_shell(pw, 7), None);
    assert_eq!(
        probe::parse_git_version("git version 2.43.0\n").as_deref(),
        Some("2.43.0")
    );
    assert_eq!(probe::parse_git_version("hello"), None);
    assert_eq!(probe::parse_git_version("git version \n"), None);
}

#[cfg(unix)]
#[test]
fn login_path_parses_through_noisy_shell() {
    let dir = std::env::temp_dir().join(format!("zk-env-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sh = dir.join("fakesh");
    let rc = "unset CLAUDE_CONFIG_DIR PI_CODING_AGENT_DIR PI_CONFIG_DIR\nexport CODEX_HOME='/x/co dex'\n";
    std::fs::write(
        &sh,
        format!("#!/bin/sh\necho motd\n{rc}shift; shift\neval \"$1\"\necho bye\n"),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let queued = sys::login_shell(&sh, Duration::from_secs(5)).expect("queued");
    let out = sys::login_output(queued, sh.to_str().unwrap(), Duration::from_secs(5)).expect("output");
    assert!(probe::parse_marker_output(&out).is_some_and(|p| !p.is_empty()));
    // The harness config dirs come from the same run (D41 session hooks); unset ones are absent.
    // The computer that runs the test may have others set.
    let vars = probe::parse_vars(&out);
    assert!(
        vars.contains(&("CODEX_HOME".to_owned(), "/x/co dex".to_owned())),
        "{vars:?}"
    );
    let unset = ["CLAUDE_CONFIG_DIR", "PI_CODING_AGENT_DIR", "PI_CONFIG_DIR"];
    assert!(vars.iter().all(|(name, _)| !unset.contains(&name.as_str())), "{vars:?}");
    let hang = dir.join("hangsh");
    std::fs::write(&hang, "#!/bin/sh\nsleep 5\n").unwrap();
    std::fs::set_permissions(&hang, std::fs::Permissions::from_mode(0o755)).unwrap();
    let queued = sys::login_shell(&hang, Duration::from_millis(100)).expect("queued");
    assert_eq!(
        sys::login_output(queued, hang.to_str().unwrap(), Duration::from_millis(100)),
        None
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A shell named `bash` is probed interactive first, with `ZOOKEEPR_RESOLVING_ENVIRONMENT=1`, in a session of its
/// own (no controlling terminal); when that run hangs past the timeout or prints no marker, the plain login run
/// answers.
#[cfg(unix)]
#[test]
fn interactive_run_falls_back_to_plain_login() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("zk-env-fallback-{}", std::process::id()));
    let bash = |name: &str, interactive: &str| {
        let sub = dir.join(name);
        std::fs::create_dir_all(&sub).unwrap();
        let sh = sub.join("bash");
        let script = format!(
            "#!/bin/sh\n[ \"$ZOOKEEPR_RESOLVING_ENVIRONMENT\" = 1 ] && export CODEX_HOME=/plain\n\
             if [ \"$1\" = -i ]; then {interactive}; fi\nshift; shift\neval \"$1\"\n"
        );
        std::fs::write(&sh, script).unwrap();
        std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
        sh
    };
    let probe_of = |sh: &std::path::Path, timeout: Duration| {
        let queued = sys::login_shell(sh, timeout).expect("queued");
        sys::login_output(queued, sh.to_str().unwrap(), timeout).expect("an answer")
    };
    // The computer that runs the test may have others of these variables set.
    let codex_home = |out: &str| {
        let vars = probe::parse_vars(out).into_iter();
        vars.filter(|(name, _)| name == "CODEX_HOME")
            .map(|(_, value)| value)
            .collect::<Vec<_>>()
    };
    // Interactive answers: its PATH, from a session leader without a terminal.
    let rc = bash(
        "rc",
        "PATH=/rc:$PATH; read -r _ _ _ _ _ sid _ < /proc/$$/stat; [ \"$sid\" = $$ ] && export CODEX_HOME=/leader; shift",
    );
    let out = probe_of(&rc, Duration::from_secs(5));
    assert!(
        probe::parse_marker_output(&out).is_some_and(|p| p.starts_with("/rc:")),
        "{out}"
    );
    #[cfg(target_os = "linux")]
    assert_eq!(codex_home(&out), ["/leader"]);
    // Hangs: killed at the timeout, then the plain login run answers.
    let hang = bash("hang", "exec sleep 5");
    let start = std::time::Instant::now();
    let out = probe_of(&hang, Duration::from_millis(50));
    assert!(start.elapsed() < Duration::from_secs(4), "the hung run was not killed");
    assert_eq!(codex_home(&out), ["/plain"]);
    // No marker (an rc that execs another program): the plain login run answers.
    let gone = bash("gone", "echo tmux: not a terminal; exit 1");
    let out = probe_of(&gone, Duration::from_secs(5));
    assert_eq!(codex_home(&out), ["/plain"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn git_facts_are_lazy_and_computed_once() {
    let calls = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&calls);
    let probe = Probe::from_parts(
        None,
        None,
        Some("/lp".into()),
        "/mnt/".into(),
        Box::new(move |lp| {
            assert_eq!(lp, Some("/lp"));
            c.fetch_add(1, Ordering::SeqCst);
            Some(GitFacts {
                path: "/usr/bin/git".into(),
                version: "2.0".into(),
            })
        }),
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(probe.login_path(), Some("/lp"));
    assert_eq!(probe.git().map(|g| g.version.as_str()), Some("2.0"));
    assert_eq!(probe.git().map(|g| g.version.as_str()), Some("2.0"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn missing_git_is_cached_too() {
    let calls = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&calls);
    let probe = Probe::from_parts(
        None,
        None,
        None,
        "/mnt/".into(),
        Box::new(move |_| {
            c.fetch_add(1, Ordering::SeqCst);
            None
        }),
    );
    assert!(probe.git().is_none());
    assert!(probe.git().is_none());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn probe_debug_shows_facts() {
    let p = Probe::from_parts(
        Some("/h".into()),
        None,
        Some("/lp".into()),
        "/mnt/".into(),
        Box::new(|_| None),
    );
    let d = format!("{p:?}");
    assert!(d.contains("/h") && d.contains("/lp") && d.contains("/mnt/"));
}

/// The home is the platform's own (D52): `%USERPROFILE%` on Windows, never a Unix-style `HOME` (Git Bash, MSYS),
/// then the profile folder; `$HOME` elsewhere. Empty counts as unset; none at all is `None`.
#[test]
fn pick_home_takes_the_platforms_own_variable() {
    use std::ffi::OsString;
    use std::path::PathBuf;

    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |key: &str| {
            pairs
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| OsString::from(value))
        }
    };
    let profile = || Some(PathBuf::from(r"C:\Users\me"));
    let no_profile = || None;
    let both = env(&[("HOME", "/c/fake"), ("USERPROFILE", r"C:\Users\u")]);
    assert_eq!(
        probe::pick_home(true, both, no_profile),
        Some(PathBuf::from(r"C:\Users\u"))
    );
    assert_eq!(
        probe::pick_home(false, both, no_profile),
        Some(PathBuf::from("/c/fake"))
    );
    let home_only = env(&[("HOME", "/c/fake"), ("USERPROFILE", "")]);
    assert_eq!(
        probe::pick_home(true, home_only, profile),
        Some(PathBuf::from(r"C:\Users\me"))
    );
    assert_eq!(probe::pick_home(true, home_only, no_profile), None);
    assert_eq!(probe::pick_home(true, home_only, || Some(PathBuf::new())), None);
    let profile_only = env(&[("USERPROFILE", r"C:\Users\u")]);
    assert_eq!(
        probe::pick_home(false, profile_only, || panic!("no profile folder on Unix")),
        None
    );
    assert_eq!(probe::pick_home(false, env(&[("HOME", "")]), no_profile), None);
}

/// The Windows profile folder comes from the OS, and this process's home is `%USERPROFILE%` whatever `HOME` says:
/// the test runs itself again with a Git Bash style `HOME` pointing elsewhere.
#[cfg(windows)]
#[test]
fn windows_home_is_the_user_profile() {
    const CHILD: &str = "ZK_TEST_HOME_CHILD";
    let profile = zookeepr::pty::profile_dir().expect("the profile folder");
    assert!(std::path::Path::new(&profile).is_dir(), "{profile:?}");
    if std::env::var_os(CHILD).is_none() {
        let out = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args(["--exact", "windows_home_is_the_user_profile", "--nocapture"])
            .env(CHILD, "1")
            .env("HOME", r"C:\not-the-home")
            .output()
            .expect("rerun");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && stdout.contains("1 passed"), "{out:?}");
        // not-a-skip: the re-executed copy ran the assertions and passed
        return;
    }
    let expected = std::env::var_os("USERPROFILE")
        .filter(|value| !value.is_empty())
        .unwrap_or(profile);
    assert_eq!(zookeepr::env::sys::home(), Some(expected.into()));
}
