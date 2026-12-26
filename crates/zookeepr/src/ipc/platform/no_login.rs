//! Everywhere but on Linux: no logout is known to end the core, and nothing keeps it from one (`login.rs`).

use std::io;

use zookeepr_proto::layout::Env;

use super::Stream;
use crate::core::ending::Unit;
use crate::core::linger::Linger;
use crate::ipc::launch::detach::Login;

/// [`Login`] decides nothing here.
pub fn sys_login(_caller: &Env) -> Login {
    Login::default()
}

pub fn sys_own_runtime_dir(_caller: &Env) -> Option<String> {
    None
}

pub fn sys_core_needs_login(_caller: &Env, _core: &Stream) -> bool {
    false
}

pub fn sys_logout_ends(_caller: &Env, _held: impl IntoIterator<Item = u32>) -> bool {
    false
}

pub fn sys_unit_ends(_caller: &Env) -> bool {
    false
}

pub fn sys_enable_linger(_caller: &Env) -> Linger {
    Linger::NoTool
}

pub fn sys_leave_session(_socket: &str, _unit: &str) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// The login of another process: only its own is known.
pub fn sys_login_unit(_pid: u32) -> Option<Unit> {
    None
}

pub fn sys_unit_ended(_unit: &Unit) -> bool {
    false
}

/// Not known. Windows ends the core before what it watches ([`super::sys_shutdown_order`]).
pub fn sys_ending() -> bool {
    false
}
