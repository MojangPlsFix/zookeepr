//! Pure: the Windows publication step over a `Win32` trait, so the partial-failure handling is testable on any OS.
//! The real syscalls live in `sys.rs` (`#[cfg(windows)]`).

use std::path::Path;

/// `REPLACEFILE_IGNORE_MERGE_ERRORS`.
pub const REPLACEFILE_IGNORE_MERGE_ERRORS: u32 = 0x2;
/// `MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH`.
pub const MOVEFILE_REPLACE_EXISTING_WRITE_THROUGH: u32 = 0x9;
/// `ERROR_UNABLE_TO_MOVE_REPLACEMENT`: the replacement could not be moved onto the original's name.
pub const ERROR_UNABLE_TO_MOVE_REPLACEMENT: u32 = 1176;
/// `ERROR_UNABLE_TO_MOVE_REPLACEMENT_2`: as above, and the replacement could not be restored either.
pub const ERROR_UNABLE_TO_MOVE_REPLACEMENT_2: u32 = 1177;

/// The three Win32 facts the procedure needs. Error values are `GetLastError` codes.
pub trait Win32 {
    fn exists(&self, path: &Path) -> bool;
    /// `ReplaceFileW(file, tmp, NULL, flags, NULL, NULL)`.
    fn replace_file(&self, file: &Path, tmp: &Path, flags: u32) -> Result<(), u32>;
    /// `MoveFileExW(tmp, file, flags)`.
    fn move_file_ex(&self, tmp: &Path, file: &Path, flags: u32) -> Result<(), u32>;
}

/// True for the two documented partial-failure codes after which the original is intact or recoverable from `.bak`.
pub const fn is_partial_failure(code: u32) -> bool {
    code == ERROR_UNABLE_TO_MOVE_REPLACEMENT || code == ERROR_UNABLE_TO_MOVE_REPLACEMENT_2
}

fn attempt(w: &dyn Win32, tmp: &Path, file: &Path) -> Result<(), u32> {
    if w.exists(file) {
        w.replace_file(file, tmp, REPLACEFILE_IGNORE_MERGE_ERRORS)
    } else {
        // A partial failure may have taken the original's name away; `.bak` holds it, and the move republishes.
        w.move_file_ex(tmp, file, MOVEFILE_REPLACE_EXISTING_WRITE_THROUGH)
    }
}

/// Publishes `tmp` over `file`: `ReplaceFileW` for an existing file, `MoveFileExW` for a missing one. A documented
/// partial failure is retried exactly once; any other failure, or a second one, is returned as its error code.
/// Whatever the outcome, the original content remains reachable from `file` or `file.bak`.
pub fn replace(w: &dyn Win32, tmp: &Path, file: &Path) -> Result<(), u32> {
    match attempt(w, tmp, file) {
        Err(code) if is_partial_failure(code) => attempt(w, tmp, file),
        other => other,
    }
}
