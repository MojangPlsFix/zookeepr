//! Facts the daemon reports about itself: `welcome`, `refused`, `core.status` and the `events.subscribe`
//! snapshot's `core` banner (PLAN §Handshake, §Requests). Values come from the IO shell; shaping them is pure.

use serde_json::{Map, Value};
use zookeepr_proto::clone::CloneState;
use zookeepr_proto::handshake::{EnvInfo, EnvKind, PROTO, Persistence, Refused, RefusedCode, Welcome};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::layout::{Layout, Platform};
use zookeepr_proto::mgmt::{CoreStatus, StartClass};
use zookeepr_proto::msg::CoreEvent;
use zookeepr_proto::update::SessionUpdate;

use super::keeper;
use crate::agent::harness;

/// The libghostty-vt version the daemon's terminals use (D16).
pub const GHOSTTY_VERSION: &str = "1.1.0";

/// The product version: what clients report as their `hello` build and terminals get as `TERM_PROGRAM_VERSION`.
/// The daemon's build is `<ver>+<hash8>` of its binary (`launch::own_build`): one version has many builds.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Test hook (`test-hooks` builds only): the daemon speaks this protocol number instead of [`PROTO`].
pub const PROTO_HOOK: &str = "ZOOKEEPR_TEST_PROTO";

/// Test hook (`test-hooks` builds only): the daemon reports this build (`<ver>+<hash8>`) and names its versioned
/// dir after it, so an "old core" of another build runs without an old binary (E2E-06).
pub const BUILD_HOOK: &str = "ZOOKEEPR_TEST_BUILD";

/// The build a hook value sets: a non-blank one, trimmed; `None` leaves the binary's own build.
pub fn build_override(hook: Option<&str>) -> Option<String> {
    hook.map(str::trim).filter(|value| !value.is_empty()).map(str::to_owned)
}

/// The protocol for a hook value `<n>` or `<n>@<build>`: a valid number, else [`PROTO`]. With a build, only the binary
/// of that build takes it: a terminal keeps its core's environment, and only the old binary run there is old.
pub fn proto_override(hook: Option<&str>) -> u32 {
    hook.map(str::trim)
        .and_then(|value| match value.split_once('@') {
            Some((proto, build)) => (build == crate::ipc::launch::own_build()).then_some(proto),
            None => Some(value),
        })
        .and_then(|proto| proto.parse().ok())
        .unwrap_or(PROTO)
}

/// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`: closing the job's last handle ends every process in it.
pub const KILL_ON_JOB_CLOSE: u32 = 0x2000;

/// `warnings` code: the daemon runs in a kill-on-close job it could not leave (a host such as a terminal, an
/// editor or a CI runner put its launcher there), so closing that host ends the daemon and its terminals.
pub const OUTER_KILL_JOB: &str = "outer_kill_job";

/// `copy.outer_kill_job` (user, 2026-12-14). The job's owner is not knowable from the daemon, so the launcher is
/// named generically; lost terminals come back through auto-resume (D41).
pub const OUTER_KILL_JOB_NOTE: &str =
    "Closing the program that started zookeepr interrupts your terminals. They resume on the next start.";

/// Whether the limits of the daemon's own job (`None`: in no job) end it when that job closes. Plain job
/// membership is not enough: many processes sit in jobs that never kill anything.
pub fn kills_on_close(job_limits: Option<u32>) -> bool {
    job_limits.is_some_and(|limits| limits & KILL_ON_JOB_CLOSE != 0)
}

/// `warnings` code: a WSL daemon whose environment has no `WSL_INTEROP` (`[interop] enabled=false`), so it cannot
/// launch its keeper and stays `degraded` (D7, P2).
pub const NO_INTEROP: &str = "no_interop";

/// `warnings` code: this Linux server ends the user's programs when he logs out, so the core and its terminals end with
/// the app's connection.
pub const LOGOUT_ENDS_TERMINALS: &str = "logout_ends_terminals";

/// `warnings` code: a login over the network started this Windows core, so its programs cannot use the logins that Windows
/// keeps for a user at the desktop (Credential Manager: git's credential manager, `gh`).
pub const NETWORK_LOGIN: &str = "network_login";

/// `warnings` code: `~/.local/bin/zookeepr` is the app's link, but the login shell does not look there
/// ([`crate::env::command`]).
pub const COMMAND_HIDDEN: &str = "command_hidden";

