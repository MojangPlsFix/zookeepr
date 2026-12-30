//! Test-only harness: isolated `ZOOKEEPR_HOME` instances, daemon and app drivers, fakes and journeys (D18b,
//! testing/E2E.md §2).
//!
//! Boundary: `publish = false`, used only as a `[dev-dependencies]` entry and never linked into a release binary.
//! Drives the `zookeepr` and `zookeepr-app` binaries (found through [`bin_dir`]), never their crates; threads and
//! channels, no async runtime.
//!
//! Failures panic: this is test code, and a panic with context is how a step fails. [`Must`] is the one way a
//! fallible call turns into such a panic.
//!
//! The process-driving parts (instances, daemons, wire clients, the CLI, the clock, cleanup) run on Linux and
//! native Windows (M1.X9), the fake harness's too (M3.X3); the pure parts (output
//! generators, the fake-harness script language, the `Mirror`, journeys) build everywhere.

pub mod app_invariants;
pub mod caps;
pub mod emit;
pub mod journey;
pub mod mirror;
pub mod probe;
pub mod replace_race;
pub mod script;

#[cfg(any(target_os = "linux", windows))]
pub mod app_driver;
#[cfg(any(target_os = "linux", windows))]
pub mod artifacts;
#[cfg(any(target_os = "linux", windows))]
pub mod block;
#[cfg(target_os = "linux")]
pub mod bus;
#[cfg(any(target_os = "linux", windows))]
pub mod cli;
#[cfg(any(target_os = "linux", windows))]
pub mod clock;
pub mod composer;
#[cfg(any(target_os = "linux", windows))]
pub mod daemon;
#[cfg(any(target_os = "linux", windows))]
pub mod fake;
pub mod fake_harness;
pub mod fake_hooks;
#[cfg(target_os = "linux")]
pub mod fs_audit;
#[cfg(any(target_os = "linux", windows))]
pub mod git_server;
#[cfg(any(target_os = "linux", windows))]
pub mod instance;
#[cfg(any(target_os = "linux", windows))]
pub mod procs;
pub mod profile;
#[cfg(any(target_os = "linux", windows))]
pub mod relay;
#[cfg(any(target_os = "linux", windows))]
pub mod release_server;
#[cfg(any(target_os = "linux", windows))]
pub mod remove;
#[cfg(any(target_os = "linux", windows))]
pub mod repo;
#[cfg(any(unix, windows))]
pub mod resize;
#[cfg(target_os = "linux")]
pub mod sshd;
#[cfg(windows)]
pub mod sys_windows;
#[cfg(any(target_os = "linux", windows))]
pub mod usage;
#[cfg(any(target_os = "linux", windows))]
pub mod wire;
#[cfg(windows)]
pub mod wsl;

use std::fmt::{Debug, Display};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub use caps::skip_without;
pub use journey::{Journey, Meta};
pub use mirror::{Mirror, Screen};

#[cfg(any(target_os = "linux", windows))]
pub use block::{BlockHandle, Hold};
#[cfg(any(target_os = "linux", windows))]
pub use cli::{Cli, CliOutput, TerminalEnv};
#[cfg(any(target_os = "linux", windows))]
pub use clock::Clock;
#[cfg(any(target_os = "linux", windows))]
pub use daemon::DaemonHandle;
#[cfg(any(target_os = "linux", windows))]
pub use fake::FakeHarness;
#[cfg(target_os = "linux")]
pub use fs_audit::FsAudit;
#[cfg(any(target_os = "linux", windows))]
pub use instance::{Instance, InstanceBuilder, TestHome};
#[cfg(any(target_os = "linux", windows))]
pub use relay::Relay;
#[cfg(any(target_os = "linux", windows))]
pub use repo::{Dirty, GitFixture, Repo, TreeDigest, tree_digest};
#[cfg(target_os = "linux")]
pub use sshd::Sshd;
#[cfg(any(target_os = "linux", windows))]
pub use wire::{ShellRun, TestApp};

/// What a zookeepr terminal gives its programs to name its instance (D22). A test run inside a zookeepr terminal (the
/// daily driver, docs/dogfooding.md) inherits them; a process a test starts for an instance of its own must not, or
/// it reaches the core hosting that terminal (an explicit `ZOOKEEPR_SOCKET` wins over `ZOOKEEPR_HOME`).
pub const TERMINAL_VARS: [&str; 4] = [
    "ZOOKEEPR_SOCKET",
    "ZOOKEEPR_TERMINAL_ID",
    "ZOOKEEPR_ENV",
    "ZOOKEEPR_BIN_DIR",
];

