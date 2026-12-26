//! The daemon-owned WSL keeper (D7, PLAN §WSL deploy, connect, keepalive step 4; S5 pins P1, P2, P6, P7): which
//! persistence the daemon reports, the launch argv, and when to launch, give up on and relaunch the Windows-side
//! `core keepalive`. Pure; the IO shell is `ipc::keeper`.
//!
//! A WSL daemon is `durable` only while a keeper is connected. Without interop ([`interop_available`]) it never
//! launches. Otherwise it launches at start, counts a
//! launch whose keeper has not connected within [`CONNECT_DEADLINE_MS`] as failed (with interop off, the
//! `wsl.exe` launched through `1_interop` hangs instead of failing), and relaunches after a failure or a lost
//! keeper with the backoff of [`BACKOFF_MS`].

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use zookeepr_proto::handshake::Persistence;

/// The distro init's interop server (P1): served by `wslhost.exe` under `wslservice.exe` for the instance's
/// lifetime, outside every user job. Never the daemon's inherited `WSL_INTEROP`, a session's socket that dies
/// with its `wsl.exe` (and puts the keeper into the app's kill job when that session is a bridge).
pub const INIT_INTEROP: &str = "/run/WSL/1_interop";

/// The interop server of a core, its PTY holders and every program they start: the init's where it `answers`, so a
/// Windows program started from a terminal is not born in the kill job of the app whose bridge started the core. Else
/// the `inherited` one, which works while its session does.
pub fn interop_server(inherited: &str, answers: impl Fn(&Path) -> bool) -> &str {
    if answers(Path::new(INIT_INTEROP)) {
        INIT_INTEROP
    } else {
        inherited
    }
}

/// Whether a WSL daemon can launch Windows programs (P2): WSL2 sets `WSL_INTEROP` exactly when interop is on (its
/// `WSLInterop` binfmt entry stays enabled VM-wide, so it is no signal there). WSL1 never sets the variable; there
/// the distro's own `WSLInterop` binfmt entry (`/proc/sys/fs/binfmt_misc/WSLInterop`, absent with `[interop]
/// enabled=false`) says it. `proc_version` is `/proc/version` (WSL1: `…-Microsoft`), `binfmt` that entry's text.
pub fn interop_available(wsl_interop: Option<&str>, proc_version: &str, binfmt: Option<&str>) -> bool {
    if wsl_interop.is_some_and(|v| !v.is_empty()) {
        return true;
    }
    let wsl1 = proc_version.contains("-Microsoft");
    wsl1 && binfmt.is_some_and(|text| text.lines().next() == Some("enabled"))
}

/// A launched keeper that has not said `hello` by then counts as a failed launch (P2).
pub const CONNECT_DEADLINE_MS: u64 = 30_000;

/// Delay before launch attempt `n` after `n` consecutive failures (the last repeats): 0, 1, 2, 5, 10, 30 s.
pub const BACKOFF_MS: [u64; 6] = [0, 1_000, 2_000, 5_000, 10_000, 30_000];

/// The delay after `failures` consecutive failed launches (or a lost keeper, which counts as one).
pub fn backoff_ms(failures: u32) -> u64 {
    let last = BACKOFF_MS.len() - 1;
    BACKOFF_MS[usize::try_from(failures).map_or(last, |n| n.min(last))]
}

/// The persistence a daemon reports: its start-up value (`degraded` in an outer kill-on-close job), and for a WSL
/// daemon also `degraded` until a keeper is connected (never `durable` by default, P6).
/// On a server that ends its user's programs at logout (`logout_ends`) it is `degraded` too.
pub fn persistence(base: Persistence, wsl: bool, keeper_connected: bool, logout_ends: bool) -> Persistence {
    if base == Persistence::Degraded || (wsl && !keeper_connected) || logout_ends {
        Persistence::Degraded
    } else {
        Persistence::Durable
    }
}

/// The persistence terminal records report, readable from any thread: [`persistence`] over the daemon's start-up
/// value and the hub's flags.
#[derive(Clone, Debug)]
pub struct Durability {
    base: Persistence,
    wsl: bool,
    flags: Flags,
}

/// What of the hub's state decides the persistence, readable without its lock.
#[derive(Clone, Debug, Default)]
pub struct Flags {
    /// A `keepalive` connection is accepted.
    pub keeper: Arc<AtomicBool>,
    /// `Live::logout_ends`.
    pub logout_ends: Arc<AtomicBool>,
}

impl Durability {
    pub fn new(base: Persistence, wsl: bool, flags: Flags) -> Self {
        Self { base, wsl, flags }
    }

