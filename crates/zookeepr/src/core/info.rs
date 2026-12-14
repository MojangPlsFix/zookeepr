//! Facts the daemon reports about itself: `welcome`, `refused`, `core.status` and the `events.subscribe`
//! snapshot's `core` banner (PLAN §Handshake, §Requests). Values come from the IO shell; shaping them is pure.

use serde_json::{Map, Value};
use zookeepr_proto::handshake::{EnvInfo, EnvKind, PROTO, Persistence, Refused, RefusedCode, Welcome};
use zookeepr_proto::layout::{Layout, Platform};
use zookeepr_proto::mgmt::{CoreStatus, StartClass};
use zookeepr_proto::msg::CoreEvent;

/// The libghostty-vt version the daemon's terminals use (D16).
pub const GHOSTTY_VERSION: &str = "1.1.0";

/// The daemon's build id. The `+<hash8>` suffix of the versioned copy arrives with the launcher (M1.D5).
pub const BUILD: &str = env!("CARGO_PKG_VERSION");

/// Test hook (`test-hooks` builds only): the daemon speaks this protocol number instead of [`PROTO`].
pub const PROTO_HOOK: &str = "ZOOKEEPR_TEST_PROTO";

/// The protocol for a hook value: a valid number, else [`PROTO`].
pub fn proto_override(hook: Option<&str>) -> u32 {
    hook.and_then(|value| value.trim().parse().ok()).unwrap_or(PROTO)
}

/// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`: closing the job's last handle ends every process in it.
pub const KILL_ON_JOB_CLOSE: u32 = 0x2000;

/// `warnings` code: the daemon runs in a kill-on-close job it could not leave (a host such as a terminal, an
/// editor or a CI runner put its launcher there), so closing that host ends the daemon and its terminals.
pub const OUTER_KILL_JOB: &str = "outer_kill_job";

/// PROPOSED copy (neither PLAN nor ui-spec has text for this case yet; RA-F8 asks for "terminals won't survive
/// closing <launcher>"). The job's owner is not knowable from the daemon, so the launcher is named generically.
pub const OUTER_KILL_JOB_NOTE: &str = "Terminals won't survive closing the program that started the core.";

/// Whether the limits of the daemon's own job (`None`: in no job) end it when that job closes. Plain job
/// membership is not enough: many processes sit in jobs that never kill anything.
pub fn kills_on_close(job_limits: Option<u32>) -> bool {
    job_limits.is_some_and(|limits| limits & KILL_ON_JOB_CLOSE != 0)
}

/// The user-facing reason for degraded persistence, from the warning codes.
fn persistence_note(warnings: &[String]) -> Option<String> {
    warnings
        .iter()
        .any(|w| w == OUTER_KILL_JOB)
        .then(|| OUTER_KILL_JOB_NOTE.to_owned())
}

/// State that changes while the daemon runs, read at the moment a message is decided.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Live {
    pub live_terminals: u32,
    /// Pending/backoff records, queued resumes, admitted spawns and in-flight long operations.
    pub pending: u32,
    /// A connection with the `app` role is open.
    pub app_attached: bool,
    /// A connection with the `keepalive` role is open.
    pub keeper_connected: bool,
}

/// What the daemon knows about itself from start-up on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DaemonInfo {
    pub proto: u32,
    pub build: String,
    pub pid: u32,
    pub started_ms: u64,
    pub env: EnvInfo,
    pub start_class: StartClass,
    pub safe_mode: bool,
    pub persistence: Persistence,
    pub features: Vec<String>,
    pub warnings: Vec<String>,
    /// The resolved layout, reported in `core.status.paths`.
    pub paths: Map<String, Value>,
}

impl DaemonInfo {
    /// Records that the daemon runs in an outer kill-on-close job: persistence is degraded, with a warning code.
    pub fn in_outer_kill_job(&mut self) {
        self.persistence = Persistence::Degraded;
        if !self.warnings.iter().any(|w| w == OUTER_KILL_JOB) {
            self.warnings.push(OUTER_KILL_JOB.to_owned());
        }
    }

    pub fn welcome(&self, live: Live) -> Welcome {
        Welcome {
            proto: self.proto,
            build: self.build.clone(),
            pid: self.pid,
            started_ms: self.started_ms,
            env: self.env.clone(),
            ghostty: GHOSTTY_VERSION.to_owned(),
            features: self.features.clone(),
            safe_mode: self.safe_mode,
            live_terminals: live.live_terminals,
            persistence: self.persistence,
            warnings: self.warnings.clone(),
        }
    }

    pub fn refused(&self, code: RefusedCode, live: Live) -> Refused {
        Refused {
            code,
            have: self.proto,
            build: self.build.clone(),
            live_terminals: live.live_terminals,
        }
    }