/// `cmd` without the [`TERMINAL_VARS`] of the test process; for a command that otherwise inherits its environment.
pub fn outside_terminal(cmd: &mut std::process::Command) -> &mut std::process::Command {
    for var in TERMINAL_VARS {
        cmd.env_remove(var);
    }
    cmd
}

/// Deadline of any wait whose timing is not under test. A limit, never a sleep (E2E.md §2.12 rule 2).
pub const PATIENCE: Duration = Duration::from_secs(20);

/// Poll interval of [`wait_for`]; the ≤ 10 ms polling E2E.md §2.12 allows.
pub const POLL: Duration = Duration::from_millis(10);

/// Turns a failed call into a panic that names what was attempted.
pub trait Must<T> {
    fn must(self, what: impl Display) -> T;
}

impl<T, E: Debug> Must<T> for Result<T, E> {
    #[track_caller]
    fn must(self, what: impl Display) -> T {
        match self {
            Ok(value) => value,
            Err(err) => panic!("{what}: {err:?}"),
        }
    }
}

impl<T> Must<T> for Option<T> {
    #[track_caller]
    fn must(self, what: impl Display) -> T {
        match self {
            Some(value) => value,
            None => panic!("{what}"),
        }
    }
}

/// The int/e2e scale (`ZOOKEEPR_TEST_SCALE`, E2E.md §1.1). Tests read iteration counts only from here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    /// The PR default.
    Pr,
    Nightly,
}

impl Scale {
    /// `pr` (or unset/empty) and `nightly`; anything else is an error naming the value.
    pub fn parse(value: Option<&str>) -> Result<Scale, String> {
        match value.unwrap_or("") {
            "" | "pr" => Ok(Scale::Pr),
            "nightly" => Ok(Scale::Nightly),
            other => Err(format!("ZOOKEEPR_TEST_SCALE={other:?}: expected pr or nightly")),
        }
    }

    /// Property-test cases.
    pub fn cases(self) -> u32 {
        match self {
            Scale::Pr => 256,
            Scale::Nightly => 100_000,
        }
    }

    /// Clients or calls in a storm.
    pub fn storm(self) -> u32 {
        match self {
            Scale::Pr => 50,
            Scale::Nightly => 1_000,
        }
    }

    /// Bytes of a flood.
    pub fn flood_bytes(self) -> u64 {
        match self {
            Scale::Pr => 10 << 20,
            Scale::Nightly => 100 << 20,
        }
    }

    /// Repetitions of a crash or restart loop.
    pub fn loops(self) -> u32 {
        match self {
            Scale::Pr => 1,
            Scale::Nightly => 20,
        }
    }
}

/// The scale of this run; panics on an unknown value.
pub fn scale() -> Scale {
    Scale::parse(std::env::var("ZOOKEEPR_TEST_SCALE").ok().as_deref()).must("ZOOKEEPR_TEST_SCALE")
}

/// The seed of `test`: `ZOOKEEPR_TEST_SEED` when set, else a hash of the test name (E2E.md §2.12 rule 3).
pub fn seed(test: &str) -> u64 {
    seed_from(std::env::var("ZOOKEEPR_TEST_SEED").ok().as_deref(), test)
}

/// [`seed`] over an explicit variable value.
pub fn seed_from(var: Option<&str>, test: &str) -> u64 {
    match var.map(str::trim).filter(|v| !v.is_empty()) {
        Some(value) => value
            .parse()
            .unwrap_or_else(|_| panic!("ZOOKEEPR_TEST_SEED={value:?} is not an unsigned integer")),
        None => fnv64(test.as_bytes()),
    }
}

/// FNV-1a 64: the kit's stable digest (seeds, transcripts, fingerprints). Not a security hash.
pub fn fnv64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &b| {
        (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// A deterministic xorshift generator for seeded choices.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// Uniform in `0..n` (`n > 0`).
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }
}

/// Polls `check` every [`POLL`] until it returns `Some`; panics naming `what` after `deadline`.
#[track_caller]
pub fn wait_for<T>(what: &str, deadline: Duration, mut check: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(
            start.elapsed() < deadline,
            "timed out after {deadline:?} waiting for {what}"
        );
        std::thread::sleep(POLL);
    }
}

