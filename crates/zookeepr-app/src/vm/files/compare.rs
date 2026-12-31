//! A changed file that is a picture: the changes show what it was beside what it is, in place of its lines.

use zookeepr_proto::files::{Change, ChangeId, ChangeKind};

use super::block::Block;
use super::tree;

/// The row of the pictures until it was measured.
const UNMEASURED: f32 = 200.0;

/// How a path says it is a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picture {
    /// Pixels: git compares no lines of it.
    Raster,
    /// Its text can be compared too.
    Svg,
}

impl Picture {
    pub fn of(path: &str) -> Option<Picture> {
        let (_, ending) = tree::name(path).rsplit_once('.')?;
        match ending.to_ascii_lowercase().as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" => Some(Picture::Raster),
            "svg" => Some(Picture::Svg),
            _ => None,
        }
    }
}

/// What of the changes is shown as pictures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shows {
    /// The core gives the sides of a changed file.
    pub pictures: bool,
    /// SVGs are looked at as text.
    pub svg_code: bool,
}

/// A picture the page asks for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Of {
    /// A file of the worktree as it is.
    Path(String),
    /// A side of a changed file: what it was (`old`) or is, in the comparison of this number.
    Version { id: ChangeId, old: bool, of: u32 },
    /// A diagram of the Markdown text on the page, which has its text already ([`crate::vm::markdown::diagrams`]).
    Diagram(u32),
}

/// Whether there is something on the old side and on the new one.
pub fn sides(change: &Change) -> (bool, bool) {
    (change.kind != ChangeKind::Added, change.kind != ChangeKind::Deleted)
}

/// The height of a block's pictures.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Height(pub f32);

impl Default for Height {
    fn default() -> Height {
        Height(UNMEASURED)
    }
}

impl Block {
    /// Whether the two pictures stand where the lines would.
    pub(super) fn is_pictured(&self) -> bool {
        let (Some(change), Some(doc), true) = (&self.change, &self.doc, self.shows.pictures) else {
            return false;
        };
        match Picture::of(&change.path) {
            Some(Picture::Raster) => doc.binary,
            // Comments stand under lines, and a conflict is read in them.
            Some(Picture::Svg) => {
                !self.shows.svg_code
                    && self.remarks.is_empty()
                    && change.kind != ChangeKind::Conflicted
                    && (!doc.lines.is_empty() || doc.binary)
            }
            None => false,
        }
    }
}