    pub fn core_status(&self, live: Live) -> CoreStatus {
        CoreStatus {
            running: true,
            build: self.build.clone(),
            proto: self.proto,
            pid: self.pid,
            env: self.env.clone(),
            started_ms: self.started_ms,
            start_class: self.start_class,
            safe_mode: self.safe_mode,
            live_terminals: live.live_terminals,
            persistence: self.persistence,
            persistence_note: persistence_note(&self.warnings),
            app_attached: live.app_attached,
            warnings: self.warnings.clone(),
            paths: self.paths.clone(),
        }
    }

    /// The `core` banner of the `events.subscribe` snapshot.
    pub fn core_event(&self) -> CoreEvent {
        CoreEvent {
            safe_mode: self.safe_mode,
            resuming: Vec::new(),
            persistence: self.persistence,
            warnings: self.warnings.clone(),
        }
    }
}

/// The daemon's environment: `native` on a host, `wsl:<distro>` inside WSL. `shell` falls back to the
/// platform's default shell; `uid` is `None` on Windows.
pub fn env_info(platform: Platform, distro: Option<&str>, home: &str, shell: Option<&str>, uid: u32) -> EnvInfo {
    let (id, kind) = match (platform, distro) {
        (Platform::Wsl, Some(distro)) => (format!("wsl:{distro}"), EnvKind::Wsl),
        _ => ("native".to_owned(), EnvKind::Native),
    };
    let default_shell = match platform {
        Platform::Windows => "powershell.exe",
        Platform::Linux | Platform::Wsl => "/bin/sh",
    };
    EnvInfo {
        id,
        kind,
        home: home.to_owned(),
        shell: shell.filter(|s| !s.is_empty()).unwrap_or(default_shell).to_owned(),
        uid: (platform != Platform::Windows).then_some(uid),
    }
}