/// [`wait_for`] a condition.
#[track_caller]
pub fn eventually(what: &str, deadline: Duration, mut check: impl FnMut() -> bool) {
    wait_for(what, deadline, || check().then_some(()));
}

/// Where the binaries under test are: `ZOOKEEPR_TEST_BIN_DIR`, else `target/e2e/bin/` of this workspace.
pub fn bin_dir() -> PathBuf {
    bin_dir_from(std::env::var_os("ZOOKEEPR_TEST_BIN_DIR"))
}

/// [`bin_dir`] over an explicit variable value (empty counts as unset).
pub fn bin_dir_from(var: Option<std::ffi::OsString>) -> PathBuf {
    match var.filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => workspace_target().join("e2e").join("bin"),
    }
}

/// `name` in [`bin_dir`]; a missing binary fails with the recipe that builds it, never with a skip.
#[track_caller]
pub fn bin(name: &str) -> PathBuf {
    let path = bin_dir().join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    assert!(path.is_file(), "{} is missing: run `just e2e-build`", path.display());
    path
}

/// The workspace `target/` directory.
pub fn workspace_target() -> PathBuf {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    // `crates/zookeepr-testkit` sits two levels below the workspace root.
    manifest.ancestors().nth(2).unwrap_or(manifest).join("target")
}

