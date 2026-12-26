//! The process between a launcher and the daemon (user, 2026-12-26: whatever ends the app leaves its core running).

use std::ffi::OsString;
use std::io;
use std::os::windows::process::CommandExt;
use std::process::Command;

use crate::ipc::launch::detach::win;

/// Starts this program again with `args`, without a console and with this process's output and variables, for this one to
/// exit at once. Then the daemon's parent is gone, and what ends an app with every process below it ("End process tree" in
/// the Task Manager, `taskkill /T`) finds no way to it.
pub fn sys_detach(args: &[OsString]) -> io::Result<()> {
    let exe = std::env::current_exe()?;
    Command::new(exe)
        .args(args)
        .creation_flags(win::DETACHED_PROCESS)
        .spawn()
        .map(drop)
}
