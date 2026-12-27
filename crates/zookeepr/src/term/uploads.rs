//! Files that come in parts (`terminal.put_part`): written to the staging dir as they arrive and moved into the
//! terminal's files dir together. One that is dropped unfinished leaves nothing behind.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use zookeepr_proto::ids::TerminalId;

use super::files::{self, PutError};
use crate::ipc::platform;

/// One that its parts share: each keeps it alive while it is written.
pub type SharedUpload = Arc<Mutex<Upload>>;
/// Uploads by connection and terminal.
pub type Uploads = HashMap<(u64, TerminalId), SharedUpload>;

/// The files of one upload, for one terminal.
#[derive(Debug)]
pub struct Upload {
    /// The announced bytes that have not come yet.
    left: u64,
    /// Each file's suggested name and where it is staged, in the order they came.
    files: Vec<(String, PathBuf)>,
    /// The last of them, still written.
    open: Option<File>,
}

/// Why a part was not taken.
#[derive(Debug)]
pub enum UploadError {
    /// It does not follow from the parts before it.
    Order(&'static str),
    Io(io::Error),
}

impl From<io::Error> for UploadError {
    fn from(err: io::Error) -> UploadError {
        UploadError::Io(err)
    }
}

impl Upload {
    /// One of `total` bytes in all.
    pub fn new(total: u64) -> Upload {
        Upload {
            left: total,
            files: Vec::new(),
            open: None,
        }
    }

    /// Writes the next `bytes`, to a new file when they come with a `name`.
    pub fn add(&mut self, root: &Path, name: Option<&str>, bytes: &[u8]) -> Result<(), UploadError> {
        self.left = self
            .left
            .checked_sub(bytes.len() as u64)
            .ok_or(UploadError::Order("more bytes came than were announced"))?;
        if let Some(name) = name {
            self.close()?;
            let (path, file) = files::stage_private(root)?;
            self.files.push((name.to_owned(), path));
            self.open = Some(file);
        }
        let file = self
            .open
            .as_mut()
            .ok_or(UploadError::Order("a file starts with its name"))?;
        Ok(file.write_all(bytes)?)
    }

    /// Ends the last file; refused while announced bytes are missing.
    pub fn complete(&mut self) -> Result<(), UploadError> {
        if self.left > 0 {
            return Err(UploadError::Order("the files are not complete"));
        }
        Ok(self.close()?)
    }

    fn close(&mut self) -> io::Result<()> {
        self.open.take().map_or(Ok(()), |file| file.sync_all())
    }

    /// Moves the complete files into terminal `id`'s dir, as [`files::publish`] does and under the same lock: all of them
    /// or none. Only this user can read them there. Returns their paths in the order they came.
    pub fn publish(&mut self, root: &Path, id: &TerminalId) -> Result<Vec<PathBuf>, PutError> {
        platform::sys_private_dir(&files::dir(root, id))?;
        let mut paths = Vec::with_capacity(self.files.len());
        while let Some((name, staged)) = self.files.first() {
            match files::place(root, id, name, staged) {
                Ok(path) => paths.push(path),
                Err(err) => {
                    paths.iter().for_each(|path| files::unstage(path));
                    return Err(err);
                }
            }
            self.files.remove(0);
        }
        Ok(paths)
    }
}

impl Drop for Upload {
    fn drop(&mut self) {
        // Windows removes no open file.
        self.open = None;
        self.files.iter().for_each(|(_, staged)| files::unstage(staged));
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    /// A file that no longer fits takes those placed before it along.
    #[test]
    fn files_are_published_all_or_none() {
        let root = std::env::temp_dir().join(format!("zk-uploads-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let id = TerminalId::try_from("t_00000001".to_owned()).expect("id");
        let dir = files::dir(&root, &id);
        fs::create_dir_all(&dir).expect("dir");
        let old = File::create(dir.join("old")).expect("file");
        old.set_len(files::MAX_TOTAL - 1).expect("sparse");
        assert!(files::fits(&root, &id, 1).expect("fits") && !files::fits(&root, &id, 2).expect("fits"));
        let mut upload = Upload::new(2);
        upload.add(&root, Some("a"), b"a").expect("a");
        upload.add(&root, Some("b"), b"b").expect("b");
        upload.complete().expect("complete");
        assert!(upload.open.is_none(), "Windows moves no open file");
        assert!(matches!(upload.publish(&root, &id), Err(PutError::Full)));
        drop(upload);
        let names = |dir: &Path| {
            let entries = fs::read_dir(dir).expect("dir");
            entries.map(|e| e.expect("entry").file_name()).collect::<Vec<_>>()
        };
        assert_eq!(names(&dir), ["old"]);
        assert!(names(&root.join(".staging")).is_empty());
        let other = TerminalId::try_from("t_00000002".to_owned()).expect("id");
        assert!(files::fits(&root, &other, files::MAX_TOTAL).expect("it has no files yet"));
        fs::write(files::dir(&root, &other), "not a folder").expect("file");
        assert!(files::fits(&root, &other, 1).is_err());
        let _ = fs::remove_dir_all(&root);
    }
}
