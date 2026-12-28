//! How the daemon is detached (D10, PLAN §Detaching per OS), as pure builders: the bootstrap env allowlist, the
//! `systemd-run` argv, the systemd unit listing, the test bootstrap file and the Windows creation flags.

use std::path::{Path, PathBuf};

use zookeepr_proto::layout::{Env, Layout, Platform};

use crate::core::keeper::interop_server;

/// Session facts the daemon needs, passed through when the caller has them.
pub const SESSION_KEYS: [&str; 5] = ["HOME", "USER", "SHELL", "XDG_RUNTIME_DIR", "LANG"];
/// The interop server Windows programs start through; unset exactly where interop is off, and on WSL1.
const WSL_INTEROP: &str = "WSL_INTEROP";
/// WSL session facts, passed through only inside a distro.
pub const WSL_KEYS: [&str; 2] = ["WSL_DISTRO_NAME", WSL_INTEROP];

/// Set in the environment of what is started from an SSH login, and so in its terminals': a `core restart` typed in
/// one of them starts the core as the login did.
const SSH_LOGIN: &str = "ZOOKEEPR_SSH_LOGIN";
/// What says that a caller comes from an SSH login: `sshd`'s own variable, or [`SSH_LOGIN`].
pub const LOGIN_KEYS: [&str; 2] = [SSH_LOGIN, "SSH_CONNECTION"];

/// Whether `caller` comes from an SSH login to this host. Never in WSL, whose keeper decides what survives.
pub fn from_ssh(platform: Platform, caller: &Env) -> bool {
    platform != Platform::Wsl && LOGIN_KEYS.iter().any(|key| caller.get(key).is_some())
}

/// Whether a login over SSH names a runtime dir that is not its own, whose owner is `named` (none when it is not
/// there), while its user, `uid`, has one, owned by `own`. A server's `/etc/environment` may set one for everybody, and
/// PAM reads that after logind has set the right one.
pub fn others_runtime_dir(named: Option<u32>, own: Option<u32>, uid: u32) -> bool {
    named != Some(uid) && own == Some(uid)
}

/// The login a start comes from, as far as it decides what outlives it. The default is any other start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Login {
    /// [`from_ssh`].
    pub ssh: bool,
    /// The user's systemd manager runs without a login (`loginctl enable-linger`).
    pub linger: bool,
    /// The caller runs in a unit of that manager ([`in_manager`]), whose end would take along what it starts itself.
    pub in_unit: bool,
}

impl Login {
    /// Whether the user's systemd manager and `$XDG_RUNTIME_DIR` end about 10 s after the last logout, with every unit
    /// and socket in them, and something started by the login itself does not.
    pub fn outlasts_manager(self) -> bool {
        self.ssh && !self.linger && !self.in_unit
    }
}

/// The components of the cgroup paths in `/proc/<pid>/cgroup` text.
fn cgroups(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .filter_map(|line| line.splitn(3, ':').nth(2))
        .flat_map(|path| path.split('/'))
}

/// The cgroup path in this `/proc/<pid>/cgroup` that is a service whose name begins with `prefix`.
pub fn own_unit<'a>(cgroup: &'a str, prefix: &str) -> Option<&'a str> {
    let paths = cgroup.lines().filter_map(|line| line.splitn(3, ':').nth(2));
    paths.into_iter().find(|path| {
        let unit = path.rsplit('/').next().unwrap_or_default();
        unit.starts_with(prefix) && unit.ends_with(".service")
    })
}

/// Whether the process with this `/proc/<pid>/cgroup` runs under the user's systemd manager.
pub fn in_manager(cgroup: &str) -> bool {
    cgroups(cgroup).any(|part| part.starts_with("user@") && part.ends_with(".service"))
}

/// Whether the process with this `/proc/<pid>/cgroup` belongs to a login session of logind.
pub fn in_session(cgroup: &str) -> bool {
    cgroups(cgroup).any(|part| part.starts_with("session-") && part.ends_with(".scope"))
}

/// Whether a core with this `/proc/<pid>/cgroup` ends after the last logout although `login` could keep it: somebody at
/// the server started it, in a unit of the manager that ends then.
pub fn needs_login(login: Login, core_cgroup: &str) -> bool {
    login.outlasts_manager() && in_manager(core_cgroup)
}

/// `busctl` arguments for what [`kills_at_logout`] reads; any user may ask.
pub const LOGIND_ARGV: [&str; 8] = [
    "--timeout=2",
    "get-property",
    "org.freedesktop.login1",
    "/org/freedesktop/login1",
    "org.freedesktop.login1.Manager",
    "KillUserProcesses",
    "KillExcludeUsers",
    "KillOnlyUsers",
];

