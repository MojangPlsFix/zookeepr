//! Pure instance-layout resolution (M1.D1, D45, D52, D54) over injected env values and filesystem facts.
//! Covers AC-ENV-01, 02, 04, 05 (unit), 06, 07 (unit), 08 (unit), 10, 12, 14, AC-WSL-06/16/27/31, AC-SEC-02/04/06
//! (unit parts), AC-SKILL-02 and AC-USE-21 (layout part). Part of the mutation suite.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use zookeepr_proto::layout::{
    DirFacts, Env, Facts, Inputs, Layout, LayoutError, Platform, SOCKET_MAX_BYTES, SocketSource, Untrusted, absolutize,
    check_dir, config_dir, hash8, is_absolute, normalize, normalize_windows_path, resolve, state_dir,
    wsl_instance_root,
};

const UID: u32 = 1000;

#[derive(Default)]
struct Fake {
    dirs: HashMap<String, DirFacts>,
    links: HashMap<String, String>,
    drvfs: Vec<String>,
    seen: RefCell<Vec<String>>,
}

impl Fake {
    fn dir(mut self, path: &str, uid: u32, mode: u32) -> Self {
        self.dirs.insert(
            path.into(),
            DirFacts {
                is_dir: true,
                uid,
                mode,
            },
        );
        self
    }

    fn file(mut self, path: &str) -> Self {
        self.dirs.insert(
            path.into(),
            DirFacts {
                is_dir: false,
                uid: UID,
                mode: 0o100_700,
            },
        );
        self
    }

    fn link(mut self, from: &str, to: &str) -> Self {
        self.links.insert(from.into(), to.into());
        self
    }

    fn drvfs(mut self, prefix: &str) -> Self {
        self.drvfs.push(prefix.into());
        self
    }

    fn touched_under(&self, prefix: &str) -> Vec<String> {
        self.seen
            .borrow()
            .iter()
            .filter(|p| p.starts_with(prefix))
            .cloned()
            .collect()
    }
}

impl Facts for Fake {
    fn uid(&self) -> u32 {
        UID
    }

    fn stat(&self, path: &str) -> Option<DirFacts> {
        self.seen.borrow_mut().push(path.into());
        let target = self.links.get(path).map_or(path, String::as_str);
        self.dirs.get(target).copied()
    }

    fn canonicalize(&self, path: &str) -> Option<String> {
        self.seen.borrow_mut().push(path.into());
        match self.links.get(path) {
            Some(target) => Some(target.clone()),
            None => self.dirs.contains_key(path).then(|| path.to_owned()),
        }
    }

    fn on_drvfs(&self, path: &str) -> bool {
        self.seen.borrow_mut().push(path.into());
        self.drvfs
            .iter()
            .any(|d| path == d || path.starts_with(&format!("{d}/")))
    }
}

fn run(platform: Platform, env: &Env, facts: &Fake) -> Result<Layout, LayoutError> {
    let cwd = if platform == Platform::Windows {
        "C:\\work"
    } else {
        "/work"
    };
    resolve(&Inputs {
        platform,
        env,
        cwd,
        facts,
    })
}

fn linux(env: &Env, facts: &Fake) -> Layout {
    run(Platform::Linux, env, facts).expect("layout")
}

fn p(s: &str) -> PathBuf {
    PathBuf::from(s)
}

fn home_env() -> Env {
    Env::new().with("HOME", "/home/u")
}

#[test]
fn isolated_layout_table() {
    // AC-ENV-01 and AC-SEC-02 isolated precedence: XDG values are present but never consulted.
    let env = Env::new()
        .with("ZOOKEEPR_HOME", "/tmp/zk/h")
        .with("HOME", "/home/u")
        .with("XDG_RUNTIME_DIR", "/run/user/1000")
        .with("XDG_STATE_HOME", "/home/u/xs")
        .with("CLAUDE_CONFIG_DIR", "/x");
    let facts = Fake::default().dir("/run/user/1000", UID, 0o700);
    let l = linux(&env, &facts);
    assert_eq!(l.home, Some(p("/tmp/zk/h")));
    assert!(l.is_isolated());
    assert_eq!(l.config, p("/tmp/zk/h/config"));
    assert_eq!(l.state, p("/tmp/zk/h/state"));
    assert_eq!(l.run, p("/tmp/zk/h/run"));
    assert_eq!(l.socket, p("/tmp/zk/h/run/core.sock"));
    assert_eq!(l.socket_source, SocketSource::Home);
    assert_eq!(l.reporter_stamp("t_7a01c3e2"), p("/tmp/zk/h/run/sl-t_7a01c3e2"));
    assert_eq!(l.data, p("/tmp/zk/h"));
    assert_eq!(l.core, p("/tmp/zk/h/core"));
    assert_eq!(l.core_version_dir("0.4.0+1a2b3c4d"), p("/tmp/zk/h/core/0.4.0-1a2b3c4d"));
    assert_eq!(l.bin_link(), p("/tmp/zk/h/bin/zookeepr"));
    assert_eq!(l.skills.claude, p("/tmp/zk/h/skills/claude/zookeepr"));
    assert_eq!(l.skills.agents, p("/tmp/zk/h/skills/agents/zookeepr"));
    assert_eq!(l.providers.claude, p("/tmp/zk/h/providers/claude"));
    assert_eq!(l.providers.codex, p("/tmp/zk/h/providers/codex"));
    assert_eq!(l.providers.copilot, p("/tmp/zk/h/providers/copilot"));
    assert_eq!(l.core_log(), p("/tmp/zk/h/state/core.log"));
    assert_eq!(l.core_lock(), p("/tmp/zk/h/state/core.lock"));
    assert_eq!(l.spawn_lock(), p("/tmp/zk/h/state/spawn.lock"));
    assert_eq!(l.instance8, hash8("/tmp/zk/h"));
    assert_eq!(l.unit_prefix(), format!("zookeepr-core-{}", hash8("/tmp/zk/h")));
    assert_eq!(
        l.unit_name("0.4.0+1a2b3c4d"),
        format!("zookeepr-core-{}-0.4.0-1a2b3c4d", hash8("/tmp/zk/h"))
    );
    assert!(!l.real_home && !l.network);
    assert!(facts.touched_under("/run/user").is_empty(), "{:?}", facts.seen.borrow());
    assert!(facts.touched_under("/home/u").is_empty(), "{:?}", facts.seen.borrow());

    // A relative home is resolved against the working directory first; `.`/`..`/trailing separators fold.
    let rel = linux(&Env::new().with("ZOOKEEPR_HOME", "./a/../h/"), &Fake::default());
    assert_eq!(rel.home, Some(p("/work/h")));
    assert_eq!(rel.socket, p("/work/h/run/core.sock"));
    assert_eq!(rel.instance8, hash8("/work/h"));

    // Two homes never share a unit.
    let other = linux(&Env::new().with("ZOOKEEPR_HOME", "/tmp/zk/h2"), &Fake::default());
    assert_ne!(other.unit_prefix(), l.unit_prefix());
}