/// `s` as one POSIX shell word.
pub fn sh_quote(s: &str) -> String {
    if !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-+=:,@%".contains(&b))
    {
        return s.to_owned();
    }
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// `s` as one PowerShell word: a verbatim single-quoted string (no `$` or backtick expansion).
pub fn ps_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        // PowerShell also takes the typographic single quotes as quote characters.
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skip_is_a_failure_where_the_capability_is_declared_or_ci_declares_nothing() {
        use caps::refusal;
        // A developer machine declares nothing: the skip is allowed.
        assert_eq!(refusal("fish", None, false), None);
        // A CI job must say what it has; an empty list says it has nothing.
        assert!(
            refusal("fish", None, true)
                .unwrap()
                .contains("declares no ZOOKEEPR_TEST_CAPS")
        );
        assert_eq!(refusal("fish", Some(""), true), None);
        assert_eq!(refusal("fish", Some("zsh,fisher"), true), None);
        for ci in [false, true] {
            assert!(
                refusal("fish", Some("zsh, fish"), ci)
                    .unwrap()
                    .contains("declares `fish`")
            );
        }
    }

    #[test]
    fn scale_values_and_counts() {
        assert_eq!(Scale::parse(None), Ok(Scale::Pr));
        assert_eq!(Scale::parse(Some("")), Ok(Scale::Pr));
        assert_eq!(Scale::parse(Some("pr")), Ok(Scale::Pr));
        assert_eq!(Scale::parse(Some("nightly")), Ok(Scale::Nightly));
        assert!(Scale::parse(Some("PR")).unwrap_err().contains("\"PR\""));
        assert_eq!(
            (
                Scale::Pr.cases(),
                Scale::Pr.storm(),
                Scale::Pr.flood_bytes(),
                Scale::Pr.loops()
            ),
            (256, 50, 10 << 20, 1)
        );
        assert_eq!(
            (
                Scale::Nightly.cases(),
                Scale::Nightly.storm(),
                Scale::Nightly.flood_bytes(),
                Scale::Nightly.loops()
            ),
            (100_000, 1_000, 100 << 20, 20)
        );
    }

    #[test]
    fn seed_is_the_variable_or_the_name_hash() {
        assert_eq!(seed_from(Some("9137"), "x"), 9137);
        assert_eq!(seed_from(Some(" 7 "), "x"), 7);
        assert_eq!(seed_from(None, "e2e_03"), fnv64(b"e2e_03"));
        assert_eq!(seed_from(Some(""), "e2e_03"), fnv64(b"e2e_03"));
        assert_ne!(seed_from(None, "a"), seed_from(None, "b"));
        assert!(std::panic::catch_unwind(|| seed_from(Some("x1"), "t")).is_err());
    }

    #[test]
    fn fnv64_reference_values() {
        assert_eq!(fnv64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv64(b"foobar"), 0x85944171f73967e8);
    }

    #[test]
    fn rng_reference_sequence() {
        // xorshift64 (13, 7, 17) over the seed spread by the golden ratio: seeds reproduce across versions.
        let mut r = Rng::new(1);
        assert_eq!(
            [r.next_u64(), r.next_u64(), r.next_u64()],
            [0xdc1b_77ae_0bf3_4dad, 0x64f0_eeb9_026e_6076, 0x7b07_ce91_e590_6136]
        );
    }

    #[test]
    fn seed_reads_the_environment() {
        let var = std::env::var("ZOOKEEPR_TEST_SEED").ok();
        assert_eq!(seed("abc"), seed_from(var.as_deref(), "abc"));
        if var.is_none() {
            assert_eq!(seed("abc"), fnv64(b"abc"));
        }
    }

    #[test]
    fn eventually_fails_after_its_deadline() {
        eventually("at once", PATIENCE, || true);
        let err = std::panic::catch_unwind(|| eventually("never", Duration::from_millis(20), || false));
        assert!(err.is_err());
    }

    #[test]
    fn bin_dir_variable() {
        let default = workspace_target().join("e2e").join("bin");
        assert_eq!(bin_dir_from(None), default);
        assert_eq!(bin_dir_from(Some("".into())), default);
        assert_eq!(bin_dir_from(Some("/x/bin".into())), PathBuf::from("/x/bin"));
    }

    #[test]
    fn rng_is_deterministic_and_bounded() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        let xs: Vec<u64> = (0..8).map(|_| a.next_u64()).collect();
        assert_eq!(xs, (0..8).map(|_| b.next_u64()).collect::<Vec<_>>());
        assert_ne!(xs[0], xs[1]);
        assert_ne!(Rng::new(1).next_u64(), Rng::new(2).next_u64());
        let mut r = Rng::new(3);
        let draws: Vec<u64> = (0..200).map(|_| r.below(7)).collect();
        assert!(draws.iter().all(|&d| d < 7));
        assert!((0..7).all(|v| draws.contains(&v)));
        // Seed 0 still moves (the `| 1`).
        assert_ne!(Rng::new(0).next_u64(), 0);
    }

    #[test]
    fn wait_for_returns_the_value_or_names_the_wait() {
        let mut n = 0;
        assert_eq!(
            wait_for("three polls", PATIENCE, || {
                n += 1;
                (n == 3).then_some(n)
            }),
            3
        );
        let err = std::panic::catch_unwind(|| wait_for::<()>("never", Duration::from_millis(30), || None));
        let msg = *err.unwrap_err().downcast::<String>().unwrap();
        assert!(msg.contains("waiting for never"), "{msg}");
    }

    #[test]
    fn must_names_the_attempt() {
        assert_eq!(Ok::<_, String>(1).must("x"), 1);
        assert_eq!(Some(2).must("y"), 2);
        let err = std::panic::catch_unwind(|| Err::<(), _>("boom").must("open f")).unwrap_err();
        assert_eq!(*err.downcast::<String>().unwrap(), "open f: \"boom\"");
        let err = std::panic::catch_unwind(|| None::<()>.must("no z")).unwrap_err();
        assert_eq!(*err.downcast::<String>().unwrap(), "no z");
    }

    #[test]
    fn bin_dir_default_and_missing_binary_message() {
        assert!(workspace_target().ends_with("target"));
        if std::env::var_os("ZOOKEEPR_TEST_BIN_DIR").is_none() {
            assert!(bin_dir().ends_with("target/e2e/bin"));
        }
        let err = std::panic::catch_unwind(|| bin("zk-no-such-binary")).unwrap_err();
        let msg = *err.downcast::<String>().unwrap();
        assert!(msg.ends_with("is missing: run `just e2e-build`"), "{msg}");
    }

    #[test]
    fn ps_quote_words() {
        assert_eq!(ps_quote(r"C:\zkt\ab12"), r"'C:\zkt\ab12'");
        assert_eq!(ps_quote(""), "''");
        assert_eq!(ps_quote("it's $x `n"), "'it''s $x `n'");
        assert_eq!(ps_quote("a\u{2019}b"), "'a\u{2019}\u{2019}b'");
    }

    #[test]
    fn sh_quote_words() {
        assert_eq!(sh_quote("/tmp/zk/ab12"), "/tmp/zk/ab12");
        assert_eq!(sh_quote(""), "''");
        assert_eq!(sh_quote("a b"), "'a b'");
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
        assert_eq!(sh_quote("$(x)"), "'$(x)'");
        assert_eq!(sh_quote("a=b,c:d@e%f+g"), "a=b,c:d@e%f+g");
    }
}
