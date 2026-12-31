//! What `+` and `−` do: whole files or lines into the next commit or out of it, and more lines around a change.

use super::{Files, MOVED_MS, SAME_PLACE};
use crate::vm::files::ask::Call;
use crate::vm::files::block::CONFLICT;
use crate::vm::files::view::Taken;

impl Files {
    /// Whether the press on a stage button at `at` means what is under it `now`: just after a stage another row or change has
    /// moved there, and a second press on the same place was meant for the first.
    pub fn means(&mut self, at: (f32, f32), now: u64) -> bool {
        let near = |(x, y): (f32, f32)| (x - at.0).abs() <= SAME_PLACE && (y - at.1).abs() <= SAME_PLACE;
        if self.pressed.is_some_and(near) && self.moved.is_some_and(|moved| now < moved + MOVED_MS) {
            return false;
        }
        self.pressed = Some(at);
        true
    }

    /// Takes `paths` into the next commit, or out of it, but for those in conflict: git would take the marks in them for
    /// the resolved file. Returned is what the user has to be told when nothing else is among them.
    pub fn stage(&mut self, mut paths: Vec<String>, stage: bool) -> Option<&'static str> {
        let asked = paths.len();
        paths.retain(|path| !self.list.conflicted(path));
        if paths.is_empty() && asked > 0 {
            return Some(CONFLICT);
        }
        if self.live && !paths.is_empty() {
            self.ask(Call::Stage {
                paths,
                stage,
                part: None,
            });
        }
        None
    }

    /// As [`Files::stage`], some lines of a file.
    pub fn stage_part(&mut self, taken: Taken, stage: bool) {
        // A second press before the answer means the same lines.
        if self.live && !self.parts.iter().any(|(part, _)| *part == taken) {
            self.parts.push((taken.clone(), false));
            self.ask(Call::Stage {
                paths: vec![taken.id.path],
                stage,
                part: Some(taken.part),
            });
        }
    }

    /// Opens the unchanged lines around the changes of file `block` of the comparison further.
    pub fn widen(&mut self, block: usize) {
        if self.changes.widen(block) {
            // The next question is about it, whatever is on its way: that is not heard, and is asked again after this one.
            let unheard = self.comparing.take();
            self.pump();
            if let Some(serial) = unheard {
                self.changes.unheard(serial);
            }
        }
    }
}
