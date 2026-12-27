//! The errors this environment keeps (`zookeepr_proto::errors`): every error-level event of the daemon's log is
//! counted into `<state>/errors.json` ([`KeepLayer`], [`Files`]), which `zookeepr errors` and the app read. What is
//! kept, and what never is, is decided in the proto crate; [`log_lines`] finds the log around an entry. What fails
//! while the computer or the login ends is only in the log.

mod files;
pub mod log_lines;
mod old_losses;

use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::errors::{
    CORE_FILE, ErrorsChanged, ErrorsCleared, ErrorsList, Keeper, KeptError, Raw, Recorder, Scrub, add,
};
use zookeepr_proto::layout::{Layout, Platform};
use zookeepr_proto::msg::EventBody;

pub use files::Files;

use crate::core::dispatch::ErrorsOp;
use crate::ipc::hub::Hub;

/// How long errors gather before the next write.
const PAUSE: Duration = Duration::from_secs(1);
/// How long the end of the process, or a panic, waits for a write under way.
const PATIENCE: Duration = Duration::from_millis(500);

/// This process's errors.
struct Service {
    files: Files,
    keeper: Keeper,
    recorder: Recorder,
}

static SERVICE: OnceLock<Service> = OnceLock::new();
/// Tells the app that the kept errors changed, once the server runs.
static CHANGED: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// What texts of the instance at `layout` are cleaned of.
pub fn scrub(layout: &Layout) -> Scrub {
    let key = if layout.platform == Platform::Windows {
        "USERPROFILE"
    } else {
        "HOME"
    };
    let home = std::env::var_os(key);
    Scrub::new(
        home.as_deref().map(Path::new),
        &[
            (&layout.state, "state"),
            (&layout.config, "config"),
            (&layout.run, "run"),
            (&layout.core, "core"),
            (&layout.data, "data"),
        ],
    )
}

/// The system an error is kept with.
fn system(platform: Platform) -> String {
    let name = match platform {
        Platform::Linux => "Linux",
        Platform::Wsl => "WSL",
        Platform::Windows => "Windows",
    };
    format!("{name} ({})", std::env::consts::ARCH)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Starts keeping the errors of the daemon at `layout`; the layer goes onto its log.
pub fn start(layout: &Layout) -> KeepLayer {
    let files = Files::new(&layout.state);
    let writes = files.clone();
    let recorder = Recorder::new(PAUSE, move |errors| {
        if crate::ipc::ending::ending() {
            tracing::info!(
                errors = errors.len(),
                "the computer or the login ends: what fails now is no error to keep"
            );
            return;
        }
        let written = writes.change(CORE_FILE, |file| {
            for error in errors {
                add(&mut file.errors, error);
            }
        });
        match written {
            Ok(()) => {
                if let Some(changed) = CHANGED.get() {
                    changed();
                }
            }
            // Not an error itself: that one would be written next.
            Err(why) => tracing::warn!("cannot keep an error: {why}"),
        }
    });
    let keeper = Keeper {
        scrub: scrub(layout),
        build: crate::ipc::launch::own_build().to_owned(),
        system: system(layout.platform),
    };
    let layer = KeepLayer {
        keeper: keeper.clone(),
        recorder: recorder.clone(),
    };
    // One daemon per process.
    let _ = SERVICE.set(Service {
        files,
        keeper,
        recorder,
    });
    layer
}

/// Tells `hub`'s apps about changes from now on.
pub(crate) fn tell(hub: std::sync::Arc<Hub>) {
    let _ = CHANGED.set(Box::new(move || {
        hub.to_apps_but(None, &EventBody::Errors(ErrorsChanged::default()));
    }));
}

/// `raw`, logged at `at_ms`, as it is kept if it turns out to be an error ([`keep`]); `None` in a process that keeps none.
/// Its lines in the log are found by that time, however long it took to get here.
pub(crate) fn prepare(raw: &Raw, at_ms: u64) -> Option<KeptError> {
    Some(SERVICE.get()?.keeper.keep(raw, at_ms))
}

/// Keeps `error`, which turned out to be one after it was logged.
pub(crate) fn keep(error: KeptError) {
    if let Some(service) = SERVICE.get() {
        service.recorder.record(error);
    }
}

/// Forgets the lost PTY holders an older build kept as errors, where its log says that they were none.
pub(crate) fn forget_shutdowns(layout: &Layout) {
    let Some(service) = SERVICE.get() else { return };
    if !service
        .files
        .read(CORE_FILE)
        .is_ok_and(|file| file.errors.iter().any(old_losses::is_loss))
    {
        return;
    }
    let read = |name| {
        let bytes = std::fs::read(layout.state.join(name)).unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let log = read(crate::log::ROTATED_FILE) + &read(crate::log::LOG_FILE);
    let forgotten = service.files.change(CORE_FILE, |file| {
        let explained = |error: &KeptError| old_losses::is_loss(error) && old_losses::explained(&log, error);
        file.errors.retain(|error| !explained(error));
    });
    if let Err(why) = forgotten {
        tracing::warn!("cannot forget the errors that were a shutdown: {why}");
    }
}

/// Writes the errors not yet written: the process ends, or a thread of it panicked.
pub fn flush() {
    if let Some(service) = SERVICE.get() {
        service.recorder.flush(PATIENCE);
    }
}

/// Performs a decoded `errors.*` request.
pub(crate) fn perform(op: ErrorsOp, hub: &Hub) -> Result<Value, ErrorBody> {
    let internal = |why: String| ErrorBody::new(ErrorCode::Internal, why);
    let Some(service) = SERVICE.get() else {
        return Err(internal("this core keeps no errors".to_owned()));
    };
    let answer = |value: Result<Value, serde_json::Error>| value.map_err(|err| internal(err.to_string()));
    match op {
        ErrorsOp::List => {
            let errors = service.files.read(CORE_FILE).map_err(internal)?.errors;
            answer(serde_json::to_value(ErrorsList { errors }))
        }
        ErrorsOp::Clear => {
            // What happened before the request goes too.
            service.recorder.flush(PATIENCE);
            let cleared = service.files.clear().map_err(internal)?;
            hub.to_apps_but(None, &EventBody::Errors(ErrorsChanged { cleared: true }));
            answer(serde_json::to_value(ErrorsCleared { cleared }))
        }
        ErrorsOp::App(list) => {
            service.files.keep_app(list).map_err(internal)?;
            Ok(json!({}))
        }
    }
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
