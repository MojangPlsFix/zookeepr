//! Whether any core can still reach the holder: its record and socket in the run dir, which it watches. A holder
//! that lost either while no controller is connected ([`rules::unreachable_ends`]) ends its programs and exits; its
//! run dir or the instance home was removed, or a core forgot it, so nothing could ever take it over again.

use std::io;
use std::path::Path;
use std::sync::MutexGuard;

use super::{Holder, State, platform, rules};

impl Holder {
    /// Whether a core can still find and reach this holder: its record and its socket are there.
    fn reachable(&self) -> bool {
        [&self.record, &self.socket]
            .iter()
            .all(|path| !matches!(std::fs::symlink_metadata(path), Err(err) if err.kind() == io::ErrorKind::NotFound))
    }

    /// Ends every program and exits once no core can reach this holder any more.
    pub(super) fn end_if_unreachable(&self, st: MutexGuard<'_, State>) {
        if rules::unreachable_ends(self.reachable(), st.ctl.is_some()) {
            eprintln!(
                "zookeepr core holder: its record or socket is gone and no core is connected; ending {} terminals",
                st.terms.len()
            );
            self.stop(st, None);
        }
    }

    /// Checks the reachability whenever a name leaves the run dir (or the dir itself goes).
    pub(super) fn watch_reach(&self, run: &Path) {
        let watch = match platform::sys_watch_dir(run) {
            Ok(watch) => watch,
            Err(err) => {
                eprintln!("zookeepr core holder: cannot watch {}: {err}", run.display());
                return;
            }
        };
        self.end_if_unreachable(self.lock());
        loop {
            let waited = watch.wait();
            self.end_if_unreachable(self.lock());
            if let Err(err) = waited {
                eprintln!("zookeepr core holder: watching {}: {err}", run.display());
                return;
            }
        }
    }
}
