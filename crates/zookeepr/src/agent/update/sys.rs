//! The IO of harness versions and updates: reading `--version`, resolving an install, asking a publisher at most daily
//! (`agent-versions.json`) and running an updater. The rules are the modules beside it.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use zookeepr_proto::update::Manual;

use super::gate::Gate;
use super::install::{self, Facts};
use super::store::{RETRY_MS, SCHEMA, VersionsFile};
use super::tail::{Tail, is_secret_name};
use super::version::{self, Release};
use super::{End, answer};
use crate::agent::harness::{Harness, Published, Setup, Updates};
use crate::agent::hooks::Roots;
use crate::agent::sys::Located;
use crate::exec::cap::Capped;
use crate::exec::tree::{self, Output, Pipe, Tree};
use crate::ipc::platform;
use crate::pty;
use crate::store::{self, Writer, to_bytes};
use crate::term::spawn::Os;
use crate::usage::http::{Endpoint, Request, Transport};

/// Bound on `<harness> --version`.
const VERSION_TIMEOUT: Duration = Duration::from_secs(10);
/// Bound on an updater: a download of some hundred MB on a slow line, or npm's install.
pub const UPDATE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// How long the daemon's end waits for a stopped updater's processes to go.
const STOP_GRACE: Duration = Duration::from_secs(3);
/// Bytes of `--version` output read.
const VERSION_OUTPUT: usize = 4096;
/// The shortest variable value hidden from an updater's output: a shorter one (`1`, `true`) would hide plain words.
const SECRET_MIN: usize = 8;

/// `test-hooks`: the updater's time in ms.
#[cfg(feature = "test-hooks")]
const TIMEOUT_HOOK: &str = "ZOOKEEPR_TEST_UPDATE_TIMEOUT_MS";

