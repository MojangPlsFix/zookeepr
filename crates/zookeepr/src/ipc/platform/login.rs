//! Linux: the login a program comes from and what its end takes along, by logind's files, `/proc/<pid>/cgroup` and systemd's
//! own tools. The rules are in `ipc::launch::detach` and `core::linger`.

use std::fs;
use std::io::{self, BufRead as _, BufReader};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use zookeepr_proto::layout::{Env, Platform};

use super::{Stream, sys_euid};
use crate::core::ending::{self, Unit};
use crate::core::linger::{self, Linger, Proc};
use crate::ipc::launch::detach::{self, Login};

fn user(caller: &Env) -> &str {
    caller.get("USER").unwrap_or_default()
}

/// Whether logind keeps `user`'s manager without a login. Its file names escape a backslash (`DOMAIN\user`).
fn linger_on(user: &str) -> bool {
    !user.is_empty()
        && Path::new("/var/lib/systemd/linger")
            .join(user.replace('\\', "\\\\"))
            .exists()
}

/// The runtime dir of this process's own user, where `caller` came over SSH and names another
/// ([`detach::others_runtime_dir`]); nothing is read unless it did.
pub fn sys_own_runtime_dir(caller: &Env) -> Option<String> {
    let named = caller.get("XDG_RUNTIME_DIR")?;
    if !detach::from_ssh(Platform::detect(false, caller.get("WSL_DISTRO_NAME")), caller) {
        return None;
    }
    let own = format!("/run/user/{}", sys_euid());
    let owner = |dir: &str| fs::metadata(dir).ok().map(|md| md.uid());
    detach::others_runtime_dir(owner(named), owner(&own), sys_euid()).then_some(own)
}

/// The login `caller` comes from; nothing is read unless it is an SSH login.
pub fn sys_login(caller: &Env) -> Login {
    let platform = Platform::detect(false, caller.get("WSL_DISTRO_NAME"));
    if !detach::from_ssh(platform, caller) {
        return Login::default();
    }
    Login {
        ssh: true,
        linger: linger_on(user(caller)),
        in_unit: detach::in_manager(&cgroup("self")),
    }
}

/// Whether the core at the other end of `core` ends at the last logout unless `caller`'s login stays
/// ([`detach::needs_login`]).
pub fn sys_core_needs_login(caller: &Env, core: &Stream) -> bool {
    let login = sys_login(caller);
    login.ssh
        && rustix::net::sockopt::socket_peercred(core)
            .is_ok_and(|peer| detach::needs_login(login, &cgroup(&peer.pid.as_raw_nonzero().to_string())))
}

fn cgroup(pid: &str) -> String {
    std::fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap_or_default()
}

/// The running boot, WSL distro (one VM, and so one boot, may run it again) and its process 1; empty when the kernel does
/// not say.
pub fn sys_session() -> String {
    let stat = fs::read_to_string("/proc/1/stat").unwrap_or_default();
    match (super::sys_boot_facts().id, ending::init_start(&stat)) {
        (Some(boot), Some(init)) => format!("{boot} {init}"),
        _ => String::new(),
    }
}

/// Where a cgroup path of `/proc/<pid>/cgroup` may be mounted: cgroup v2, and v1 beside it or alone.
const CGROUPS: [&str; 3] = ["/sys/fs/cgroup", "/sys/fs/cgroup/unified", "/sys/fs/cgroup/systemd"];

/// The login process `pid` runs in.
pub fn sys_login_unit(pid: u32) -> Option<Unit> {
    let cgroup = cgroup(&pid.to_string());
    let unit = ending::login_unit(&cgroup)?;
    CGROUPS.iter().find_map(|root| {
        let path = format!("{root}{unit}");
        let inode = fs::metadata(&path).ok()?.ino();
        Some(Unit { path, inode })
    })
}

/// The processes of the control group at `dir` and of every group below it: a rootless container with cgroupfs puts
/// what it runs into groups of its own there.
fn procs_below(dir: &Path, found: &mut Vec<u32>) {
    let listed = fs::read_to_string(dir.join("cgroup.procs")).unwrap_or_default();
    found.extend(listed.lines().filter_map(|pid| pid.parse::<u32>().ok()));
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
    {
        procs_below(&entry.path(), found);
    }
}

