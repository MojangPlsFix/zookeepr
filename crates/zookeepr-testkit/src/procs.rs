//! Process identity and cleanup (testing/E2E.md §2.2, §2.13): pid + start time from `/proc`, the child subreaper,
//! reaping reparented orphans, and the scan that finds what a test left behind. Matching is only ever on the
//! instance's `<h>` or the test's own process tree, never on a program name.
//!
//! Windows: the start time is the process creation time (100 ns units), the table a Toolhelp snapshot, and a
//! process refers to `<h>` through its image path or command line (another process's environment and cwd are not
//! read). A kill is `TerminateProcess`; there is no subreaper, and nothing is left to reap.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{LazyLock, Mutex};

#[cfg(target_os = "linux")]
use rustix::process::{Pid, Signal, WaitOptions};
#[cfg(target_os = "linux")]
use std::sync::Once;

#[cfg(windows)]
use crate::sys_windows as sys;

/// The fields of `/proc/<pid>/stat` the kit uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stat {
    /// `R`, `S`, `Z`, …
    pub state: char,
    pub ppid: u32,
    pub pgrp: i32,
    pub session: i32,
    /// Start time in clock ticks since boot (field 22).
    pub start: u64,
}

/// Parses `/proc/<pid>/stat` (the command name may hold spaces and parentheses; fields follow the last `)`).
pub fn parse_stat(text: &str) -> Option<Stat> {
    let (_, rest) = text.rsplit_once(')')?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // `rest` starts at field 3 (state), so field n is `fields[n - 3]`.
    Some(Stat {
        state: fields.first()?.chars().next()?,
        ppid: fields.get(1)?.parse().ok()?,
        pgrp: fields.get(2)?.parse().ok()?,
        session: fields.get(3)?.parse().ok()?,
        start: fields.get(19)?.parse().ok()?,
    })
}

