use std::path::{Path, PathBuf};

use zookeepr_proto::layout::{Env, Layout, Platform, ProviderRoots, SkillRoots, SocketSource};

use super::*;
use crate::agent::scratch::Scratch;
use crate::core::keeper::{INIT_INTEROP, interop_available};
use crate::ipc::launch::answers;
use crate::ipc::platform;
use crate::term::spawn::{self, EnvFacts, Os};

/// The interop socket of the `wsl.exe` a core was started through.
const SESSION_INTEROP: &str = "/run/WSL/77_interop";

fn no_init(_: &Path) -> bool {
    false
}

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
        .with("WSL_INTEROP", SESSION_INTEROP)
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
    let env = daemon_env(&l, &caller_env(), &[], no_init);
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
    let env = daemon_env(&l, &Env::new(), &[], no_init);
    assert_eq!(env[1], ("ZOOKEEPR_ALLOW_REAL_HOME".to_owned(), "1".to_owned()));
    assert!(!env.iter().any(|(k, _)| k == "ZOOKEEPR_ALLOW_NETWORK"));
    l.network = true;
    let env = daemon_env(&l, &Env::new(), &[], no_init);
    assert_eq!(env[2], ("ZOOKEEPR_ALLOW_NETWORK".to_owned(), "1".to_owned()));
    // Outside isolation the real home is the instance's anyway: no flag.
    let mut real = layout(Platform::Linux, None);
    real.real_home = true;
    real.network = true;
    assert!(
        !daemon_env(&real, &Env::new(), &[], no_init)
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
        daemon_env(&l, &env, &[], no_init),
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
    let env = daemon_env(&l, &caller_env(), &extra, no_init);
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

/// AC-WSL-60: the interop server of a terminal of a core started by a caller with `inherited`, where the init's socket
/// is `init` (a real one in place of `/run/WSL/1_interop`).
fn terminal_interop(platform: Platform, inherited: Option<&str>, init: &Path) -> Option<String> {
    let mut caller = caller_env().without("WSL_INTEROP");
    if let Some(socket) = inherited {
        caller.insert("WSL_INTEROP", socket);
    }
    let core = daemon_env(&layout(platform, Some("/h")), &caller, &[], |asked| {
        assert_eq!(asked, Path::new(INIT_INTEROP));
        answers(init)
    });
    let facts = EnvFacts {
        os: Os::Unix,
        terminal: &"t_1".parse().unwrap(),
        env: &"wsl:Ubuntu".parse().unwrap(),
        socket: Path::new("/h/run/core.sock"),
        bin_dir: Path::new("/h/bin"),
    };
    spawn::env(core.into_iter().map(|(k, v)| (k.into(), v.into())), &facts)
        .into_iter()
        .find(|(key, _)| key == "WSL_INTEROP")
        .map(|(_, socket)| socket.into_string().unwrap())
}

#[test]
fn a_terminals_windows_programs_start_outside_the_session_that_started_the_core() {
    const WSL1: &str = "Linux version 4.4.0-26100-Microsoft";
    const WSL2: &str = "Linux version 6.18.58.1-microsoft-standard-WSL2";
    let dir = Scratch::new("interop");
    let live = dir.path().join("live");
    let _listener = platform::sys_bind_owner_only(&live).unwrap();
    let dead = dir.path().join("dead");
    drop(platform::sys_bind_owner_only(&dead).unwrap());
    let missing = dir.path().join("missing");
    let (app, admin) = (Some(SESSION_INTEROP), Some("/run/WSL/900_interop"));
    let init = Some(INIT_INTEROP);
    // Case, `/proc/version`, what the core's caller has, the init's socket; what a terminal gets, whether the core can
    // start Windows programs. The init's socket is there with interop off and on WSL1 too.
    for (case, version, caller, socket, wanted, interop) in [
        ("the app's bridge", WSL2, app, &live, init, true),
        ("an elevated wsl.exe", WSL2, admin, &live, init, true),
        ("no socket of the init", WSL2, app, &missing, app, true),
        ("the init's server is gone", WSL2, app, &dead, app, true),
        ("interop off", WSL2, None, &live, None, false),
        ("WSL1 sets no variable", WSL1, None, &live, None, true),
    ] {
        let got = terminal_interop(Platform::Wsl, caller, socket);
        assert_eq!(got.as_deref(), wanted, "{case}");
        let can = interop_available(got.as_deref(), version, Some("enabled\n"));
        assert_eq!(can, interop, "{case}");
    }
    assert_eq!(terminal_interop(Platform::Linux, app, &live), None, "not WSL");
}

/// With systemd `/run/WSL/1_interop` is a link to the socket of WSL's own init, which is not process 1 there.
#[cfg(unix)]
#[test]
fn the_inits_interop_server_is_found_through_systemds_link() {
    let dir = Scratch::new("interop-link");
    let socket = dir.path().join("2_interop");
    let _listener = platform::sys_bind_owner_only(&socket).unwrap();
    let link = dir.path().join("1_interop");
    std::os::unix::fs::symlink(&socket, &link).unwrap();
    let got = terminal_interop(Platform::Wsl, Some(SESSION_INTEROP), &link);
    assert_eq!(got.as_deref(), Some(INIT_INTEROP));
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
    assert_eq!(choose(true, Login::default()), Detach::Systemd);
    assert_eq!(choose(false, Login::default()), Detach::Direct);
}

/// `sshd` on a host with `$XDG_RUNTIME_DIR`, as `caller_env` has it.
fn ssh_env() -> Env {
    caller_env().with("SSH_CONNECTION", "192.0.2.1 50000 192.0.2.2 22")
}

#[test]
fn only_an_ssh_login_to_the_host_counts_and_what_it_starts_knows_it() {
    assert!(from_ssh(Platform::Linux, &ssh_env()) && from_ssh(Platform::Windows, &ssh_env()));
    assert!(!from_ssh(Platform::Linux, &caller_env()), "a local caller");
    assert!(!from_ssh(Platform::Wsl, &ssh_env()), "a distro's keeper decides");

    // The core and its holders, and a `core restart` in one of its terminals, whose environment is the core's.
    let started = |platform, caller: &Env| {
        daemon_env(&layout(platform, None), caller, &[], no_init)
            .iter()
            .fold(Env::new(), |env, (key, value)| env.with(key, value))
    };
    let core = started(Platform::Linux, &ssh_env());
    assert_eq!(core.get("SSH_CONNECTION"), None, "the client's address goes nowhere");
    assert!(from_ssh(Platform::Linux, &core));
    assert!(from_ssh(Platform::Linux, &started(Platform::Linux, &core)));
    for (platform, caller) in [(Platform::Linux, caller_env()), (Platform::Wsl, ssh_env())] {
        let core = started(platform, &caller);
        assert!(!from_ssh(Platform::Linux, &core), "{platform:?}");
    }
}

/// What logind answers on Rocky 10 and Debian 13 as they come.
const KEEPS: &str = "b false\nas 0\nas 0\n";
const KILLS: &str = "b true\nas 0\nas 0\n";

/// The rule for a core started from an SSH login (`docs/spikes/f-ssh.md` section 2): a unit with linger, else in the login's
/// own session, which the core reports as degraded exactly where logind ends it.
#[test]
fn an_ssh_login_starts_what_outlives_it() {
    use Detach::{Direct, Systemd};
    for (linger, answer, user, start, ends) in [
        (false, KEEPS, "dev", Direct, false),
        (false, KEEPS, "root", Direct, false),
        (true, KEEPS, "dev", Systemd, false),
        (true, KILLS, "dev", Systemd, false),
        (false, KILLS, "dev", Direct, true),
        (false, KILLS, "root", Direct, false),
    ] {
        let login = Login {
            ssh: true,
            linger,
            in_unit: false,
        };
        let row = format!("linger={linger} {user} {answer:?}");
        assert_eq!(choose(true, login), start, "{row}");
        assert_eq!(start == Direct && kills_at_logout(user, answer), ends, "{row}");
    }
    // A child of a unit ends with it, so a caller in one starts another unit.
    let in_unit = Login {
        ssh: true,
        linger: false,
        in_unit: true,
    };
    assert_eq!(choose(true, in_unit), Systemd);
    assert_eq!(choose(false, in_unit), Direct, "no manager to ask");
}

/// AC-SSH-86: only a user who has a runtime dir gets it in the place of another's.
#[test]
fn a_login_that_names_anothers_runtime_dir_gets_its_own() {
    let (me, other) = (Some(1003), Some(1001));
    for (named, own, wrong) in [
        (other, me, true),
        (None, me, true),
        (me, me, false),
        (other, None, false),
        (other, other, false),
    ] {
        assert_eq!(others_runtime_dir(named, own, 1003), wrong, "{named:?} {own:?}");
    }
}

#[test]
fn logind_spares_and_names_users() {
    let only_dev = "b false\nas 0\nas 1 \"dev\"\n";
    assert!(
        kills_at_logout("dev", only_dev),
        "named, whatever KillUserProcesses says"
    );
    assert!(!kills_at_logout("eve", only_dev));
    assert!(
        !kills_at_logout("eve", "b true\nas 0\nas 1 \"dev\"\n"),
        "not among the only ones"
    );
    let spares = "b true\nas 2 \"adm\" \"dev\"\nas 0\n";
    assert!(!kills_at_logout("dev", spares));
    assert!(
        !kills_at_logout("dev", "b true\nas 1 \"dev\"\nas 1 \"dev\"\n"),
        "spared wins"
    );
    assert!(
        kills_at_logout("root", spares),
        "root is spared only while nobody is named"
    );
    assert!(!kills_at_logout("dev", ""));
}

#[test]
fn a_cgroup_tells_a_login_session_from_a_user_unit() {
    let session = "0::/user.slice/user-1000.slice/session-c23.scope\n";
    let unit = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/zookeepr-core-0badf00d.service\n";
    let hybrid = "12:pids:/user.slice/user-0.slice/session-4.scope\n1:name=systemd:/user.slice/user-0.slice/session-4.scope\n0::/\n";
    for (cgroup, manager, login) in [
        (session, false, true),
        (hybrid, false, true),
        (unit, true, false),
        ("0::/system.slice/sshd.service\n", false, false),
        (
            "0::/user.slice/user-1000.slice/user@1000.service/init.scope\n",
            true,
            false,
        ),
        ("0::/\n", false, false),
        ("", false, false),
    ] {
        assert_eq!((in_manager(cgroup), in_session(cgroup)), (manager, login), "{cgroup}");
    }

    // The app came over SSH to a core somebody at the server had started.
    let ssh = Login {
        ssh: true,
        ..Login::default()
    };
    assert!(needs_login(ssh, unit));
    assert!(!needs_login(ssh, session), "the core is a login's own");
    assert!(!needs_login(Login { linger: true, ..ssh }, unit));
    assert!(!needs_login(Login::default(), unit), "a native caller");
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
    let login = ["SSH_CLIENT", "SSH_CONNECTION", "SSH_AUTH_SOCK"].map(|key| os(key, "x"));
    assert_eq!(
        win::merge_env(login, &[]),
        [os("SSH_AUTH_SOCK", "x")],
        "the client's address goes nowhere"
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

#[test]
fn a_holder_is_known_by_its_own_unit() {
    let slice = "/user.slice/user-1000.slice/user@1000.service/app.slice";
    let own = |cgroup: &str| own_unit(cgroup, "zookeepr-holder-0badf00d").map(str::to_owned);
    let path = format!("{slice}/zookeepr-holder-0badf00d-ab12cd.service");
    assert_eq!(own(&format!("0::{path}\n")), Some(path.clone()));
    assert_eq!(
        own(&format!("4:pids:/user.slice\n1:name=systemd:{path}\n0::/\n")),
        Some(path)
    );
    for other in [
        format!("0::{slice}/zookeepr-holder-feedbeef-ab12cd.service\n"),
        format!("0::{slice}/zookeepr-holder-0badf00d-ab12cd.scope\n"),
        "0::/user.slice/user-1000.slice/session-c23.scope\n".to_owned(),
        String::new(),
    ] {
        assert_eq!(own(&other), None, "{other}");
    }
}
