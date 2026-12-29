//! `terminal.clear`: the history and what stands above the prompt go, in the VT and in every stream that shows it.

use std::thread;
use std::time::Duration;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_vt::Keep;

use super::{Session, pictures};
use crate::pty;

/// How often, and how long apart, the program is looked at again while it is in the middle of a sequence. The rest of one
/// comes with the next read.
const LOOKS: u32 = 50;
const APART: Duration = Duration::from_millis(2);

impl Session {
    /// The history goes and, unless `drawn` (the program counts the rows it drew on the main screen), what stands above the
    /// prompt. The program is not told. Nothing happens to a full-screen program.
    pub fn clear(&self, drawn: bool) -> Result<(), ErrorBody> {
        let shared = &self.shared;
        for _ in 0..LOOKS {
            let mut vt = self.vt();
            if !vt.at_ground().map_err(internal)? {
                drop(vt);
                thread::sleep(APART);
                continue;
            }
            let keep = match (drawn, pty::CONSOLE_HOST) {
                (true, _) => Keep::Screen,
                (false, true) => Keep::CursorRow,
                (false, false) => Keep::Prompt,
            };
            let Some(mut clearing) = vt.clearing(keep).map_err(internal)? else {
                return Ok(());
            };
            // A console that keeps its rows would go on writing to where they were.
            if clearing.moves && !self.program.clear() {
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
            let signals = &self.reporter.signals;
            if signals.output(&vt, bytes, self.reporter.sink.now_ms()) {
                self.reporter.sink.changed();
            }
            return Ok(());
        }
        Err(ErrorBody::new(
            ErrorCode::Conflict,
            "the program is in the middle of writing something: try again",
        ))
    }
}

fn internal(err: zookeepr_vt::Error) -> ErrorBody {
    ErrorBody::new(ErrorCode::Internal, err.to_string())
}
