//! Starts the file manager (M2.U3 "Open in Explorer") as [`crate::reveal_plan::reveal`] decided, or the program for a file
//! ([`crate::open_plan`]), on Windows windowless in the app's helper job (`win_job::spawn`). IO shell, given to the app by
//! `ui::window::run` alone ([`crate::ui::file_manager`]); the child is reaped off the caller's thread (Explorer hands the
//! window to its running instance and exits).

use std::io;
use std::process::Command;

pub fn open(program: &str, arg: &str) -> io::Result<()> {
    let mut command = Command::new(program);
    #[cfg(not(windows))]
    if program == crate::open_plan::PLAIN_LINUX {
        command.arg(text_editor()?);
    }
    command.arg(arg);
    let mut child = spawn(&mut command)?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// The program the desktop has for plain text, whatever the file is taken for.
#[cfg(not(windows))]
fn text_editor() -> io::Result<String> {
    let out = Command::new("xdg-mime")
        .args(["query", "default", "text/plain"])
        .output()?;
    let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if name.is_empty() {
        return Err(io::Error::other("this desktop has no program set for plain text"));
    }
    Ok(name)
}

#[cfg(windows)]
fn spawn(command: &mut Command) -> io::Result<std::process::Child> {
    crate::win_job::spawn(command)
}

#[cfg(not(windows))]
fn spawn(command: &mut Command) -> io::Result<std::process::Child> {
    command.spawn()
}