/// The processes of the systemd unit of process `pid`, when its name begins with `prefix`; none otherwise.
pub fn sys_unit_processes(pid: u32, prefix: &str) -> Vec<u32> {
    let cgroup = cgroup(&pid.to_string());
    let Some(unit) = detach::own_unit(&cgroup, prefix) else {
        return Vec::new();
    };
    let dirs = CGROUPS.iter().map(|root| format!("{root}{unit}"));
    let mut found = Vec::new();
    if let Some(dir) = dirs.map(PathBuf::from).find(|dir| dir.join("cgroup.procs").exists()) {
        procs_below(&dir, &mut found);
    }
    found
}

/// Whether `unit` ended: its cgroup is gone, or a later login has one of the same name.
pub fn sys_unit_ended(unit: &Unit) -> bool {
    match fs::metadata(&unit.path) {
        Ok(now) => now.ino() != unit.inode,
        Err(err) => err.kind() == io::ErrorKind::NotFound,
    }
}

/// Whether systemd stops the system, or the user's manager with this process in it.
pub fn sys_ending() -> bool {
    let stops = |manager: &[&str]| {
        // `timeout`: a manager that stops may be too busy to answer.
        Command::new("timeout")
            .args(["1", "systemctl"])
            .args(manager)
            .arg("is-system-running")
            .stdin(Stdio::null())
            .output()
            .is_ok_and(|out| ending::stopping(&String::from_utf8_lossy(&out.stdout)))
    };
    (detach::in_manager(&cgroup("self")) && stops(&["--user"])) || stops(&[])
}

/// Whether the logout of the SSH login `caller` comes from ends this process or one of `held`: one of them is in a login
/// session, and logind ends those.
pub fn sys_logout_ends(caller: &Env, held: impl IntoIterator<Item = u32>) -> bool {
    let in_session = |pid: String| detach::in_session(&cgroup(&pid));
    sys_login(caller).ssh
        && std::iter::once("self".to_owned())
            .chain(held.into_iter().map(|pid| pid.to_string()))
            .any(in_session)
        && session_killed(caller)
}

/// Whether the last logout ends this process whatever a login leaves behind: it is a unit of the user's manager, which goes
/// with the last session, and logind ends the sessions' own processes.
pub fn sys_unit_ends(caller: &Env) -> bool {
    detach::in_manager(&cgroup("self")) && !linger_on(user(caller)) && session_killed(caller)
}

/// Whether logind ends what is left in a session of `caller`'s user at logout. When it does not answer it may.
fn session_killed(caller: &Env) -> bool {
    match Command::new("busctl")
        .args(detach::LOGIND_ARGV)
        .stdin(Stdio::null())
        .output()
    {
        Ok(out) if out.status.success() => detach::kills_at_logout(user(caller), &String::from_utf8_lossy(&out.stdout)),
        other => {
            tracing::warn!(?other, "cannot ask logind whether a logout ends this user's programs");
            true
        }
    }
}

/// Turns linger on for this process's own user, where it is not on: named by uid, which logind lets a user do for himself
/// where polkit is installed. Never asks for a password.
pub fn sys_enable_linger(caller: &Env) -> Linger {
    let on = || linger_on(user(caller));
    if on() {
        return Linger::On;
    }
    let done = Command::new("loginctl")
        .args(["--no-ask-password", "enable-linger", &sys_euid().to_string()])
        .stdin(Stdio::null())
        .output();
    match done {
        Ok(out) if out.status.success() || on() => Linger::On,
        Err(err) if err.kind() == io::ErrorKind::NotFound => Linger::NoTool,
        other => {
            tracing::warn!(?other, "cannot turn linger on");
            Linger::Refused
        }
    }
}

/// How often a move is tried: a program may start others while its own processes move.
const ROUNDS: u32 = 50;
/// The wait before the next try of a move, and of a user manager that is only starting.
const AGAIN: Duration = Duration::from_millis(50);

/// Moves the instance with the socket `socket` out of the login's session into the new scope `unit` of the user's manager.
/// Nothing is stopped: systemd changes the cgroup of processes that run. What they start from then on is there too.
pub fn sys_leave_session(socket: &str, unit: &str) -> io::Result<()> {
    let mut left = linger::to_move(&processes(socket)?);
    if left.is_empty() {
        return Ok(());
    }
    let scope = Scope::open(unit)?;
    for _ in 0..ROUNDS {
        // One that ended meanwhile fails the call for all.
        if scope.take(&left).is_err() {
            for pid in &left {
                let _ = scope.take(&[*pid]);
            }
        }
        left = linger::to_move(&processes(socket)?);
        if left.is_empty() {
            return Ok(());
        }
        std::thread::sleep(AGAIN);
    }
    Err(io::Error::other(format!("{left:?} stay in the login's session")))
}

