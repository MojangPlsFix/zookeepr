//! Credential file reads for the providers (M4.Q8, Q9). The seam keeps the providers pure: the real reader is
//! `cred_fs_sys::StdFs`, tests use [`MemFs`].

use std::path::Path;
use zeroize::Zeroizing;

/// Reads whole credential files. The text may hold a token, so it is zeroed on drop.
pub trait CredFs: Send + Sync {
    /// The file's text; `None` when it is absent, unreadable or not UTF-8.
    fn read(&self, path: &Path) -> Option<Zeroizing<String>>;
}

/// An in-memory file set for tests.
#[cfg(test)]
#[derive(Default)]
pub struct MemFs {
    files: std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, String>>,
}

#[cfg(test)]
impl MemFs {
    pub fn with(self, path: impl Into<std::path::PathBuf>, text: &str) -> Self {
        if let Ok(mut files) = self.files.lock() {
            files.insert(path.into(), text.to_owned());
        }
        self
    }
}

#[cfg(test)]
impl CredFs for MemFs {
    fn read(&self, path: &Path) -> Option<Zeroizing<String>> {
        self.files
            .lock()
            .ok()?
            .get(path)
            .map(|text| Zeroizing::new(text.clone()))
    }
}