#[cfg(target_os = "linux")]
pub fn stat(pid: u32) -> Option<Stat> {
    parse_stat(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

/// The process start time of `pid`, while it exists.
#[cfg(target_os = "linux")]
pub fn start_time(pid: u32) -> Option<u64> {
    stat(pid).map(|s| s.start)
}

/// The process creation time of `pid`, while it exists.
#[cfg(windows)]
pub fn start_time(pid: u32) -> Option<u64> {
    sys::start_time(pid)
}

/// Whether `pid` still is the process created at `start` and has not exited.
#[cfg(windows)]
pub fn alive(pid: u32, start: u64) -> bool {
    sys::alive(pid, start)
}

/// `TerminateProcess`es `pid` if it still is the process created at `start`; returns whether it was sent.
#[cfg(windows)]
pub fn kill9(pid: u32, start: u64) -> bool {
    sys::terminate(pid, start)
}

/// Windows has no subreaper: a detached daemon has no parent to reparent to.
#[cfg(windows)]
pub fn init_subreaper() {}

/// Nothing to reap on Windows (an exited process is gone once its handles close).
#[cfg(windows)]
pub fn reap_orphans() -> Vec<u32> {
    Vec::new()
}

/// `(pid, ppid, creation time)` of every live process.
#[cfg(windows)]
fn table() -> Vec<(u32, u32, Option<u64>)> {
    let processes = sys::processes().into_iter();
    processes.map(|(pid, ppid)| (pid, ppid, sys::start_time(pid))).collect()
}

/// Pid → ppid of every live process, by [`true_parents`].
#[cfg(windows)]
fn ppids() -> BTreeMap<u32, u32> {
    true_parents(table())
}

/// Pid → ppid of the processes `(pid, ppid, creation time)`: 0 where that parent is gone. Windows never changes a ppid and
/// gives the pid of an ended process to a later one, which is younger than the child. What cannot be read counts as gone.
#[cfg(any(windows, test))]
pub(crate) fn true_parents(table: impl IntoIterator<Item = (u32, u32, Option<u64>)>) -> BTreeMap<u32, u32> {
    let table: Vec<_> = table.into_iter().collect();
    let created: BTreeMap<u32, u64> = table
        .iter()
        .filter_map(|&(pid, _, created)| Some((pid, created?)))
        .collect();
    table
        .into_iter()
        .map(|(pid, ppid, _)| {
            let parent_older = matches!((created.get(&ppid), created.get(&pid)), (Some(p), Some(c)) if p <= c);
            (pid, if parent_older { ppid } else { 0 })
        })
        .collect()
}

/// Every live process below `root`.
#[cfg(windows)]
pub fn descendants(root: u32) -> Vec<u32> {
    let ppids = ppids();
    ppids
        .keys()
        .copied()
        .filter(|&pid| descends(&ppids, pid, root))
        .collect()
}

/// Kills `root` and everything below it, as `taskkill /F /T` does, but never what only names the number of a process that
/// ended ([`true_parents`]), which can be a program of Windows itself. Returns whether `root` was killed.
#[cfg(windows)]
pub fn kill_tree(root: u32) -> bool {
    // The creation times of the tree come from the table it was built from: read later, a number could be another
    // process's by then.
    let table = table();
    let ppids = true_parents(table.iter().copied());
    let tree: Vec<_> = table
        .into_iter()
        .filter(|&(pid, ..)| pid == root || descends(&ppids, pid, root))
        .filter_map(|(pid, _, created)| Some((pid, created?)))
        .collect();
    let killed: Vec<u32> = tree
        .into_iter()
        .filter(|&(pid, start)| kill9(pid, start))
        .map(|(pid, _)| pid)
        .collect();
    killed.contains(&root)
}

/// Which of `pid`'s image path or command line refers to `home`, if any (case-insensitive, as Windows paths are).
#[cfg(windows)]
pub fn refers(pid: u32, home: &Path) -> Option<&'static str> {
    let home = home.to_string_lossy().to_lowercase();
    let exe = sys::image_path(pid).map(|p| p.to_string_lossy().to_lowercase());
    if exe.is_some_and(|exe| refers_to(exe.as_bytes(), home.as_bytes())) {
        return Some("exe");
    }
    let line = sys::command_line(pid).map(|l| l.to_lowercase());
    line.is_some_and(|line| refers_to(line.as_bytes(), home.as_bytes()))
        .then_some("cmdline")
}

/// Every process except this one whose image path or command line refers to `home` and, when `tree` is set (one
/// test per process, as under nextest), every descendant of this process.
#[cfg(windows)]
pub fn scan(home: &Path, tree: bool) -> Vec<ProcInfo> {
    let me = std::process::id();
    let ppids = ppids();
    let mut out = Vec::new();
    for (&p, &ppid) in ppids.iter().filter(|(p, _)| **p != me && **p != 0) {
        let why = match refers(p, home) {
            Some(why) => why,
            None if tree && descends(&ppids, p, me) => "descendant",
            None => continue,
        };
        let Some(start) = sys::start_time(p) else { continue };
        out.push(ProcInfo {
            pid: p,
            stat: Stat {
                state: 'R',
                ppid,
                pgrp: 0,
                session: 0,
                start,
            },
            cmdline: sys::command_line(p).unwrap_or_default(),
            why,
        });
    }
    out
}

/// Whether `pid` still is the process that started at `start` and has not exited. A zombie has exited, but only
/// once all its threads have: after SIGKILL the group leader turns `Z` first while the other threads still exit,
/// and until the last one does the process keeps its files (its listening socket keeps accepting connections).
#[cfg(target_os = "linux")]
pub fn alive(pid: u32, start: u64) -> bool {
    match stat(pid) {
        Some(s) if s.start == start => !matches!(s.state, 'Z' | 'X') || threads_alive(pid),
        _ => false,
    }
}

/// Whether some thread of `pid` (in `/proc/<pid>/task/`) has not exited yet.
#[cfg(target_os = "linux")]
fn threads_alive(pid: u32) -> bool {
    std::fs::read_dir(format!("/proc/{pid}/task"))
        .into_iter()
        .flatten()
        .flatten()
        .any(|task| {
            std::fs::read_to_string(task.path().join("stat"))
                .ok()
                .and_then(|text| parse_stat(&text))
                .is_some_and(|s| !matches!(s.state, 'Z' | 'X'))
        })
}

#[cfg(target_os = "linux")]
fn pid(pid: u32) -> Option<Pid> {
    Pid::from_raw(i32::try_from(pid).ok()?)
}

/// SIGKILLs `pid` if it still is the process started at `start`; returns whether a signal was sent.
#[cfg(target_os = "linux")]
pub fn kill9(pid_: u32, start: u64) -> bool {
    signal(pid_, start, Signal::KILL)
}

/// SIGTERMs `pid` if it still is the process started at `start`.
#[cfg(target_os = "linux")]
pub fn sigterm(pid_: u32, start: u64) -> bool {
    signal(pid_, start, Signal::TERM)
}

/// Sends `sig` to `pid` if it still is the process started at `start`.
#[cfg(target_os = "linux")]
pub fn signal(pid_: u32, start: u64, sig: Signal) -> bool {
    alive(pid_, start) && pid(pid_).is_some_and(|p| rustix::process::kill_process(p, sig).is_ok())
}

/// Pids the kit spawned through `std::process::Child` and waits for itself: never reaped behind its back.
static OWNED: LazyLock<Mutex<BTreeSet<u32>>> = LazyLock::new(|| Mutex::new(BTreeSet::new()));

pub fn own(pid: u32) {
    OWNED.lock().unwrap_or_else(|e| e.into_inner()).insert(pid);
}

pub fn disown(pid: u32) {
    OWNED.lock().unwrap_or_else(|e| e.into_inner()).remove(&pid);
}

/// Spawns `cmd` as one of the kit's own children: the owned set stays locked from the spawn until the pid is in
/// it, and [`reap_orphans`] scans under the same lock, so a child that exits at once is never reaped behind the
/// waiter's back. [`disown`] it after the wait.
pub fn spawn_owned(cmd: &mut std::process::Command) -> std::io::Result<std::process::Child> {
    let mut owned = OWNED.lock().unwrap_or_else(|e| e.into_inner());
    let child = cmd.spawn()?;
    owned.insert(child.id());
    Ok(child)
}

/// Makes this test process the subreaper of its descendants (once per process), so a double-forked daemon and
/// orphaned terminal children reparent here instead of to init.
#[cfg(target_os = "linux")]
pub fn init_subreaper() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if let Err(err) = rustix::process::set_child_subreaper(Some(rustix::process::getpid())) {
            eprintln!("zookeepr-testkit: PR_SET_CHILD_SUBREAPER failed: {err}");
        }
    });
}

