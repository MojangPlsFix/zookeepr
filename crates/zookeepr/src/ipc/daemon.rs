//! `zookeepr core serve` (PLAN §Autostart 2–5, §Lifecycle; D10): take `core.lock`, run the start sequence of
//! `core::startup` over the real store (classification and the unclean marker committed before the socket is
//! bound), serve until a stop reason arrives (`core.stop`, `core.restart`, SIGTERM, 60 s idle), then drain in the
//! `core::lifecycle` order and exit.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use zookeepr_proto::handshake::Persistence;
use zookeepr_proto::layout::{Layout, LayoutError, Platform, SocketSource};
use zookeepr_proto::mgmt::StartClass;
use zookeepr_proto::model::EnvId;

use super::clock::{CLOCK_HOOK, DaemonClock, parse_clock_file, real_wall_ms};
use super::core_file::CoreFile;
use super::holder::link::{Found, Holders};
use super::keeper::{INTEROP_LAUNCHER_HOOK, Shell};
use super::platform;
use super::server::{Config, CoreLock, Lifecycle, Server, StopHandle};
use crate::core::boot::{BOOT_ID_HOOK, BootFacts, parse_hook};
use crate::core::dispatch::StopKind;
use crate::core::ending::{self, Loss};
use crate::core::holder;
use crate::core::info::{
    BUILD_HOOK, DaemonInfo, LOGOUT_ENDS_TERMINALS, LOGOUT_ENDS_TERMINALS_NOTE, NETWORK_LOGIN, NO_INTEROP,
    OUTER_KILL_JOB, OUTER_KILL_JOB_NOTE, PROTO_HOOK, build_override, env_info, kills_on_close, layout_paths,
    proto_override, wsl_distro,
};
use crate::core::keeper::{self, Keeper};
use crate::core::lifecycle::{self, Deferred, Drain, final_state, load_of};
use crate::core::queue::{QUEUE_CAP_HOOK, queue_cap};
use crate::core::startup::{
    self, CORE_VERSION, CoreRecord, Facts, Run, StartIo, ended_by_boot, rebooted, reconcile_state,
};
use crate::env::{Probe, shell_integration};
use crate::model::{Service, random_ids};
use crate::store::{self, RealFs, Schema, Writer, to_bytes};

use super::server::Projects;

type Ids = Box<dyn FnMut() -> u32 + Send>;

/// How long an orderly stop waits for the daemon's children to end after the hang-up (Windows: the job ends what
/// still runs when the daemon exits). Half of AC-CORE-17's 2 s for the terminals' processes to be gone: a program
/// slow to take its `CTRL_CLOSE_EVENT` (a loaded machine) is ended by the job well within it, not at its edge.
const CHILD_GRACE: Duration = Duration::from_secs(1);

/// `test-hooks`: while this file exists in `<state>`, a drained `core serve` does not exit (AC-UPG-13).
#[cfg(feature = "test-hooks")]
const EXIT_GATE: &str = "test.exit_gate";

/// Windows test hook (E2E.md §2.13): the named Job Object `core serve` joins first, so the testkit's cleanup can
/// kill the daemon's whole tree.
pub const JOB_HOOK: &str = "ZOOKEEPR_TEST_JOB";

/// Windows test hook: `none` stands in for the job the core was started in (E2E.md §2.10).
const OUTER_JOB_HOOK: &str = "ZOOKEEPR_TEST_OUTER_JOB";

/// A `test-hooks` override, read only in builds with that feature.
pub(crate) fn hook(name: &str) -> Option<String> {
    if cfg!(feature = "test-hooks") {
        std::env::var(name).ok()
    } else {
        None
    }
}

/// Test hook: `1` / `0` stands in for the token elevation, so the refusal runs without an elevated shell and the OSC
/// 7577 user check (`pty::sys_resume_user`, Windows) runs on an elevated one.
pub const ELEVATED_HOOK: &str = "ZOOKEEPR_TEST_ELEVATED";