#[test]
fn state_dir_equals_layout_state_without_facts() {
    // The app's `ui.json` directory (M1.U3): the same value `resolve` reports, for every root rule.
    let cases = [
        (
            Platform::Linux,
            Env::new().with("ZOOKEEPR_HOME", "./a/../h/"),
            "/work/h/state",
        ),
        (Platform::Linux, home_env(), "/home/u/.local/state/zookeepr"),
        (
            Platform::Linux,
            home_env().with("XDG_STATE_HOME", "/xs"),
            "/xs/zookeepr",
        ),
        (Platform::Linux, home_env().with("ZOOKEEPR_STATE_DIR", "st"), "/work/st"),
        (Platform::Wsl, home_env(), "/home/u/.local/state/zookeepr"),
        (
            Platform::Windows,
            Env::new()
                .with("USERPROFILE", "C:\\Users\\u")
                .with("APPDATA", "C:\\Users\\u\\AppData\\Roaming")
                .with("LOCALAPPDATA", "C:\\Users\\u\\AppData\\Local"),
            "C:\\Users\\u\\AppData\\Local\\zookeepr",
        ),
    ];
    for (platform, env, want) in cases {
        let cwd = if platform == Platform::Windows {
            "C:\\work"
        } else {
            "/work"
        };
        let state = state_dir(platform, &env, cwd).expect("state dir");
        assert_eq!(state, p(want), "{platform:?} {env:?}");
        assert_eq!(state, run(platform, &env, &Fake::default()).expect("layout").state);
    }
    // A missing root variable is the same error as `resolve`'s.
    assert_eq!(
        state_dir(Platform::Linux, &Env::new(), "/work"),
        Err(LayoutError::MissingVar("HOME"))
    );
    // A socket that `resolve` refuses does not hide the state dir.
    let long = format!("/{}", "h".repeat(SOCKET_MAX_BYTES));
    let env = Env::new().with("ZOOKEEPR_HOME", &long);
    assert!(matches!(
        run(Platform::Linux, &env, &Fake::default()),
        Err(LayoutError::SocketTooLong { .. })
    ));
    assert_eq!(
        state_dir(Platform::Linux, &env, "/work"),
        Ok(p(&format!("{long}/state")))
    );
}

#[test]
fn config_dir_equals_layout_config_without_facts() {
    // The app's `config.toml` directory (M1.U24 reads `app.start_at_login`): the same value `resolve` reports.
    let cases = [
        (
            Platform::Linux,
            Env::new().with("ZOOKEEPR_HOME", "./a/../h/"),
            "/work/h/config",
        ),
        (Platform::Linux, home_env(), "/home/u/.config/zookeepr"),
        (
            Platform::Linux,
            home_env().with("XDG_CONFIG_HOME", "/xc"),
            "/xc/zookeepr",
        ),
        (
            Platform::Windows,
            Env::new()
                .with("USERPROFILE", "C:\\Users\\u")
                .with("APPDATA", "C:\\Users\\u\\AppData\\Roaming")
                .with("LOCALAPPDATA", "C:\\Users\\u\\AppData\\Local"),
            "C:\\Users\\u\\AppData\\Roaming\\zookeepr",
        ),
    ];
    for (platform, env, want) in cases {
        let cwd = if platform == Platform::Windows {
            "C:\\work"
        } else {
            "/work"
        };
        let config = config_dir(platform, &env, cwd).expect("config dir");
        assert_eq!(config, p(want), "{platform:?} {env:?}");
        assert_eq!(config, run(platform, &env, &Fake::default()).expect("layout").config);
    }
    assert_eq!(
        config_dir(Platform::Linux, &Env::new(), "/work"),
        Err(LayoutError::MissingVar("HOME"))
    );
}

