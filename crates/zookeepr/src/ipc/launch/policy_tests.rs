use std::io;
use std::time::Duration;

use zookeepr_proto::error::ErrorCode;

use super::*;

const S: Duration = Duration::from_secs(1);

/// A scripted [`LaunchIo`] on a virtual clock that only `sleep` advances.
struct Fake {
    now: Duration,
    calls: Vec<&'static str>,
    /// `connect` succeeds from this instant on.
    listening_at: Option<Duration>,
    /// What `connect` fails with before that.
    refuse: io::ErrorKind,
    lock_free_at: Duration,
    lock_fails: bool,
    prepare_fails: bool,
    /// `predecessor_gone` is true from this instant on.
    gone_at: Option<Duration>,
    gone_fails: bool,
    /// The spawned daemon listens this long after `spawn`; `None`: it never binds.
    binds_after: Option<Duration>,
    spawn_fails: Option<fn() -> SpawnError>,
    /// What the spawned core says before it ends, and how long after `spawn`.
    ends_with: Option<(Duration, &'static str)>,
    /// When `try_spawn_lock` returned the lock.
    locked_at: Option<Duration>,
    /// Virtual time each `connect` takes.
    connect_cost: Duration,
    /// A raw OS error `connect` fails with instead of `refuse`.
    refuse_raw: Option<i32>,
}

impl Fake {
    fn new(refuse: io::ErrorKind) -> Fake {
        Fake {
            now: Duration::ZERO,
            calls: Vec::new(),
            listening_at: None,
            refuse,
            lock_free_at: Duration::ZERO,
            lock_fails: false,
            prepare_fails: false,
            gone_at: Some(Duration::ZERO),
            gone_fails: false,
            binds_after: Some(Duration::from_millis(50)),
            spawn_fails: None,
            ends_with: None,
            locked_at: None,
            connect_cost: Duration::ZERO,
            refuse_raw: None,
        }
    }

    fn count(&self, call: &str) -> usize {
        self.calls.iter().filter(|c| **c == call).count()
    }

    /// Every call except `connect` and `sleep`, in order.
    fn steps(&self) -> Vec<&'static str> {
        self.calls
            .iter()
            .copied()
            .filter(|c| *c != "connect" && *c != "sleep")
            .collect()
    }
}

impl LaunchIo for Fake {
    type Conn = Duration;
    type Lock = ();

    fn connect(&mut self) -> io::Result<Duration> {
        self.calls.push("connect");
        self.now += self.connect_cost;
        match self.listening_at {
            Some(at) if self.now >= at => Ok(self.now),
            _ => Err(self
                .refuse_raw
                .map_or_else(|| io::Error::from(self.refuse), io::Error::from_raw_os_error)),
        }
    }

    fn try_spawn_lock(&mut self) -> io::Result<Option<()>> {
        self.calls.push("lock");
        if self.lock_fails {
            return Err(io::Error::other("read-only state dir"));
        }
        if self.now >= self.lock_free_at {
            self.locked_at = Some(self.now);
            return Ok(Some(()));
        }
        Ok(None)
    }