/// The updater's time.
pub fn update_timeout() -> Duration {
    #[cfg(feature = "test-hooks")]
    if let Some(ms) = std::env::var(TIMEOUT_HOOK).ok().and_then(|ms| ms.parse().ok()) {
        return Duration::from_millis(ms);
    }
    UPDATE_TIMEOUT
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a harness runs with outside a terminal.
pub struct Place {
    /// The environment an agent launch starts from, without a terminal's variables.
    pub env: Vec<(OsString, OsString)>,
    pub home: PathBuf,
    /// Windows: the user's own folders.
    pub own: Vec<PathBuf>,
}

impl Place {
    pub fn new(env: Vec<(OsString, OsString)>, home: PathBuf, instance: Option<PathBuf>) -> Place {
        let own = ["USERPROFILE", "LOCALAPPDATA", "APPDATA"]
            .iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .chain(instance)
            .filter_map(|dir| std::fs::canonicalize(dir).ok())
            .collect();
        Place { env, home, own }
    }

    /// The environment with `path` as its `PATH`.
    fn on_path(&self, path: &str) -> Vec<(OsString, OsString)> {
        crate::term::spawn::with_login_path(Os::HOST, self.env.iter().cloned(), Some(path.as_ref()))
    }

    /// The values of its variables that are named like secrets.
    fn secrets(&self) -> Vec<String> {
        self.env
            .iter()
            .filter(|(name, _)| name.to_str().is_some_and(is_secret_name))
            .filter_map(|(_, value)| value.to_str())
            .filter(|value| value.len() >= SECRET_MIN)
            .map(str::to_owned)
            .collect()
    }
}

/// An installed harness as it is now.
#[derive(Clone)]
pub struct Found {
    pub harness: Harness,
    /// It is being updated: the rest is as it was before.
    pub updating: bool,
    pub version: Option<Release>,
    /// Why zookeepr does not update it.
    pub manual: Option<Manual>,
    pub updates: Option<&'static Updates>,
    /// Where its newest version is published.
    pub published: Option<Published>,
    located: Located,
}

/// Looks at `located`: its version, its owner and its channel.
fn look(harness: Harness, located: Located, roots: Option<&Roots>, place: &Place, stop: &AtomicBool) -> Found {
    let version = version_of(&located, place, stop);
    let resolved = std::fs::canonicalize(located.file()).unwrap_or_else(|_| PathBuf::from(located.file()));
    let own = platform::sys_is_own(&resolved, &place.own);
    let file = resolved.to_string_lossy();
    // Windows' canonical paths carry a verbatim prefix no user knows.
    let file = file.strip_prefix(r"\\?\").unwrap_or(&file);
    let updates = harness.spec().updates.as_ref();
    let published = updates.map(|updates| {
        let settings = updates
            .settings
            .zip(roots)
            .and_then(|(file, roots)| std::fs::read_to_string(file(roots)).ok());
        (updates.source)(&Setup {
            file,
            version: version.as_ref(),
            settings: settings.as_deref(),
        })
    });
    let manual = match updates {
        None => Some(Manual {
            reason: format!("zookeepr knows no updater of {}", harness.name()),
            command: None,
        }),
        Some(_) => install::managed(&Facts {
            file,
            windows: Os::HOST == Os::Windows,
            own,
            exists: &|program| pty::executable(Path::new(program)),
        }),
    };
    Found {
        harness,
        updating: false,
        version,
        manual,
        updates,
        published,
        located,
    }
}

/// The version `located` says it is.
pub fn version_of(located: &Located, place: &Place, stop: &AtomicBool) -> Option<Release> {
    let text = Arc::new(Mutex::new(Capped::new(VERSION_OUTPUT)));
    let sink = Arc::clone(&text);
    let output: Output = Arc::new(move |pipe, chunk| {
        if pipe == Pipe::Out {
            lock(&sink).push(chunk);
        }
    });
    let run = Tree {
        argv: &located.direct(&["--version"]),
        env: &place.on_path(located.path()),
        cwd: &place.home,
        timeout: VERSION_TIMEOUT,
        stop,
    };
    let end = tree::run(&run, &output);
    let version = version::find(&lock(&text).text());
    if version.is_none() {
        tracing::warn!(program = located.file(), ?end, "no version read from --version");
    }
    version
}

/// Runs the updater of `found`; how it ended, and its last lines.
pub fn run_updater(found: &Found, updates: &Updates, place: &Place, stop: &AtomicBool) -> (End, Vec<String>) {
    let tail = Arc::new(Mutex::new(Tail::default()));
    let sink = Arc::clone(&tail);
    let output: Output = Arc::new(move |pipe, chunk| lock(&sink).push(pipe, chunk));
    let run = Tree {
        argv: &found.located.launched(updates.argv),
        env: &place.env,
        cwd: &place.home,
        timeout: update_timeout(),
        stop,
    };
    let end = match tree::run(&run, &output) {
        Ok(tree::End::Exited(code)) => End::Exited(code),
        Ok(tree::End::TimedOut) => End::TimedOut,
        Ok(tree::End::Stopped) => End::Stopped,
        Err(err) => {
            tracing::warn!(harness = found.harness.key(), %err, "cannot run an updater");
            End::Broken
        }
    };
    let lines = lock(&tail).lines(&place.home.to_string_lossy(), &place.secrets());
    (end, lines)
}

/// The publishers' answers and how they are asked and kept.
#[derive(Default)]
struct Answers {
    file: VersionsFile,
    /// `agent-versions.json`; `None` keeps them in memory (a newer build wrote the file, or a server without one).
    writer: Option<Arc<Writer>>,
    /// `None`: this instance makes no outbound call.
    transport: Option<Arc<dyn Transport>>,
}

/// Versions and updates of one environment's harnesses.
#[derive(Default)]
pub struct Service {
    pub gate: Arc<Gate>,
    pub stop: AtomicBool,
    /// What the last look at each harness found.
    seen: Mutex<HashMap<Harness, Found>>,
    answers: Mutex<Answers>,
    /// Held through a round of requests, so two callers never ask twice.
    asking: Mutex<()>,
    /// When the next look in the background is due.
    look_ms: AtomicU64,
}

impl Service {
    /// Starts with the answers kept in `path`; `transport` is what asks for new ones, if this instance may.
    pub fn attach(&self, env: &store::Env, path: &Path, transport: Option<Arc<dyn Transport>>) {
        let mut answers = lock(&self.answers);
        answers.transport = transport;
        match store::load::<VersionsFile>(env, path, &SCHEMA) {
            Ok(loaded) => {
                answers.file = loaded.value.unwrap_or_default();
                answers.writer = Some(Writer::new(env.clone(), path));
            }
            Err(err) => tracing::warn!(%err, "starting without the last version answers; the file stays as it is"),
        }
    }

    /// Looks at `harness` where `locate` finds it. While it is being updated nothing of it runs, since its files are
    /// being replaced: it is then as the last look found it.
    pub fn look(
        &self,
        harness: Harness,
        locate: impl FnOnce() -> Option<Located>,
        roots: Option<&Roots>,
        place: &Place,
    ) -> Option<Found> {
        let Some(_looking) = self.gate.look(harness) else {
            let before = lock(&self.seen).get(&harness).cloned()?;
            return Some(Found {
                updating: true,
                ..before
            });
        };
        let found = look(harness, locate()?, roots, place, &self.stop);
        lock(&self.seen).insert(harness, found.clone());
        Some(found)
    }

    /// Whether this instance may ask at all.
    pub fn online(&self) -> bool {
        lock(&self.answers).transport.is_some()
    }

    /// The last answer for `found`, and when it came.
    pub fn latest(&self, found: &Found) -> Option<(Release, u64)> {
        let published = found.published.as_ref()?;
        lock(&self.answers).file.latest(found.harness.key(), published)
    }

    /// Asks the publishers of `found` whose answer is due at `now_ms`, all at once; a failure keeps the last answer.
    pub fn ask(&self, found: &[Found], now_ms: u64) {
        let _round = lock(&self.asking);
        let (transport, due) = {
            let answers = lock(&self.answers);
            let Some(transport) = answers.transport.clone() else {
                return;
            };
            let due: Vec<(Harness, Published)> = found
                .iter()
                .filter_map(|found| Some((found.harness, found.published?)))
                .filter(|(harness, published)| answers.file.next_ms(harness.key(), published, now_ms) <= now_ms)
                .collect();
            (transport, due)
        };
        if due.is_empty() {
            return;
        }
        let replies: Vec<Option<Release>> = std::thread::scope(|scope| {
            let asked: Vec<_> = due
                .iter()
                .map(|(harness, published)| {
                    let transport = &transport;
                    scope.spawn(move || request(transport.as_ref(), *harness, published))
                })
                .collect();
            asked.into_iter().map(|one| one.join().unwrap_or_default()).collect()
        });
        let mut answers = lock(&self.answers);
        for ((harness, published), reply) in due.iter().zip(&replies) {
            answers.file.record(harness.key(), published, reply.as_ref(), now_ms);
        }
        let Some(writer) = &answers.writer else { return };
        let saved = to_bytes(&answers.file)
            .map_err(|err| err.to_string())
            .and_then(|bytes| writer.commit(&bytes).map_err(|err| err.to_string()));
        if let Err(err) = saved {
            tracing::warn!(%err, "cannot save the version answers");
        }
    }

    /// Whether a look in the background is due at `now_ms`; the next one is then an hour away, or when
    /// [`Service::looked`] says.
    pub fn take_look(&self, now_ms: u64) -> bool {
        let due = self.look_ms.load(Ordering::Acquire);
        now_ms >= due
            && self
                .look_ms
                .compare_exchange(
                    due,
                    now_ms.saturating_add(RETRY_MS),
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_ok()
    }

    /// A look at `found` is done: the next is due with the first answer that runs out.
    pub fn looked(&self, found: &[Found], now_ms: u64) {
        let answers = lock(&self.answers);
        let next = found
            .iter()
            .filter_map(|found| {
                Some(
                    answers
                        .file
                        .next_ms(found.harness.key(), found.published.as_ref()?, now_ms),
                )
            })
            .min();
        if let Some(next) = next {
            self.look_ms
                .store(next.max(now_ms.saturating_add(RETRY_MS)), Ordering::Release);
        }
    }

    /// The daemon's end: a running updater is stopped with all it started, and none begins.
    pub fn close(&self) {
        self.stop.store(true, Ordering::Release);
        self.gate.close(STOP_GRACE);
    }
}

/// Asks `published` once.
fn request(transport: &dyn Transport, harness: Harness, published: &Published) -> Option<Release> {
    let reply = transport.get(&Request::new(Endpoint::Published(published.url)));
    let release = match &reply {
        Ok(reply) if reply.is_success() => answer(published, &reply.body),
        _ => None,
    };
    if release.is_none() {
        let status = reply.map(|reply| reply.status);
        tracing::info!(harness = harness.key(), ?status, "no version from the publisher");
    }
    release
}

#[cfg(test)]
#[path = "sys_tests.rs"]
mod tests;
