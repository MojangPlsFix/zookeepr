//! Starts the file manager (M2.U3 "Open in Explorer") as [`crate::reveal_plan::reveal`] decided, or the program for a file
//! ([`crate::open_plan`]), and looks for the user's editor ([`crate::editor_plan`]). IO shell, given to the app by
//! `ui::window::run` alone ([`crate::ui::file_manager`]). What it starts is the user's and stays when the app ends; the child
//! is reaped off the caller's thread (Explorer hands the window to its running instance and exits).

use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;

use crate::editor_plan::{self, Editor, Here, Start};
use crate::ui::file_manager::Desktop;
use crate::vm::remove::HostOs;

/// The real desktop.
pub fn desktop() -> Desktop {
    Desktop {
        open: Box::new(open),
        find: Arc::new(find),
    }
}

fn open(start: &Start) -> io::Result<()> {
    let mut command = Command::new(&start.program);
    #[cfg(not(windows))]
    if start.program == crate::open_plan::PLAIN_LINUX {
        command.arg(text_editor()?);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // The helpers' job would end an editor with the app, and what was not saved in it.
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    // Set when the app was started from an editor's own terminal, it would make a script runner of that editor.
    command.env_remove("ELECTRON_RUN_AS_NODE");
    #[cfg(windows)]
    if let Some(line) = crate::open_plan::explorer_line(start) {
        use std::os::windows::process::CommandExt as _;
        command.raw_arg(line.map_err(io::Error::other)?);
    } else {
        command.args(&start.args);
    }
    #[cfg(not(windows))]
    command.args(&start.args);
    let null = Stdio::null;
    let mut child = command.stdin(null()).stdout(null()).stderr(null()).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// The editor of the setting `text` on this computer.
fn find(text: &str) -> Result<Option<Editor>, String> {
    editor_plan::find(
        text,
        &Here {
            host: HostOs::from_os(std::env::consts::OS),
            var: &|name| std::env::var(name).ok(),
            runs: &|path| runs(Path::new(path)),
        },
    )
}

fn runs(path: &Path) -> bool {
    #[cfg(windows)]
    {
        path.is_file()
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }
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