#[test]
fn default_layout_per_os() {
    // AC-ENV-02, Linux defaults.
    let l = linux(&home_env(), &Fake::default());
    assert_eq!(l.home, None);
    assert!(!l.is_isolated());
    assert_eq!(l.config, p("/home/u/.config/zookeepr"));
    assert_eq!(l.state, p("/home/u/.local/state/zookeepr"));
    assert_eq!(l.data, p("/home/u/.local/share/zookeepr"));
    assert_eq!(l.core, p("/home/u/.local/share/zookeepr/core"));
    assert_eq!(l.socket, p("/home/u/.local/state/zookeepr/run/core.sock"));
    assert_eq!(l.skills.claude, p("/home/u/.claude/skills/zookeepr"));
    assert_eq!(l.skills.agents, p("/home/u/.agents/skills/zookeepr"));
    assert_eq!(l.instance8, hash8("/home/u/.local/state/zookeepr"));
    assert!(l.real_home && l.network);

    // XDG overrides; relative XDG values are ignored (XDG Base Directory rule).
    let env = home_env()
        .with("XDG_CONFIG_HOME", "/c")
        .with("XDG_STATE_HOME", "/s/")
        .with("XDG_DATA_HOME", "/d");
    let l = linux(&env, &Fake::default());
    assert_eq!(l.config, p("/c/zookeepr"));
    assert_eq!(l.state, p("/s/zookeepr"));
    assert_eq!(l.core, p("/d/zookeepr/core"));
    assert_eq!(l.socket, p("/s/zookeepr/run/core.sock"));
    let env = home_env()
        .with("XDG_CONFIG_HOME", "c")
        .with("XDG_STATE_HOME", "s")
        .with("XDG_DATA_HOME", "d");
    assert_eq!(linux(&env, &Fake::default()), linux(&home_env(), &Fake::default()));

    // The launcher's ZOOKEEPR_STATE_DIR names the state dir (and so the fallback socket) of a detached daemon.
    let l = linux(&home_env().with("ZOOKEEPR_STATE_DIR", "/st/zk"), &Fake::default());
    assert_eq!(l.state, p("/st/zk"));
    assert_eq!(l.socket, p("/st/zk/run/core.sock"));
    assert_eq!(l.instance8, hash8("/st/zk"));
    assert_eq!(
        linux(&home_env().with("ZOOKEEPR_STATE_DIR", "st"), &Fake::default()).state,
        p("/work/st")
    );

    // WSL: the versioned core always lives under ~/.local/share/zookeepr (D54, AC-WSL-27).
    let l = run(Platform::Wsl, &home_env().with("XDG_DATA_HOME", "/d"), &Fake::default()).expect("wsl");
    assert_eq!(l.data, p("/home/u/.local/share/zookeepr"));
    assert_eq!(l.core, p("/home/u/.local/share/zookeepr/core"));
    assert_eq!(l.bin_link(), p("/home/u/.local/share/zookeepr/bin/zookeepr"));
    assert_eq!(l.platform, Platform::Wsl);

    // Windows defaults.
    let env = Env::new()
        .with("USERPROFILE", "C:\\Users\\u")
        .with("APPDATA", "C:\\Users\\u\\AppData\\Roaming")
        .with("LOCALAPPDATA", "C:\\Users\\u\\AppData\\Local")
        .with("XDG_RUNTIME_DIR", "/run/user/1000");
    let facts = Fake::default().dir("/run/user/1000", UID, 0o700).drvfs("C:");
    let w = run(Platform::Windows, &env, &facts).expect("windows");
    assert_eq!(w.config, p("C:\\Users\\u\\AppData\\Roaming\\zookeepr"));
    assert_eq!(w.state, p("C:\\Users\\u\\AppData\\Local\\zookeepr"));
    assert_eq!(w.run, p("C:\\Users\\u\\AppData\\Local\\zookeepr\\run"));
    assert_eq!(w.socket, p("C:\\Users\\u\\AppData\\Local\\zookeepr\\run\\core.sock"));
    assert_eq!(w.socket_source, SocketSource::StateRun);
    assert_eq!(w.core, p("C:\\Users\\u\\AppData\\Local\\zookeepr\\core"));
    assert!(
        facts.seen.borrow().is_empty(),
        "Windows asks no unix facts: {:?}",
        facts.seen.borrow()
    );

    // Missing platform variables are loud.
    assert_eq!(
        run(Platform::Linux, &Env::new(), &Fake::default()),
        Err(LayoutError::MissingVar("HOME"))
    );
    assert_eq!(
        run(Platform::Linux, &Env::new().with("HOME", "home/u"), &Fake::default()),
        Err(LayoutError::MissingVar("HOME"))
    );
    assert_eq!(
        run(Platform::Windows, &env.without("APPDATA"), &Fake::default()),
        Err(LayoutError::MissingVar("APPDATA"))
    );
    assert_eq!(
        run(Platform::Windows, &env.without("LOCALAPPDATA"), &Fake::default()),
        Err(LayoutError::MissingVar("LOCALAPPDATA"))
    );
    assert_eq!(
        run(Platform::Windows, &env.without("USERPROFILE"), &Fake::default()),
        Err(LayoutError::MissingVar("USERPROFILE"))
    );
}

