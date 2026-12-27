//! `zk-holder-audit --mark` | `zk-holder-audit --since <mark>`: the run-level PTY holder audit of `just test-unit`,
//! `just test-int` and `just e2e`, run from the checkout. `--mark` prints its own process start time (the units of
//! `procs::start_time`) before the tests; `--since` then finds the PTY holders (`zookeepr core holder <key>`) that
//! started since and outlived the test home they belong to, gives them a moment to end on their own (a holder no
//! core can reach ends its programs and exits), then lists and kills the rest and exits 1.
//!
//! A holder belongs to a test root (`<checkout>/target/zk/<8 hex>` or `TMP_ROOTS/<8 hex>`) when its executable (or,
//! on Linux, its `ZOOKEEPR_HOME`) lies in one: it leaked when that root is gone or its test process is
//! ([`abandoned`]), so a concurrent run's live root never counts. Otherwise it leaked when its executable or home
//! lies in the checkout or the temp dir and its home is gone (Linux), or always (Windows, where another process's
//! environment is not read: a holder running a binary of this checkout outlived the run that started it). Older
//! leftovers are listed as a warning and left alone.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use zookeepr_testkit::instance::{TARGET_ROOTS, TMP_ROOTS, abandoned};
use zookeepr_testkit::procs;

/// How long a leaked holder gets to end on its own (its programs' hangup and kill grace) before it counts.
const SETTLE: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(50);

struct Holder {
    pid: u32,
    start: u64,
    exe: Option<PathBuf>,
    /// Its `ZOOKEEPR_HOME` (Linux only).
    home: Option<PathBuf>,
    cmdline: String,
}

fn usage() -> ! {
    eprintln!("usage: zk-holder-audit --mark | --since <mark>");
    std::process::exit(2);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["--mark"] => println!("{}", procs::start_time(std::process::id()).unwrap_or_default()),
        ["--since", mark] => std::process::exit(audit(mark.parse().unwrap_or_else(|_| usage()))),
        _ => usage(),
    }
}

fn is_holder(cmdline: &str) -> bool {
    cmdline.contains(" core holder ")
}

#[cfg(target_os = "linux")]
fn holders() -> Vec<Holder> {
    use std::os::unix::ffi::OsStrExt;
    let mut out = Vec::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(cmdline) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
            continue;
        };
        let cmdline = String::from_utf8_lossy(&cmdline).replace('\0', " ");
        if !is_holder(&cmdline) {
            continue;
        }
        let Some(start) = procs::start_time(pid) else {
            continue;
        };
        let home = std::fs::read(format!("/proc/{pid}/environ")).ok().and_then(|env| {
            env.split(|b| *b == 0)
                .find_map(|var| var.strip_prefix(b"ZOOKEEPR_HOME="))
                .map(|home| PathBuf::from(std::ffi::OsStr::from_bytes(home)))
        });
        out.push(Holder {
            pid,
            start,
            exe: std::fs::read_link(format!("/proc/{pid}/exe")).ok(),
            home,
            cmdline: cmdline.trim_end().to_owned(),
        });
    }
    out
}

#[cfg(windows)]
fn holders() -> Vec<Holder> {
    use zookeepr_testkit::sys_windows as sys;
    sys::process_counters()
        .into_iter()
        .filter_map(|sys::ProcCounters { pid, .. }| {
            let cmdline = sys::command_line(pid).filter(|line| is_holder(line))?;
            Some(Holder {
                pid,
                start: sys::start_time(pid)?,
                exe: sys::image_path(pid),
                home: None,
                cmdline,
            })
        })
        .collect()
}

/// `path` with Windows' case-insensitive comparison made plain.
fn fold(path: &Path) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(path.to_string_lossy().to_lowercase())
    } else {
        path.to_owned()
    }
}

fn under(path: &Path, dir: &Path) -> bool {
    fold(path).starts_with(fold(dir))
}

/// The test root (`<parent>/<8 hex>`) `path` lies in, for one of `parents`.
fn root_of(path: &Path, parents: &[PathBuf]) -> Option<PathBuf> {
    parents.iter().find_map(|parent| {
        let rest = fold(path).strip_prefix(fold(parent)).ok()?.to_owned();
        let first = rest.components().next()?;
        Some(parent.join(first))
    })
}

fn audit(since: u64) -> i32 {
    let checkout = std::env::current_dir().unwrap_or_default();
    let parents = [checkout.join("target").join(TARGET_ROOTS), PathBuf::from(TMP_ROOTS)];
    let scopes = [checkout, std::env::temp_dir()];
    let leaked = |h: &Holder| {
        let paths: Vec<&Path> = [h.exe.as_deref(), h.home.as_deref()].into_iter().flatten().collect();
        if let Some(root) = paths.iter().find_map(|p| root_of(p, &parents)) {
            return !root.exists() || abandoned(&root);
        }
        paths.iter().any(|p| scopes.iter().any(|scope| under(p, scope)))
            && h.home.as_ref().map_or(cfg!(windows), |home| !home.exists())
    };
    let (mut leaks, older): (Vec<Holder>, Vec<Holder>) = holders()
        .into_iter()
        .filter(|h| leaked(h))
        .partition(|h| h.start >= since);
    for h in &older {
        eprintln!(
            "zk-holder-audit: warning: an older run left PTY holder {} running: {}",
            h.pid, h.cmdline
        );
    }
    let deadline = Instant::now() + SETTLE;
    while !leaks.is_empty() && Instant::now() < deadline {
        std::thread::sleep(POLL);
        leaks.retain(|h| procs::alive(h.pid, h.start));
    }
    if leaks.is_empty() {
        return 0;
    }
    eprintln!(
        "zk-holder-audit: {} PTY holders of this run outlived their test homes (killed now):",
        leaks.len()
    );
    for h in &leaks {
        eprintln!("  pid {} home {:?} exe {:?}: {}", h.pid, h.home, h.exe, h.cmdline);
        procs::kill9(h.pid, h.start);
    }
    1
}
