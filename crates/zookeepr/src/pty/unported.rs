//! A Unix without a port: the functions of `linux.rs`. Where the answer has a word for "cannot tell" it is that one,
//! where it has an error it is an error, and the rest panic: a wrong answer would resume a session twice or trust a
//! stranger's report. A port replaces this file with one of its own (`mod.rs` picks it).

use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;

use rustix::io::FdFlags;
use rustix::pty::OpenptFlags;

use super::{Foreground, Shell};
use crate::resume::program::Proc;

const OS: &str = std::env::consts::OS;

/// A new terminal's master. No flag of `posix_openpt` that every Unix has makes it close-on-exec: a program another
/// thread starts between the two calls inherits it.
pub(super) fn open_master() -> io::Result<OwnedFd> {
    let master = rustix::pty::openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY)?;
    rustix::io::fcntl_setfd(&master, FdFlags::CLOEXEC)?;
    Ok(master)
}

pub fn sys_pid_start(_pid: u32) -> Option<(u32, u64)> {
    panic!("the start time of a process is not implemented on {OS}")
}

pub fn sys_process(_pid: u32) -> Proc {
    Proc::Unknown
}

pub fn sys_resume_user() -> Option<String> {
    panic!("the user of program reports is not implemented on {OS}")
}

pub fn sys_process_cwd(_pid: u32) -> Option<String> {
    panic!("the directory of a process is not implemented on {OS}")
}

pub fn sys_process_command(_pid: u32) -> Option<Foreground> {
    None
}

pub(super) fn read_process(_proc: &Path, _pid: u32) -> io::Result<Foreground> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!("reading the foreground process is not implemented on {OS}"),
    ))
}

/// What reading several terminals' programs shares: nothing here.
#[derive(Default)]
pub struct Processes {}

pub fn jobs_of(_shell: Shell, _proc: &Path, _seen: &Processes) -> Vec<String> {
    Vec::new()
}

pub fn detached(_: &[Shell], _: &[u32], _: &[u32], _: &Path, _: &Processes) -> Vec<String> {
    Vec::new()
}

pub fn foreground_of(leader: u32, proc: &Path, _seen: &Processes) -> io::Result<Foreground> {
    read_process(proc, leader)
}