#[test]
fn socket_precedence() {
    // AC-ENV-04: (1) ZOOKEEPR_SOCKET, (2) <h>/run, (3) trusted runtime dir, (4) <state>/run.
    let rt = Fake::default().dir("/run/user/1000", UID, 0o700);
    let all = home_env()
        .with("ZOOKEEPR_SOCKET", "/sock/s.sock")
        .with("ZOOKEEPR_HOME", "/h")
        .with("XDG_RUNTIME_DIR", "/run/user/1000");
    let l = linux(&all, &rt);
    assert_eq!(
        (l.socket, l.run, l.socket_source),
        (p("/sock/s.sock"), p("/sock"), SocketSource::Explicit)
    );
    let l = linux(&all.without("ZOOKEEPR_SOCKET"), &rt);
    assert_eq!((l.socket, l.socket_source), (p("/h/run/core.sock"), SocketSource::Home));
    let l = linux(&all.without("ZOOKEEPR_SOCKET").without("ZOOKEEPR_HOME"), &rt);
    assert_eq!(
        (l.socket.clone(), l.run.clone(), l.socket_source),
        (
            p("/run/user/1000/zookeepr/core.sock"),
            p("/run/user/1000/zookeepr"),
            SocketSource::Runtime
        )
    );
    assert_eq!(l.reporter_stamp("t1"), p("/run/user/1000/zookeepr/sl-t1"));
    let l = linux(&home_env(), &rt);
    assert_eq!(
        (l.socket, l.socket_source),
        (p("/home/u/.local/state/zookeepr/run/core.sock"), SocketSource::StateRun)
    );

    // A relative ZOOKEEPR_SOCKET resolves against the working directory; an empty one counts as unset.
    assert_eq!(
        linux(&home_env().with("ZOOKEEPR_SOCKET", "s/core.sock"), &rt).socket,
        p("/work/s/core.sock")
    );
    assert_eq!(
        linux(&home_env().with("ZOOKEEPR_SOCKET", ""), &rt).socket_source,
        SocketSource::StateRun
    );

    // The explicit socket's directory is the managed caller's business: not owner-checked here.
    let foreign = Fake::default().dir("/sock", 0, 0o755);
    assert_eq!(
        linux(&home_env().with("ZOOKEEPR_SOCKET", "/sock/s.sock"), &foreign).socket,
        p("/sock/s.sock")
    );

    // Windows: ZOOKEEPR_SOCKET and ZOOKEEPR_HOME win the same way.
    let win = Env::new().with("ZOOKEEPR_HOME", "C:\\zk\\h");
    let w = run(Platform::Windows, &win, &Fake::default()).expect("win home");
    assert_eq!(
        (w.socket, w.socket_source),
        (p("C:\\zk\\h\\run\\core.sock"), SocketSource::Home)
    );
    let w = run(
        Platform::Windows,
        &win.with("ZOOKEEPR_SOCKET", "D:/s/core.sock"),
        &Fake::default(),
    )
    .expect("win");
    assert_eq!(w.socket, p("D:\\s\\core.sock"));
}

#[test]
fn wslg_runtime_dir_rejected() {
    // AC-ENV-05 (unit), AC-WSL-06 (unit), AC-SEC-02: under /mnt/wslg is never trusted, even owned and 0700.
    let fallback = p("/home/u/.local/state/zookeepr/run/core.sock");
    let env = home_env().with("XDG_RUNTIME_DIR", "/mnt/wslg/runtime-dir");
    let facts = Fake::default().dir("/mnt/wslg/runtime-dir", UID, 0o700);
    assert_eq!(run(Platform::Wsl, &env, &facts).expect("wsl").socket, fallback);

    let env = home_env().with("XDG_RUNTIME_DIR", "/run/user/1000");
    let facts = Fake::default()
        .dir("/mnt/wslg/runtime-dir", UID, 0o700)
        .link("/run/user/1000", "/mnt/wslg/runtime-dir");
    assert_eq!(run(Platform::Wsl, &env, &facts).expect("wsl").socket, fallback);

    let facts = Fake::default().dir("/mnt/wslg", UID, 0o700);
    assert_eq!(
        linux(&home_env().with("XDG_RUNTIME_DIR", "/mnt/wslg"), &facts).socket,
        fallback
    );

    // Only the /mnt/wslg tree itself: a sibling with the same prefix is fine.
    let facts = Fake::default().dir("/mnt/wslg2", UID, 0o700);
    assert_eq!(
        linux(&home_env().with("XDG_RUNTIME_DIR", "/mnt/wslg2"), &facts).socket,
        p("/mnt/wslg2/zookeepr/core.sock")
    );

    // A symlink to a trusted dir outside /mnt/wslg is accepted.
    let facts = Fake::default()
        .dir("/run/user/1000", UID, 0o700)
        .link("/rt", "/run/user/1000");
    let l = linux(&home_env().with("XDG_RUNTIME_DIR", "/rt"), &facts);
    assert_eq!(
        (l.socket, l.socket_source),
        (p("/rt/zookeepr/core.sock"), SocketSource::Runtime)
    );
}

