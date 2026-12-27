//! Starts the file manager (M2.U3 "Open in Explorer") as [`crate::reveal_plan::reveal`] decided, on Windows windowless in
//! the app's helper job (`win_job::spawn`). IO shell, given to the app by `ui::window::run` alone
//! ([`crate::ui::file_manager`]); the child is reaped off the caller's thread (Explorer hands the window to its running
//! instance and exits).

use std::io;
use std::process::Command;

pub fn open(program: &str, arg: &str) -> io::Result<()> {
    let mut command = Command::new(program);
    command.arg(arg);
    let mut child = spawn(&mut command)?;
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