/// The pids in `/proc/self/task/*/children`.
#[cfg(target_os = "linux")]
fn own_children() -> Vec<u32> {
    let mut out = Vec::new();
    for task in std::fs::read_dir("/proc/self/task").into_iter().flatten().flatten() {
        if let Ok(text) = std::fs::read_to_string(task.path().join("children")) {
            out.extend(text.split_whitespace().filter_map(|p| p.parse::<u32>().ok()));
        }
    }
    out
}

/// Reaps exited children that nobody here waits for (reparented orphans); returns their pids. One of this process's own
/// session may be a `Command` that a parallel test, or the code it tests, still waits for: it stays, and counts as dead
/// ([`alive`]). A core, its holders and what runs in a terminal have sessions of their own.
#[cfg(target_os = "linux")]
pub fn reap_orphans() -> Vec<u32> {
    // Held for the whole scan: see `spawn_owned`.
    let owned = OWNED.lock().unwrap_or_else(|e| e.into_inner());
    let session = stat(std::process::id()).map(|s| s.session);
    let mut reaped = Vec::new();
    for child in own_children() {
        let orphan = stat(child).is_some_and(|s| s.state == 'Z' && Some(s.session) != session);
        if owned.contains(&child) || !orphan {
            continue;
        }
        if let Some(p) = pid(child)
            && matches!(rustix::process::waitpid(Some(p), WaitOptions::NOHANG), Ok(Some(_)))
        {
            reaped.push(child);
        }
    }
    reaped
}