#[test]
fn runtime_dir_checks() {
    // AC-ENV-06: unset, missing, foreign, 0755, a file or relative all fall through to rule (4) without error.
    let fallback = p("/home/u/.local/state/zookeepr/run/core.sock");
    let with_rt = |v: &str| home_env().with("XDG_RUNTIME_DIR", v);
    let cases = [
        (home_env(), Fake::default()),
        (with_rt("/run/user/1000"), Fake::default()),
        (
            with_rt("/run/user/1000"),
            Fake::default().dir("/run/user/1000", 0, 0o700),
        ),
        (
            with_rt("/run/user/1000"),
            Fake::default().dir("/run/user/1000", UID, 0o755),
        ),
        (
            with_rt("/run/user/1000"),
            Fake::default().dir("/run/user/1000", UID, 0o710),
        ),
        (with_rt("/run/user/1000"), Fake::default().file("/run/user/1000")),
        (
            with_rt("run/user/1000"),
            Fake::default().dir("/work/run/user/1000", UID, 0o700),
        ),
    ];
    for (i, (env, facts)) in cases.iter().enumerate() {
        let l = linux(env, facts);
        assert_eq!(
            (l.socket, l.socket_source),
            (fallback.clone(), SocketSource::StateRun),
            "case {i}"
        );
    }
    // Only the permission bits count: a directory st_mode of 040700 is trusted.
    let l = linux(
        &with_rt("/run/user/1000"),
        &Fake::default().dir("/run/user/1000", UID, 0o040_700),
    );
    assert_eq!(l.socket_source, SocketSource::Runtime);
}

#[test]
fn state_run_dir_owner_checked() {
    // AC-ENV-07 (unit, injected owner): an existing fallback dir owned by another uid fails resolution, naming it.
    let env = Env::new().with("HOME", "/t/home").with("XDG_STATE_HOME", "/t/xs");
    let run_dir = "/t/xs/zookeepr/run";
    let err = |facts: Fake| run(Platform::Linux, &env, &facts).expect_err("untrusted");
    assert_eq!(
        err(Fake::default().dir(run_dir, 0, 0o700)),
        LayoutError::UntrustedRunDir {
            path: run_dir.into(),
            reason: Untrusted::Owner {
                found: 0,
                expected: UID
            }
        }
    );
    assert_eq!(
        err(Fake::default().dir(run_dir, UID, 0o755)),
        LayoutError::UntrustedRunDir {
            path: run_dir.into(),
            reason: Untrusted::Mode(0o755)
        }
    );
    assert_eq!(
        err(Fake::default().file(run_dir)),
        LayoutError::UntrustedRunDir {
            path: run_dir.into(),
            reason: Untrusted::NotDir
        }
    );
    // Missing (created later, 0700) or already ours and 0700: fine.
    assert_eq!(linux(&env, &Fake::default()).run, p(run_dir));
    assert_eq!(linux(&env, &Fake::default().dir(run_dir, UID, 0o700)).run, p(run_dir));

    // AC-SEC-02 loud failure: an isolated <h>/run with mode 0755 or another owner.
    let iso = Env::new().with("ZOOKEEPR_HOME", "/h");
    assert!(matches!(
        run(Platform::Linux, &iso, &Fake::default().dir("/h/run", UID, 0o755)),
        Err(LayoutError::UntrustedRunDir {
            reason: Untrusted::Mode(0o755),
            ..
        })
    ));
    assert!(matches!(
        run(Platform::Linux, &iso, &Fake::default().dir("/h/run", 7, 0o700)),
        Err(LayoutError::UntrustedRunDir {
            reason: Untrusted::Owner { found: 7, .. },
            ..
        })
    ));

    // The zookeepr dir inside a trusted runtime dir is checked too.
    let facts = Fake::default()
        .dir("/run/user/1000", UID, 0o700)
        .dir("/run/user/1000/zookeepr", 0, 0o777);
    assert!(matches!(
        run(
            Platform::Linux,
            &home_env().with("XDG_RUNTIME_DIR", "/run/user/1000"),
            &facts
        ),
        Err(LayoutError::UntrustedRunDir { .. })
    ));
}

#[test]
fn check_dir_rules() {
    let d = |is_dir, uid, mode| DirFacts { is_dir, uid, mode };
    assert_eq!(check_dir(d(true, UID, 0o700), UID), Ok(()));
    assert_eq!(check_dir(d(true, UID, 0o040_700), UID), Ok(()));
    assert_eq!(check_dir(d(false, UID, 0o700), UID), Err(Untrusted::NotDir));
    assert_eq!(
        check_dir(d(true, 0, 0o700), UID),
        Err(Untrusted::Owner {
            found: 0,
            expected: UID
        })
    );
    assert_eq!(check_dir(d(true, UID, 0o600), UID), Err(Untrusted::Mode(0o600)));
    assert_eq!(check_dir(d(true, UID, 0o701), UID), Err(Untrusted::Mode(0o701)));
}