/// Whether logind ends the processes in `user`'s sessions at logout, from the answer to [`LOGIND_ARGV`], one line per
/// property (`b true`, `as 2 "root" "dev"`), by logind's own rule: an excluded user never (root, unless others are named),
/// else one of the named only ones when there are any, else as `KillUserProcesses` says.
pub fn kills_at_logout(user: &str, answer: &str) -> bool {
    let mut lines = answer.lines();
    let kill = lines.next().is_some_and(|line| line.trim() == "b true");
    let mut names = || {
        lines
            .next()
            .map(|line| line.split('"').skip(1).step_by(2).collect::<Vec<_>>())
    };
    let (exclude, only) = (names().unwrap_or_default(), names().unwrap_or_default());
    if exclude.contains(&user) || (exclude.is_empty() && user == "root") {
        return false;
    }
    if only.is_empty() { kill } else { only.contains(&user) }
}

/// How `core serve` is started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detach {
    /// Linux/WSL with a user systemd manager: a transient service.
    Systemd,
    /// Double fork + `setsid` (Linux without systemd, or an SSH login that systemd's user manager does not outlive: it
    /// stays in the login's session, which then stays too), or the breakaway `CreateProcessW` (Windows).
    Direct,
}

/// `$XDG_RUNTIME_DIR/systemd/private`, whose existence means a user systemd manager runs. Never on Windows.
pub fn systemd_private(platform: Platform, env: &Env) -> Option<PathBuf> {
    match platform {
        Platform::Windows => None,
        Platform::Linux | Platform::Wsl => env
            .get("XDG_RUNTIME_DIR")
            .map(|rt| Path::new(rt).join("systemd").join("private")),
    }
}

pub fn choose(systemd_manager: bool, login: Login) -> Detach {
    if systemd_manager && !login.outlasts_manager() {
        Detach::Systemd
    } else {
        Detach::Direct
    }
}

/// The daemon's env id: `native`, or `wsl:<distro>` inside a distro.
pub fn env_id(platform: Platform, env: &Env) -> String {
    match (platform, env.get("WSL_DISTRO_NAME")) {
        (Platform::Wsl, Some(distro)) => format!("wsl:{distro}"),
        _ => "native".to_owned(),
    }
}

/// The daemon's bootstrap env (AC-CORE-24): the resolved instance paths, the env id and the allowlisted session
/// facts the caller has, then `extra` (the `test-hooks` bootstrap file). Nothing else from the caller's env. A
/// caller's `WSL_INTEROP` becomes the one that outlives it ([`interop_server`]; `answers`: whether a socket accepts a
/// connection), here and nowhere else: terminals and the programs the core runs inherit the daemon's.
pub fn daemon_env(
    layout: &Layout,
    env: &Env,
    extra: &[(String, String)],
    answers: impl Fn(&Path) -> bool,
) -> Vec<(String, String)> {
    let path = |p: &Path| p.to_string_lossy().into_owned();
    let mut out = Vec::with_capacity(SESSION_KEYS.len() + WSL_KEYS.len() + 4 + extra.len());
    if let Some(home) = &layout.home {
        out.push(("ZOOKEEPR_HOME".to_owned(), path(home)));
        // An isolated instance keeps what the caller allowed it (the dev launcher's real test install, D52).
        for (flag, on) in [
            ("ZOOKEEPR_ALLOW_REAL_HOME", layout.real_home),
            ("ZOOKEEPR_ALLOW_NETWORK", layout.network),
        ] {
            if on {
                out.push((flag.to_owned(), zookeepr_proto::layout::ALLOW_VALUE.to_owned()));
            }
        }
    }
    out.push(("ZOOKEEPR_STATE_DIR".to_owned(), path(&layout.state)));
    out.push(("ZOOKEEPR_SOCKET".to_owned(), path(&layout.socket)));
    out.push(("ZOOKEEPR_ENV".to_owned(), env_id(layout.platform, env)));
    let wsl: &[&str] = if layout.platform == Platform::Wsl {
        &WSL_KEYS
    } else {
        &[]
    };
    for &key in SESSION_KEYS.iter().chain(wsl) {
        if let Some(mut value) = env.get(key) {
            if key == WSL_INTEROP {
                value = interop_server(value, &answers);
            }
            out.push((key.to_owned(), value.to_owned()));
        }
    }
    if from_ssh(layout.platform, env) {
        out.push((SSH_LOGIN.to_owned(), "1".to_owned()));
    }
    out.extend(extra.iter().cloned());
    out
}

/// `systemd-run --user` for a transient service running `bin args…` (`core serve`, or a PTY holder's `core holder
/// <key>` in a unit of its own), never `--scope`, with the default control-group cleanup (no `KillMode`).
pub fn systemd_argv(unit: &str, bin: &Path, env: &[(String, String)], args: &[&str]) -> Vec<String> {
    let mut argv: Vec<String> = ["systemd-run", "--user", "--collect", "--quiet", "--unit", unit]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    argv.push("-p".to_owned());
    argv.push("OOMPolicy=continue".to_owned());
    argv.extend(env.iter().map(|(k, v)| format!("--setenv={k}={v}")));
    argv.push(bin.to_string_lossy().into_owned());
    argv.extend(args.iter().map(|arg| (*arg).to_owned()));
    argv
}