/// One process found by [`scan`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcInfo {
    pub pid: u32,
    pub stat: Stat,
    pub cmdline: String,
    /// Why it matched: `exe`, `cwd`, `environ` or `descendant` (Windows: `exe`, `cmdline` or `descendant`).
    pub why: &'static str,
}

/// Whether `haystack` names `home` as a path: `home` followed by a separator (`/`, `\`), a list or record end
/// (NUL, `:`, `;`, newline), the end of a quoted or spaced command-line word, or nothing.
pub fn refers_to(haystack: &[u8], home: &[u8]) -> bool {
    haystack.windows(home.len()).enumerate().any(|(at, w)| {
        w == home
            && matches!(
                haystack.get(at + home.len()),
                None | Some(b'/' | b'\\' | b'\0' | b':' | b';' | b'\n' | b'"' | b'\'' | b' ')
            )
    })
}

/// Pid → ppid of every live process.
#[cfg(target_os = "linux")]
pub(crate) fn ppids() -> BTreeMap<u32, u32> {
    std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter_map(|pid| Some((pid, stat(pid)?.ppid)))
        .collect()
}

/// Whether `pid` descends from `root` in `ppids`.
pub fn descends(ppids: &BTreeMap<u32, u32>, mut pid: u32, root: u32) -> bool {
    for _ in 0..ppids.len() {
        match ppids.get(&pid) {
            Some(&parent) if parent == root => return true,
            Some(&parent) if parent > 1 && parent != pid => pid = parent,
            _ => return false,
        }
    }
    false
}

/// Which of `pid`'s `exe`, `cwd` or environment refers to `home`, if any.
#[cfg(target_os = "linux")]
pub fn refers(pid: u32, home: &Path) -> Option<&'static str> {
    let home = home.as_os_str().as_encoded_bytes();
    let link = |name: &str| {
        std::fs::read_link(format!("/proc/{pid}/{name}"))
            .map(|l| l.into_os_string().into_encoded_bytes())
            .unwrap_or_default()
    };
    if refers_to(&link("exe"), home) {
        Some("exe")
    } else if refers_to(&link("cwd"), home) {
        Some("cwd")
    } else if refers_to(&std::fs::read(format!("/proc/{pid}/environ")).unwrap_or_default(), home) {
        Some("environ")
    } else {
        None
    }
}

/// Every process except this one whose `exe`, `cwd` or environment refers to `home` and, when `tree` is set (one
/// test per process, as under nextest), every descendant of this process.
#[cfg(target_os = "linux")]
pub fn scan(home: &Path, tree: bool) -> Vec<ProcInfo> {
    let me = std::process::id();
    let ppids = ppids();
    let mut out = Vec::new();
    for (&p, _) in ppids.iter().filter(|(p, _)| **p != me) {
        let why = match refers(p, home) {
            Some(why) => why,
            None if tree && descends(&ppids, p, me) => "descendant",
            None => continue,
        };
        let Some(stat) = stat(p) else { continue };
        let cmdline = std::fs::read(format!("/proc/{p}/cmdline")).unwrap_or_default();
        out.push(ProcInfo {
            pid: p,
            stat,
            cmdline: String::from_utf8_lossy(&cmdline)
                .replace('\0', " ")
                .trim_end()
                .to_owned(),
            why,
        });
    }
    out
}

/// Whether this process runs exactly one test (nextest's process-per-test mode), so its whole tree is the test's.
pub fn one_test_per_process() -> bool {
    std::env::var("NEXTEST_EXECUTION_MODE").as_deref() == Ok("process-per-test")
}