#[test]
fn socket_len_lt_108_bytes_incl_nul() {
    // AC-ENV-08, AC-SEC-06 boundary: 106 bytes accepted, 107 rejected, counted in UTF-8 bytes.
    let sock = |path: &str| {
        run(
            Platform::Linux,
            &home_env().with("ZOOKEEPR_SOCKET", path),
            &Fake::default(),
        )
    };
    let ok = format!("/{}", "a".repeat(105));
    assert_eq!(ok.len(), SOCKET_MAX_BYTES);
    assert_eq!(sock(&ok).expect("106 bytes").socket, p(&ok));
    let long = format!("/{}", "a".repeat(106));
    assert_eq!(
        sock(&long),
        Err(LayoutError::SocketTooLong {
            path: long.clone(),
            bytes: 107
        })
    );

    let giraffe = "Тест-🦒".repeat(8);
    let ok = format!("/{giraffe}a");
    assert_eq!(ok.len(), 106);
    assert!(sock(&ok).is_ok());
    let long = format!("/{giraffe}ab");
    assert_eq!(long.len(), 107);
    assert!(long.chars().count() < 107);
    let e = sock(&long).expect_err("107 bytes");
    let text = e.to_string();
    assert!(
        text.contains(&long) && text.contains("107 bytes") && text.contains("108 with the NUL"),
        "{text}"
    );
    assert!(text.contains("limit is 106 bytes"), "{text}");

    // Rule (2): <h>/run/core.sock is measured the same way.
    let h = format!("/{}", "h".repeat(SOCKET_MAX_BYTES - 15));
    assert!(run(Platform::Linux, &Env::new().with("ZOOKEEPR_HOME", &h), &Fake::default()).is_ok());
    let h = format!("{h}x");
    assert!(matches!(
        run(Platform::Linux, &Env::new().with("ZOOKEEPR_HOME", &h), &Fake::default()),
        Err(LayoutError::SocketTooLong { bytes: 107, .. })
    ));
}

#[test]
fn socket_path_byte_limit() {
    // AC-WSL-16 (a), AC-SEC-06 non-ASCII: the Windows platform default with injected non-ASCII profiles.
    for local in [
        "C:\\Users\\Zoë-Δοκιμή\\AppData\\Local",
        "C:\\Users\\Zoë-测试\\AppData\\Local",
    ] {
        let env = Env::new()
            .with("USERPROFILE", "C:\\Users\\x")
            .with("APPDATA", "C:\\Users\\x\\AppData\\Roaming")
            .with("LOCALAPPDATA", local);
        let w = run(Platform::Windows, &env, &Fake::default()).expect("fits");
        let expected = format!("{local}\\zookeepr\\run\\core.sock");
        assert!(expected.len() <= SOCKET_MAX_BYTES);
        assert_eq!(w.socket, p(&expected));
    }
    let local = format!("C:\\Users\\{}\\AppData\\Local", "Zoë".repeat(20));
    let env = Env::new()
        .with("USERPROFILE", "C:\\Users\\x")
        .with("APPDATA", "C:\\Users\\x\\AppData\\Roaming")
        .with("LOCALAPPDATA", &local);
    let path = format!("{local}\\zookeepr\\run\\core.sock");
    assert_eq!(
        run(Platform::Windows, &env, &Fake::default()),
        Err(LayoutError::SocketTooLong {
            bytes: path.len(),
            path
        })
    );
}

#[test]
fn drvfs_socket_rejected() {
    // AC-ENV-10: a socket on drvfs/9p is refused and the message names the path.
    let facts = Fake::default().drvfs("/mnt/c");
    let e = run(
        Platform::Wsl,
        &home_env().with("ZOOKEEPR_SOCKET", "/mnt/c/zk/core.sock"),
        &facts,
    )
    .expect_err("drvfs");
    assert_eq!(
        e,
        LayoutError::SocketOnDrvfs {
            path: "/mnt/c/zk/core.sock".into()
        }
    );
    assert!(e.to_string().contains("/mnt/c/zk/core.sock"));
    let e = run(Platform::Wsl, &home_env().with("XDG_STATE_HOME", "/mnt/c/st"), &facts).expect_err("drvfs state");
    assert_eq!(
        e,
        LayoutError::SocketOnDrvfs {
            path: "/mnt/c/st/zookeepr/run/core.sock".into()
        }
    );
    // A drvfs mount elsewhere does not matter.
    assert!(run(Platform::Wsl, &home_env(), &facts).is_ok());
}

#[test]
fn allow_flags_only_exact_1() {
    // AC-ENV-12: in isolated mode only the exact value "1" turns real-home discovery or network back on.
    let base = Env::new().with("ZOOKEEPR_HOME", "/h").with("HOME", "/home/u");
    for v in ["", "0", "true", "yes", " 1", "1 ", "11"] {
        let env = base
            .clone()
            .with("ZOOKEEPR_ALLOW_REAL_HOME", v)
            .with("ZOOKEEPR_ALLOW_NETWORK", v);
        let l = linux(&env, &Fake::default());
        assert!(!l.real_home && !l.network, "{v:?}");
        assert_eq!(l.providers.claude, p("/h/providers/claude"), "{v:?}");
    }
    let l = linux(&base.clone().with("ZOOKEEPR_ALLOW_NETWORK", "1"), &Fake::default());
    assert!(l.network && !l.real_home);
    assert_eq!(l.providers.codex, p("/h/providers/codex"));

    let l = linux(&base.clone().with("ZOOKEEPR_ALLOW_REAL_HOME", "1"), &Fake::default());
    assert!(l.real_home && !l.network);
    assert_eq!(l.providers.claude, p("/home/u/.claude"));
    assert_eq!(l.providers.codex, p("/home/u/.codex"));
    // Skill roots stay inside the home either way.
    assert_eq!(l.skills.claude, p("/h/skills/claude/zookeepr"));
    // Real-home discovery needs a real home.
    assert_eq!(
        run(
            Platform::Linux,
            &base.without("HOME").with("ZOOKEEPR_ALLOW_REAL_HOME", "1"),
            &Fake::default()
        ),
        Err(LayoutError::MissingVar("HOME"))
    );
}