/// The elevation rule (D45, risk 15c): an elevated daemon would hand an elevated shell to every process of the
/// normal account that reaches the socket, so it is refused unless `ZOOKEEPR_ALLOW_ELEVATED=1`. A token that
/// cannot be read is treated as elevated: refusing is the safe side. `Err` is the message for stderr and `core.log`.
pub(crate) fn elevation_check(elevated: io::Result<bool>, allow: Option<&str>) -> Result<(), String> {
    let why = match elevated {
        Ok(false) => return Ok(()),
        Ok(true) => "the daemon is elevated".to_owned(),
        Err(err) => format!("cannot tell whether the daemon is elevated ({err})"),
    };
    if allow == Some("1") {
        return Ok(());
    }
    Err(format!(
        "refusing to run elevated: {why}; an elevated daemon gives an elevated shell to every process of your \
         normal account that can reach its socket. Set ZOOKEEPR_ALLOW_ELEVATED=1 to allow it"
    ))
}

pub(crate) fn elevation() -> io::Result<bool> {
    match hook(ELEVATED_HOOK) {
        Some(v) => Ok(v == "1"),
        None => platform::sys_is_elevated(),
    }
}

/// The socket self-check (AC-CORE-28, D10): the socket `core serve` was given must be one its layout resolves for the
/// same instance (`own`, `layout::own_sockets`), else it would serve another instance's socket. The error names both.
fn socket_check(given: &Path, own: Result<Vec<PathBuf>, LayoutError>) -> Result<(), String> {
    match own {
        Ok(own) if own.iter().any(|own| own == given) => Ok(()),
        Ok(own) => Err(format!(
            "ZOOKEEPR_SOCKET {} is not this instance's socket {}; refusing to serve",
            given.display(),
            own.first().map_or_else(String::new, |own| own.display().to_string())
        )),
        Err(err) => Err(format!(
            "ZOOKEEPR_SOCKET {} cannot be checked against this instance's socket ({err}); refusing to serve",
            given.display()
        )),
    }
}

/// `core.json` in the state dir.
pub fn core_json(layout: &Layout) -> PathBuf {
    layout.state.join("core.json")
}

/// `usage.json` in the state dir.
pub fn usage_json(layout: &Layout) -> PathBuf {
    layout.state.join("usage.json")
}

/// Takes the readings a previous run saved (no network involved) and starts saving them.
fn attach_usage(server: &Server, env: &store::Env, path: PathBuf, claude_root: PathBuf) {
    let (saves, loaded) = crate::usage::open_file(env, &path);
    let file = loaded.and_then(|loaded| {
        report(&path, &loaded.report);
        loaded.value
    });
    server.attach_usage(saves, file, Some(claude_root));
}

/// Hands the daemon's providers (this instance's credential roots, the real transport) to the usage scheduler, and the
/// transport to the harnesses' version check, which has read its last answers before the resume was planned. In a
/// `test-hooks` build an isolated instance with a `<h>/test/http.json` script uses the fixture transport instead,
/// which reaches no network, so its providers are registered whatever `ZOOKEEPR_ALLOW_NETWORK` says.
fn register_network(server: &Server, layout: &Layout) {
    let mut plan = crate::usage::wire::Plan::of(
        layout,
        std::env::var_os("CLAUDE_CONFIG_DIR").is_some(),
        std::env::var("ZOOKEEPR_ALLOW_NETWORK").ok().as_deref(),
    );
    let transport: Arc<dyn crate::usage::http::Transport> = match fixture_transport(server, layout) {
        Some(fixture) => {
            plan.network = true;
            fixture
        }
        None => Arc::new(crate::usage::UreqTransport::new()),
    };
    server.register_usage(crate::usage::wire::providers(&plan, &transport));
    server.updates().connect(plan.network.then_some(transport));
}

/// The usage fixture transport of an isolated instance whose home holds the script.
#[cfg(feature = "test-hooks")]
fn fixture_transport(server: &Server, layout: &Layout) -> Option<Arc<dyn crate::usage::http::Transport>> {
    let home = layout.home.as_deref()?;
    let fixture = crate::usage::fixture_sys::FixtureFile::of(home, server.holds())?;
    tracing::info!(
        "test fixture: usage requests go to {}",
        crate::usage::fixture_sys::SCRIPT
    );
    Some(Arc::new(fixture))
}

#[cfg(not(feature = "test-hooks"))]
fn fixture_transport(_: &Server, _: &Layout) -> Option<Arc<dyn crate::usage::http::Transport>> {
    None
}

