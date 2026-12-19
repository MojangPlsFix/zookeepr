use std::path::{Path, PathBuf};

use zookeepr_proto::layout::{Env, Layout, Platform, ProviderRoots, SkillRoots, SocketSource};

use super::*;

fn layout(platform: Platform, home: Option<&str>) -> Layout {
    let p = PathBuf::from;
    Layout {
        platform,
        home: home.map(p),
        config: p("/h/config"),
        state: p("/h/state"),
        run: p("/h/run"),
        socket: p("/h/run/core.sock"),
        socket_source: SocketSource::Home,
        data: p("/h"),
        core: p("/h/core"),
        instance8: "0badf00d".to_owned(),
        skills: SkillRoots {
            claude: p("/h/skills/claude"),
            agents: p("/h/skills/agents"),
        },
        providers: ProviderRoots {
            claude: p("/h/providers/claude"),
            codex: p("/h/providers/codex"),
            copilot: p("/h/providers/copilot"),
        },
        real_home: false,
        network: false,
    }
}

fn caller_env() -> Env {
    Env::new()
        .with("HOME", "/home/u")
        .with("USER", "u")
        .with("SHELL", "/bin/zsh")
        .with("XDG_RUNTIME_DIR", "/run/user/1000")
        .with("LANG", "C.UTF-8")
        .with("WSL_DISTRO_NAME", "Ubuntu")
        .with("WSL_INTEROP", "/run/WSL/1_interop")
        .with("ZOOKEEPR_TEST_CANARY", "leak")
        .with("PATH", "/bogus:/usr/bin")
        .with("ZOOKEEPR_ALLOW_NETWORK", "1")
}

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn argv_is_allowlisted() {
    // AC-CORE-24: the exact production argv for layout L, build 0.4.0+1a2b3c4d, env native.
    let l = layout(Platform::Linux, Some("/h"));
    let env = daemon_env(&l, &caller_env(), &[]);
    let argv = systemd_argv(
        &l.unit_name("0.4.0+1a2b3c4d"),
        Path::new("/h/core/0.4.0-1a2b3c4d/zookeepr"),
        &env,
        &["core", "serve"],
    );
    assert_eq!(
        argv,
        strings(&[
            "systemd-run",
            "--user",
            "--collect",
            "--quiet",
            "--unit",
            "zookeepr-core-0badf00d-0.4.0-1a2b3c4d",
            "-p",
            "OOMPolicy=continue",
            "--setenv=ZOOKEEPR_HOME=/h",
            "--setenv=ZOOKEEPR_STATE_DIR=/h/state",
            "--setenv=ZOOKEEPR_SOCKET=/h/run/core.sock",
            "--setenv=ZOOKEEPR_ENV=native",
            "--setenv=HOME=/home/u",
            "--setenv=USER=u",
            "--setenv=SHELL=/bin/zsh",
            "--setenv=XDG_RUNTIME_DIR=/run/user/1000",
            "--setenv=LANG=C.UTF-8",
            "/h/core/0.4.0-1a2b3c4d/zookeepr",
            "core",
            "serve",
        ])
    );
    let joined = argv.join(" ");
    for absent in ["--scope", "KillMode", "CANARY", "PATH", "WSL_", "ALLOW"] {
        assert!(!joined.contains(absent), "{absent} in {joined}");
    }
}

#[test]
fn an_isolated_daemon_keeps_what_its_caller_allowed() {
    let mut l = layout(Platform::Linux, Some("/h"));
    l.real_home = true;
    let env = daemon_env(&l, &Env::new(), &[]);
    assert_eq!(env[1], ("ZOOKEEPR_ALLOW_REAL_HOME".to_owned(), "1".to_owned()));
    assert!(!env.iter().any(|(k, _)| k == "ZOOKEEPR_ALLOW_NETWORK"));
    l.network = true;
    let env = daemon_env(&l, &Env::new(), &[]);
    assert_eq!(env[2], ("ZOOKEEPR_ALLOW_NETWORK".to_owned(), "1".to_owned()));
    // Outside isolation the real home is the instance's anyway: no flag.
    let mut real = layout(Platform::Linux, None);
    real.real_home = true;
    real.network = true;
    assert!(
        !daemon_env(&real, &Env::new(), &[])
            .iter()
            .any(|(k, _)| k.contains("ALLOW"))
    );
}

