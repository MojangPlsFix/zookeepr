//! `FsAudit` (testing/E2E.md §2.2, AC-ENV-11, AC-ENV-19): proves that zookeepr processes never read, stat, list
//! or write a path under the sentinels (the fake HOME, `$XDG_RUNTIME_DIR`, …), which fingerprints alone cannot.
//! No product instrumentation: every `zookeepr` the instance runs goes through `strace -f -ff -D -s 0 -e
//! trace=%file,%desc`, which also follows the daemons a CLI call or bridge starts and their terminals.
//!
//! [`FsAudit::install`] moves `<h>/install/zookeepr` to `zookeepr.real` behind a wrapper script, so the CLI, the
//! `TestApp`/`zookeepr-app` bridges and every daemon they autostart are traced, one log per process under
//! `<h>/test/fs-audit/`. [`FsAudit::wrap`] puts another binary (e.g. a WSL-style deployed copy) behind the same
//! wrapper. [`FsAudit::assert_clean`] waits for every traced process to exit and checks the logs. Lines after a
//! process `exec`s anything but a `zookeepr` image (a terminal's program, e.g. the user's login shell reading its
//! rc files) are the user's and not audited. `strace` is required: without it the audit panics, never skips.
//!
//! A wrapper has the build (`<ver>+<hash8>`, FNV-1a 32 of the file) of the binary it wraps: its last line is a
//! comment chosen to make the hashes equal ([`fnv_bridge`]). The app holds its cores against the build of the
//! `zookeepr` it runs, which is the wrapper, while the daemon reports the real binary's; a mismatch would make
//! the app restart every idle core it meets.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::instance::TestHome;
use crate::{Must, PATIENCE, sh_quote, wait_for};

/// Where `strace` may live.
const STRACE: [&str; 4] = ["/usr/bin/strace", "/usr/sbin/strace", "/bin/strace", "/sbin/strace"];

/// FNV-1a 32 (a build's `<hash8>`): its offset basis and prime.
const FNV_BASIS: u32 = 0x811c_9dc5;
const FNV_PRIME: u32 = 0x0100_0193;
/// The inverse of [`FNV_PRIME`] mod 2^32 (Newton's iteration; each step doubles the correct low bits).
const FNV_PRIME_INV: u32 = {
    let mut inv = FNV_PRIME;
    let mut i = 0;
    while i < 5 {
        inv = inv.wrapping_mul(2u32.wrapping_sub(FNV_PRIME.wrapping_mul(inv)));
        i += 1;
    }
    inv
};

/// The FNV-1a 32 state `state` after `bytes`.
fn fnv32(state: u32, bytes: &[u8]) -> u32 {
    bytes
        .iter()
        .fold(state, |h, &b| (h ^ u32::from(b)).wrapping_mul(FNV_PRIME))
}

/// The FNV-1a 32 hash of the file at `path`.
fn fnv32_file(path: &Path) -> u32 {
    let mut file = fs::File::open(path).must(format!("open {}", path.display()));
    let mut buf = vec![0u8; 256 << 10];
    let mut h = FNV_BASIS;
    loop {
        match file.read(&mut buf).must(format!("read {}", path.display())) {
            0 => return h,
            n => h = fnv32(h, &buf[..n]),
        }
    }
}

/// A comment line that takes the FNV-1a 32 state `from` to `to`: `# build <6 base64 chars>\n`, met in the middle
/// (three chars hashed forward from `from`, three unhashed back from `to`; about 16 solutions expected).
fn fnv_bridge(from: u32, to: u32) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    const HEAD: &str = "# build ";
    let unstep = |h: u32, b: u8| h.wrapping_mul(FNV_PRIME_INV) ^ u32::from(b);
    let triples = || {
        ALPHABET.iter().flat_map(|&a| {
            ALPHABET
                .iter()
                .flat_map(move |&b| ALPHABET.iter().map(move |&c| [a, b, c]))
        })
    };
    let before_newline = unstep(to, b'\n');
    let back: HashMap<u32, [u8; 3]> = triples()
        .map(|t| (t.iter().rev().fold(before_newline, |h, &b| unstep(h, b)), t))
        .collect();
    let head = fnv32(from, HEAD.as_bytes());
    let (front, back) = triples()
        .find_map(|t| back.get(&fnv32(head, &t)).map(|&b| (t, b)))
        .must(format!("no 6-char FNV bridge from {from:08x} to {to:08x}"));
    let tail: String = front.iter().chain(&back).map(|&b| char::from(b)).collect();
    format!("{HEAD}{tail}\n")
}

