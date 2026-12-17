//! Credential file stat and the per-process fingerprint key (M4.Q6). IO shell: the rules live in `creds.rs`.

use super::creds::{Fingerprinter, Signature};
use std::path::Path;
use std::time::UNIX_EPOCH;

/// Length and mtime of the file at `path`; `None` when it cannot be stat'ed (absent or unreadable).
#[must_use]
pub fn signature_of(path: &Path) -> Option<Signature> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime_ms = match meta.modified().ok()?.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_millis()).ok()?,
        Err(e) => -i64::try_from(e.duration().as_millis()).ok()?,
    };
    Some(Signature {
        len: meta.len(),
        mtime_ms,
    })
}

/// A [`Fingerprinter`] under a fresh random key; `None` when the OS gives no randomness.
#[must_use]
pub fn fingerprinter() -> Option<Fingerprinter> {
    let mut key = [0_u8; 32];
    getrandom::fill(&mut key).ok()?;
    Some(Fingerprinter::new(key))
}