#[test]
fn daemon_env_variants() {
    // No isolated home: no ZOOKEEPR_HOME; missing session facts are skipped, never empty.
    let l = layout(Platform::Linux, None);
    let env = Env::new().with("HOME", "/home/u").with("USER", "");
    assert_eq!(
        daemon_env(&l, &env, &[]),
        vec![
            ("ZOOKEEPR_STATE_DIR".to_owned(), "/h/state".to_owned()),
            ("ZOOKEEPR_SOCKET".to_owned(), "/h/run/core.sock".to_owned()),
            ("ZOOKEEPR_ENV".to_owned(), "native".to_owned()),
            ("HOME".to_owned(), "/home/u".to_owned()),
        ]
    );
    // WSL: the env id and the two WSL facts; the bootstrap entries come last.
    let l = layout(Platform::Wsl, Some("/h"));
    let extra = [("ZOOKEEPR_TEST_CLOCK".to_owned(), "virtual".to_owned())];
    let env = daemon_env(&l, &caller_env(), &extra);
    let keys: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        keys,
        [
            "ZOOKEEPR_HOME",
            "ZOOKEEPR_STATE_DIR",
            "ZOOKEEPR_SOCKET",
            "ZOOKEEPR_ENV",
            "HOME",
            "USER",
            "SHELL",
            "XDG_RUNTIME_DIR",
            "LANG",
            "WSL_DISTRO_NAME",
            "WSL_INTEROP",
            "ZOOKEEPR_TEST_CLOCK",
        ]
    );
    assert_eq!(env[3].1, "wsl:Ubuntu");
    assert_eq!(env[11].1, "virtual");
}

#[test]
fn env_ids() {
    let distro = Env::new().with("WSL_DISTRO_NAME", "Debian");
    assert_eq!(env_id(Platform::Wsl, &distro), "wsl:Debian");
    assert_eq!(env_id(Platform::Wsl, &Env::new()), "native");
    assert_eq!(env_id(Platform::Linux, &distro), "native");
    assert_eq!(env_id(Platform::Windows, &distro), "native");
}

#[test]
fn systemd_manager_detection() {
    let env = Env::new().with("XDG_RUNTIME_DIR", "/run/user/7");
    let private = Some(PathBuf::from("/run/user/7/systemd/private"));
    assert_eq!(systemd_private(Platform::Linux, &env), private);
    assert_eq!(systemd_private(Platform::Wsl, &env), private);
    assert_eq!(systemd_private(Platform::Windows, &env), None);
    assert_eq!(systemd_private(Platform::Linux, &Env::new()), None);
    assert_eq!(choose(true), Detach::Systemd);
    assert_eq!(choose(false), Detach::Direct);
}

#[test]
fn waits_for_old_unit_inactive() {
    // AC-CORE-26 (unit): the listing of a fake `systemctl` decides whether old units still run.
    assert_eq!(
        list_units_argv("zookeepr-core-0badf00d"),
        strings(&[
            "--user",
            "list-units",
            "--all",
            "--plain",
            "--no-legend",
            "--no-pager",
            "zookeepr-core-0badf00d-*",
        ])
    );
    let unit = "zookeepr-core-0badf00d-0.4.0-1a2b3c4d.service loaded";
    assert!(!units_busy(""));
    assert!(!units_busy("\n"));
    for state in ["inactive", "failed"] {
        assert!(!units_busy(&format!("{unit} {state} dead zookeepr\n")), "{state}");
    }
    for state in ["active", "activating", "deactivating", "reloading"] {
        assert!(units_busy(&format!("{unit} {state} running zookeepr\n")), "{state}");
    }
    let two = format!("{unit} inactive dead a\n{unit} deactivating stop-sigterm b\n");
    assert!(units_busy(&two));
    assert!(
        !units_busy("short line\n"),
        "a line without an ACTIVE column is ignored"
    );
}