    pub fn get(&self) -> Persistence {
        let on = |flag: &AtomicBool| flag.load(Ordering::Acquire);
        persistence(self.base, self.wsl, on(&self.flags.keeper), on(&self.flags.logout_ends))
    }
}

/// A daemon without a keeper: `base` always.
impl From<Persistence> for Durability {
    fn from(base: Persistence) -> Self {
        Self::new(base, false, Flags::default())
    }
}

/// `C:\Windows\System32\wsl.exe` under the automount root (P7; the root ends in `/`, default `/mnt/`), never a
/// hard-coded `/mnt/c`.
pub fn wsl_exe(automount_root: &str) -> String {
    format!("{automount_root}c/Windows/System32/wsl.exe")
}

/// The keeper's argv: `<wsl.exe> -d <distro> --exec [env ZOOKEEPR_HOME=<home>] <bin> core keepalive`. An isolated
/// instance passes its home through `env` (D52, PLAN §WSL step 5): `wsl.exe` starts the keeper with a fresh
/// environment, and the home alone resolves the daemon's socket (the daemon checks that at start, AC-CORE-28).
pub fn keeper_argv(wsl_exe: &str, distro: &str, home: Option<&str>, bin: &str) -> Vec<String> {
    let mut argv: Vec<String> = [wsl_exe, "-d", distro, "--exec"].map(str::to_owned).into();
    if let Some(home) = home {
        argv.push("env".to_owned());
        argv.push(format!("ZOOKEEPR_HOME={home}"));
    }
    argv.extend([bin, "core", "keepalive"].map(str::to_owned));
    argv
}

/// The program and arguments a launch runs: the argv itself, or with the `test-hooks` fake interop launcher, that
/// launcher with the whole argv as its arguments (it sees exactly what would run).
pub fn launch_command(argv: &[String], fake: Option<&str>) -> Option<(String, Vec<String>)> {
    match fake {
        Some(fake) => Some((fake.to_owned(), argv.to_vec())),
        None => argv
            .split_first()
            .map(|(program, args)| (program.clone(), args.to_vec())),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Not a WSL daemon: nothing to keep alive.
    Off,
    /// No keeper and none launched: interop is unavailable, or the daemon is past its last launch.
    Idle,
    /// The next launch is due at this monotonic time (ms).
    Due(u64),
    /// Launched; the keeper must say `hello` by this time.
    Launched(u64),
    Connected,
}

/// What [`Keeper::step`] decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    /// Launch a keeper now and report the outcome with [`Keeper::launched`].
    pub launch: bool,
    /// The keeper connected or went away: the reported persistence moved.
    pub changed: bool,
    /// A launched keeper missed its connect deadline: that launch failed.
    pub missed: bool,
}

/// The keeper launch schedule of one daemon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keeper {
    phase: Phase,
    /// `WSL_INTEROP` is set: launches can work.
    interop: bool,
    /// Consecutive failed launches (a lost keeper counts as one).
    failures: u32,
}

impl Keeper {
    /// The schedule at daemon start (`now`): a WSL daemon with interop launches at once; one without never does.
    pub fn new(wsl: bool, interop: bool, now: u64) -> Self {
        let phase = match (wsl, interop) {
            (false, _) => Phase::Off,
            (true, false) => Phase::Idle,
            (true, true) => Phase::Due(now),
        };
        Self {
            phase,
            interop,
            failures: 0,
        }
    }

    /// When [`Keeper::step`] must run next, if it waits for the clock.
    pub fn deadline(&self) -> Option<u64> {
        match self.phase {
            Phase::Due(at) | Phase::Launched(at) => Some(at),
            Phase::Off | Phase::Idle | Phase::Connected => None,
        }
    }

    /// Observes whether a keeper is connected now, and the clock: a new keeper ends any wait; a lost one is
    /// relaunched after one backoff step; a launch whose keeper missed its deadline counts as failed.
    pub fn step(&mut self, connected: bool, now: u64) -> Step {
        let mut changed = false;
        let mut missed = false;
        match (self.phase, connected) {
            (Phase::Off, _) | (Phase::Connected, true) => {}
            (Phase::Connected, false) => {
                changed = true;
                self.phase = Phase::Idle;
                if self.interop {
                    self.fail(now);
                }
            }
            (_, true) => {
                changed = true;
                self.phase = Phase::Connected;
                self.failures = 0;
            }
            (Phase::Launched(deadline), false) if now >= deadline => {
                missed = true;
                self.fail(now);
            }
            (Phase::Idle | Phase::Due(_) | Phase::Launched(_), false) => {}
        }
        let launch = matches!(self.phase, Phase::Due(at) if now >= at);
        Step {
            launch,
            changed,
            missed,
        }
    }

