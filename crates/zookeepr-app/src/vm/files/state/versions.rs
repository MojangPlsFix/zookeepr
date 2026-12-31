//! The pictures the page asks for: those a Markdown text names, and the old and new side of a changed one.

use zookeepr_proto::files::ChangeId;

use super::{Files, Page};
use crate::vm::files::ask::Call;
use crate::vm::files::compare::{Of, Picture, Shows};
use crate::vm::files::state::shown::Kind;

impl Files {
    /// The changes show pictures as the core and his choice for SVGs say.
    pub(super) fn sync_shows(&mut self) {
        let shows = Shows {
            pictures: self.status.versions,
            svg_code: self.shown.code.contains(&Kind::Svg),
        };
        self.changes.set_shows(shows);
    }

    /// Whether an SVG among the changes can be turned between its pictures and its text.
    pub(super) fn turns_changes(&self) -> bool {
        let svg = |path: &str| Picture::of(path) == Some(Picture::Svg);
        self.page() == Some(&Page::Changes) && self.status.versions && self.list.files().iter().any(|f| svg(&f.path))
    }

    /// The picture of the old or new side of the changed file `id`, in what is compared now.
    pub fn version_of(&self, id: &ChangeId, old: bool) -> Of {
        Of::Version {
            id: id.clone(),
            old,
            of: self.shown.comparison,
        }
    }

    /// Asks for the picture `of`, once.
    pub fn want_picture(&mut self, of: &Of) {
        if !self.live || self.pictures.contains(of) {
            return;
        }
        let call = match of {
            Of::Path(path) => Call::Picture(path.clone()),
            // Its text is here.
            Of::Diagram(_) => return,
            Of::Version { of: comparison, .. } if *comparison != self.shown.comparison => return,
            Of::Version { id, old, of } => Call::Version {
                against: self.against().clone(),
                id: id.clone(),
                old: *old,
                of: *of,
            },
        };
        self.pictures.insert(of.clone());
        self.ask(call);
    }

    /// The diagrams that are being drawn.
    pub fn wait_for_diagrams(&mut self, those: impl Iterator<Item = Of>) {
        self.pictures.retain(|of| !matches!(of, Of::Diagram(_)));
        self.pictures.extend(those);
    }

    /// The picture `of` came, or will not; false when nobody waits for it any more.
    pub fn pictured(&mut self, of: &Of) -> bool {
        self.pictures.remove(of)
    }

    pub fn waits_for_picture(&self, of: &Of) -> bool {
        self.pictures.contains(of)
    }

    /// The diffs of `ids` came anew: the pictures among them may be others now.
    pub(super) fn renew(&mut self, ids: &[ChangeId]) {
        let pictures = ids.iter().filter(|id| Picture::of(&id.path).is_some());
        self.shown.renewed.extend(pictures.cloned());
    }

    /// The changed files whose pictures are to be read again.
    pub fn take_renewed(&mut self) -> Vec<ChangeId> {
        std::mem::take(&mut self.shown.renewed)
    }
}

#[cfg(test)]
#[path = "versions_tests.rs"]
mod tests;
