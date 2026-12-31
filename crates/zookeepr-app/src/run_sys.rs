//! Which login or boot the app runs in (`errors::begin_run`), and whether it ends: when it is over, it ended the app too,
//! and that is no crash. Windows: the logon session (a shutdown with fast startup keeps the boot, not the logon). Linux: the boot,
//! the start of process 1 (a WSL distro has its own, under one boot of the VM) and the desktop's session.

#![cfg_attr(target_os = "linux", allow(unsafe_code))]

/// Lets this process wait for its children: a caller that ignores `SIGCHLD` hands that on, and the system then drops their exit
/// codes. A sound that was played counted as failed, and the next player played it again.
#[cfg(all(target_os = "linux", feature = "gui"))]
pub fn sys_keep_exit_codes() {
    // SAFETY: `signal` with `SIG_DFL` installs no handler and takes numbers alone. It cannot fail for `SIGCHLD`.
    unsafe {
        libc::signal(libc::SIGCHLD, libc::SIG_DFL);
    }
}

/// A name for the running login or boot; empty when the system does not say.
#[cfg(windows)]
pub fn session() -> String {
    crate::win_job::logon_session().map_or_else(|_| String::new(), |id| format!("{id:x}"))
}

/// A name for the running login or boot; empty when the system does not say.
#[cfg(not(windows))]
pub fn session() -> String {
    let read = |path: &str| std::fs::read_to_string(path).unwrap_or_default();
    let boot = read("/proc/sys/kernel/random/boot_id");
    let init = read("/proc/1/stat");
    // Field 22, counted behind the name, which may hold spaces.
    let started = init.rsplit(')').next().and_then(|rest| rest.split_whitespace().nth(19));
    let desktop = std::env::var("XDG_SESSION_ID").unwrap_or_default();
    format!("{} {} {desktop}", boot.trim(), started.unwrap_or_default())
}

/// Whether the computer shuts down or the user logs out.
#[cfg(windows)]
pub fn ending() -> bool {
    crate::win_job::session_ends()
}

/// Whether the computer shuts down or the user logs out: systemd stops the system or the user's manager. `timeout`, as a
/// manager that stops may be too busy to answer.
#[cfg(not(windows))]
pub fn ending() -> bool {
    let stops = |manager: &[&str]| {
        std::process::Command::new("timeout")
            .args(["1", "systemctl"])
            .args(manager)
            .arg("is-system-running")
            .stdin(std::process::Stdio::null())
            .output()
            .is_ok_and(|out| out.stdout.trim_ascii() == b"stopping")
    };
    stops(&["--user"]) || stops(&[])
}