/// `workspace.json` in the state dir.
pub fn workspace_json(layout: &Layout) -> PathBuf {
    layout.state.join("workspace.json")
}

/// The daemon clock: virtual (from `<home>/test/clock.json`) under the test hook, else real.
fn daemon_clock(layout: &Layout) -> DaemonClock {
    if hook(CLOCK_HOOK).as_deref() != Some("virtual") {
        return DaemonClock::real();
    }
    let start = layout
        .home
        .as_ref()
        .and_then(|home| std::fs::read_to_string(home.join("test").join("clock.json")).ok())
        .and_then(|text| parse_clock_file(&text))
        .unwrap_or_else(real_wall_ms);
    DaemonClock::virtual_at(start)
}

/// The boot facts: the hook file in test builds, else the platform's.
fn boot_facts() -> BootFacts {
    hook(BOOT_ID_HOOK)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| parse_hook(&text))
        .unwrap_or_else(platform::sys_boot_facts)
}

/// The daemon's self-description for `layout`, from the process env; the start facts are filled in at bind.
fn daemon_info(layout: &Layout, outer_job: Option<u32>) -> DaemonInfo {
    let var = |key: &str| std::env::var(key).ok();
    let home = var("HOME").or_else(|| var("USERPROFILE")).unwrap_or_default();
    let mut info = DaemonInfo {
        proto: proto_override(hook(PROTO_HOOK).as_deref()),
        build: build_override(hook(BUILD_HOOK).as_deref()).unwrap_or_else(|| super::launch::own_build().to_owned()),
        pid: std::process::id(),
        started_ms: 0,
        env: env_info(
            layout.platform,
            var("WSL_DISTRO_NAME").as_deref(),
            &home,
            var("SHELL").as_deref(),
            platform::sys_euid(),
        ),
        start_class: StartClass::Clean,
        safe_mode: false,
        logout_ends: false,
        persistence: Persistence::Durable,
        features: Vec::new(),
        // `conpty_inbox` (D20) on Windows without the bundled ConPTY; loading it here also logs why.
        warnings: crate::pty::warnings(),
        paths: layout_paths(layout),
    };
    // WSL without interop (`[interop] enabled=false`): no keeper can be launched (P2).
    if wsl_distro(&info.env).is_some()
        && !keeper::interop_available(
            var("WSL_INTEROP").as_deref(),
            &std::fs::read_to_string("/proc/version").unwrap_or_default(),
            std::fs::read_to_string("/proc/sys/fs/binfmt_misc/WSLInterop")
                .ok()
                .as_deref(),
        )
    {
        info.no_interop();
        tracing::warn!(
            code = NO_INTEROP,
            "WSL interop is off: no keeper can be launched; terminals won't survive closing WSL windows"
        );
    }
    // Windows: the launcher left the app's job, but a host's kill-on-close job it could not leave still holds the
    // daemon (RA-F8). Logged once, here; reported in `welcome`, `core.status` and the `core` banner.
    if kills_on_close(outer_job) {
        info.in_outer_kill_job();
        tracing::warn!(
            code = OUTER_KILL_JOB,
            "{OUTER_KILL_JOB_NOTE} The core runs in a kill-on-close job it could not leave; start zookeepr from the Start menu for durable terminals"
        );
    }
    if platform::sys_from_network() {
        info.from_network();
        tracing::info!(code = NETWORK_LOGIN, "a login over the network started this core");
    }
    info
}

/// The keeper of a WSL daemon (D7, P1, P7): `<automount root>c/Windows/System32/wsl.exe -d <distro> --exec
/// [env ZOOKEEPR_HOME=…] <this executable> core keepalive`, first launched at `now`. The daemon is a WSL one, and
/// reports `degraded` without a keeper, exactly when `info.env` names a distro; interop counts as available exactly
/// when `info` has no `no_interop` warning.
fn keeper_shell(layout: &Layout, info: &DaemonInfo, probe: &Probe, now: u64) -> Shell {
    let distro = wsl_distro(&info.env);
    let interop = !info.warnings.iter().any(|w| w == NO_INTEROP);
    let command = std::env::current_exe().ok().and_then(|bin| {
        let home = layout.home.as_ref().map(|h| h.to_string_lossy().into_owned());
        let argv = keeper::keeper_argv(
            &keeper::wsl_exe(&probe.automount_root),
            distro.unwrap_or_default(),
            home.as_deref(),
            &bin.to_string_lossy(),
        );
        keeper::launch_command(&argv, hook(INTEROP_LAUNCHER_HOOK).as_deref())
    });
    Shell::new(Keeper::new(distro.is_some(), interop, now), command)
}

