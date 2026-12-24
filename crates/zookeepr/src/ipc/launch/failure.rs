//! What a core that could not start leaves behind for the launcher that waits for it: its last line in `core.log`, where
//! its stderr goes.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// How the line starts with which `core serve` says why it ends at its start.
const ENDS: &str = "zookeepr core serve: ";
/// The most of the log that is read for it.
const MAX: u64 = 64 << 10;

/// `core serve` cannot start and ends.
pub(crate) fn tell(why: impl std::fmt::Display) {
    eprintln!("{ENDS}{why}");
}

/// The reason in `text`, what the log gained since the start; a line that is still being written is none yet.
fn reason(text: &str) -> Option<String> {
    let (whole, _) = text.rsplit_once('\n')?;
    whole
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix(ENDS))
        .map(str::to_owned)
}

/// Why the core that was started when `log` was `from` long has ended; `None` while it did not say.
pub(crate) fn told(log: &Path, from: u64) -> Option<String> {
    let mut file = File::open(log).ok()?;
    let len = file.metadata().ok()?.len();
    // A shorter one was rotated: all of it is new.
    let from = if len < from { 0 } else { from }.max(len.saturating_sub(MAX));
    if from == len {
        return None;
    }
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX).read_to_end(&mut bytes).ok()?;
    reason(&String::from_utf8_lossy(&bytes))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    /// AC-SSH-80
    #[test]
    fn the_reason_is_what_this_start_wrote() {
        let log = std::env::temp_dir().join(format!("zk-failure-{}", std::process::id()));
        let old = "zookeepr core serve: an older reason\n";
        fs::write(&log, old).unwrap();
        let from = old.len() as u64;
        let after = |text: &str| {
            fs::write(&log, format!("{old}{text}")).unwrap();
            told(&log, from)
        };
        assert_eq!(after(""), None);
        assert_eq!(after("{\"level\":\"ERROR\"}\nsome library: hm\n"), None);
        assert_eq!(after("zookeepr core serve: State: No sp"), None, "still being written");
        assert_eq!(
            after("zookeepr core serve: State: No space left\n{}\n").as_deref(),
            Some("State: No space left")
        );
        let long = format!("{}\nzookeepr core serve: last\n", "x".repeat(200 << 10));
        assert_eq!(after(&long).as_deref(), Some("last"));
        // Rotated since: shorter than it was.
        fs::write(&log, "zookeepr core serve: new\n").unwrap();
        assert_eq!(told(&log, from + 100).as_deref(), Some("new"));
        fs::remove_file(&log).unwrap();
        assert_eq!(told(&log, 0), None);
    }
}