/// What a `zookeepr` process may touch under a forbidden root.
#[derive(Clone, Debug, Default)]
pub struct Allow {
    /// Instance roots under a sentinel (a WSL-style `<h>` under the fake HOME): everything below them, and each
    /// ancestor itself (resolving `<h>` stats and readlinks every component).
    pub roots: Vec<PathBuf>,
    /// Exact paths, e.g. the systemd user manager probe `$XDG_RUNTIME_DIR/systemd/private` (D5, S5 P5), which
    /// decides `systemd-run` versus `setsid` also for an isolated instance.
    pub exact: Vec<PathBuf>,
}

impl Allow {
    pub fn allows(&self, path: &Path) -> bool {
        self.exact.iter().any(|e| path == e) || self.roots.iter().any(|r| path.starts_with(r) || r.starts_with(path))
    }
}

/// The strace audit of one instance.
pub struct FsAudit {
    dir: PathBuf,
    scratch: PathBuf,
}

/// `strace`; panics when it is not installed (`ci/images/linux/packages.txt` has it).
pub fn strace() -> PathBuf {
    STRACE
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("strace is not installed: the fs audit (AC-ENV-11) needs it"))
}

/// Whether a successful `execve` line starts a `zookeepr` image (the CLI, a versioned copy, `zookeepr.real`).
pub fn execs_zookeepr(line: &str) -> Option<bool> {
    let path = line.strip_prefix("execve(\"")?.split('"').next()?;
    line.trim_end().ends_with("= 0").then(|| {
        Path::new(path)
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("zookeepr"))
    })
}

/// The paths of one strace log under `forbidden` (and not allowed), audited only while a `zookeepr` image runs.
/// With `-s 0` the only non-empty quoted strings are paths.
pub fn log_violations(log: &str, forbidden: &[PathBuf], allow: &Allow) -> Vec<String> {
    let mut zookeepr = true;
    let mut out = Vec::new();
    for line in log.lines() {
        if let Some(is_zk) = execs_zookeepr(line) {
            zookeepr = is_zk;
        }
        if !zookeepr {
            continue;
        }
        let hit = line
            .split('"')
            .skip(1)
            .step_by(2)
            .map(Path::new)
            .any(|p| p.is_absolute() && forbidden.iter().any(|f| p.starts_with(f)) && !allow.allows(p));
        if hit {
            out.push(line.to_owned());
        }
    }
    out
}

impl FsAudit {
    /// Puts `home`'s installed `zookeepr` behind the traced wrapper. Call before anything runs.
    pub fn install(home: &TestHome) -> FsAudit {
        let audit = FsAudit {
            dir: home.path("test/fs-audit"),
            scratch: home.path("test"),
        };
        fs::create_dir_all(&audit.dir).must("create the fs-audit dir");
        let bin = home.zookeepr();
        let real = Self::real(home);
        fs::rename(&bin, &real).must("move the installed zookeepr aside");
        audit.wrap(&bin, &real, "z");
        audit
    }

    /// The real installed binary behind the wrapper (for hashing or copying it).
    pub fn real(home: &TestHome) -> PathBuf {
        home.zookeepr().with_file_name("zookeepr.real")
    }

    /// Writes `wrapper`, which runs `real` under strace into `<fs-audit>/<tag>.<pid>`, with the build of `real`.
    /// The detached tracer outlives a CLI call that autostarts a daemon and would hold the caller's stdout/stderr
    /// open until the daemon exits, so a call's output passes through files; `core connect` (a bridge) streams
    /// directly.
    pub fn wrap(&self, wrapper: &Path, real: &Path, tag: &str) {
        let traced: Vec<String> = std::iter::once(strace().display().to_string())
            .chain(["-f", "-ff", "-D", "-q", "-s", "0", "-e", "trace=%file,%desc", "-o"].map(str::to_owned))
            .chain([self.dir.join(tag).display().to_string(), real.display().to_string()])
            .map(|a| sh_quote(&a))
            .collect();
        let traced = traced.join(" ");
        let scratch = sh_quote(&self.scratch.join("cli.XXXXXX").display().to_string());
        let mut script = format!(
            "#!/bin/sh\n\
             [ \"$1 $2\" = 'core connect' ] && exec {traced} \"$@\"\n\
             d=$(mktemp -d {scratch}) || exit 99\n\
             {traced} \"$@\" >\"$d/out\" 2>\"$d/err\"\n\
             rc=$?\n\
             cat \"$d/out\"; cat \"$d/err\" >&2; rm -rf \"$d\"\n\
             exit $rc\n"
        );
        script.push_str(&fnv_bridge(fnv32(FNV_BASIS, script.as_bytes()), fnv32_file(real)));
        fs::write(wrapper, script).must("write the strace wrapper");
        fs::set_permissions(wrapper, fs::Permissions::from_mode(0o755)).must("chmod the strace wrapper");
    }

