//! Opens a folder in the file manager (M2.U3 "Open in Explorer"): runs what [`crate::reveal_plan::reveal`] decides,
//! on Windows windowless in the app's helper job (`win_job::spawn`). IO shell; the child is reaped off the caller's
//! thread (Explorer hands the window to its running instance and exits).

use std::io;
use std::process::Command;

use crate::reveal_plan::reveal;
use crate::vm::remove::HostOs;

/// Opens `path` of environment `env` (`native`, `wsl:<distro>`); an error names what could not start.
pub fn open(env: &str, path: &str) -> Result<(), String> {
    let host = HostOs::from_os(std::env::consts::OS);
    let (program, arg) = reveal(host, env, path).ok_or_else(|| format!("cannot open {path} of {env} here"))?;
    let mut command = Command::new(program);
    command.arg(&arg);
    let mut child = spawn(&mut command).map_err(|e| format!("{program} {arg}: {e}"))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(windows)]
fn spawn(command: &mut Command) -> io::Result<std::process::Child> {
    crate::win_job::spawn(command)
}

#[cfg(not(windows))]
fn spawn(command: &mut Command) -> io::Result<std::process::Child> {
    command.spawn()
}