#[test]
fn wsl_instance_root_full_path_hash() {
    // AC-ENV-14, AC-WSL-31.
    let a = wsl_instance_root("/home/u", "C:\\dev\\a\\.dev-home");
    let b = wsl_instance_root("/home/u", "C:\\dev\\b\\.dev-home");
    assert_eq!(a, format!("/home/u/.zookeepr-home/{}", hash8("c:\\dev\\a\\.dev-home")));
    assert_ne!(a, b, "same basename, different paths");
    assert_eq!(wsl_instance_root("/home/u", "C:\\dev\\a\\.dev-home\\"), a);
    assert_eq!(wsl_instance_root("/home/u", "C:/dev/a/.dev-home"), a);
    assert_eq!(wsl_instance_root("/home/u/", "c:\\DEV\\a\\.\\.dev-home"), a);
    assert_eq!(normalize_windows_path("C:/Dev//A/"), "c:\\dev\\a");
    assert_eq!(normalize_windows_path("\\\\server\\share\\x\\"), "\\\\server\\share\\x");
    let root = a.rsplit('/').next().expect("hash");
    assert_eq!(root.len(), 8);
    assert!(root.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
}

#[test]
fn skill_roots() {
    // AC-SKILL-02.
    let l = linux(&home_env().with("CLAUDE_CONFIG_DIR", "/x"), &Fake::default());
    assert_eq!(l.skills.claude, p("/x/skills/zookeepr"));
    assert_eq!(l.skills.agents, p("/home/u/.agents/skills/zookeepr"));
    let env = Env::new()
        .with("USERPROFILE", "C:\\Users\\u")
        .with("APPDATA", "C:\\Users\\u\\AppData\\Roaming")
        .with("LOCALAPPDATA", "C:\\Users\\u\\AppData\\Local");
    let w = run(Platform::Windows, &env, &Fake::default()).expect("windows");
    assert_eq!(w.skills.claude, p("C:\\Users\\u\\.claude\\skills\\zookeepr"));
    assert_eq!(w.skills.agents, p("C:\\Users\\u\\.agents\\skills\\zookeepr"));
    let iso = linux(
        &home_env().with("CLAUDE_CONFIG_DIR", "/x").with("ZOOKEEPR_HOME", "/h"),
        &Fake::default(),
    );
    assert_eq!(iso.skills.claude, p("/h/skills/claude/zookeepr"));
    assert_eq!(iso.skills.agents, p("/h/skills/agents/zookeepr"));
}

#[test]
fn provider_roots_never_unc() {
    // AC-USE-21 (layout part).
    let l = linux(
        &home_env()
            .with("CLAUDE_CONFIG_DIR", "/cc")
            .with("CODEX_HOME", "/cx")
            .with("COPILOT_HOME", "/cp"),
        &Fake::default(),
    );
    assert_eq!(
        (l.providers.claude, l.providers.codex, l.providers.copilot),
        (p("/cc"), p("/cx"), p("/cp"))
    );
    let l = linux(&home_env(), &Fake::default());
    assert_eq!(l.providers.copilot, p("/home/u/.copilot"));

    let win = Env::new()
        .with("USERPROFILE", "C:\\Users\\u")
        .with("APPDATA", "C:\\Users\\u\\AppData\\Roaming")
        .with("LOCALAPPDATA", "C:\\Users\\u\\AppData\\Local");
    let w = run(Platform::Windows, &win, &Fake::default()).expect("windows");
    assert_eq!(w.providers.codex, p("C:\\Users\\u\\.codex"));
    for (key, value) in [
        ("USERPROFILE", "\\\\wsl.localhost\\Ubuntu\\home\\u"),
        ("CODEX_HOME", "//wsl$/Ubuntu/home/u/.codex"),
        ("CLAUDE_CONFIG_DIR", "\\\\?\\UNC\\wsl.localhost\\Ubuntu\\c"),
        ("COPILOT_HOME", "\\\\WSL$\\Ubuntu\\cp"),
    ] {
        let e = run(Platform::Windows, &win.clone().with(key, value), &Fake::default()).expect_err(key);
        assert!(matches!(&e, LayoutError::UncRoot { .. }), "{key}: {e:?}");
        assert!(e.to_string().contains("UNC"), "{e}");
    }
    // A plain network share that is not WSL is allowed.
    assert!(
        run(
            Platform::Windows,
            &win.with("CODEX_HOME", "\\\\nas\\c"),
            &Fake::default()
        )
        .is_ok()
    );
}

#[test]
fn windows_default_run_dir() {
    // AC-SEC-04 (layout part): without ZOOKEEPR_HOME the run dir is %LOCALAPPDATA%\zookeepr\run.
    let env = Env::new()
        .with("USERPROFILE", "C:\\Users\\u")
        .with("APPDATA", "C:\\Users\\u\\AppData\\Roaming")
        .with("LOCALAPPDATA", "C:\\Users\\u\\AppData\\Local\\");
    let w = run(Platform::Windows, &env, &Fake::default()).expect("windows");
    assert_eq!(w.run, p("C:\\Users\\u\\AppData\\Local\\zookeepr\\run"));
    let w = run(
        Platform::Windows,
        &env.with("ZOOKEEPR_STATE_DIR", "st"),
        &Fake::default(),
    )
    .expect("override");
    assert_eq!(w.socket, p("C:\\work\\st\\run\\core.sock"));
}

#[test]
fn path_helpers() {
    use Platform::{Linux, Windows, Wsl};
    assert!(is_absolute(Linux, "/a") && is_absolute(Wsl, "/"));
    assert!(!is_absolute(Linux, "a/b") && !is_absolute(Linux, "C:\\a") && !is_absolute(Linux, ""));
    assert!(is_absolute(Windows, "C:\\a") && is_absolute(Windows, "c:/a") && is_absolute(Windows, "\\\\srv\\s"));
    assert!(is_absolute(Windows, "//srv/s"));
    assert!(!is_absolute(Windows, "C:a") && !is_absolute(Windows, "\\a") && !is_absolute(Windows, "a\\b"));
    assert!(!is_absolute(Windows, "1:\\a") && !is_absolute(Windows, "C") && !is_absolute(Windows, ""));

    assert_eq!(normalize(Linux, "/a//b/./c/../d/"), "/a/b/d");
    assert_eq!(normalize(Linux, "/../a"), "/a");
    assert_eq!(normalize(Linux, "/"), "/");
    assert_eq!(
        normalize(Linux, "a\\b"),
        "a\\b",
        "backslash is not a separator on Linux"
    );
    assert_eq!(normalize(Windows, "C:/a\\\\b\\"), "C:\\a\\b");
    assert_eq!(normalize(Windows, "//srv/share/x"), "\\\\srv\\share\\x");
    assert_eq!(normalize(Windows, "\\a"), "\\a");
    assert_eq!(
        normalize(Windows, "C:\\..\\x"),
        "C:\\x",
        "the drive is a root, not a component"
    );
    assert_eq!(normalize(Windows, "1:\\..\\x"), "x", "only letters are drives");
    assert_eq!(normalize(Linux, "a:/b"), "a:/b", "no drives on Linux");

    assert_eq!(absolutize(Linux, "/w", "x/y"), "/w/x/y");
    assert_eq!(absolutize(Linux, "/w", "/x/../y"), "/y");
    assert_eq!(absolutize(Windows, "C:\\w", "x/y"), "C:\\w\\x\\y");
    assert_eq!(absolutize(Windows, "C:\\w", "D:\\y"), "D:\\y");

    assert_eq!(hash8(""), "811c9dc5");
    assert_eq!(hash8("a"), "e40c292c");
    assert_eq!(hash8("foobar"), "bf9cf968");

    assert_eq!(Platform::detect(true, Some("Ubuntu")), Windows);
    assert_eq!(Platform::detect(false, Some("Ubuntu")), Wsl);
    assert_eq!(Platform::detect(false, Some("")), Linux);
    assert_eq!(Platform::detect(false, None), Linux);
}

#[test]
fn env_values() {
    let env = Env::new().with("A", "1").with("B", "");
    assert_eq!(env.get("A"), Some("1"));
    assert_eq!(env.get("B"), None, "empty counts as unset");
    assert_eq!(env.get("C"), None);
    assert_eq!(env.without("A").get("A"), None);
    assert_eq!(env.get("A"), Some("1"), "without copies");
}

#[test]
fn error_messages_name_the_problem() {
    let cases = [
        (LayoutError::MissingVar("HOME"), "$HOME must be set to an absolute path"),
        (
            LayoutError::NotUnicode("ZOOKEEPR_HOME"),
            "$ZOOKEEPR_HOME is not valid Unicode",
        ),
        (
            LayoutError::SocketOnDrvfs {
                path: "/mnt/c/s".into(),
            },
            "socket path /mnt/c/s is on drvfs/9p; sockets must be on a Linux filesystem",
        ),
        (
            LayoutError::UntrustedRunDir {
                path: "/r".into(),
                reason: Untrusted::NotDir,
            },
            "run dir /r is not a directory",
        ),
        (
            LayoutError::UntrustedRunDir {
                path: "/r".into(),
                reason: Untrusted::Owner {
                    found: 0,
                    expected: 1000,
                },
            },
            "run dir /r is owned by uid 0, expected 1000",
        ),
        (
            LayoutError::UntrustedRunDir {
                path: "/r".into(),
                reason: Untrusted::Mode(0o040_755),
            },
            "run dir /r has mode 0755, expected 0700",
        ),
        (
            LayoutError::UncRoot {
                path: "\\\\wsl$\\x".into(),
            },
            "root \\\\wsl$\\x is a UNC path; roots must be local to the environment",
        ),
        (
            LayoutError::Io {
                path: "/p".into(),
                error: "denied".into(),
            },
            "/p: denied",
        ),
        (
            LayoutError::SocketTooLong {
                path: "/s".into(),
                bytes: 107,
            },
            "socket path /s is 107 bytes (108 with the NUL terminator); the limit is 106 bytes",
        ),
    ];
    for (e, text) in cases {
        assert_eq!(e.to_string(), text);
    }
}
