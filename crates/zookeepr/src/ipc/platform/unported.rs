//! A Unix without a port: the functions of `linux.rs` as far as they have an answer that is true everywhere, and an
//! error for the rest. Nothing here pretends: a port replaces this file with one of its own (`mod.rs` picks it).

use std::io;
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use rustix::path::Arg;
use zookeepr_proto::layout::Env;

use super::{Stream, sys_spawn_daemon};
use crate::core::boot::BootFacts;
use crate::ipc::launch::detach::Login;
use crate::ipc::launch::{DaemonCommand, SpawnError};

fn unported<T>(what: &str) -> io::Result<T> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!("{what} is not implemented on {}", std::env::consts::OS),
    ))
}

/// Unknown, so the server refuses every peer.
pub fn sys_peer_uid(_stream: &Stream) -> io::Result<u32> {
    unported("the peer user check")
}

/// Unknown: no start is classified as the first after a reboot.
pub fn sys_boot_facts() -> BootFacts {
    tracing::error!(
        os = std::env::consts::OS,
        "the boot identity is not implemented on this OS"
    );
    BootFacts {
        id: None,
        time_ms: None,
    }
}

/// Unknown, so no old version dir is collected.
pub fn sys_running_exes() -> io::Result<Vec<PathBuf>> {
    unported("listing the running executables")
}

/// Starts `cmd` in a session of its own; there is no service manager to give it to.
pub fn sys_start_detached(_unit: &str, _caller: &Env, cmd: &DaemonCommand) -> Result<(), SpawnError> {
    sys_spawn_daemon(cmd)
}

/// [`sys_start_detached`] starts no services.
pub fn sys_service_busy(_unit_prefix: &str, _caller: &Env) -> io::Result<bool> {
    Ok(false)
}

/// [`Login`] decides nothing here.
pub fn sys_login(_caller: &Env) -> Login {
    Login::default()
}

/// No login keeps a core here.
pub fn sys_core_needs_login(_caller: &Env, _core: &Stream) -> bool {
    false
}

/// No logout is known to end the core.
pub fn sys_logout_ends(_caller: &Env, _held: impl IntoIterator<Item = u32>) -> bool {
    false
}

/// `Unsupported`: the caller links and unlinks instead.
pub(super) fn rename_noreplace_at(
    _from_dir: impl AsFd,
    _from: impl Arg,
    _to_dir: impl AsFd,
    _to: impl Arg,
) -> io::Result<()> {
    unported("a rename that replaces nothing")
}

pub(super) fn exchange_at(_dir: impl AsFd, _a: impl Arg, _b: impl Arg) -> io::Result<()> {
    unported("exchanging two files")
}

pub enum DirWatch {}

pub fn sys_watch_dir(_dir: &Path) -> io::Result<DirWatch> {
    unported("watching a directory")
}

impl DirWatch {
    pub fn wait(&self) -> io::Result<()> {
        match *self {}
    }
}
