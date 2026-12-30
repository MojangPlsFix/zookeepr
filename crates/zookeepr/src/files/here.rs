//! The only way to a path of a repository on the disk. Windows asks another computer for a file by a path alone, and signs
//! the user in there: a link in a repository, or in a folder above a file of it, would do that by being looked at. So a
//! [`Here`] or an [`Entry`] exists only after every link on the way was followed by its text ([`path::leads_away`]), and
//! they alone read: `just test-policy` (rule `whose-path`) wants a reason for any other look at the disk.

use std::fs::{self, DirEntry, File, Metadata, ReadDir};
use std::io;
use std::path::{Component, Path, PathBuf};

use zookeepr_proto::error::ErrorBody;

use super::path;
use crate::ipc::platform;

fn away(what: &str) -> ErrorBody {
    ErrorBody::bad_request(format!("{what:?} goes through a link to a network share or a device"))
}

/// `rel` below `root`, if Windows would ask no other computer and no device for `looked_at`.
fn below(root: &Path, rel: &str, looked_at: &str) -> Result<PathBuf, ErrorBody> {
    path::below(cfg!(windows), rel)?;
    if cfg!(windows) && path::leads_away(root, looked_at, |at| fs::read_link(at).ok()) {
        return Err(away(rel));
    }
    Ok(root.join(rel))
}

/// A path that ends on this computer, also what a link there leads to.
pub struct Here(PathBuf);

impl Here {
    /// `rel` below `root`. The root is a folder the user named, wherever it is.
    ///
    /// # Errors
    /// `bad_request` for a path out of `root` ([`path::below`]), and on Windows for one that leads to a share or a device.
    pub fn inside(root: impl AsRef<Path>, rel: &str) -> Result<Here, ErrorBody> {
        below(root.as_ref(), rel, rel).map(Here)
    }

    /// The path `named` by the user, on a share too if that is what it says, but not by way of a link.
    ///
    /// # Errors
    /// `bad_request` on Windows for one that a link leads to a share or a device.
    pub fn named(named: &Path) -> Result<Here, ErrorBody> {
        if cfg!(windows) && !path::is_share(&named.to_string_lossy()) {
            let (mut root, mut rel) = (PathBuf::new(), Vec::new());
            for part in named.components() {
                match part {
                    Component::Prefix(_) | Component::RootDir => root.push(part),
                    part => rel.push(part.as_os_str().to_string_lossy()),
                }
            }
            if path::leads_away(&root, &rel.join("/"), |at| fs::read_link(at).ok()) {
                return Err(away(&named.to_string_lossy()));
            }
        }
        Ok(Here(named.to_owned()))
    }

    /// `rel` below `root`, if no link leads out of it. None is followed even to look where it ends: on the way there may be
    /// a share that is told who asks, or a folder that is mounted by asking.
    ///
    /// # Errors
    /// `bad_request` for a path out of `root` and for such a link.
    pub fn never_out(root: &Path, rel: &str) -> Result<Here, ErrorBody> {
        let mut way = path::Way::new(cfg!(windows), rel)?;
        let mut full = root.to_owned();
        while way.step()? {
            full = [root, way.here()].iter().collect();
            if let Ok(target) = fs::read_link(&full) {
                way.follow(&target)?;
            }
        }
        Ok(Here(full))
    }

    /// `path`, a place of the user's own that no repository has a say in: his links are followed wherever they lead.
    pub fn users(path: impl Into<PathBuf>) -> Here {
        Here(path.into())
    }

    /// The folder `entry` of this folder; `None` for what is none itself, a link to one too.
    pub fn folder(entry: &DirEntry) -> Option<Here> {
        let folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
        folder.then(|| Here(entry.path()))
    }

    /// For a program that is started here.
    pub fn path(&self) -> &Path {
        &self.0
    }

    /// # Errors
    /// It is not there or may not be looked at.
    pub fn meta(&self) -> io::Result<Metadata> {
        fs::metadata(&self.0)
    }

    pub fn is_file(&self) -> bool {
        self.0.is_file()
    }

    pub fn is_dir(&self) -> bool {
        self.0.is_dir()
    }

    /// The regular file here, opened without waiting on anything; `None` for what is none.
    ///
    /// # Errors
    /// It is not there or may not be read.
    pub fn open(&self) -> io::Result<Option<(File, Metadata)>> {
        // Looked at first: opening a FIFO waits for a writer, a device may do anything.
        if !self.meta()?.is_file() {
            return Ok(None);
        }
        let file = platform::sys_open_listed(&self.0)?;
        let meta = file.metadata()?;
        Ok(meta.is_file().then_some((file, meta)))
    }

    /// The whole file.
    ///
    /// # Errors
    /// It is not there or may not be read.
    pub fn bytes(&self) -> io::Result<Vec<u8>> {
        fs::read(&self.0)
    }

    /// The entries of this folder.
    ///
    /// # Errors
    /// It is no folder, not there or may not be read.
    pub fn entries(&self) -> io::Result<ReadDir> {
        fs::read_dir(&self.0)
    }
}

/// What stands at a path itself: a link is one, whatever it leads to. Only the folders above it are on this computer.
pub struct Entry {
    path: PathBuf,
    pub meta: Metadata,
}

impl Entry {
    /// What stands at `rel` below `root`; `None` when nothing does, or it is behind a link to a share or a device.
    pub fn at(root: impl AsRef<Path>, rel: &str) -> Option<Entry> {
        let above = rel.rsplit_once('/').map_or("", |(above, _)| above);
        let path = below(root.as_ref(), rel, above).ok()?;
        let meta = fs::symlink_metadata(&path).ok()?;
        Some(Entry { path, meta })
    }

    /// The text of the link this is.
    pub fn link(&self) -> Option<PathBuf> {
        fs::read_link(&self.path).ok().filter(|_| self.meta.is_symlink())
    }

    /// The file this is itself.
    pub fn file(self) -> Option<Here> {
        self.meta.is_file().then_some(Here(self.path))
    }
}