/// The start IO over the real store.
struct RealStart {
    env: store::Env,
    workspace: PathBuf,
    /// The state directory.
    state: PathBuf,
    core_path: PathBuf,
    core_writer: Arc<Writer>,
    /// The committed `core.json`, from bind on.
    core_file: Option<Arc<CoreFile>>,
    env_id: EnvId,
    windows_host: bool,
    service: Option<Projects>,
    lock: Option<CoreLock>,
    socket: PathBuf,
    /// The versioned core dir's shell-integration scripts (M1.T12).
    shell_dir: PathBuf,
    /// The environment probe of this start (M1.W6).
    probe: Arc<Probe>,
    info: DaemonInfo,
    /// The WSL keeper, handed to the server at bind.
    keeper: Option<Shell>,
    clock: Arc<DaemonClock>,
    /// The PTY holders every terminal runs in.
    holders: Arc<Holders>,
    /// What the holders still running hold, until the start adopts it.
    found: Found,
    /// The machine (or the distro) started since the core before this one.
    rebooted: bool,
    /// The runs that boot ended, until the resume is planned.
    ended: Vec<Run>,
    /// The PTY holders the last core lost and did not live to judge.
    losses: Vec<Loss>,
}

fn report(file: &Path, report: &store::LoadReport) {
    for problem in &report.problems {
        if report.source == store::Source::Empty {
            tracing::error!(file = %file.display(), %problem, "state file unusable; starting empty");
        } else {
            tracing::warn!(file = %file.display(), %problem, "state file recovered");
        }
    }
}

impl StartIo for RealStart {
    type Bound = Server;

    fn read_core(&mut self) -> Result<Option<CoreRecord>, String> {
        let loaded = store::load::<CoreRecord>(&self.env, &self.core_path, &Schema::new(CORE_VERSION))
            .map_err(|err| err.to_string())?;
        report(&self.core_path, &loaded.report);
        let mut record = loaded.value;
        self.losses = record.as_mut().map(|it| ending::take(&mut it.rest)).unwrap_or_default();
        Ok(record)
    }

    fn read_records(&mut self) -> Result<(), String> {
        let ids: Ids = Box::new(random_ids());
        let (mut service, loaded) = Service::open(
            self.env.clone(),
            self.workspace.clone(),
            self.env_id.clone(),
            self.windows_host,
            ids,
        )
        .map_err(|err| err.to_string())?;
        report(&self.workspace, &loaded);
        let home = std::env::var(if self.windows_host { "USERPROFILE" } else { "HOME" });
        service.set_home(home.as_deref().unwrap_or_default());
        self.service = Some(service);
        Ok(())
    }

    fn take_over(&mut self, previous: Option<&CoreRecord>) -> Result<(), String> {
        let boot = boot_facts().id;
        self.rebooted = previous.is_some_and(|record| rebooted(record, boot.as_deref()));
        let run = previous.and_then(|record| record.run_dir.as_deref()).map(Path::new);
        self.found = self.holders.connect_all(run).map_err(|err| err.to_string())?;
        let held = self.found.held.iter().map(|held| held.pid);
        if platform::sys_logout_ends(&super::launch::caller_env(), held) {
            self.info.logout_ends = true;
            tracing::warn!(code = LOGOUT_ENDS_TERMINALS, "{LOGOUT_ENDS_TERMINALS_NOTE}");
        }
        Ok(())
    }

    fn commit_core(&mut self, record: &CoreRecord) -> Result<(), String> {
        let bytes = to_bytes(record).map_err(|err| err.to_string())?;
        self.core_writer.commit(&bytes).map_err(|err| err.to_string())?;
        // Off `core.json` now.
        super::ending::judge(std::mem::take(&mut self.losses));
        Ok(())
    }