/// Every process that can be read, zombies left out.
fn processes(socket: &str) -> io::Result<Vec<Proc>> {
    let mark = format!("ZOOKEEPR_SOCKET={socket}");
    let uid = sys_euid();
    Ok(fs::read_dir("/proc")?
        .flatten()
        .filter_map(|entry| {
            let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
            let stat = fs::read_to_string(entry.path().join("stat")).ok()?;
            let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
            let state = fields.next()?;
            let parent = fields.next()?.parse().ok()?;
            let own = entry.metadata().ok()?.uid() == uid;
            let environ = if own {
                fs::read(entry.path().join("environ"))
            } else {
                Ok(Vec::new())
            };
            (state != "Z").then(|| Proc {
                pid,
                parent,
                own,
                in_session: detach::in_session(&cgroup(&pid.to_string())),
                marked: environ.is_ok_and(|env| env.split(|b| *b == 0).any(|var| var == mark.as_bytes())),
            })
        })
        .collect())
}

/// A scope of the user's manager. The `cat` that opened it keeps it until it is dropped, what was moved there from then on.
struct Scope {
    cat: Child,
    /// The manager's unit, and the scope's path below it.
    target: (String, String),
}

impl Scope {
    fn open(unit: &str) -> io::Result<Scope> {
        let mut last = None;
        for _ in 0..ROUNDS {
            // Without it an out-of-memory kill of one program may stop the whole scope; older systemd refuses it there.
            for policy in [&["-p", "OOMPolicy=continue"][..], &[]] {
                match Scope::start(unit, policy) {
                    Ok(scope) => return Ok(scope),
                    Err(err) => last = Some(err),
                }
            }
            std::thread::sleep(AGAIN);
        }
        Err(last.unwrap_or_else(|| io::Error::other("no scope was tried")))
    }

    fn start(unit: &str, policy: &[&str]) -> io::Result<Scope> {
        let mut cat = Command::new("systemd-run")
            .args(["--user", "--scope", "--collect", "--quiet", "--unit", unit])
            .args(policy)
            .args(["sh", "-c", "echo; exec cat"])
            .env("XDG_RUNTIME_DIR", format!("/run/user/{}", sys_euid()))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut line = String::new();
        if let Some(out) = cat.stdout.as_mut() {
            BufReader::new(out).read_line(&mut line)?;
        }
        let there = cgroup(&cat.id().to_string());
        let target = linger::manager_path(&there).map(|(unit, path)| (unit.to_owned(), path.to_owned()));
        let mut scope = Scope {
            cat,
            target: target.unwrap_or_default(),
        };
        if line.is_empty() || scope.target.1.is_empty() {
            scope.end();
            return Err(io::Error::other("systemd-run opened no scope"));
        }
        Ok(scope)
    }

    /// The system's manager moves `pids`, as it does for the user's manager: only a user's own processes, and only into a
    /// unit of his own.
    fn take(&self, pids: &[u32]) -> io::Result<()> {
        let out = Command::new("busctl")
            .args([
                "--timeout=5",
                "call",
                "org.freedesktop.systemd1",
                "/org/freedesktop/systemd1",
            ])
            .args(["org.freedesktop.systemd1.Manager", "AttachProcessesToUnit", "ssau"])
            .args([&self.target.0, &self.target.1, &pids.len().to_string()])
            .args(pids.iter().map(u32::to_string))
            .stdin(Stdio::null())
            .output()?;
        if out.status.success() {
            return Ok(());
        }
        let why = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        tracing::debug!(?pids, %why, "not moved out of the login's session yet");
        Err(io::Error::other(why))
    }

    fn end(&mut self) {
        drop(self.cat.stdin.take());
        let _ = self.cat.wait();
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        self.end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What runs in a group below a unit's own ends with the unit, so it is one of its processes.
    #[test]
    fn a_units_processes_include_the_groups_below_it() {
        let unit = std::env::temp_dir().join(format!("zk-cgroup-{}", std::process::id()));
        let below = unit.join("libpod/conmon");
        fs::create_dir_all(&below).unwrap();
        fs::write(unit.join("cgroup.procs"), "7\n8\n").unwrap();
        fs::write(unit.join("libpod/cgroup.procs"), "").unwrap();
        fs::write(below.join("cgroup.procs"), "9\n").unwrap();
        let mut found = Vec::new();
        procs_below(&unit, &mut found);
        fs::remove_dir_all(&unit).unwrap();
        found.sort_unstable();
        assert_eq!(found, [7, 8, 9]);
    }
}
