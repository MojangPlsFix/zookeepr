//! A local branch that was not pulled for long: what was merged since looks new beside it (AC-FILES-76). Counted from the refs
//! that are here; nothing is fetched for it.

/// From this many commits on a branch is far behind the one it follows. Fewer are everyday: a hint that always stands there is
/// read by nobody.
pub const FAR: u32 = 10;

/// `400 behind origin/main`.
pub fn told(count: u32, of: &str) -> String {
    format!("{count} behind {of}")
}