    fn reconcile(&mut self) -> Result<(), String> {
        let service = self.service.as_mut().ok_or("workspace.json was not read")?;
        // Running terminals a holder still runs are adopted, not lost; those a holder of another wire version runs
        // drain there, stopped here (never resumed beside the running originals).
        let held: HashSet<&str> = self.found.held.iter().map(|held| held.name.as_str()).collect();
        let old: HashSet<&str> = self.found.old.iter().map(String::as_str).collect();
        if self.rebooted {
            let kept = |id: &str| held.contains(id) || old.contains(id);
            self.ended = ended_by_boot(&service.workspace().terminals, kept);
        }
        let changed = service
            .set_terminal_states(|rec| {
                let id = rec.id.as_str();
                old.contains(id)
                    .then(|| holder::old_holder_state(rec))
                    .flatten()
                    .or_else(|| reconcile_state(rec, held.contains(id)))
            })
            .map_err(|err| err.to_string())?;
        if !changed.is_empty() {
            tracing::info!(terminals = changed.len(), "reconciled the previous run's terminals");
        }
        Ok(())
    }

    fn bind(&mut self, core: &CoreRecord, class: StartClass) -> Result<Server, String> {
        let lock = self.lock.take().ok_or("the socket is already bound")?;
        let service = self.service.take().ok_or("workspace.json was not read")?;
        let (live_terminals, pending) = load_of(&service.workspace().terminals);
        let mut info = self.info.clone();
        info.pid = core.pid;
        info.started_ms = core.started_ms;
        info.start_class = class;
        info.safe_mode = class == StartClass::CrashLoop;
        let config = Config {
            socket: self.socket.clone(),
            queue_cap: queue_cap(hook(QUEUE_CAP_HOOK).as_deref()),
            info,
        };
        let life = Lifecycle {
            clock: Arc::clone(&self.clock),
            live_terminals,
            pending,
        };
        let core_file = Arc::new(CoreFile::new(core.clone(), Arc::clone(&self.core_writer)));
        self.core_file = Some(Arc::clone(&core_file));
        let shell_dir = self.shell_dir.clone();
        let keeper = self.keeper.take().unwrap_or_else(Shell::off);
        let server = Server::start_core(
            lock,
            config,
            life,
            core_file,
            (shell_dir, Arc::clone(&self.probe)),
            service,
            keeper,
        )
        .map_err(|err| format!("{}: {err}", self.socket.display()))?;
        server.terminals().set_holders(Arc::clone(&self.holders));
        self.holders.set_events(server.holder_events());
        Ok(server)
    }

    fn plan_resume(&mut self, server: &Server, safe_mode: bool) -> Result<(), String> {
        let (settings, display) = (server.settings(), server.display());
        for held in std::mem::take(&mut self.found.held) {
            if let Err(err) = server.terminals().adopt(held, &settings, display.as_ref(), safe_mode) {
                // The start ends here, the sessions with it: their programs stay with the holders for the next one.
                self.holders.leave();
                return Err(err);
            }
        }
        self.holders.finish_adoption();
        // What is outdated, and an updater that still runs, decide what resumes.
        let versions = self.state.join("agent-versions.json");
        server.updates().open(&self.env, &versions);
        server.attach_clones(&self.env, &self.state);
        // Before anything resumes: the launch files no adopted shell still needs go.
        server.terminals().sweep_launches();
        server.resume_start(safe_mode, std::mem::take(&mut self.ended));
        Ok(())
    }

    fn serve(&mut self, server: &mut Server) -> Result<(), String> {
        server.open().map_err(|err| format!("{}: {err}", self.socket.display()))
    }
}

/// The drain IO over the running daemon.
struct RealDrain<'a> {
    server: &'a Server,
    kind: StopKind,
    /// Taken back from the server once admission is closed.
    service: Option<Projects>,
    core_file: Arc<CoreFile>,
    holders: Arc<Holders>,
    /// The terminals the holders keep running after the handover.
    handed: HashSet<String>,
}

