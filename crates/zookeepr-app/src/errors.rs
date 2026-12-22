//! The app's own kept errors (`zookeepr_proto::errors`): every error-level event of `app.log` is counted into
//! `<state>/app-errors.json`, and a run that ended without closing is told at the next start. `zookeepr errors` and
//! the app's list read the file. IO only: what is kept is decided in the proto crate, what the list shows in
//! `vm::errors`. Nothing here opens a connection.

use std::fs::{File, OpenOptions, TryLockError};
use std::future::poll_fn;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::task::{Poll, Waker};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;
use zookeepr_proto::errors::{APP_FILE, ErrorsFile, Keeper, LOCK_FILE, Raw, Recorder, Run, SCHEMA, Scrub, add};
use zookeepr_proto::layout::Platform;
use zookeepr_proto::statefile::{Parsed, bak_path, parse};

use crate::vm::ui_state::{Source, Store, UiFs, UiStore};

/// This app's version.
const BUILD: &str = env!("CARGO_PKG_VERSION");
/// How long errors gather before the next write.
const PAUSE: Duration = Duration::from_secs(1);
/// How long the end of the process, or a panic, waits for a write under way.
const PATIENCE: Duration = Duration::from_millis(500);
/// The longest wait for another process's change, which takes milliseconds.
const LOCK_WAIT: Duration = Duration::from_secs(2);
const LOCK_POLL: Duration = Duration::from_millis(5);

/// `app-errors.json` in one state dir. The app and `zookeepr errors --clear` both change it, so each change is a read
/// and an atomic write under `errors.lock`.
#[derive(Clone)]
pub struct Files {
    dir: PathBuf,
    fs: fn() -> Box<dyn UiFs>,
}

impl Files {
    pub fn new(state: &Path, fs: fn() -> Box<dyn UiFs>) -> Files {
        Files {
            dir: state.to_owned(),
            fs,
        }
    }

    fn lock(&self) -> io::Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join(LOCK_FILE))?;
        let start = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(TryLockError::WouldBlock) if start.elapsed() < LOCK_WAIT => thread::sleep(LOCK_POLL),
                Err(TryLockError::WouldBlock) => return Err(io::ErrorKind::TimedOut.into()),
                Err(TryLockError::Error(err)) => return Err(err),
            }
        }
    }

    /// What the file holds; empty when it cannot be read or a newer build wrote it.
    pub fn read(&self) -> ErrorsFile {
        match (self.fs)().read(&self.dir.join(APP_FILE)) {
            Ok(Some(bytes)) => match parse(&bytes, &SCHEMA) {
                Parsed::Ok { value, .. } => value,
                Parsed::TooNew(_) | Parsed::Unusable(_) => ErrorsFile::default(),
            },
            _ => ErrorsFile::default(),
        }
    }

    /// Changes the file; one written by a newer build stays as it is.
    pub fn change<R>(&self, change: impl FnOnce(&mut ErrorsFile) -> R) -> Result<R, String> {
        let _lock = self.lock().map_err(|e| format!("{LOCK_FILE}: {e}"))?;
        let mut store: Store<ErrorsFile> =
            UiStore::new((self.fs)(), &self.dir, std::process::id()).sibling(Path::new(APP_FILE));
        let secs = now_ms() / 1000;
        let mut loaded = store.load(secs);
        if loaded.source == Source::Refused {
            return Err(loaded.problems.join("; "));
        }
        let result = change(&mut loaded.state);
        store.save(&loaded.state, secs).map_err(|e| e.to_string())?;
        Ok(result)
    }

    /// Empties the list, the copy of its last version with it.
    pub fn clear(&self) -> Result<(), String> {
        self.change(|file| file.errors.clear())?;
        match (self.fs)().remove(&bak_path(&self.dir.join(APP_FILE))) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}

/// "The app's errors changed", from the thread that wrote them to the UI thread.
#[derive(Clone, Default)]
pub struct Signal(Arc<Mutex<(bool, Option<Waker>)>>);

