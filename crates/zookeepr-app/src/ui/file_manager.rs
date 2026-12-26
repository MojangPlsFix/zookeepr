//! The file manager that shows a worktree's folder, as the app was given it: the real one (`open_path::open`) by
//! `window::run`, a recorder by the e2e control channel and the UI suite. Without one nothing opens, so no test can put a
//! window on the desktop of whoever runs it.

use std::io;

use gpui::{App, Global};

/// Starts a program with one argument.
pub type Open = Box<dyn Fn(&str, &str) -> io::Result<()>>;

struct FileManager(Open);

impl Global for FileManager {}

pub fn install(cx: &mut App, open: Open) {
    cx.set_global(FileManager(open));
}

/// Opens `path` of environment `env` (`native`, `wsl:<distro>`, whose drives are mounted under `automount_root`); an
/// error names why the path cannot be shown or what could not start.
pub fn open(cx: &App, env: &str, path: &str, automount_root: Option<&str>) -> Result<(), String> {
    let host = crate::vm::remove::HostOs::from_os(std::env::consts::OS);
    let (program, arg) = crate::reveal_plan::reveal(host, env, path, automount_root)?;
    let manager = cx
        .try_global::<FileManager>()
        .ok_or("this app was given no file manager")?;
    manager.0(program, &arg).map_err(|e| format!("{program} {arg}: {e}"))
}
