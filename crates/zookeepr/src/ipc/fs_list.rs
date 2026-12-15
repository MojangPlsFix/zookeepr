//! IO half of `fs.complete` (M2.U2): reads the planned directory; the rules live in `core::fs_complete`.
//!
//! Links are never followed: a symlink (or, on Windows, any reparse point: junctions, mount points, cloud
//! placeholders) is not offered, so completion never reaches a network share through one.

use std::fs::DirEntry;

use crate::core::fs_complete::{self, Entry, Listing, MAX_SCAN};

/// `FILE_ATTRIBUTE_REPARSE_POINT`.
#[cfg(windows)]
const REPARSE_POINT: u32 = 0x400;

/// Whether `entry` is a plain directory: not a link, and on Windows not a reparse point.
fn plain_dir(entry: &DirEntry) -> bool {
    if !entry.file_type().is_ok_and(|t| t.is_dir()) {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // `DirEntry::metadata` does not traverse links on Windows.
        if !entry.metadata().is_ok_and(|m| m.file_attributes() & REPARSE_POINT == 0) {
            return false;
        }
    }
    true
}

/// The completions of `listing`: its directory's matching plain subdirectories. An unreadable or missing directory
/// completes to nothing.
pub fn complete(listing: &Listing) -> Vec<String> {
    let Ok(dir) = std::fs::read_dir(&listing.dir) else {
        return Vec::new();
    };
    let entries = dir
        .take(MAX_SCAN)
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let dir = plain_dir(&entry);
            let name = entry.file_name().into_string().ok()?;
            Some(Entry { name, dir })
        })
        .collect();
    fs_complete::select(cfg!(windows), listing, entries)
}
