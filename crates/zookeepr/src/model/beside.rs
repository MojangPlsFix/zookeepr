//! The files beside `workspace.json` that hold a part of the workspace the build released before cannot read
//! (`tabs.json`, `marks.json`): it still reads `workspace.json`, starts, and leaves these alone.

use std::path::Path;
use std::sync::Arc;

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::Workspace;
use super::marks_file::{self, Marks};
use super::tabs_file::{self, Tabs};
use crate::store::{Env, Schema, Source, Writer, load, to_bytes};

/// Where each is written.
pub(super) struct Beside {
    tabs: Arc<Writer>,
    marks: Arc<Writer>,
}

/// What a file held.
enum Held<T> {
    /// `None`: there is no file yet.
    All(Option<T>),
    /// It was there and could not be read.
    Unread,
}

/// What `name` beside `file` holds, given to `give`, and where to write it. One that does not load is kept
/// ([`Writer::over_unread`]), and the error list says that what it held is not shown.
fn open<T: DeserializeOwned + Serialize>(
    env: &Env,
    file: &Path,
    (name, schema): (&str, &Schema),
    without: &str,
    give: impl FnOnce(Held<T>),
) -> Arc<Writer> {
    let path = file.with_file_name(name);
    match load::<T>(env, &path, schema) {
        Ok(loaded) => {
            loaded.report.log(&path);
            let unusable = loaded.report.source == Source::Empty && !loaded.report.problems.is_empty();
            give(if unusable {
                Held::Unread
            } else {
                Held::All(loaded.value)
            });
            Writer::new(env.clone(), path)
        }
        Err(err) => {
            tracing::error!(%err, "{name} cannot be read, so zookeepr starts without {without}; the file is kept");
            give(Held::Unread);
            Writer::over_unread(env.clone(), path)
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
            tabs: open(
                env,
                file,
                tabs,
                "the closed tabs and the options of agents typed by hand",
                |held: Held<Tabs>| match held {
                    Held::All(held) => held.into_iter().for_each(|held| held.give(ws)),
                    Held::Unread => Tabs::lost(ws),
                },
            ),
            marks: open(
                env,
                file,
                marks,
                "the icons and pins of worktrees and tabs",
                // Unread, nobody knows the folders of an agent, which are looked for then.
                |held: Held<Marks>| {
                    if let Held::All(held) = held {
                        held.unwrap_or_else(Marks::none).give(ws);
                    }
                },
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
        match self.write(ws, &next) {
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
        if marks_file::changed(before, next) {
            commit(&self.marks, &Marks::of(next))?;
        }
        if tabs_file::changed(before, next) {
            commit(&self.tabs, &Tabs::of(next))?;
        }
        Ok(())
    }
}