impl Signal {
    fn set(&self) {
        let waker = {
            let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            state.0 = true;
            state.1.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Resolves once it was set since the last time.
    pub async fn next(&self) {
        poll_fn(|cx| {
            let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if std::mem::take(&mut state.0) {
                return Poll::Ready(());
            }
            state.1 = Some(cx.waker().clone());
            Poll::Pending
        })
        .await
    }
}

/// This process's errors.
struct Service {
    files: Files,
    recorder: Recorder,
    changed: Signal,
    /// Notes the start of this run.
    begun: Mutex<Option<JoinHandle<()>>>,
}

static SERVICE: OnceLock<Service> = OnceLock::new();

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Starts keeping this process's errors in the state dir `state`; the layer goes onto its log. `config` is the config
/// dir, `fs` the filesystem the file is written with.
pub fn start(state: &Path, config: &Path, fs: fn() -> Box<dyn UiFs>) -> KeepLayer {
    let wsl = std::env::var("WSL_DISTRO_NAME").ok();
    let platform = Platform::detect(cfg!(windows), wsl.as_deref());
    let (name, home) = match platform {
        Platform::Windows => ("Windows", "USERPROFILE"),
        Platform::Wsl => ("WSL", "HOME"),
        Platform::Linux => ("Linux", "HOME"),
    };
    let home = std::env::var_os(home);
    let keeper = Keeper {
        scrub: Scrub::new(home.as_deref().map(Path::new), &[(state, "state"), (config, "config")]),
        build: BUILD.to_owned(),
        system: format!("{name} ({})", std::env::consts::ARCH),
    };
    let (files, changed) = (Files::new(state, fs), Signal::default());
    let (writes, told) = (files.clone(), changed.clone());
    let recorder = Recorder::new(PAUSE, move |errors| {
        let written = writes.change(|file| {
            for error in errors {
                add(&mut file.errors, error);
            }
        });
        match written {
            Ok(()) => told.set(),
            // Not an error itself: that one would be written next.
            Err(why) => tracing::warn!("cannot keep an error: {why}"),
        }
    });
    // One app per process.
    let _ = SERVICE.set(Service {
        files,
        recorder: recorder.clone(),
        changed,
        begun: Mutex::default(),
    });
    KeepLayer { keeper, recorder }
}

/// Notes that this run started, and tells how the last one ended when it neither closed nor said why. `session` names
/// the login or boot. Off the calling thread, which draws the first frame.
pub fn begin_run(session: String) {
    let Some(service) = SERVICE.get() else { return };
    let noted = thread::Builder::new().name("zk-run".to_owned()).spawn(move || {
        let now = Run {
            since_ms: now_ms(),
            build: BUILD.to_owned(),
            session,
        };
        match service.files.change(|file| file.begin(now)) {
            Ok(Some(_)) => tracing::error!(
                target: "panic",
                "zookeepr-app did not close normally the last time: it crashed or was ended"
            ),
            Ok(None) => {}
            Err(why) => tracing::warn!("cannot note the start of the app: {why}"),
        }
    });
    match noted {
        Ok(thread) => *service.begun.lock().unwrap_or_else(PoisonError::into_inner) = Some(thread),
        Err(e) => tracing::warn!("cannot note the start of the app: {e}"),
    }
}

/// The app closes: what waits is written, and this run ended well.
pub fn end_run() {
    let Some(service) = SERVICE.get() else { return };
    // An app that closes at once has not noted its start yet.
    let begun = service.begun.lock().unwrap_or_else(PoisonError::into_inner).take();
    if begun.is_some_and(|thread| thread.join().is_err()) {
        return;
    }
    service.recorder.flush(PATIENCE);
    if let Err(why) = service.files.change(|file| file.run = None) {
        tracing::warn!("cannot note the end of the app: {why}");
    }
}

/// Writes the errors not yet written: a thread panicked, which may end the process.
pub fn flush() {
    if let Some(service) = SERVICE.get() {
        service.recorder.flush(PATIENCE);
    }
}

/// What this process keeps its errors in, and the signal that they changed; `None` where nothing is kept (tests).
pub fn kept() -> Option<(Files, Signal)> {
    SERVICE
        .get()
        .map(|service| (service.files.clone(), service.changed.clone()))
}

/// Takes every error-level event into the kept errors.
pub struct KeepLayer {
    keeper: Keeper,
    recorder: Recorder,
}

impl<S: Subscriber> Layer<S> for KeepLayer {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let meta = event.metadata();
        if *meta.level() != Level::ERROR {
            return;
        }
        let mut fields = Fields(Raw::at(meta.target(), meta.file(), meta.line()));
        event.record(&mut fields);
        self.recorder.record(self.keeper.keep(&fields.0, now_ms()));
    }
}

/// Hands an event's fields to [`Raw`], which decides which are kept.
struct Fields(Raw);

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.field(field.name(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.field(field.name(), format!("{value:?}"));
    }
}
