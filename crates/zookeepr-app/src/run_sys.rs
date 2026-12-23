//! Which login or boot the app runs in (`errors::begin_run`): when it is over, it ended the app too, and that is no
//! crash. Windows: the logon session (a shutdown with fast startup keeps the boot, not the logon). Linux: the boot,
//! the start of process 1 (a WSL distro has its own, under one boot of the VM) and the desktop's session.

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
