//! The Windows retry of D53's publishing rename, shared by the core's store and the app's (`ui.json`, `envs/`).
//! Pure: the caller passes the rename and the pause.
//!
//! Windows publishes with `std::fs::rename`, a superseding rename (POSIX semantics when the target is open), so
//! the name always resolves to the old or the new file. `ReplaceFileW` is not used: while it replaces, a reader
//! opening the name gets `ERROR_FILE_NOT_FOUND` or `ERROR_SHARING_VIOLATION`. The rename itself fails while
//! another process holds the temp file or the target without `FILE_SHARE_DELETE`, typically an antivirus scan of
//! the file just written; that clears within milliseconds, so the rename is retried briefly.

use std::io;
use std::time::Duration;

/// `ERROR_ACCESS_DENIED`: the target is open without `FILE_SHARE_DELETE`.
pub const ERROR_ACCESS_DENIED: i32 = 5;
/// `ERROR_SHARING_VIOLATION`: the temp file is open without `FILE_SHARE_DELETE`.
pub const ERROR_SHARING_VIOLATION: i32 = 32;
/// Renames attempted before the error is returned.
pub const RENAME_ATTEMPTS: u32 = 40;
/// The pause between two attempts (at most 195 ms in all).
pub const RENAME_PAUSE: Duration = Duration::from_millis(5);

/// True for the Windows errors of a rename blocked by another process's open handle.
pub fn is_transient(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION))
}

/// Runs `rename` until it succeeds, fails with a non-transient error, or [`RENAME_ATTEMPTS`] attempts failed;
/// `pause` is called with [`RENAME_PAUSE`] between attempts. Windows only: the codes mean other things elsewhere.
pub fn rename_retrying(mut rename: impl FnMut() -> io::Result<()>, mut pause: impl FnMut(Duration)) -> io::Result<()> {
    let mut attempt = 1;
    loop {
        match rename() {
            Err(e) if is_transient(&e) && attempt < RENAME_ATTEMPTS => {
                pause(RENAME_PAUSE);
                attempt += 1;
            }
            other => return other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(results: &[i32]) -> (io::Result<()>, usize, usize) {
        let mut results = results.iter();
        let (mut calls, mut pauses) = (0, 0);
        let r = rename_retrying(
            || {
                calls += 1;
                results
                    .next()
                    .map_or(Ok(()), |&code| Err(io::Error::from_raw_os_error(code)))
            },
            |d| {
                assert_eq!(d, RENAME_PAUSE);
                pauses += 1;
            },
        );
        (r, calls, pauses)
    }

    #[test]
    fn transient_errors_are_retried_until_the_rename_succeeds() {
        let (r, calls, pauses) = run(&[ERROR_SHARING_VIOLATION, ERROR_ACCESS_DENIED]);
        assert!(r.is_ok());
        assert_eq!((calls, pauses), (3, 2));
        let (r, calls, pauses) = run(&[]);
        assert!(r.is_ok());
        assert_eq!((calls, pauses), (1, 0));
    }

    #[test]
    fn other_errors_and_the_last_attempt_are_returned() {
        let (r, calls, pauses) = run(&[3]);
        assert_eq!(r.map_err(|e| e.raw_os_error()), Err(Some(3)));
        assert_eq!((calls, pauses), (1, 0));
        let n = RENAME_ATTEMPTS as usize;
        let (r, calls, pauses) = run(&vec![ERROR_ACCESS_DENIED; n]);
        assert_eq!(r.map_err(|e| e.raw_os_error()), Err(Some(ERROR_ACCESS_DENIED)));
        assert_eq!((calls, pauses), (n, n - 1));
    }
}
