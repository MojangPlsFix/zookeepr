//! Files of this computer opened for a server ([`crate::vm::paste::send`] says which may go). Off the UI thread: a path may be on a
//! network share.

use std::fs::{self, File, Metadata};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::vm::paste::send::{Kind, Outgoing, Refusal, check, shown};

/// `path`'s own name.
pub fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn kind(meta: &Metadata) -> Kind {
    if meta.is_dir() {
        Kind::Folder
    } else if meta.is_file() {
        Kind::File(meta.len())
    } else {
        Kind::Other
    }
}

/// The files at `paths`, all open; a refusal when one of them cannot go. Nothing is read yet, and a device or a pipe is
/// never opened.
pub fn open(paths: &[PathBuf]) -> Result<Outgoing, Refusal> {
    let unreadable = |path: &Path, err| Refusal::Unreadable(shown(&name(path)), err);
    let look = |path: &PathBuf| match fs::metadata(path) {
        Ok(meta) => Ok((shown(&name(path)), kind(&meta))),
        Err(err) => Err(unreadable(path, err)),
    };
    check(&paths.iter().map(look).collect::<Result<Vec<_>, _>>()?)?;
    let open = |path: &PathBuf| {
        let file = File::open(path).and_then(|file| Ok((file.metadata()?.len(), file)));
        let (len, file) = file.map_err(|err| unreadable(path, err))?;
        Ok((name(path), len, Box::new(file) as Box<dyn Read + Send>))
    };
    Ok(Outgoing::new(paths.iter().map(open).collect::<Result<Vec<_>, _>>()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AC-SSH-58: files with any name go; a folder, a file that is gone and, on Unix, a pipe are refused by name.
    #[test]
    fn files_are_opened_and_anything_else_is_refused() {
        let dir = std::env::temp_dir().join(format!("zk-local-files-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("some folder")).expect("dir");
        let odd = dir.join("Bericht (März) 'neu'.txt");
        fs::write(&odd, "text").expect("file");
        let why = |name: &str| match open(&[odd.clone(), dir.join(name)]) {
            Ok(_) => panic!("{name} opened"),
            Err(refusal) => refusal.to_string(),
        };
        let part = open(std::slice::from_ref(&odd)).expect("open").next(99).expect("part");
        assert_eq!(
            (part.name.as_deref(), part.data.as_str()),
            (Some("Bericht (März) 'neu'.txt"), "dGV4dA==")
        );
        assert_eq!(
            why("some folder"),
            "some folder is a folder, and only files can be sent"
        );
        assert!(why("gone.txt").starts_with("gone.txt cannot be read: "));
        #[cfg(unix)]
        {
            let pipe = dir.join("pipe");
            assert!(
                std::process::Command::new("mkfifo")
                    .arg(&pipe)
                    .status()
                    .expect("mkfifo")
                    .success()
            );
            assert_eq!(why("pipe"), "pipe is not a file");
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
