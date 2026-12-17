//! The real credential file reader (M4.Q8, Q9). IO shell: the rules live in `claude.rs` and `codex.rs`.

use super::cred_fs::CredFs;
use std::path::Path;
use zeroize::Zeroizing;

/// Reads credential files with `std::fs`, at most [`MAX_BYTES`].
pub struct StdFs;

/// Credential and config files are small; anything larger is not one.
const MAX_BYTES: u64 = 1024 * 1024;

impl CredFs for StdFs {
    fn read(&self, path: &Path) -> Option<Zeroizing<String>> {
        use std::io::Read;
        let file = std::fs::File::open(path).ok()?;
        let mut text = Zeroizing::new(String::new());
        file.take(MAX_BYTES).read_to_string(&mut text).ok()?;
        Some(text)
    }
}
