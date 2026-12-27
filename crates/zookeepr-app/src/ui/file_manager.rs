//! The file manager that shows a worktree's folder and the editor its files open in, as the app was given them: the real ones
//! (`open_path`) by `window::run`, recorders by the e2e control channel and the UI suite. Without them nothing opens, so no
//! test can put a window on the desktop of whoever runs it.

use std::io;
use std::sync::Arc;

use gpui::{App, AppContext as _, Global, Task};

use crate::editor_plan::{Editor, Start};
use crate::{open_plan, reveal_plan};

/// The editor files open in; `None` leaves each to the program the system has for it. The error says why the one the user
/// named cannot be used.
pub type Found = Result<Option<Editor>, String>;

type Open = Box<dyn Fn(&Start) -> io::Result<()>>;

pub struct Desktop {
    /// Starts a program.
    pub open: Open,
    /// The editor of a setting. It reads the disk.
    pub find: Arc<dyn Fn(&str) -> Found + Send + Sync>,
}

impl Global for Desktop {}

pub fn install(cx: &mut App, desktop: Desktop) {
    cx.set_global(desktop);
}

/// Opens `path` of environment `env` (`native`, `wsl:<distro>`, whose drives are mounted under `automount_root`); an
/// error names why the path cannot be shown or what could not start.
pub fn open(cx: &App, env: &str, path: &str, automount_root: Option<&str>) -> Result<(), String> {
    start(cx, &reveal_plan::reveal(host(), env, path, automount_root)?)
}

/// Looks for the editor of `setting`, off the caller's thread.
pub fn find(cx: &App, setting: String) -> Task<Found> {
    let Some(find) = cx.try_global::<Desktop>().map(|desktop| desktop.find.clone()) else {
        return Task::ready(Ok(None));
    };
    cx.background_spawn(async move { find(&setting) })
}

/// A file to open.
pub struct OpenFile<'a> {
    pub env: &'a str,
    /// The worktree it is in.
    pub folder: &'a str,
    pub path: &'a str,
    pub automount_root: Option<&'a str>,
    pub line: Option<u32>,
}

/// Opens `file` in the editor that was `found`, or as the system does ([`open_plan`]).
pub fn open_file(cx: &App, file: &OpenFile<'_>, found: Found) -> Result<(), String> {
    let (host, env, root) = (host(), file.env, file.automount_root);
    let editor = if open_plan::for_editor(file.path) { found? } else { None };
    if let Some(editor) = editor.as_ref().filter(|editor| editor.automatic) {
        let folder = reveal_plan::reveal(host, env, file.folder, root)?;
        if folder.args.iter().any(|folder| editor.is_in(folder)) {
            return Err(format!("{} is in this folder and was not started", editor.program));
        }
    }
    start(
        cx,
        &open_plan::open(host, env, file.path, root, editor.as_ref(), file.line)?,
    )
}

fn host() -> crate::vm::remove::HostOs {
    crate::vm::remove::HostOs::from_os(std::env::consts::OS)
}

fn start(cx: &App, start: &Start) -> Result<(), String> {
    let desktop = cx.try_global::<Desktop>().ok_or("this app was given no file manager")?;
    (desktop.open)(start).map_err(|e| match e.kind() {
        // The program is missing, not the file.
        io::ErrorKind::NotFound => format!("{} is not installed on this computer", start.program),
        _ => format!("{} {}: {e}", start.program, start.args.join(" ")),
    })
}
