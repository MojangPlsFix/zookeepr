//! The files beside `workspace.json` that hold a part of the workspace the build released before cannot read
//! (`tabs.json`, `marks.json`): it still reads `workspace.json`, starts, and leaves these alone.

use std::path::Path;
use std::sync::Arc;

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::Workspace;
use super::marks_file::{self, Marks};
use super::tabs_file::{self, Tabs};
use crate::store::{Env, Schema, Writer, load, to_bytes};

/// Where each is written; none for one that did not load, which stays as it is.
pub(super) struct Beside {
    tabs: Option<Arc<Writer>>,
    marks: Option<Arc<Writer>>,
}

/// What `name` beside `file` holds, given to `give`, and where to write it.
fn open<T: DeserializeOwned + Serialize>(
    env: &Env,
    file: &Path,
    (name, schema): (&str, &Schema),
    without: &str,
    give: impl FnOnce(T),
) -> Option<Arc<Writer>> {
    let path = file.with_file_name(name);
    match load::<T>(env, &path, schema) {
        Ok(loaded) => {
            loaded.value.map(give);
            Some(Writer::new(env.clone(), path))
        }
        Err(err) => {
            tracing::warn!(file = %path.display(), %err, "starting without {without}; the file stays as it is");
            None
        }
    }
}

impl Beside {
    /// Puts what the files beside `file` hold into `ws`, as read from it.
    pub(super) fn open(env: &Env, file: &Path, ws: &mut Workspace) -> Beside {
        let tabs = (tabs_file::FILE, &tabs_file::SCHEMA);
        let marks = (marks_file::FILE, &marks_file::SCHEMA);
        // The closed tabs first: they are marked too.
        Beside {
            tabs: open(env, file, tabs, "closed tabs", |held: Tabs| held.give(ws)),
            marks: open(
                env,
                file,
                marks,
                "the icons and pins of worktrees and tabs",
                |held: Marks| held.give(ws),
            ),
        }
    }

    /// Moves the pins that a development build kept with the records ([`TerminalRec::pinned_here`]) out of them. True when
    /// `ws` is to be written without them: then they are on disk here. What cannot be written stays where it is.
    ///
    /// [`TerminalRec::pinned_here`]: zookeepr_proto::model::TerminalRec::pinned_here
    pub(super) fn take_pins(&self, ws: &mut Workspace) -> bool {
        let notes = ws.closed.iter().map(|note| &note.terminal);
        if !ws.terminals.iter().chain(notes).any(|rec| rec.pinned_here) {
            return false;
        }
        let mut next = ws.clone();
        let notes = next.closed.iter_mut().map(|note| &mut note.terminal);
        for rec in next.terminals.iter_mut().chain(notes) {
            rec.pinned |= std::mem::take(&mut rec.pinned_here);
        }
        let kept = match &self.marks {
            Some(_) => self.write(ws, &next),
            None => Err("marks.json did not load".to_owned()),
        };
        match kept {
            Ok(()) => {
                *ws = next;
                true
            }
            Err(err) => {
                tracing::warn!(%err, "the pins stay in workspace.json");
                let notes = ws.closed.iter_mut().map(|note| &mut note.terminal);
                for rec in ws.terminals.iter_mut().chain(notes) {
                    rec.pinned |= rec.pinned_here;
                }
                false
            }
        }
    }

    /// Writes those that change from `before` to `next`, at once: they change seldom.
    pub(super) fn write(&self, before: &Workspace, next: &Workspace) -> Result<(), String> {
        fn commit(writer: &Writer, file: &impl Serialize) -> Result<(), String> {
            let bytes = to_bytes(file).map_err(|err| err.to_string())?;
            writer.commit(&bytes).map_err(|err| err.to_string())
        }
        // The marks first: a pin leaves the note of a closed tab only once it is in them.
        if let Some(marks) = &self.marks
            && marks_file::changed(before, next)
        {
            commit(marks, &Marks::of(next))?;
        }
        if let Some(tabs) = &self.tabs
            && tabs_file::changed(before, next)
        {
            commit(tabs, &Tabs::of(next))?;
        }
        Ok(())
    }
}
