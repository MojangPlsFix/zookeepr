//! `terminal.clear`: the history and what stands above the prompt go, in the VT and in every stream that shows it.

use std::thread;
use std::time::Duration;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_vt::Keep;

use super::{Session, pictures};
use crate::pty::{self, Size};

/// How often, and how long apart, the program is looked at again while it is in the middle of a sequence. The rest of one
/// comes with the next read.
const LOOKS: u32 = 50;
const APART: Duration = Duration::from_millis(2);

/// F24, down and up, as a console takes any key (win32-input-mode): `zookeepr.ps1` has PSReadLine draw its prompt with what
/// is typed there anew at the top.
const REDRAW: &[u8] = b"\x1b[135;0;0;1;0;1_\x1b[135;0;0;0;0;1_";

/// Who draws in a terminal, as far as clearing it goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drawer {
    /// An agent, which counts the rows it drew on the main screen.
    Agent,
    /// PowerShell, whose prompt remembers its row behind a console.
    PowerShell,
    /// cmd, whose line the console reads and draws, at a row it remembers too.
    Cmd,
    Other,
}

impl Drawer {
    /// That of a terminal whose own program is `program`.
    pub fn of(program: &str) -> Drawer {
        match program.to_ascii_lowercase().as_str() {
            "powershell" | "pwsh" => Drawer::PowerShell,
            "cmd" => Drawer::Cmd,
            _ => Drawer::Other,
        }
    }
}

impl Session {
    /// The history goes and, unless an agent draws there, what stands above the prompt. The program is not told, but for a
    /// PowerShell at its prompt. Nothing happens to a full-screen program.
    pub fn clear(&self, drawer: Drawer) -> Result<(), ErrorBody> {
        let shared = &self.shared;
        for _ in 0..LOOKS {
            let mut vt = self.vt();
            if !vt.at_ground().map_err(internal)? {
                drop(vt);
                thread::sleep(APART);
                continue;
            }
            // Behind a console a shell's own way to have its line at the top, while it stands at its prompt.
            let at_prompt = pty::CONSOLE_HOST
                && match drawer {
                    Drawer::PowerShell => vt.prompt_top().map_err(internal)?.is_some(),
                    // It does not say when a command begins.
                    Drawer::Cmd => vt.in_typed_line().map_err(internal)?,
                    Drawer::Agent | Drawer::Other => false,
                };
            let shell = at_prompt.then_some(drawer);
            let keep = match (drawer, shell, pty::CONSOLE_HOST) {
                (Drawer::Agent, ..) => Keep::Screen,
                (_, Some(Drawer::Cmd), _) => Keep::Typed,
                (_, _, true) => Keep::CursorRow,
                (_, _, false) => Keep::Prompt,
            };
            let Some(mut clearing) = vt.clearing(keep).map_err(internal)? else {
                return Ok(());
            };
            // Only a console keeps rows of its own: where it cannot forget them it would go on writing to where they were.
            // No other terminal's holder is asked, as one of alpha 7 knows nothing of this.
            let told = clearing.moves && pty::CONSOLE_HOST;
            if told && shell != Some(Drawer::Cmd) && !self.program.clear() {
                let history = vt.clearing(Keep::Screen).map_err(internal)?;
                clearing = history.unwrap_or(clearing);
            }
            // As the program's own output, for the streams, the pictures and the waits.
            let bytes = &*shared
                .pictures()
                .feed(&mut vt, clearing.bytes.as_bytes(), &mut |answer| {
                    (shared.reply)(&pictures::typed(answer, pty::CONSOLE_HOST));
                });
            shared.streams().output(&vt, bytes);
            shared.streams().cleared();
            let signals = &self.reporter.signals;
            if signals.output(&vt, bytes, self.reporter.sink.now_ms()) {
                self.reporter.sink.changed();
            }
            match shell.filter(|_| clearing.moves) {
                // Refused only when its input is full: then it is not at its prompt.
                Some(Drawer::PowerShell) => drop(self.send(REDRAW.to_vec())),
                Some(_) => {
                    let (cols, rows) = vt.size().map_err(internal)?;
                    self.line_to_top(cols, [vt.typed_height().map_err(internal)?, rows]);
                }
                None => {}
            }
            return Ok(());
        }
        Err(ErrorBody::new(
            ErrorCode::Conflict,
            "the program is in the middle of writing something: try again",
        ))
    }

    /// Has the console forget all but the line it reads, which goes to its top: `heights` are that of the line, as a screen
    /// that high keeps nothing else, and that of the screen. The console draws the line anew for each.
    fn line_to_top(&self, cols: u16, heights: [u16; 2]) {
        let cell = self.shared.pictures().cell();
        for rows in heights {
            if let Err(err) = self.program.resize(Size { cols, rows, cell }) {
                tracing::warn!(terminal = %self.terminal(), %err, "the console kept its rows");
            }
        }
    }
}

fn internal(err: zookeepr_vt::Error) -> ErrorBody {
    ErrorBody::new(ErrorCode::Internal, err.to_string())
}

#[cfg(all(test, unix))]
#[path = "clear_tests.rs"]
mod tests;