    fn prepare(&mut self) -> io::Result<()> {
        self.calls.push("prepare");
        if self.prepare_fails {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        Ok(())
    }

    fn predecessor_gone(&mut self) -> io::Result<bool> {
        self.calls.push("gone?");
        if self.gone_fails {
            return Err(io::Error::other("systemctl failed"));
        }
        Ok(self.gone_at.is_some_and(|at| self.now >= at))
    }

    fn spawn(&mut self) -> Result<(), SpawnError> {
        self.calls.push("spawn");
        if let Some(err) = self.spawn_fails {
            return Err(err());
        }
        if let Some(after) = self.binds_after {
            self.listening_at = Some(self.now + after);
        }
        self.ends_with = self.ends_with.map(|(after, why)| (self.now + after, why));
        Ok(())
    }

    fn spawn_failure(&mut self) -> Option<String> {
        self.ends_with
            .and_then(|(at, why)| (self.now >= at).then(|| why.to_owned()))
    }

    fn now(&self) -> Duration {
        self.now
    }

    fn sleep(&mut self, duration: Duration) {
        self.calls.push("sleep");
        self.now += duration;
    }
}

fn run(fake: &mut Fake, caller: Caller) -> Result<Duration, LaunchError> {
    ensure_daemon(fake, caller, "/run/core.sock")
}

fn code(result: &Result<Duration, LaunchError>) -> Option<ErrorCode> {
    result.as_ref().err().map(|err| err.body().code)
}

const AUTOSTART_KINDS: [io::ErrorKind; 2] = [io::ErrorKind::NotFound, io::ErrorKind::ConnectionRefused];
const SANDBOX_KINDS: [io::ErrorKind; 3] = [
    io::ErrorKind::NotFound,
    io::ErrorKind::ConnectionRefused,
    io::ErrorKind::PermissionDenied,
];

#[test]
fn managed_never_spawns_or_locks() {
    // AC-CORE-52 (unit), AC-CLI-05: ENOENT, ECONNREFUSED and EACCES/EPERM (both `PermissionDenied`).
    for kind in SANDBOX_KINDS {
        let mut fake = Fake::new(kind);
        let result = run(&mut fake, Caller::Managed);
        assert_eq!(code(&result), Some(ErrorCode::SandboxDenied), "{kind:?}");
        assert_eq!(fake.calls, ["connect"], "{kind:?}: no lock, no copy, no spawn");
        let body = result.unwrap_err().body();
        assert!(body.hint.unwrap().contains("escalated permissions"));
        assert!(body.message.contains("/run/core.sock"), "{}", body.message);
    }
}

#[test]
fn connected_caller_does_nothing_else() {
    for caller in [Caller::Managed, Caller::Unmanaged] {
        let mut fake = Fake::new(io::ErrorKind::NotFound);
        fake.listening_at = Some(Duration::ZERO);
        assert_eq!(run(&mut fake, caller), Ok(Duration::ZERO));
        assert_eq!(fake.calls, ["connect"]);
    }
}

#[test]
fn unmanaged_missing_or_refused_autostarts_once() {
    for kind in AUTOSTART_KINDS {
        let mut fake = Fake::new(kind);
        let result = run(&mut fake, Caller::Unmanaged);
        assert_eq!(result, Ok(Duration::from_millis(50)), "{kind:?}");
        assert_eq!(fake.steps(), ["lock", "prepare", "gone?", "spawn"], "{kind:?}");
        assert_eq!(fake.calls[..2], ["connect", "lock"]);
        assert_eq!(fake.calls[2], "connect", "connects again under the lock");
    }
}

#[test]
fn unmanaged_permission_error_is_sandbox_denied_without_lock() {
    let mut fake = Fake::new(io::ErrorKind::PermissionDenied);
    assert_eq!(code(&run(&mut fake, Caller::Unmanaged)), Some(ErrorCode::SandboxDenied));
    assert_eq!(fake.calls, ["connect"]);
}

#[test]
fn other_connect_errors_are_unavailable_without_lock() {
    for caller in [Caller::Managed, Caller::Unmanaged] {
        let mut fake = Fake::new(io::ErrorKind::Unsupported);
        let result = run(&mut fake, caller);
        assert_eq!(code(&result), Some(ErrorCode::Unavailable));
        assert_eq!(fake.calls, ["connect"]);
        assert!(result.unwrap_err().body().hint.is_none());
    }
}

#[test]
fn second_connect_under_the_lock_wins_without_spawn() {
    // Another launcher started the daemon while this one waited for spawn.lock.
    let mut fake = Fake::new(io::ErrorKind::ConnectionRefused);
    fake.lock_free_at = 2 * S;
    fake.listening_at = Some(2 * S);
    assert_eq!(run(&mut fake, Caller::Unmanaged), Ok(2 * S));
    assert_eq!(fake.count("spawn"), 0);
    assert_eq!(fake.count("prepare"), 0);
}

#[test]
fn error_under_the_lock_follows_the_table() {
    // The socket became unreadable while waiting: no copy, no spawn.
    struct Flip(Fake);
    impl LaunchIo for Flip {
        type Conn = Duration;
        type Lock = ();
        fn connect(&mut self) -> io::Result<Duration> {
            self.0.connect()
        }
        fn try_spawn_lock(&mut self) -> io::Result<Option<()>> {
            self.0.refuse = io::ErrorKind::PermissionDenied;
            self.0.try_spawn_lock()
        }
        fn prepare(&mut self) -> io::Result<()> {
            self.0.prepare()
        }
        fn predecessor_gone(&mut self) -> io::Result<bool> {
            self.0.predecessor_gone()
        }
        fn spawn(&mut self) -> Result<(), SpawnError> {
            self.0.spawn()
        }
        fn spawn_failure(&mut self) -> Option<String> {
            self.0.spawn_failure()
        }
        fn now(&self) -> Duration {
            self.0.now()
        }
        fn sleep(&mut self, duration: Duration) {
            self.0.sleep(duration);
        }
    }
    let mut flip = Flip(Fake::new(io::ErrorKind::NotFound));
    let result = ensure_daemon(&mut flip, Caller::Unmanaged, "s");
    assert!(matches!(result, Err(LaunchError::SandboxDenied(_))));
    assert_eq!(flip.0.steps(), ["lock"]);
}

#[test]
fn spawn_wait_capped_at_15s() {
    // AC-CORE-08: a daemon that never binds is `unavailable` at virtual 15 s, not before.
    let mut fake = Fake::new(io::ErrorKind::NotFound);
    fake.binds_after = None;
    let result = run(&mut fake, Caller::Unmanaged);
    assert_eq!(code(&result), Some(ErrorCode::Unavailable));
    assert_eq!(fake.now, START_WAIT);
    assert_eq!(fake.count("spawn"), 1);
    assert_eq!(fake.calls.last(), Some(&"connect"), "the last probe ran at 15 s");

    // One that binds at 14.99 s is in time.
    let mut fake = Fake::new(io::ErrorKind::NotFound);
    fake.binds_after = Some(START_WAIT - POLL);
    assert_eq!(run(&mut fake, Caller::Unmanaged), Ok(START_WAIT - POLL));
}

/// AC-SSH-80: a core that ends at its start is not waited for, and its own reason is told.
#[test]
fn a_core_that_cannot_start_says_why() {
    let mut fake = Fake::new(io::ErrorKind::NotFound);
    fake.binds_after = None;
    fake.ends_with = Some((S, "State: No space left on device (os error 28)"));
    let result = run(&mut fake, Caller::Unmanaged);
    let body = result.expect_err("no core").body();
    assert_eq!(
        (body.code, body.message.as_str()),
        (
            ErrorCode::Unavailable,
            "the core did not start: State: No space left on device (os error 28)"
        )
    );
    assert_eq!(fake.now, S);
}

#[test]
fn spawn_lock_wait_capped_at_15s() {
    // AC-CORE-08: spawn.lock held by another holder for more than 15 s.
    let mut fake = Fake::new(io::ErrorKind::NotFound);
    fake.lock_free_at = START_WAIT + S;
    let result = run(&mut fake, Caller::Unmanaged);
    assert_eq!(code(&result), Some(ErrorCode::Unavailable));
    assert_eq!(fake.now, LOCK_WAIT);
    assert_eq!(fake.steps().last(), Some(&"lock"));
    assert_eq!(fake.count("prepare"), 0);

    // Released at 14.99 s: taken, and the 15 s start budget begins after it.
    let mut fake = Fake::new(io::ErrorKind::NotFound);
    fake.lock_free_at = LOCK_WAIT - POLL;
    fake.binds_after = Some(START_WAIT - POLL);
    assert_eq!(fake.locked_at, None);
    assert_eq!(
        run(&mut fake, Caller::Unmanaged),
        Ok(LOCK_WAIT - POLL + START_WAIT - POLL)
    );
    assert_eq!(fake.locked_at, Some(LOCK_WAIT - POLL));

    // The 15 s count from when the wait began, not from the clock's origin.
    let mut fake = Fake::new(io::ErrorKind::NotFound);
    fake.connect_cost = 2 * S;
    fake.lock_free_at = Duration::MAX;
    assert_eq!(code(&run(&mut fake, Caller::Unmanaged)), Some(ErrorCode::Unavailable));
    assert_eq!(fake.now, 2 * S + LOCK_WAIT);
}

#[test]
fn spawn_waits_for_the_previous_daemon() {
    // AC-CORE-26 (unit): the replacement starts only once the old unit/lock is gone.
    let mut fake = Fake::new(io::ErrorKind::ConnectionRefused);
    fake.gone_at = Some(2 * S);
    assert_eq!(run(&mut fake, Caller::Unmanaged), Ok(2 * S + Duration::from_millis(50)));
    assert_eq!(fake.count("spawn"), 1);
    let spawn = fake.calls.iter().position(|c| *c == "spawn").unwrap();
    assert_eq!(fake.calls[spawn - 1], "gone?");

    // Never gone: no spawn, `unavailable` at 15 s.
    let mut fake = Fake::new(io::ErrorKind::ConnectionRefused);
    fake.gone_at = None;
    assert_eq!(code(&run(&mut fake, Caller::Unmanaged)), Some(ErrorCode::Unavailable));
    assert_eq!((fake.count("spawn"), fake.now), (0, START_WAIT));

    // A predecessor that starts answering meanwhile is used as is.
    let mut fake = Fake::new(io::ErrorKind::ConnectionRefused);
    fake.gone_at = None;
    fake.listening_at = Some(S);
    assert_eq!(run(&mut fake, Caller::Unmanaged), Ok(S));
    assert_eq!(fake.count("spawn"), 0);
}

#[test]
fn io_failures_are_unavailable() {
    let mut fake = Fake::new(io::ErrorKind::NotFound);
    fake.lock_fails = true;
    assert_eq!(code(&run(&mut fake, Caller::Unmanaged)), Some(ErrorCode::Unavailable));
    assert_eq!(fake.steps(), ["lock"]);

    // AC-CLI-04: the versioned copy cannot be written.
    let mut fake = Fake::new(io::ErrorKind::NotFound);
    fake.prepare_fails = true;
    let result = run(&mut fake, Caller::Unmanaged);
    assert_eq!(code(&result), Some(ErrorCode::Unavailable));
    assert_eq!(fake.steps(), ["lock", "prepare"]);
    assert!(result.unwrap_err().to_string().contains("versioned core"));

    let mut fake = Fake::new(io::ErrorKind::NotFound);
    fake.gone_fails = true;
    assert_eq!(code(&run(&mut fake, Caller::Unmanaged)), Some(ErrorCode::Unavailable));
    assert_eq!(fake.count("spawn"), 0);
}

#[test]
fn spawn_failures_map_to_codes() {
    let mut fake = Fake::new(io::ErrorKind::NotFound);
    fake.spawn_fails = Some(|| SpawnError::BreakawayDenied("job forbids breakaway".to_owned()));
    let result = run(&mut fake, Caller::Unmanaged);
    assert_eq!(
        result,
        Err(LaunchError::BreakawayDenied("job forbids breakaway".to_owned()))
    );
    assert_eq!(fake.count("connect"), 2, "no wait after a failed spawn");

    let mut fake = Fake::new(io::ErrorKind::NotFound);
    fake.spawn_fails = Some(|| SpawnError::from(io::Error::other("exec failed")));
    let result = run(&mut fake, Caller::Unmanaged);
    assert_eq!(code(&result), Some(ErrorCode::Unavailable));
    assert!(result.unwrap_err().to_string().contains("exec failed"));
}

#[test]
fn decision_table() {
    use Action::*;
    use Failure::*;
    let cases = [
        (Caller::Managed, Missing, SandboxDenied),
        (Caller::Managed, Refused, SandboxDenied),
        (Caller::Managed, Denied, SandboxDenied),
        (Caller::Managed, Other, Unavailable),
        (Caller::Unmanaged, Missing, Autostart),
        (Caller::Unmanaged, Refused, Autostart),
        (Caller::Unmanaged, Denied, SandboxDenied),
        (Caller::Unmanaged, Other, Unavailable),
    ];
    for (caller, failure, expected) in cases {
        assert_eq!(action(caller, failure), expected, "{caller:?} {failure:?}");
    }
}

/// Whoever may not start a core reads whether there is none or whether it may not reach it.
#[test]
fn a_managed_caller_reads_why_it_has_no_core() {
    let says = |kind| {
        let result = run(&mut Fake::new(kind), Caller::Managed);
        result.unwrap_err().to_string()
    };
    assert!(says(io::ErrorKind::NotFound).starts_with("there is no core socket at "));
    assert!(says(io::ErrorKind::PermissionDenied).starts_with("cannot connect to the core socket "));
}

#[test]
fn windows_netdown_is_a_missing_socket() {
    // Server 2022 reports a socket path whose directory does not exist (first start) as WSAENETDOWN.
    assert_eq!(classify(&io::Error::from_raw_os_error(10050)), Failure::Missing);
    assert_eq!(classify(&io::Error::from_raw_os_error(10051)), Failure::Other);
    let wrapped = io::Error::other(io::Error::from_raw_os_error(10050));
    assert_eq!(classify(&wrapped), Failure::Other, "only the raw code counts");

    let mut fake = Fake::new(io::ErrorKind::Other);
    fake.refuse_raw = Some(10050);
    assert_eq!(run(&mut fake, Caller::Unmanaged), Ok(Duration::from_millis(50)));
    assert_eq!(fake.steps(), ["lock", "prepare", "gone?", "spawn"]);

    let mut fake = Fake::new(io::ErrorKind::Other);
    fake.refuse_raw = Some(10050);
    assert_eq!(code(&run(&mut fake, Caller::Managed)), Some(ErrorCode::SandboxDenied));
    assert_eq!(fake.calls, ["connect"]);
}

#[test]
fn windows_invalid_argument_is_a_core_that_starts_or_goes() {
    // `core restart` on Windows 11 met it while the new core bound its socket.
    assert_eq!(classify(&io::Error::from_raw_os_error(10022)), Failure::Refused);
    let mut fake = Fake::new(io::ErrorKind::Other);
    fake.refuse_raw = Some(10022);
    assert_eq!(run(&mut fake, Caller::Unmanaged), Ok(Duration::from_millis(50)));
    assert_eq!(fake.steps(), ["lock", "prepare", "gone?", "spawn"]);
}

#[test]
fn classify_by_error_kind() {
    let kind = |kind: io::ErrorKind| classify(&io::Error::from(kind));
    assert_eq!(kind(io::ErrorKind::NotFound), Failure::Missing);
    assert_eq!(kind(io::ErrorKind::ConnectionRefused), Failure::Refused);
    assert_eq!(kind(io::ErrorKind::PermissionDenied), Failure::Denied);
    for other in [
        io::ErrorKind::AddrInUse,
        io::ErrorKind::TimedOut,
        io::ErrorKind::Unsupported,
        io::ErrorKind::InvalidInput,
    ] {
        assert_eq!(kind(other), Failure::Other, "{other:?}");
    }
}

#[test]
fn an_unanswered_close_launches_again_within_the_start_wait() {
    assert!(relaunches(Duration::ZERO));
    assert!(relaunches(START_WAIT - Duration::from_millis(1)));
    assert!(!relaunches(START_WAIT), "a core that never answers ends the caller");
}

#[test]
fn caller_from_socket_var() {
    assert_eq!(Caller::from_socket_var(Some("/run/zk/core.sock")), Caller::Managed);
    assert_eq!(Caller::from_socket_var(Some("")), Caller::Unmanaged);
    assert_eq!(Caller::from_socket_var(None), Caller::Unmanaged);
}

#[test]
fn error_bodies() {
    let denied = LaunchError::SandboxDenied("m1".to_owned());
    let body = denied.body();
    assert_eq!(
        (body.code, body.message.as_str(), body.hint.as_deref()),
        (ErrorCode::SandboxDenied, "m1", Some(SANDBOX_HINT))
    );
    let body = LaunchError::Unavailable("m2".to_owned()).body();
    assert_eq!(
        (body.code, body.message.as_str(), body.hint),
        (ErrorCode::Unavailable, "m2", None)
    );
    let body = LaunchError::BreakawayDenied("m3".to_owned()).body();
    assert_eq!((body.code, body.message.as_str()), (ErrorCode::BreakawayDenied, "m3"));
    assert_eq!(denied.to_string(), "m1");
    assert_eq!(LaunchError::Unavailable("m2".to_owned()).to_string(), "m2");
    assert_eq!(EXIT_TRANSPORT, 3);
}
