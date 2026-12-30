//! Whether an installed program is the harness of its name, where another one has that name too
//! ([`Spec::own_version`](super::harness::Spec::own_version)): by its npm package, else by what its `--version` prints, asked
//! once for each file. IO shell: the rule is the harness's.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use super::harness::{Harness, Spec};
use super::sys::Located;
use crate::exec::{self, ExecRequest};

/// Bound on its `--version`; the first one after an update may unpack the program.
const TIMEOUT: Duration = Duration::from_secs(20);

/// A file as it was when it was asked.
type File = (String, Option<(u64, SystemTime)>);

/// The answers so far: `None` while one is awaited.
#[derive(Debug, Default)]
struct Asked {
    known: Mutex<HashMap<File, Option<bool>>>,
    told: Condvar,
}

impl Asked {
    fn lock(&self) -> MutexGuard<'_, HashMap<File, Option<bool>>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Debug, Default)]
pub struct Own(Arc<Asked>);

fn stamp(file: &str) -> File {
    let meta = std::fs::metadata(file).ok();
    let seen = meta.and_then(|meta| Some((meta.len(), meta.modified().ok()?)));
    (file.to_owned(), seen)
}

/// Whether npm installed `file` as one of the packages of `spec`.
fn packaged(spec: &Spec, file: &str) -> bool {
    let real = std::fs::canonicalize(file).unwrap_or_else(|_| Path::new(file).to_path_buf());
    let real = real.to_string_lossy().replace('\\', "/");
    let mut packages = spec.packages.iter();
    packages.any(|package| real.contains(&format!("node_modules/{package}/")))
}

impl Own {
    /// Whether `located` is `harness` itself. Waits at most `patience` for its answer; one that comes later is there the next
    /// time. Until then it is taken for it, as is one that fails: the other program answers at once, the harness may take
    /// seconds.
    pub fn is(&self, harness: Harness, located: &Located, patience: Duration) -> bool {
        let spec = harness.spec();
        let Some(own_version) = spec.own_version else {
            return true;
        };
        if packaged(spec, located.file()) {
            return true;
        }
        let file = stamp(located.file());
        let deadline = Instant::now() + patience;
        let mut known = self.0.lock();
        if !known.contains_key(&file) {
            known.insert(file.clone(), None);
            let (asked, file) = (Arc::clone(&self.0), file.clone());
            let req = ExecRequest::new(located.direct(&["--version"]))
                .env("PATH", located.path())
                .timeout(TIMEOUT);
            let ask = move || {
                let own =
                    exec::run_first(req).map_or(true, |out| out.code != Some(0) || own_version(&out.stdout).is_some());
                asked.lock().insert(file, Some(own));
                asked.told.notify_all();
            };
            let spawned = std::thread::Builder::new().name("zk-own-version".to_owned()).spawn(ask);
            if let Err(err) = spawned {
                tracing::warn!(%err, "cannot ask a program who it is");
                return true;
            }
        }
        loop {
            if let Some(Some(own)) = known.get(&file) {
                return *own;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            known = self
                .0
                .told
                .wait_timeout(known, left)
                .map_or_else(|err| err.into_inner().0, |(known, _)| known);
        }
    }
}
