//! Whether any core can still reach the holder: its record and socket in the run dir, which it watches between
//! controllers. A holder
//! that lost either while no controller is connected ([`rules::unreachable_ends`]) ends its programs and exits; its
//! run dir or the instance home was removed, or a core forgot it, so nothing could ever take it over again.

use std::io;
use std::path::Path;
use std::sync::{Arc, MutexGuard, PoisonError};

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

    /// While no controller is connected, checks the reachability whenever a name leaves the run dir (or the dir itself
    /// goes). A connected one runs the holder whatever happens there, so nothing is watched then.
    pub(super) fn watch_reach(&self, run: &Path) {
        loop {
            drop(self.wait_while(|st| st.ctl.is_some()));
            let watch = match platform::sys_watch_dir(run) {
                Ok(watch) => Arc::new(watch),
                Err(err) => {
                    eprintln!("zookeepr core holder: cannot watch {}: {err}", run.display());
                    // The next controller that leaves has it tried again.
                    drop(self.wait_while(|st| st.ctl.is_none()));
                    continue;
                }
            };
            // [`Holder::claim`] ends the wait.
            self.lock().watch = Some(Arc::clone(&watch));
            loop {
                self.end_if_unreachable(self.lock());
                let mut st = self.lock();
                if st.ctl.is_some() {
                    st.watch = None;
                    break;
                }
                drop(st);
                if let Err(err) = watch.wait() {
                    eprintln!("zookeepr core holder: watching {}: {err}", run.display());
                    return;
                }
            }
        }
    }

    fn wait_while(&self, on: impl Fn(&State) -> bool) -> MutexGuard<'_, State> {
        self.changed
            .wait_while(self.lock(), |st| on(st))
            .unwrap_or_else(PoisonError::into_inner)
    }
}