    /// Whether a launch now comes after one that failed or a keeper that went away.
    pub fn again(&self) -> bool {
        self.failures > 0
    }

    /// The outcome of the launch [`Keeper::step`] asked for: started (now waiting for the keeper's `hello`), or
    /// failed (the next attempt after the backoff).
    pub fn launched(&mut self, ok: bool, now: u64) {
        if self.phase == Phase::Connected {
            return;
        }
        if ok {
            self.phase = Phase::Launched(now.saturating_add(CONNECT_DEADLINE_MS));
        } else {
            self.fail(now);
        }
    }

    fn fail(&mut self, now: u64) {
        self.failures = self.failures.saturating_add(1);
        self.phase = Phase::Due(now.saturating_add(backoff_ms(self.failures)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO: Step = Step {
        launch: false,
        changed: false,
        missed: false,
    };
    const LAUNCH: Step = Step { launch: true, ..NO };
    const CHANGED: Step = Step { changed: true, ..NO };
    const MISSED: Step = Step { missed: true, ..NO };

    #[test]
    fn durable_only_with_a_keeper_in_wsl() {
        use Persistence::{Degraded, Durable};
        assert_eq!(
            persistence(Durable, false, false, false),
            Durable,
            "native needs no keeper"
        );
        assert_eq!(persistence(Durable, true, false, false), Degraded);
        assert_eq!(persistence(Durable, true, true, false), Durable);
        assert_eq!(
            persistence(Degraded, true, true, false),
            Degraded,
            "an outer kill job wins"
        );
        assert_eq!(persistence(Degraded, false, true, false), Degraded);
        assert_eq!(persistence(Durable, false, false, true), Degraded, "a logout ends it");

        let flags = Flags::default();
        let wsl = Durability::new(Durable, true, flags.clone());
        assert_eq!(wsl.get(), Degraded);
        flags.keeper.store(true, Ordering::Release);
        assert_eq!(wsl.get(), Durable);
        assert_eq!(Durability::from(Durable).get(), Durable);
        assert_eq!(Durability::from(Degraded).get(), Degraded);
    }

    #[test]
    fn backoff_is_0_1_2_5_10_30_then_30() {
        let delays: Vec<u64> = (0..9).map(backoff_ms).collect();
        assert_eq!(delays, [0, 1_000, 2_000, 5_000, 10_000, 30_000, 30_000, 30_000, 30_000]);
        assert_eq!(backoff_ms(u32::MAX), 30_000);
    }

    #[test]
    fn argv_finds_wsl_exe_under_the_automount_root() {
        assert_eq!(wsl_exe("/mnt/"), "/mnt/c/Windows/System32/wsl.exe");
        assert_eq!(wsl_exe("/"), "/c/Windows/System32/wsl.exe");
        let exe = wsl_exe("/win/");
        assert_eq!(
            keeper_argv(&exe, "Test", None, "/h/bin/zookeepr"),
            [
                "/win/c/Windows/System32/wsl.exe",
                "-d",
                "Test",
                "--exec",
                "/h/bin/zookeepr",
                "core",
                "keepalive"
            ]
        );
        let isolated = keeper_argv(&exe, "Ubuntu 2", Some("/tmp/zk h"), "/b/zookeepr");
        assert_eq!(
            isolated[3..],
            [
                "--exec",
                "env",
                "ZOOKEEPR_HOME=/tmp/zk h",
                "/b/zookeepr",
                "core",
                "keepalive"
            ]
        );
        assert_eq!(isolated[2], "Ubuntu 2");
    }

    #[test]
    fn fake_launcher_gets_the_whole_argv() {
        let argv = keeper_argv("/mnt/c/Windows/System32/wsl.exe", "T", None, "/z");
        let (program, args) = launch_command(&argv, None).unwrap();
        assert_eq!(program, "/mnt/c/Windows/System32/wsl.exe");
        assert_eq!(args, argv[1..]);
        let (program, args) = launch_command(&argv, Some("/fake")).unwrap();
        assert_eq!(program, "/fake");
        assert_eq!(args, argv);
        assert_eq!(launch_command(&[], None), None);
    }

    #[test]
    fn native_daemon_never_launches() {
        let mut k = Keeper::new(false, true, 0);
        assert_eq!(k.deadline(), None);
        assert_eq!(k.step(false, 100_000), NO);
        assert_eq!(k.step(true, 100_000), NO, "a keeper of a native daemon changes nothing");
        assert_eq!(k.deadline(), None);
    }

    #[test]
    fn interop_from_the_variable_on_wsl2_and_the_binfmt_entry_on_wsl1() {
        const WSL1: &str = "Linux version 4.4.0-26100-Microsoft (Microsoft@Microsoft.com) (gcc version 5.4.0)";
        const WSL2: &str = "Linux version 6.18.58.1-microsoft-standard-WSL2 (root@x) (gcc 13)";
        let enabled = Some("enabled\ninterpreter /init\n");
        assert!(interop_available(Some("/run/WSL/8_interop"), WSL2, enabled));
        assert!(
            !interop_available(None, WSL2, enabled),
            "WSL2's binfmt entry is VM-wide: no signal"
        );
        assert!(!interop_available(Some(""), WSL2, enabled));
        assert!(interop_available(None, WSL1, enabled), "WSL1 never sets WSL_INTEROP");
        assert!(
            !interop_available(None, WSL1, None),
            "WSL1 with interop off has no entry"
        );
        assert!(!interop_available(None, WSL1, Some("disabled\ninterpreter /init\n")));
    }

    #[test]
    fn no_interop_never_launches_but_a_keeper_still_counts() {
        let mut k = Keeper::new(true, false, 5);
        assert_eq!(k.deadline(), None);
        assert_eq!(k.step(false, 1_000_000), NO);
        assert_eq!(k.step(true, 1_000_001), CHANGED);
        assert_eq!(k.step(false, 1_000_002), CHANGED);
        assert_eq!(k.deadline(), None, "no relaunch without interop");
        assert_eq!(k.step(false, 9_000_000), NO);
    }

    #[test]
    fn launches_at_start_and_is_durable_once_connected() {
        let mut k = Keeper::new(true, true, 7);
        assert_eq!(k.deadline(), Some(7));
        assert_eq!(k.step(false, 6), NO, "not due yet");
        assert_eq!(k.step(false, 7), LAUNCH);
        k.launched(true, 7);
        assert_eq!(k.deadline(), Some(7 + CONNECT_DEADLINE_MS));
        assert_eq!(k.step(false, 7 + CONNECT_DEADLINE_MS - 1), NO);
        assert_eq!(k.step(true, 200), CHANGED);
        assert_eq!(k.deadline(), None);
        assert_eq!(k.step(true, 1_000_000), NO);
    }

    #[test]
    fn a_lost_keeper_is_relaunched_after_one_second() {
        let mut k = Keeper::new(true, true, 0);
        assert_eq!(k.step(false, 0), LAUNCH);
        k.launched(true, 0);
        assert_eq!(k.step(true, 100), CHANGED);
        assert!(!k.again());
        assert_eq!(k.step(false, 5_000), CHANGED);
        assert!(k.again());
        assert_eq!(k.deadline(), Some(6_000));
        assert_eq!(k.step(false, 5_999), NO);
        assert_eq!(k.step(false, 6_000), LAUNCH);
        k.launched(true, 6_000);
        assert_eq!(k.step(true, 6_100), CHANGED);
        assert_eq!(k.step(false, 7_000), CHANGED);
        assert_eq!(k.deadline(), Some(8_000), "a connect resets the failures");
    }

    #[test]
    fn failed_launches_back_off_without_shrinking() {
        // Every launch fails at once (the fake launcher's ENOENT): attempts at 0, 1, 3, 8, 18, 48, 78 s.
        let mut k = Keeper::new(true, true, 0);
        let mut attempts = Vec::new();
        let mut now = 0;
        for _ in 0..20 {
            if k.step(false, now).launch {
                attempts.push(now);
                k.launched(false, now);
            }
            if attempts.len() == 7 {
                break;
            }
            now = k.deadline().unwrap();
        }
        assert_eq!(attempts, [0, 1_000, 3_000, 8_000, 18_000, 48_000, 78_000]);
    }

    #[test]
    fn a_keeper_that_never_connects_fails_at_the_connect_deadline() {
        let mut k = Keeper::new(true, true, 0);
        assert!(k.step(false, 0).launch);
        k.launched(true, 0);
        assert_eq!(k.step(false, CONNECT_DEADLINE_MS), MISSED);
        assert_eq!(k.deadline(), Some(CONNECT_DEADLINE_MS + 1_000));
        assert_eq!(k.step(false, CONNECT_DEADLINE_MS + 1_000), LAUNCH);
        k.launched(true, CONNECT_DEADLINE_MS + 1_000);
        let second = 2 * CONNECT_DEADLINE_MS + 1_000;
        assert_eq!(k.step(false, second - 1), NO);
        assert_eq!(k.step(false, second), MISSED);
        assert_eq!(k.deadline(), Some(second + 2_000));
        // A late keeper still counts and cancels the pending relaunch.
        assert_eq!(k.step(true, second + 1), CHANGED);
        assert_eq!(k.deadline(), None);
        k.launched(false, second + 2);
        assert_eq!(k.deadline(), None, "an outcome after the connect is ignored");
    }
}