/// What a user can do about [`LOGOUT_ENDS_TERMINALS`]. The core and its terminals stay in the session they were started
/// in, so linger helps those started after it.
pub const LOGOUT_ENDS_TERMINALS_NOTE: &str = "Programs here end when you log out. To keep them running, run \
    `sudo loginctl enable-linger $USER` once, then `zookeepr core stop`; what starts after that stays.";

/// The user-facing reason for degraded persistence (PLAN §UI "Persistence degraded"): an outer kill-on-close job, a server
/// that ends programs at logout, else for a WSL daemon without a connected keeper why it has none (no interop, or the keeper is not connected:
/// launching, between relaunches, or every launch failing).
fn persistence_note(warnings: &[String], env: &EnvInfo, live: Live) -> Option<String> {
    let has = |code: &str| warnings.iter().any(|w| w == code);
    if has(OUTER_KILL_JOB) {
        return Some(OUTER_KILL_JOB_NOTE.to_owned());
    }
    if live.logout_ends {
        return Some(LOGOUT_ENDS_TERMINALS_NOTE.to_owned());
    }
    if env.kind != EnvKind::Wsl || live.keeper_connected {
        return None;
    }
    let distro = wsl_distro(env).unwrap_or(&env.id);
    let reason = if has(NO_INTEROP) {
        "no keepalive: interop unavailable"
    } else {
        "keepalive not connected"
    };
    Some(format!(
        "Terminals in {distro} won't survive closing WSL windows ({reason})."
    ))
}

/// State that changes while the daemon runs, read at the moment a message is decided.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Live {
    pub live_terminals: u32,
    /// Pending/backoff records, queued resumes, and the admitted launches and mutations under way (D11).
    pub pending: u32,
    /// A connection with the `app` role is open.
    pub app_attached: bool,
    /// A connection with the `keepalive` role is open.
    pub keeper_connected: bool,
    /// Safe mode (M3.A9): a crash-loop start, until `core.resume_all`.
    pub safe_mode: bool,
    /// The logout of the login over SSH ends the daemon or what it holds ([`LOGOUT_ENDS_TERMINALS`]).
    pub logout_ends: bool,
    /// The user's other terminals do not find `zookeepr` ([`COMMAND_HIDDEN`]).
    pub command_hidden: bool,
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
    /// A logout ends what this start began with; the hub has it from then on ([`Live::logout_ends`]).
    pub logout_ends: bool,
    /// Persistence from the start-up facts; a WSL daemon reports `durable` only with a keeper on top
    /// ([`DaemonInfo::persistence`]).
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

    /// Records that a login over the network started the daemon ([`NETWORK_LOGIN`]).
    pub fn from_network(&mut self) {
        if !self.warnings.iter().any(|w| w == NETWORK_LOGIN) {
            self.warnings.push(NETWORK_LOGIN.to_owned());
        }
    }

    /// Records that a WSL daemon has no interop: it never launches a keeper, so it stays `degraded`.
    pub fn no_interop(&mut self) {
        if !self.warnings.iter().any(|w| w == NO_INTEROP) {
            self.warnings.push(NO_INTEROP.to_owned());
        }
    }

    /// The persistence reported now: the start-up value, and for a WSL daemon a connected keeper (D7, P6).
    pub fn persistence(&self, live: Live) -> Persistence {
        let wsl = self.env.kind == EnvKind::Wsl;
        keeper::persistence(self.persistence, wsl, live.keeper_connected, live.logout_ends)
    }

    /// The warnings reported now.
    fn warnings(&self, live: Live) -> Vec<String> {
        let logout = live.logout_ends.then(|| LOGOUT_ENDS_TERMINALS.to_owned());
        let hidden = live.command_hidden.then(|| COMMAND_HIDDEN.to_owned());
        self.warnings.iter().cloned().chain(logout).chain(hidden).collect()
    }

    /// [`DaemonInfo::persistence`] for terminal records, over the hub's flags.
    pub fn durability(&self, flags: keeper::Flags) -> keeper::Durability {
        keeper::Durability::new(self.persistence, self.env.kind == EnvKind::Wsl, flags)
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
            safe_mode: live.safe_mode,
            live_terminals: live.live_terminals,
            persistence: self.persistence(live),
            warnings: self.warnings(live),
            harnesses: Vec::new(),
            harness_descriptors: harness::descriptors(),
        }
    }

    pub fn refused(&self, code: RefusedCode, live: Live) -> Refused {
        Refused {
            code,
            have: self.proto,
            build: self.build.clone(),
            live_terminals: live.live_terminals,
            features: self.features.clone(),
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
            safe_mode: live.safe_mode,
            live_terminals: live.live_terminals,
            persistence: self.persistence(live),
            persistence_note: persistence_note(&self.warnings, &self.env, live),
            app_attached: live.app_attached,
            warnings: self.warnings(live),
            paths: self.paths.clone(),
            harnesses: Vec::new(),
            harness_descriptors: harness::descriptors(),
        }
    }

    /// The `core` banner of the `events.subscribe` snapshot, and the `core` event when persistence or the
    /// sessions that are `waiting` move.
    pub fn core_event(&self, live: Live, waiting: &Waiting) -> CoreEvent {
        CoreEvent {
            safe_mode: live.safe_mode,
            resuming: waiting.resuming.clone(),
            persistence: self.persistence(live),
            warnings: self.warnings(live),
            updates: waiting.updates.clone(),
            clones: waiting.clones.clone(),
        }
    }
}