/// `systemctl --user list-units` arguments for every unit of an instance (any build).
pub fn list_units_argv(unit_prefix: &str) -> Vec<String> {
    ["--user", "list-units", "--all", "--plain", "--no-legend", "--no-pager"]
        .iter()
        .map(|s| (*s).to_owned())
        .chain([format!("{unit_prefix}-*")])
        .collect()
}

/// Whether a `list-units --plain --no-legend` listing (`UNIT LOAD ACTIVE SUB DESCRIPTION`) still has a unit that
/// is not inactive or failed: its processes may still run.
pub fn units_busy(listing: &str) -> bool {
    listing.lines().any(|line| {
        let mut cols = line.split_whitespace();
        let active = cols.nth(2);
        active.is_some_and(|state| !matches!(state, "inactive" | "failed"))
    })
}

/// The `[env]` table of the `test-hooks` bootstrap file `<h>/test/bootstrap.toml` (AC-CORE-47): `KEY = "value"`
/// lines with basic (`\"`, `\\` escapes) or literal strings. Anything else is skipped.
pub fn parse_bootstrap(text: &str) -> Vec<(String, String)> {
    let mut in_env = false;
    let mut out = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_env = line == "[env]";
            continue;
        }
        if !in_env {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().trim_matches('"');
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            continue;
        }
        if let Some(value) = toml_string(value.trim()) {
            out.push((key.to_owned(), value));
        }
    }
    out
}

fn toml_string(raw: &str) -> Option<String> {
    if let Some(rest) = raw.strip_prefix('\'') {
        return rest.split_once('\'').map(|(value, _)| value.to_owned());
    }
    let mut chars = raw.strip_prefix('"')?.chars();
    let mut out = String::new();
    loop {
        match chars.next()? {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                c @ ('"' | '\\') => out.push(c),
                'n' => out.push('\n'),
                't' => out.push('\t'),
                _ => return None,
            },
            c => out.push(c),
        }
    }
}

/// Windows process creation flags (`windows-sys` values; `platform::windows` asserts them).
pub mod win {
    use std::collections::BTreeMap;
    use std::ffi::OsString;

    pub const CREATE_SUSPENDED: u32 = 0x0000_0004;
    pub const DETACHED_PROCESS: u32 = 0x0000_0008;
    pub const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    pub const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// The daemon's flags (AC-CORE-29), `DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB | CREATE_SUSPENDED`: no
    /// console, out of the caller's job, suspended until its job membership is checked. Never
    /// `CREATE_NEW_PROCESS_GROUP` (it would disable Ctrl+C for the terminals' children) and never
    /// `CREATE_NO_WINDOW` (ignored with `DETACHED_PROCESS`). A literal: the bits are disjoint, so no operator
    /// spelling of the union could be told apart from another.
    pub const DAEMON_FLAGS: u32 = 0x0100_000c;

    /// `zookeepr core detach <args>` runs `zookeepr <args>` as a process whose parent is gone (`platform::sys_detach`).
    pub const DETACH: &str = "detach";

    /// Whether a suspended daemon may be resumed, from the process ids of the launcher's **immediate** job
    /// (`None`: the launcher is in no job). A daemon listed there did not break away: it is in the caller's kill
    /// job, which is never accepted (D10). Breaking away from a nested job (the app's bridge job) leaves the
    /// daemon in the outer jobs (a terminal host's, a CI runner's); those are not the caller's and are accepted.
    pub fn accept_child(launcher_job_pids: Option<&[usize]>, child_pid: u32) -> bool {
        launcher_job_pids.is_none_or(|pids| !pids.contains(&(child_pid as usize)))
    }

    /// The daemon's Windows environment: the caller's whole environment (the session essentials `SystemRoot`,
    /// `PATH`, `USERPROFILE`, `TEMP`, … included; terminals build their own from `CreateEnvironmentBlock`), with
    /// `overrides` replacing variables of the same name, and without the addresses of an SSH login. Names compare case-insensitively, as on Windows, and the
    /// result is sorted by upper-cased name, as `CreateProcessW` expects of an environment block.
    pub fn merge_env(
        inherited: impl IntoIterator<Item = (OsString, OsString)>,
        overrides: &[(String, String)],
    ) -> Vec<(OsString, OsString)> {
        let mut vars: BTreeMap<String, (OsString, OsString)> = inherited
            .into_iter()
            .map(|(k, v)| (k.to_string_lossy().to_uppercase(), (k, v)))
            .filter(|(name, _)| !matches!(name.as_str(), "SSH_CONNECTION" | "SSH_CLIENT" | "SSH_TTY"))
            .collect();
        for (k, v) in overrides {
            vars.insert(k.to_uppercase(), (OsString::from(k), OsString::from(v)));
        }
        vars.into_values().collect()
    }

    /// `"<exe>" core serve`: Windows paths cannot contain `"`, so quoting the program is enough.
    pub fn command_line(exe: &str, args: &[&str]) -> String {
        let mut line = format!("\"{exe}\"");
        for arg in args {
            line.push(' ');
            line.push_str(arg);
        }
        line
    }
}

#[cfg(test)]
#[path = "detach_tests.rs"]
mod tests;