/// A `ps`-like listing of `procs`.
pub fn render(procs: &[ProcInfo]) -> String {
    let mut out = String::from("PID PPID PGID SID STATE START WHY ARGS\n");
    for p in procs {
        out.push_str(&format!(
            "{} {} {} {} {} {} {} {}\n",
            p.pid, p.stat.ppid, p.stat.pgrp, p.stat.session, p.stat.state, p.stat.start, p.why, p.cmdline
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_fields_after_the_last_paren() {
        let line = "4242 (zk (odd) name) S 17 4242 4242 34816 4242 4194560 1 0 0 0 0 0 0 0 20 0 1 0 987654 1 2 3";
        assert_eq!(
            parse_stat(line),
            Some(Stat {
                state: 'S',
                ppid: 17,
                pgrp: 4242,
                session: 4242,
                start: 987_654
            })
        );
        assert_eq!(parse_stat("1 (x) Z 0 0 0"), None);
        assert_eq!(parse_stat("no paren"), None);
        assert_eq!(parse_stat("1 (x) S a 1 1 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 5"), None);
    }

    #[test]
    fn own_process_is_alive_with_its_start_time() {
        let me = std::process::id();
        let start = start_time(me).unwrap();
        assert!(alive(me, start));
        assert!(!alive(me, start + 1));
        assert!(!alive(u32::MAX, start));
        assert!(!kill9(me, start + 1), "a different start time is never signalled");
        #[cfg(target_os = "linux")]
        assert!(!matches!(stat(me).unwrap().state, 'Z' | 'X'));
    }

    #[test]
    fn refers_to_needs_a_path_boundary() {
        let home = b"/tmp/zk/ab12";
        assert!(refers_to(b"/tmp/zk/ab12", home));
        assert!(refers_to(b"/tmp/zk/ab12/core/x", home));
        assert!(refers_to(b"A=1\0ZOOKEEPR_HOME=/tmp/zk/ab12\0B=2", home));
        assert!(refers_to(b"PATH=/tmp/zk/ab12/fakebin:/usr/bin", home));
        assert!(refers_to(b"x\n/tmp/zk/ab12\n", home));
        assert!(!refers_to(b"/tmp/zk/ab123", home));
        assert!(!refers_to(b"/tmp/zk/ab1", home));
        assert!(!refers_to(b"", home));
        // Windows image paths and command lines (lower-cased by `refers`).
        let home = br"c:\zkt\ab12";
        assert!(refers_to(br"c:\zkt\ab12\core\0.1.0-x\zookeepr.exe", home));
        assert!(refers_to(br#""c:\zkt\ab12" core serve"#, home));
        assert!(refers_to(br"pwsh -command c:\zkt\ab12 x", home));
        assert!(refers_to(br"path=c:\zkt\ab12;c:\windows", home));
        assert!(!refers_to(br"c:\zkt\ab123\x", home));
    }

    #[test]
    fn a_reused_parent_id_makes_no_family() {
        let parents = true_parents([
            (4, 0, None),
            (10, 1, Some(50)),
            (11, 10, Some(2)),  // csrss: an earlier process 10 started it
            (12, 11, Some(60)), // below it: not below 10
            (13, 10, Some(50)), // the same tick
            (14, 13, Some(70)),
            (15, 10, None), // cannot be read
            (16, 99, Some(80)),
        ]);
        let want = [(4, 0), (10, 0), (11, 0), (12, 11), (13, 10), (14, 13), (15, 0), (16, 0)];
        assert_eq!(parents, want.into());
        let below: Vec<u32> = (0..20).filter(|&pid| descends(&parents, pid, 10)).collect();
        assert_eq!(below, [13, 14]);
    }

    #[test]
    fn descends_walks_the_parent_chain() {
        let ppids: BTreeMap<u32, u32> = [(10, 1), (20, 10), (30, 20), (40, 1), (50, 50)].into();
        assert!(descends(&ppids, 20, 10));
        assert!(descends(&ppids, 30, 10));
        assert!(!descends(&ppids, 40, 10));
        assert!(!descends(&ppids, 10, 10));
        assert!(!descends(&ppids, 50, 10), "a self-parent loop ends");
        assert!(!descends(&ppids, 99, 10));
        assert!(descends(&ppids, 10, 1));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn scan_finds_a_child_by_cwd_and_by_tree() {
        let dir = std::env::temp_dir().join(format!("zk-scan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut child = std::process::Command::new("cat")
            .current_dir(&dir)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id();
        own(pid);
        // The child changes directory and execs after the fork: wait until it has.
        let found = crate::wait_for("the child to exec `cat` in the dir", LOADED, || {
            let found = scan(&dir, false);
            (found.len() == 1 && found[0].cmdline == "cat").then_some(found)
        });
        assert_eq!(
            found.iter().map(|p| (p.pid, p.why)).collect::<Vec<_>>(),
            vec![(pid, "cwd")]
        );
        assert_eq!(found[0].cmdline, "cat");
        assert!(render(&found).contains(&format!("{pid} {} ", std::process::id())));
        let other = std::env::temp_dir().join("zk-scan-nothing-here");
        assert!(scan(&other, false).is_empty());
        assert!(scan(&other, true).iter().any(|p| p.pid == pid && p.why == "descendant"));
        drop(child.stdin.take());
        child.wait().unwrap();
        disown(pid);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Waits on observable process state only; the deadline is a limit for a loaded machine, never a pacing.
    #[cfg(target_os = "linux")]
    const LOADED: std::time::Duration = std::time::Duration::from_secs(120);

    #[cfg(target_os = "linux")]
    #[test]
    fn orphans_are_reaped_owned_children_are_not() {
        init_subreaper();
        let me = std::process::id();
        // An owned child that exits stays for its owner's `wait`, and so does one of this session that nobody named.
        let mut owned = std::process::Command::new("setsid").arg("true").spawn().unwrap();
        own(owned.id());
        let mut unnamed = std::process::Command::new("true").spawn().unwrap();
        crate::wait_for("the unnamed child to exit", LOADED, || {
            stat(unnamed.id()).is_some_and(|s| s.state == 'Z').then_some(())
        });
        let owned_start = start_time(owned.id()).unwrap();
        crate::wait_for("the owned child to exit", LOADED, || {
            stat(owned.id()).is_some_and(|s| s.state == 'Z').then_some(())
        });
        assert!(
            !alive(owned.id(), owned_start),
            "a zombie whose threads are gone has exited"
        );
        let reaped = reap_orphans();
        assert!(!reaped.contains(&owned.id()) && !reaped.contains(&unnamed.id()));
        assert!(unnamed.wait().unwrap().success());
        assert!(
            stat(owned.id()).is_some_and(|s| s.state == 'Z'),
            "still there for its owner"
        );
        assert!(owned.wait().unwrap().success());
        disown(owned.id());

        // A grandchild in a session of its own, orphaned by its parent, reparents here and is reaped. It blocks on a FIFO this test holds,
        // so it outlives its shell whatever the load (a shell may reap a background job that already ended).
        let dir = std::env::temp_dir().join(format!("zk-orphan-{me}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fifo = dir.join("hold");
        crate::block::mkfifo(&fifo).unwrap();
        let holder = std::fs::OpenOptions::new().read(true).write(true).open(&fifo).unwrap();
        let out = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!(
                "setsid cat {} > /dev/null 2>&1 & echo $!",
                crate::sh_quote(fifo.to_str().unwrap())
            ))
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(out.status.success());
        let orphan: u32 = String::from_utf8(out.stdout).unwrap().trim().parse().unwrap();
        let start = start_time(orphan).expect("the orphan is alive: it blocks on the FIFO");
        crate::wait_for("the orphan to reparent here", LOADED, || {
            stat(orphan)
                .is_some_and(|s| s.start == start && s.ppid == me)
                .then_some(())
        });
        // Released only once it has the FIFO open: an open after the release would wait for a writer forever.
        crate::wait_for("the orphan to open the FIFO", LOADED, || {
            let fds = std::fs::read_dir(format!("/proc/{orphan}/fd")).ok()?;
            fds.flatten()
                .any(|fd| std::fs::read_link(fd.path()).is_ok_and(|target| target == fifo))
                .then_some(())
        });
        assert!(!reap_orphans().contains(&orphan), "a running orphan is never reaped");
        assert!(alive(orphan, start));
        drop(holder);
        crate::wait_for("the orphan to be reaped", LOADED, || {
            reap_orphans().contains(&orphan).then_some(())
        });
        assert!(stat(orphan).is_none_or(|s| s.start != start), "reaped: its pid is gone");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