/// What the `core` banner says of the sessions and projects that are not there yet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Waiting {
    /// The terminals waiting to be resumed.
    pub resuming: Vec<TerminalId>,
    /// The harnesses updated together with their sessions.
    pub updates: Vec<SessionUpdate>,
    /// The clones a window asked for.
    pub clones: Vec<CloneState>,
}

/// The daemon's environment: `native` on a host, `wsl:<distro>` inside WSL (an empty distro name is no distro, as
/// in `Platform::detect`). `shell` falls back to the platform's default shell; `uid` is `None` on Windows.
pub fn env_info(platform: Platform, distro: Option<&str>, home: &str, shell: Option<&str>, uid: u32) -> EnvInfo {
    let (id, kind) = match (platform, distro) {
        (Platform::Wsl, Some(distro)) if !distro.is_empty() => (format!("wsl:{distro}"), EnvKind::Wsl),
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
        // Filled in by `core serve` from its environment probe.
        automount_root: None,
    }
}

/// The distro of a WSL daemon's environment; `None` for `native`. The keeper launches for exactly these.
pub fn wsl_distro(env: &EnvInfo) -> Option<&str> {
    match env.kind {
        EnvKind::Wsl => env.id.strip_prefix("wsl:"),
        EnvKind::Native | EnvKind::Unknown => None,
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
            logout_ends: false,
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
        safe_mode: true,
        logout_ends: false,
        command_hidden: false,
    };

    #[test]
    fn proto_hook_overrides_only_with_a_number() {
        assert_eq!(proto_override(None), PROTO);
        assert_eq!(proto_override(Some("7")), 7);
        assert_eq!(proto_override(Some(" 8\n")), 8);
        assert_eq!(proto_override(Some("x")), PROTO);
        let own = crate::ipc::launch::own_build();
        assert_eq!(proto_override(Some(&format!("7@{own}"))), 7);
        assert_eq!(proto_override(Some("7@0.0.0+0ld0ld00")), PROTO);
    }

    #[test]
    fn build_hook_overrides_only_when_set() {
        assert_eq!(build_override(None), None);
        assert_eq!(
            build_override(Some(" 0.0.1+0ld0ld00\n")).as_deref(),
            Some("0.0.1+0ld0ld00")
        );
        assert_eq!(build_override(Some(" ")), None);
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
        let empty = env_info(Platform::Wsl, Some(""), "/h", None, 1);
        assert_eq!((empty.id.as_str(), empty.kind), ("native", EnvKind::Native));
        assert_eq!(wsl_distro(&empty), None);
        assert_eq!(wsl_distro(&wsl), Some("Ubuntu"));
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

        let e = info.core_event(LIVE, &Waiting::default());
        assert!(e.safe_mode && e.resuming.is_empty() && e.updates.is_empty());
        let waiting = Waiting {
            resuming: vec![TerminalId::from_u32(7)],
            updates: vec![SessionUpdate::default()],
            clones: Vec::new(),
        };
        let told = info.core_event(LIVE, &waiting);
        assert_eq!((told.resuming, told.updates), (waiting.resuming, waiting.updates));
        assert_eq!(
            (e.persistence, e.warnings),
            (Persistence::Degraded, vec!["w".to_owned()])
        );
        // Safe mode is the running daemon's, not the start's: `core.resume_all` leaves it.
        let left = Live {
            safe_mode: false,
            ..LIVE
        };
        assert!(
            !info.welcome(left).safe_mode
                && !info.core_status(left).safe_mode
                && !info.core_event(left, &Waiting::default()).safe_mode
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
        assert_eq!(
            info.core_event(LIVE, &Waiting::default()).persistence,
            Persistence::Degraded
        );
        assert!(OUTER_KILL_JOB_NOTE.starts_with("Closing the program that started zookeepr"));
    }

    #[test]
    fn a_command_no_shell_finds_is_a_warning_while_it_is_so() {
        let mut info = info();
        info.warnings.clear();
        assert!(info.welcome(LIVE).warnings.is_empty());
        let live = Live {
            command_hidden: true,
            ..LIVE
        };
        assert_eq!(info.welcome(live).warnings, ["command_hidden"]);
        assert_eq!(info.core_event(live, &Waiting::default()).warnings, ["command_hidden"]);
    }

    #[test]
    fn a_server_that_ends_programs_at_logout_is_degraded_with_the_way_out() {
        let mut info = info();
        info.persistence = Persistence::Durable;
        info.warnings.clear();
        assert_eq!(info.core_status(LIVE).persistence, Persistence::Durable);
        let live = Live {
            logout_ends: true,
            ..LIVE
        };
        let s = info.core_status(live);
        assert_eq!(s.persistence, Persistence::Degraded);
        assert_eq!(s.warnings, ["logout_ends_terminals"]);
        let note = s.persistence_note.unwrap_or_default();
        assert!(note.contains("loginctl enable-linger"), "{note}");
        assert_eq!(info.welcome(live).warnings, ["logout_ends_terminals"]);
        let event = info.core_event(live, &Waiting::default());
        assert_eq!((event.persistence, event.warnings), (Persistence::Degraded, s.warnings));
        let flags = keeper::Flags::default();
        let records = info.durability(flags.clone());
        assert_eq!(records.get(), Persistence::Durable);
        flags.logout_ends.store(true, std::sync::atomic::Ordering::Release);
        assert_eq!(records.get(), Persistence::Degraded);
    }

    #[test]
    fn wsl_is_durable_only_with_a_keeper() {
        let mut info = info();
        info.persistence = Persistence::Durable;
        info.warnings.clear();
        let with = |keeper_connected| Live {
            keeper_connected,
            ..LIVE
        };
        assert_eq!(info.persistence(with(false)), Persistence::Durable, "native");
        info.env = env_info(Platform::Wsl, Some("Ubuntu"), "/home/u", None, 1000);
        for (keeper, expected) in [(false, Persistence::Degraded), (true, Persistence::Durable)] {
            let live = with(keeper);
            assert_eq!(info.persistence(live), expected);
            assert_eq!(info.welcome(live).persistence, expected);
            assert_eq!(info.core_status(live).persistence, expected);
            assert_eq!(info.core_event(live, &Waiting::default()).persistence, expected);
        }
        // Interop exists but no keeper is connected (launching, or every launch failing): `keeper_down`.
        assert_eq!(
            info.core_status(with(false)).persistence_note.as_deref(),
            Some("Terminals in Ubuntu won't survive closing WSL windows (keepalive not connected).")
        );
        assert_eq!(
            info.core_status(with(true)).persistence_note,
            None,
            "durable needs no note"
        );
        let flags = keeper::Flags::default();
        let records = info.durability(flags.clone());
        assert_eq!(records.get(), Persistence::Degraded);
        flags.keeper.store(true, std::sync::atomic::Ordering::Release);
        assert_eq!(records.get(), Persistence::Durable);

        info.no_interop();
        info.no_interop();
        assert_eq!(info.warnings, [NO_INTEROP]);
        let s = info.core_status(with(false));
        assert_eq!(
            s.persistence_note.as_deref(),
            Some("Terminals in Ubuntu won't survive closing WSL windows (no keepalive: interop unavailable).")
        );
        assert_eq!(
            info.core_status(with(true)).persistence_note,
            None,
            "a keeper started by hand makes it durable"
        );
        info.in_outer_kill_job();
        assert_eq!(
            info.core_status(with(true)).persistence_note.as_deref(),
            Some(OUTER_KILL_JOB_NOTE)
        );
        assert_eq!(info.persistence(with(true)), Persistence::Degraded);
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