/// `core.status.paths`: the layout's directories, the socket and the lock files.
pub fn layout_paths(layout: &Layout) -> Map<String, Value> {
    let mut paths = Map::new();
    let mut put = |key: &str, path: &std::path::Path| {
        paths.insert(key.to_owned(), Value::String(path.to_string_lossy().into_owned()));
    };
    if let Some(home) = &layout.home {
        put("home", home);
    }
    put("config", &layout.config);
    put("state", &layout.state);
    put("run", &layout.run);
    put("socket", &layout.socket);
    put("data", &layout.data);
    put("core", &layout.core);
    put("core_log", &layout.core_log());
    put("core_lock", &layout.core_lock());
    put("spawn_lock", &layout.spawn_lock());
    paths
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::layout::{DirFacts, Env, Facts, Inputs, resolve};

    use super::*;

    fn info() -> DaemonInfo {
        DaemonInfo {
            proto: 3,
            build: "0.1.0".to_owned(),
            pid: 42,
            started_ms: 1_000,
            env: env_info(Platform::Linux, None, "/home/u", Some("/bin/zsh"), 1000),
            start_class: StartClass::Crash,
            safe_mode: true,
            persistence: Persistence::Degraded,
            features: vec!["f".to_owned()],
            warnings: vec!["w".to_owned()],
            paths: Map::new(),
        }
    }

    const LIVE: Live = Live {
        live_terminals: 5,
        pending: 1,
        app_attached: true,
        keeper_connected: false,
    };

    #[test]
    fn proto_hook_overrides_only_with_a_number() {
        assert_eq!(proto_override(None), PROTO);
        assert_eq!(proto_override(Some("7")), 7);
        assert_eq!(proto_override(Some(" 8\n")), 8);
        assert_eq!(proto_override(Some("x")), PROTO);
    }

    #[test]
    fn env_id_is_native_or_wsl_distro() {
        let wsl = env_info(Platform::Wsl, Some("Ubuntu"), "/home/u", None, 1000);
        assert_eq!((wsl.id.as_str(), wsl.kind), ("wsl:Ubuntu", EnvKind::Wsl));
        assert_eq!(wsl.shell, "/bin/sh");
        assert_eq!(wsl.uid, Some(1000));
        let linux = env_info(Platform::Linux, Some("Ubuntu"), "/h", Some(""), 7);
        assert_eq!((linux.id.as_str(), linux.kind), ("native", EnvKind::Native));
        assert_eq!(linux.shell, "/bin/sh");
        assert_eq!(linux.home, "/h");
        let win = env_info(Platform::Windows, None, "C:\\Users\\u", Some("pwsh.exe"), 0);
        assert_eq!(
            (win.id.as_str(), win.shell.as_str(), win.uid),
            ("native", "pwsh.exe", None)
        );
        assert_eq!(
            env_info(Platform::Windows, None, "C:\\", None, 0).shell,
            "powershell.exe"
        );
        assert_eq!(env_info(Platform::Wsl, None, "/h", None, 1).id, "native");
    }

    #[test]
    fn welcome_refused_and_status_report_the_same_facts() {
        let info = info();
        let w = info.welcome(LIVE);
        assert_eq!(
            (w.proto, w.build.as_str(), w.pid, w.started_ms),
            (3, "0.1.0", 42, 1_000)
        );
        assert_eq!((w.ghostty.as_str(), w.safe_mode, w.live_terminals), ("1.1.0", true, 5));
        assert_eq!(
            (w.persistence, w.env.shell.as_str()),
            (Persistence::Degraded, "/bin/zsh")
        );
        assert_eq!((w.features, w.warnings), (vec!["f".to_owned()], vec!["w".to_owned()]));

        let r = info.refused(RefusedCode::Already, LIVE);
        assert_eq!(
            (r.code, r.have, r.build.as_str(), r.live_terminals),
            (RefusedCode::Already, 3, "0.1.0", 5)
        );

        let s = info.core_status(LIVE);
        assert!(s.running && s.safe_mode && s.app_attached);
        assert_eq!((s.proto, s.pid, s.started_ms, s.live_terminals), (3, 42, 1_000, 5));
        assert_eq!(
            (s.start_class, s.persistence),
            (StartClass::Crash, Persistence::Degraded)
        );
        assert_eq!(s.warnings, vec!["w".to_owned()]);
        assert_eq!(s.persistence_note, None);
        assert!(!info.core_status(Live::default()).app_attached);

        let e = info.core_event();
        assert!(e.safe_mode && e.resuming.is_empty());
        assert_eq!(
            (e.persistence, e.warnings),
            (Persistence::Degraded, vec!["w".to_owned()])
        );
    }

    #[test]
    fn kill_on_close_job_degrades_persistence() {
        assert!(!kills_on_close(None), "in no job");
        assert!(!kills_on_close(Some(0)));
        assert!(!kills_on_close(Some(0x0800)), "a breakaway-only job (Explorer's)");
        assert!(
            kills_on_close(Some(KILL_ON_JOB_CLOSE)),
            "the CI runner's and WSL interop's job"
        );
        assert!(kills_on_close(Some(0x2800)));

        let mut info = info();
        info.persistence = Persistence::Durable;
        info.in_outer_kill_job();
        info.in_outer_kill_job();
        assert_eq!(info.persistence, Persistence::Degraded);
        assert_eq!(info.warnings, ["w", OUTER_KILL_JOB]);
        let s = info.core_status(LIVE);
        assert_eq!(
            (s.persistence, s.persistence_note.as_deref()),
            (Persistence::Degraded, Some(OUTER_KILL_JOB_NOTE))
        );
        let json = serde_json::to_value(&s).unwrap();
        assert_eq!(json["persistence_note"], OUTER_KILL_JOB_NOTE);
        assert_eq!(info.welcome(LIVE).warnings, ["w", OUTER_KILL_JOB]);
        assert_eq!(info.core_event().persistence, Persistence::Degraded);
        assert!(OUTER_KILL_JOB_NOTE.contains("won't survive closing"));
    }

    /// A filesystem where nothing exists yet.
    struct Empty;

    impl Facts for Empty {
        fn uid(&self) -> u32 {
            1000
        }
        fn stat(&self, _: &str) -> Option<DirFacts> {
            None
        }
        fn canonicalize(&self, path: &str) -> Option<String> {
            Some(path.to_owned())
        }
        fn on_drvfs(&self, _: &str) -> bool {
            false
        }
    }

    #[test]
    fn paths_name_the_layout() {
        let mut env = Env::new();
        env.insert("ZOOKEEPR_HOME", "/zk");
        let facts = Empty;
        let layout = resolve(&Inputs {
            platform: Platform::Linux,
            env: &env,
            cwd: "/",
            facts: &facts,
        })
        .expect("layout");
        let paths = layout_paths(&layout);
        let get = |k: &str| paths.get(k).and_then(Value::as_str).map(str::to_owned);
        assert_eq!(get("home").as_deref(), Some("/zk"));
        assert_eq!(get("socket"), Some(layout.socket.to_string_lossy().into_owned()));
        assert_eq!(get("state"), Some(layout.state.to_string_lossy().into_owned()));
        assert_eq!(
            get("core_lock"),
            Some(layout.core_lock().to_string_lossy().into_owned())
        );
        assert_eq!(paths.len(), 10);
    }
}