impl Drain for RealDrain<'_> {
    fn close_admission(&mut self) {
        self.server.close_admission();
    }

    fn hand_over(&mut self) {
        let terminals = self.server.terminals();
        self.handed = self
            .holders
            .hand_over(&|| terminals.drain_input(), &|name| terminals.handover_screen(name));
        tracing::info!(
            terminals = self.handed.len(),
            "handed the terminals over to their holders"
        );
    }

    fn commit_records(&mut self, kind: StopKind) -> Result<(), String> {
        self.service = self.server.take_projects();
        let Some(service) = self.service.as_mut() else {
            return Ok(());
        };
        let handed = &self.handed;
        let changed = service
            .stop_terminals(|rec| final_state(kind, &rec.state, handed.contains(rec.id.as_str())))
            .map_err(|err| err.to_string())?;
        tracing::info!(?kind, terminals = changed.len(), "committed final terminal states");
        Ok(())
    }

    fn hang_up(&mut self) {
        self.server.hang_up(self.kind);
        if matches!(self.kind, StopKind::Stop { .. }) {
            self.holders.shutdown();
        }
    }

    fn flush(&mut self) -> Result<(), String> {
        if let Some(service) = &mut self.service {
            service.flush().map_err(|err| err.to_string())?;
        }
        Ok(())
    }

    fn mark_clean(&mut self) -> Result<(), String> {
        self.core_file.update(|record| {
            record.clean_exit = true;
            Ok(())
        })
    }
}

/// `zookeepr core serve`: the process exit code. A busy `core.lock` means another daemon serves: exit 0.
pub fn run() -> i32 {
    let code = serve();
    crate::errors::flush();
    code
}

/// Says why `core serve` ends at its start; the launcher that waits for it reads this line in `core.log`.
fn cannot_start(why: impl std::fmt::Display) {
    eprintln!("{}{why}", super::launch::ENDS);
}