#[test]
fn bootstrap_file() {
    let text = r#"
# comment
TOP = "ignored"
[env]
ZOOKEEPR_TEST_CLOCK = "virtual"
PATH="/fake/bin:/usr/bin"
"QUOTED_KEY" = 'lit\eral'
ESC = "a\"b\\c\nd\te"
BAD KEY = "x"
NOVALUE
UNTERMINATED = "abc
BADESC = "\q"
NUM = 5
[other]
AFTER = "ignored"
"#;
    assert_eq!(
        parse_bootstrap(text),
        vec![
            ("ZOOKEEPR_TEST_CLOCK".to_owned(), "virtual".to_owned()),
            ("PATH".to_owned(), "/fake/bin:/usr/bin".to_owned()),
            ("QUOTED_KEY".to_owned(), "lit\\eral".to_owned()),
            ("ESC".to_owned(), "a\"b\\c\nd\te".to_owned()),
        ]
    );
    assert_eq!(parse_bootstrap("[env]\n = \"x\"\nK = 'open"), vec![]);
}

#[test]
fn spawn_flags() {
    // AC-CORE-29: the daemon's flags, as a pure function.
    let flags = win::DAEMON_FLAGS;
    assert_eq!(
        flags,
        win::DETACHED_PROCESS | win::CREATE_BREAKAWAY_FROM_JOB | win::CREATE_SUSPENDED
    );
    assert_eq!(flags & win::CREATE_NEW_PROCESS_GROUP, 0);
    assert_eq!(flags & win::CREATE_NO_WINDOW, 0);
    assert_eq!(flags, 0x0100_000c);
}

#[test]
fn job_membership_check() {
    assert!(win::accept_child(None, 7), "a launcher outside any job");
    assert!(win::accept_child(Some(&[]), 7));
    assert!(win::accept_child(Some(&[3, 5]), 7), "left in an outer job only");
    assert!(
        !win::accept_child(Some(&[3, 7, 5]), 7),
        "in the caller's kill job: never accepted"
    );
}

#[test]
fn windows_daemon_env_keeps_the_session_essentials() {
    use std::ffi::OsString;
    let os = |k: &str, v: &str| (OsString::from(k), OsString::from(v));
    let inherited = [
        os("windir", r"C:\Windows"),
        os("Path", r"C:\Windows\system32;C:\Windows"),
        os("SystemRoot", r"C:\Windows"),
        os("TEMP", r"C:\Users\u\AppData\Local\Temp"),
        os("USERPROFILE", r"C:\Users\u"),
        os("zookeepr_home", r"C:\old"),
    ];
    let overrides = [
        ("ZOOKEEPR_HOME".to_owned(), r"C:\h".to_owned()),
        ("ZOOKEEPR_ENV".to_owned(), "native".to_owned()),
    ];
    assert_eq!(
        win::merge_env(inherited, &overrides),
        vec![
            os("Path", r"C:\Windows\system32;C:\Windows"),
            os("SystemRoot", r"C:\Windows"),
            os("TEMP", r"C:\Users\u\AppData\Local\Temp"),
            os("USERPROFILE", r"C:\Users\u"),
            os("windir", r"C:\Windows"),
            os("ZOOKEEPR_ENV", "native"),
            os("ZOOKEEPR_HOME", r"C:\h"),
        ],
        "everything inherited stays; an override replaces its name whatever the case"
    );
}

#[test]
fn windows_command_line() {
    assert_eq!(
        win::command_line(r"C:\Users\A B\zookeepr.exe", &["core", "serve"]),
        r#""C:\Users\A B\zookeepr.exe" core serve"#
    );
    assert_eq!(win::command_line("z", &[]), "\"z\"");
}