    /// The offending lines (`<log>: <line>`), once every traced process exited (its `+++` line is in).
    pub fn violations(&self, forbidden: &[PathBuf], allow: &Allow) -> Vec<String> {
        let logs = || -> Vec<PathBuf> {
            fs::read_dir(&self.dir)
                .map(|e| e.flatten().map(|e| e.path()).collect())
                .unwrap_or_default()
        };
        wait_for("every traced process to exit", PATIENCE, || {
            logs()
                .iter()
                .all(|p| {
                    fs::read_to_string(p)
                        .unwrap_or_default()
                        .lines()
                        .last()
                        .is_some_and(|l| l.starts_with("+++ "))
                })
                .then_some(())
        });
        let logs = logs();
        assert!(!logs.is_empty(), "strace wrote no log in {}", self.dir.display());
        logs.iter()
            .flat_map(|log| {
                let name = log.file_name().unwrap_or_default().to_string_lossy().into_owned();
                log_violations(&fs::read_to_string(log).unwrap_or_default(), forbidden, allow)
                    .into_iter()
                    .map(move |line| format!("{name}: {line}"))
            })
            .collect()
    }

    /// No `zookeepr` process touched a path under `forbidden` that `allow` does not cover.
    #[track_caller]
    pub fn assert_clean(&self, forbidden: &[PathBuf], allow: &Allow) {
        let found = self.violations(forbidden, allow);
        assert!(
            found.is_empty(),
            "paths under a sentinel were touched:\n{}",
            found.join("\n")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bridge_line_gives_the_wrapper_the_wrapped_binary_hash() {
        assert_eq!(FNV_PRIME.wrapping_mul(FNV_PRIME_INV), 1);
        for (from, to) in [(FNV_BASIS, 0), (0x1234_5678, 0xdead_beef), (u32::MAX, 0x811c_9dc5)] {
            let line = fnv_bridge(from, to);
            assert!(
                line.starts_with("# build ") && line.ends_with('\n') && line.is_ascii(),
                "{line:?}"
            );
            assert_eq!(fnv32(from, line.as_bytes()), to, "{line:?}");
        }
    }

    #[test]
    fn only_zookeepr_images_are_audited_and_the_allowlist_holds() {
        let forbidden = [PathBuf::from("/h/home"), PathBuf::from("/h/run-user")];
        let allow = Allow {
            roots: vec![PathBuf::from("/h/home/.zookeepr-home/abcd1234")],
            exact: vec![PathBuf::from("/h/run-user/systemd/private")],
        };
        let log = "\
execve(\"/h/install/zookeepr.real\", [\"\"...], 0x0 /* 3 vars */) = 0
openat(AT_FDCWD, \"/h/home/.claude/x\", O_RDONLY) = -1 EACCES
statx(AT_FDCWD, \"/h/run-user/systemd/private\", 0) = -1 ENOENT
newfstatat(AT_FDCWD, \"/h/home/.zookeepr-home\", {}, 0) = 0
openat(AT_FDCWD, \"/h/home/.zookeepr-home/abcd1234/state/core.json\", O_RDONLY) = 3
openat(AT_FDCWD, \"/h/state/core.json\", O_RDONLY) = 3
write(3, \"\"..., 12) = 12
execve(\"/h/home/.zookeepr-home/x\", [\"\"...], 0x0) = -1 ENOENT
openat(AT_FDCWD, \"/h/run-user/other\", O_RDONLY) = -1 ENOENT
execve(\"/bin/bash\", [\"\"...], 0x0 /* 3 vars */) = 0
openat(AT_FDCWD, \"/h/home/.bashrc\", O_RDONLY) = 3
execve(\"/h/core/v/zookeepr\", [\"\"...], 0x0) = 0
openat(AT_FDCWD, \"/h/home/.config/gh\", O_RDONLY) = 3
";
        assert_eq!(
            log_violations(log, &forbidden, &allow),
            [
                "openat(AT_FDCWD, \"/h/home/.claude/x\", O_RDONLY) = -1 EACCES",
                "execve(\"/h/home/.zookeepr-home/x\", [\"\"...], 0x0) = -1 ENOENT",
                "openat(AT_FDCWD, \"/h/run-user/other\", O_RDONLY) = -1 ENOENT",
                "openat(AT_FDCWD, \"/h/home/.config/gh\", O_RDONLY) = 3",
            ]
        );
        assert_eq!(execs_zookeepr("execve(\"/x/zookeepr\", [], 0x0) = 0"), Some(true));
        assert_eq!(execs_zookeepr("execve(\"/bin/sh\", [], 0x0) = 0"), Some(false));
        assert_eq!(execs_zookeepr("execve(\"/bin/sh\", [], 0x0) = -1 ENOENT"), None);
        assert_eq!(execs_zookeepr("openat(\"/x\")"), None);
    }
}