fn serve() -> i32 {
    if let Some(name) = hook(JOB_HOOK)
        && let Err(err) = platform::sys_join_job(&name)
    {
        cannot_start(format_args!("cannot join the test job {name}: {err}"));
        return 1;
    }
    // Read before the daemon joins its own job: the job it was started in decides durability (RA-F8).
    let outer_job = match hook(OUTER_JOB_HOOK).as_deref() {
        Some("none") => None,
        _ => platform::sys_job_limits(),
    };
    // Every child from here on is in the daemon's kill-on-close job (D10); without one, they may outlive a crash.
    let own_job = platform::sys_own_job();
    let layout = match crate::layout::resolve_current() {
        Ok(layout) => layout,
        Err(err) => {
            cannot_start(err);
            return 1;
        }
    };
    if layout.socket_source == SocketSource::Explicit
        && let Err(err) = socket_check(&layout.socket, crate::layout::own_sockets())
    {
        cannot_start(err);
        return 1;
    }
    if let Err(err) = crate::layout::prepare_state_dir(&layout) {
        cannot_start(format_args!("{}: {err}", layout.state.display()));
        return 1;
    }
    let lock = match CoreLock::try_acquire(&layout.core_lock()) {
        Ok(Some(lock)) => lock,
        Ok(None) => return 0,
        Err(err) => {
            cannot_start(format_args!("{}: {err}", layout.core_lock().display()));
            return 1;
        }
    };
    if let Err(err) = crate::log::init_daemon(&layout.state, Some(crate::errors::start(&layout))) {
        eprintln!("zookeepr core serve goes on without its log: {err}");
    }
    if let Err(msg) = elevation_check(elevation(), std::env::var("ZOOKEEPR_ALLOW_ELEVATED").ok().as_deref()) {
        tracing::error!("{msg}");
        cannot_start(msg);
        return 1;
    }
    crate::errors::forget_shutdowns(&layout);
    if let Err(err) = platform::sys_shutdown_order(true) {
        tracing::warn!(%err, "at a shutdown the core may outlive its terminals");
    }
    let own_job = own_job
        .inspect_err(|err| tracing::warn!(%err, "no daemon job: children may outlive a crash"))
        .ok();
    if let Err(err) = crate::layout::prepare_run_dir(&layout) {
        tracing::error!(%err, "cannot use the run dir");
        cannot_start(err);
        return 1;
    }
    // SIGTERM is watched before anything is bound: one that comes while the daemon starts, or after its socket
    // answers but before the server's stop exists, is kept and drains the daemon as soon as it can (AC-CORE-19);
    // without the watch its default action would end the daemon uncleanly.
    let term = Arc::new(Deferred::<StopHandle>::default());
    let on_term = Arc::clone(&term);
    if let Err(err) = platform::sys_on_terminate(move || on_term.fire(|stop| stop.request(StopKind::Signal))) {
        tracing::warn!(%err, "cannot watch SIGTERM; it will end the core uncleanly");
    }
    // Once per start, before the store work so the login shell overlaps it; terminals wait for it on first use.
    let probe = Arc::new(Probe::detect());
    let clock = Arc::new(daemon_clock(&layout));
    let env = store::Env {
        fs: Arc::new(RealFs),
        clock: Arc::clone(&clock) as Arc<dyn store::Clock>,
        pid: std::process::id(),
    };
    let mut info = daemon_info(&layout, outer_job);
    // `core serve` keeps per-terminal files (`terminal.put_file`), runs its terminals in a PTY holder (they keep
    // running across its restart), and a WSL one says where the drives are mounted.
    let more = [
        zookeepr_proto::terminal::TERMINAL_PUT_FILE,
        zookeepr_proto::terminal::TERMINAL_PUT_PART,
        zookeepr_proto::picture::TERMINAL_PICTURE,
        zookeepr_proto::handshake::PTY_HOLDER,
        zookeepr_proto::mgmt::CORE_STOP_RESUME,
        zookeepr_proto::msg::TERMINAL_JOBS,
        zookeepr_proto::agent::AGENT_MARK_UNREAD,
        zookeepr_proto::errors::ERRORS_LIST,
        // All of `files.*` and `changes.*`.
        zookeepr_proto::files::FILES_LIST,
        zookeepr_proto::notes::CHANGES_NOTES,
        zookeepr_proto::files::FILES_PART,
        zookeepr_proto::files::CHANGES_FILE,
        zookeepr_proto::closed::TERMINAL_CLOSED,
        zookeepr_proto::since::WHEEL,
        zookeepr_proto::terminal::TERMINAL_LINE_EMPTY,
        zookeepr_proto::terminal::TERMINAL_PIN,
        zookeepr_proto::terminal::TERMINAL_TO_WORKTREE,
        zookeepr_proto::variables::VARIABLES,
        zookeepr_proto::update::AGENT_UPDATE,
        zookeepr_proto::update::AGENT_SESSION_UPDATE,
        zookeepr_proto::setup::SETUP_STATUS,
        zookeepr_proto::clone::PROJECT_CLONE,
    ];
    info.features.extend(more.map(str::to_owned));
    if cfg!(target_os = "linux") && layout.platform == Platform::Linux {
        info.features.push(zookeepr_proto::linger::CORE_LINGER.to_owned());
    }
    if wsl_distro(&info.env).is_some() {
        info.env.automount_root = Some(probe.automount_root.clone());
    }
    let core_path = core_json(&layout);
    let core_writer = Writer::new(env.clone(), core_path.clone());
    let facts = Facts {
        pid: info.pid,
        build: info.build.clone(),
        proto: info.proto,
        now_ms: clock.wall_ms(),
        boot: boot_facts(),
        run_dir: layout.run.to_string_lossy().into_owned(),
    };
    let mut io = RealStart {
        env,
        workspace: workspace_json(&layout),
        state: layout.state.clone(),
        core_path,
        core_writer: Arc::clone(&core_writer),
        core_file: None,
        env_id: info.env.id.parse().unwrap_or(EnvId::Native),
        windows_host: layout.platform == Platform::Windows,
        service: None,
        lock: Some(lock),
        socket: layout.socket.clone(),
        shell_dir: shell_integration::shell_dir(&layout.core_version_dir(&info.build)),
        keeper: Some(keeper_shell(&layout, &info, &probe, clock.mono_ms())),
        probe,
        info,
        clock,
        holders: Holders::new(layout.clone(), super::launch::own_build().to_owned()),
        found: Found::default(),
        rebooted: false,
        ended: Vec::new(),
        losses: Vec::new(),
    };
    let started = match startup::start(&mut io, &facts) {
        Ok(started) => started,
        Err(err) => {
            tracing::error!(step = ?err.step, error = %err.message, "core serve cannot start");
            cannot_start(format_args!("{:?}: {}", err.step, err.message));
            return 1;
        }
    };
    let server = started.bound;
    attach_usage(&server, &io.env, usage_json(&layout), layout.providers.claude.clone());
    server.attach_notes(&io.env, &layout.state);
    server.tell_errors();
    register_network(&server, &layout);
    tracing::info!(
        pid = started.core.pid,
        class = ?started.class,
        safe_mode = started.safe_mode,
        socket = %layout.socket.display(),
        "core serve started"
    );
    #[cfg(feature = "test-hooks")]
    server.holds().before_signals();
    term.arm(server.stop_handle(), |stop| stop.request(StopKind::Signal));
    let kind = server.wait_stop();
    #[cfg(feature = "test-hooks")]
    server.holds().before_drain();
    tracing::info!(?kind, "core serve draining");
    // `bind` set it; the committed record is the same either way.
    let core_file = io
        .core_file
        .take()
        .unwrap_or_else(|| Arc::new(CoreFile::new(started.core, core_writer)));
    let mut drain = RealDrain {
        server: &server,
        kind,
        service: None,
        core_file,
        holders: Arc::clone(&io.holders),
        handed: HashSet::new(),
    };
    let errors = lifecycle::drain(&mut drain, kind);
    server.shutdown_for_exit();
    // The hung-up terminals' programs and console hosts, and any exec child, end before the daemon does; what is
    // still running at the budget is killed with the job when the daemon exits.
    if let Some(job) = &own_job {
        let left = job.wait_children(Instant::now() + CHILD_GRACE);
        if left > 0 {
            tracing::warn!(left, "children still ran at exit; the daemon's job ends them");
        }
    }
    for error in &errors {
        tracing::error!(%error, "unclean drain; the next start is classified unclean");
    }
    #[cfg(feature = "test-hooks")]
    if layout.state.join(EXIT_GATE).exists() {
        tracing::info!("test hold: the exit gate");
        while layout.state.join(EXIT_GATE).exists() {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    tracing::info!(?kind, "core serve exiting");
    i32::from(!errors.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_check_refuses_any_other_socket_naming_both() {
        let given = Path::new("/h/other/core.sock");
        let own = |paths: &[&str]| Ok(paths.iter().map(PathBuf::from).collect());
        assert_eq!(
            socket_check(given, own(&["/h/run/core.sock", "/h/other/core.sock"])),
            Ok(())
        );
        let refused = socket_check(given, own(&["/h/run/core.sock"])).unwrap_err();
        assert!(
            refused.contains("/h/other/core.sock") && refused.contains("/h/run/core.sock"),
            "{refused}"
        );
        let unresolved = socket_check(given, Err(LayoutError::MissingVar("HOME"))).unwrap_err();
        assert!(
            unresolved.contains("/h/other/core.sock") && unresolved.contains("$HOME must be set"),
            "{unresolved}"
        );
    }

    #[test]
    fn elevated_daemon_refused_unless_allowed() {
        let ok = |e: bool, a: Option<&str>| elevation_check(Ok(e), a);
        assert_eq!(ok(false, None), Ok(()));
        assert_eq!(ok(false, Some("0")), Ok(()));
        let refused = ok(true, None).unwrap_err();
        assert!(
            refused.contains("elevated") && refused.contains("ZOOKEEPR_ALLOW_ELEVATED"),
            "{refused}"
        );
        assert!(ok(true, Some("0")).is_err());
        assert!(ok(true, Some("")).is_err());
        assert!(ok(true, Some("true")).is_err());
        assert_eq!(ok(true, Some("1")), Ok(()));
        // An unreadable token is refused like an elevated one.
        assert!(
            elevation_check(Err(io::Error::other("denied")), None)
                .unwrap_err()
                .contains("denied")
        );
        assert_eq!(elevation_check(Err(io::Error::other("denied")), Some("1")), Ok(()));
    }

    #[test]
    fn hooks_are_ignored_without_the_feature() {
        if !cfg!(feature = "test-hooks") {
            assert_eq!(hook("PATH"), None);
        }
        assert!(real_wall_ms() > 1_700_000_000_000);
    }
}
