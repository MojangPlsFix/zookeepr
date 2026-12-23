//! App logging (M1.D2, D52, AC-PERSIST-19): `tracing` records to `<state>/app.log`, rotated once at 5 MiB into
//! `app.log.1`, filtered by `ZOOKEEPR_LOG` over `[log] level` ([`set_level`], AC-CONFIG-05), with a panic hook. Each
//! `core connect` stderr line lands here as `bridge[<env>] <line>` ([`bridge_line`], PLAN §WSL "Bridge").
//!
//! The record format, rotation and filter are the daemon's `core.log` ones (`zookeepr::log`), restated here because
//! the app never depends on the `zookeepr` crate (D14): plain text, RFC 3339 UTC timestamp, level, thread name,
//! target. Every record is one unbuffered append, so a reader sees it as soon as it is logged. The rotation
//! decision ([`plan_write`]), the filter parse ([`parse_filter`]) and the bridge line ([`bridge_line`]) are pure.

use std::any::Any;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use tracing::Subscriber;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::filter::Targets;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::{Registry, reload};

use crate::errors::KeepLayer;

/// The app log file inside the app state dir.
pub const LOG_FILE: &str = "app.log";
/// The single rotated generation.
pub const ROTATED_FILE: &str = "app.log.1";
/// `app.log` never grows past this many bytes (5 MiB, as `core.log`).
pub const MAX_BYTES: u64 = 5 * 1024 * 1024;
/// The filter variable: a level (`debug`) or `tracing` target directives (`info,bridge=warn`).
pub const FILTER_VAR: &str = "ZOOKEEPR_LOG";
/// Level of `app.log` until `config.toml` was read.
pub const DEFAULT: LevelFilter = LevelFilter::INFO;
/// The target of forwarded bridge stderr lines.
pub const BRIDGE_TARGET: &str = "bridge";

/// What to do with one record of `incoming` bytes when the file already holds `current` bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WritePlan {
    /// Move the current file to the rotated name and start a new one first.
    pub rotate: bool,
    /// How many bytes of the record to write (a record longer than the cap is cut, so the cap always holds).
    pub take: usize,
}

/// The rotation decision: rotate when the file plus the record would exceed `max`. The record is cut to `max`
/// first, so an empty file never rotates.
pub fn plan_write(current: u64, incoming: usize, max: u64) -> WritePlan {
    let take = usize::try_from(max).map_or(incoming, |cap| incoming.min(cap));
    let after = current.saturating_add(u64::try_from(take).unwrap_or(u64::MAX));
    WritePlan {
        rotate: after > max,
        take,
    }
}

/// Parses `ZOOKEEPR_LOG`. Unset or empty gives `default`; an invalid value gives `default` plus the rejected value,
/// which [`init`] logs once the subscriber is up.
pub fn parse_filter(spec: Option<&str>, default: LevelFilter) -> (Targets, Option<String>) {
    let fallback = Targets::new().with_default(default);
    match spec.map(str::trim).filter(|s| !s.is_empty()) {
        None => (fallback, None),
        Some(s) => match s.parse::<Targets>() {
            Ok(targets) => (targets, None),
            Err(_) => (fallback, Some(s.to_owned())),
        },
    }
}

/// One `core connect` stderr line of environment `env` as logged: `bridge[<env>] <line>`, without the line end
/// (`\n` or `\r\n`). `None` for a blank line.
pub fn bridge_line(env: &str, line: &str) -> Option<String> {
    let line = line.trim_end();
    (!line.is_empty()).then(|| format!("{BRIDGE_TARGET}[{env}] {line}"))
}

/// An append-only log file that keeps one rotated generation.
#[derive(Debug)]
pub struct RotatingFile {
    path: PathBuf,
    rotated: PathBuf,
    max: u64,
    file: Mutex<File>,
}

impl RotatingFile {
    /// Opens (creating) `<dir>/app.log`, rotating at [`MAX_BYTES`].
    pub fn open(dir: &Path) -> io::Result<Self> {
        Self::with_max(dir, MAX_BYTES)
    }

    /// Opens `<dir>/app.log` with a custom cap.
    pub fn with_max(dir: &Path, max: u64) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(LOG_FILE);
        let file = open_append(&path)?;
        Ok(Self {
            rotated: dir.join(ROTATED_FILE),
            path,
            max,
            file: Mutex::new(file),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends one record, rotating first when [`plan_write`] says so. The size is read from the file on every
    /// write, so bytes another process appended (a second launch activating this one) count too.
    pub fn append(&self, record: &[u8]) -> io::Result<()> {
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        let plan = plan_write(file.metadata()?.len(), record.len(), self.max);
        if plan.rotate {
            fs::rename(&self.path, &self.rotated)?;
            *file = open_append(&self.path)?;
        }
        file.write_all(&record[..plan.take])
    }
}

fn open_append(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

/// One `tracing` record's writer over a shared [`RotatingFile`].
#[derive(Debug)]
pub struct RecordWriter<'a>(&'a RotatingFile);

impl Write for RecordWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.append(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for RotatingFile {
    type Writer = RecordWriter<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        RecordWriter(self)
    }
}

/// Changes the filter of a running [`subscriber`].
pub type Filter = reload::Handle<Targets, Registry>;

/// The subscriber: plain-text records (no ANSI) with timestamp, target and thread name, filtered by `filter`, which
/// the returned handle replaces.
pub fn subscriber<W>(writer: W, filter: Targets) -> (impl Subscriber + Send + Sync, Filter)
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    let fmt = tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_ansi(false)
        .with_thread_names(true);
    let (filter, handle) = reload::Layer::new(filter);
    (tracing_subscriber::registry().with(filter).with(fmt), handle)
}

/// A logging setup failure.
#[derive(Debug)]
pub enum LogError {
    Io(io::Error),
    /// A global subscriber was already installed in this process.
    AlreadySet,
}

impl std::fmt::Display for LogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "cannot open {LOG_FILE}: {e}"),
            Self::AlreadySet => f.write_str("logging is already initialised"),
        }
    }
}

impl std::error::Error for LogError {}

/// The filter of the subscriber [`init`] installed.
static FILTER: OnceLock<Filter> = OnceLock::new();

/// `[log] level` (`error` to `trace`) from now on; a valid `ZOOKEEPR_LOG` wins over it. Nothing without [`init`].
pub fn set_level(level: &str) {
    let (Some(filter), Ok(level)) = (FILTER.get(), level.parse()) else {
        return;
    };
    let (targets, _) = parse_filter(std::env::var(FILTER_VAR).ok().as_deref(), level);
    // It fails only once the subscriber is gone, and the global one stays.
    let _ = filter.reload(targets);
}

/// App logging: `<state_dir>/app.log` (rotated), `ZOOKEEPR_LOG` over an `info` default, panic hook.
/// Its errors go to `keep` too.
pub fn init(state_dir: &Path, keep: Option<KeepLayer>) -> Result<(), LogError> {
    let file = RotatingFile::open(state_dir).map_err(LogError::Io)?;
    let spec = std::env::var(FILTER_VAR).ok();
    let (filter, rejected) = parse_filter(spec.as_deref(), DEFAULT);
    let (subscriber, handle) = subscriber(file, filter);
    tracing::subscriber::set_global_default(subscriber.with(keep)).map_err(|_| LogError::AlreadySet)?;
    let _ = FILTER.set(handle);
    install_panic_hook();
    if let Some(value) = rejected {
        tracing::warn!("ignoring invalid {FILTER_VAR}={value:?}; using {DEFAULT} until [log] level is read");
    }
    Ok(())
}

/// Routes panics into the log with thread name, location and a backtrace, replacing the default stderr hook.
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current();
        let location = info
            .location()
            .map_or_else(|| "unknown".to_owned(), ToString::to_string);
        tracing::error!(
            target: "panic",
            thread = thread.name().unwrap_or("<unnamed>"),
            %location,
            backtrace = %std::backtrace::Backtrace::force_capture(),
            "panicked: {}",
            panic_message(info.payload()),
        );
        crate::errors::flush();
    }));
}

/// The text of a panic payload (`panic!` produces `&str` or `String`).
pub fn panic_message(payload: &(dyn Any + Send)) -> &str {
    if let Some(s) = payload.downcast_ref::<&str>() {
        s
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s
    } else {
        "<non-string panic payload>"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use tracing::Level;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "zk-applog-{tag}-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("temp dir");
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn len(path: &Path) -> u64 {
        fs::metadata(path).map(|m| m.len()).unwrap_or(0)
    }

    #[test]
    fn plan_write_table() {
        let p = |rotate, take| WritePlan { rotate, take };
        assert_eq!(plan_write(0, 10, 100), p(false, 10));
        assert_eq!(plan_write(90, 10, 100), p(false, 10), "exactly at the cap stays");
        assert_eq!(plan_write(91, 10, 100), p(true, 10), "one byte over rotates");
        assert_eq!(
            plan_write(0, 200, 100),
            p(false, 100),
            "an empty file never rotates; the record is cut"
        );
        assert_eq!(plan_write(50, 200, 100), p(true, 100));
        assert_eq!(plan_write(100, 0, 100), p(false, 0));
        assert_eq!(plan_write(u64::MAX, 1, 100), p(true, 1), "no overflow");
        assert_eq!(
            plan_write(u64::MAX - 1, 5, u64::MAX),
            p(false, 5),
            "saturates at the cap"
        );
    }

    #[test]
    fn rotation_keeps_one_generation_and_counts_foreign_bytes() {
        let dir = TempDir::new("gen");
        let file = RotatingFile::with_max(&dir.0, 100).expect("open");
        assert_eq!(file.path(), dir.0.join(LOG_FILE));
        file.append(&[b'a'; 40]).expect("a");
        file.append(&[b'b'; 40]).expect("b");
        file.append(&[b'c'; 40]).expect("c");
        assert_eq!(
            fs::read(dir.0.join(ROTATED_FILE)).expect("rotated"),
            [[b'a'; 40], [b'b'; 40]].concat()
        );
        assert_eq!(fs::read(dir.0.join(LOG_FILE)).expect("log"), vec![b'c'; 40]);

        // Another process appends to app.log: its bytes count towards the cap.
        let mut other = open_append(&dir.0.join(LOG_FILE)).expect("other");
        other.write_all(&[b'e'; 50]).expect("foreign");
        drop(other);
        file.append(&[b'd'; 20]).expect("d");
        assert_eq!(len(&dir.0.join(ROTATED_FILE)), 90, "the older generation was replaced");
        assert_eq!(fs::read(dir.0.join(LOG_FILE)).expect("log"), vec![b'd'; 20]);
    }

    #[test]
    fn the_default_cap_is_5_mib() {
        let dir = TempDir::new("cap");
        let file = RotatingFile::open(&dir.0).expect("open");
        file.append(&vec![b'x'; 5 * 1024 * 1024]).expect("fill");
        file.append(b"y").expect("over");
        assert_eq!(len(&dir.0.join(ROTATED_FILE)), 5_242_880);
        assert_eq!(len(&dir.0.join(LOG_FILE)), 1);
    }

    #[test]
    fn oversized_record_is_cut_and_reported_whole() {
        let dir = TempDir::new("cut");
        let file = RotatingFile::with_max(&dir.0, 10).expect("open");
        let mut writer = file.make_writer();
        assert_eq!(writer.write(&[b'z'; 25]).expect("write"), 25);
        writer.flush().expect("flush");
        assert_eq!(len(&dir.0.join(LOG_FILE)), 10);
    }

    #[test]
    fn filter_parse() {
        let (t, bad) = parse_filter(None, LevelFilter::INFO);
        assert!(bad.is_none());
        assert!(t.would_enable("zookeepr_app", &Level::INFO));
        assert!(!t.would_enable("zookeepr_app", &Level::DEBUG));

        let (t, bad) = parse_filter(Some("  "), LevelFilter::WARN);
        assert!(bad.is_none());
        assert!(t.would_enable("x", &Level::WARN));
        assert!(!t.would_enable("x", &Level::INFO));

        let (t, bad) = parse_filter(Some("debug"), LevelFilter::WARN);
        assert!(bad.is_none());
        assert!(t.would_enable("x", &Level::DEBUG));
        assert!(!t.would_enable("x", &Level::TRACE));

        let (t, bad) = parse_filter(Some("warn,zookeepr::perf=info"), LevelFilter::INFO);
        assert!(bad.is_none());
        assert!(t.would_enable("zookeepr::perf", &Level::INFO));
        assert!(!t.would_enable(BRIDGE_TARGET, &Level::INFO));

        let (t, bad) = parse_filter(Some("bridge=loud"), LevelFilter::INFO);
        assert_eq!(bad.as_deref(), Some("bridge=loud"));
        assert!(t.would_enable("x", &Level::INFO));
        assert!(!t.would_enable("x", &Level::DEBUG));
    }

    #[test]
    fn bridge_lines_carry_their_environment() {
        assert_eq!(
            bridge_line("Ubuntu", "{\"error\":\"unavailable\"}\r\n").as_deref(),
            Some("bridge[Ubuntu] {\"error\":\"unavailable\"}")
        );
        assert_eq!(bridge_line("native", "  x  \n").as_deref(), Some("bridge[native]   x"));
        assert_eq!(bridge_line("native", " \r\n"), None);
        assert_eq!(bridge_line("native", ""), None);
    }

    #[test]
    fn subscriber_writes_timestamped_plain_filtered_records() {
        let dir = TempDir::new("sub");
        let file = RotatingFile::open(&dir.0).expect("open");
        let (filter, _) = parse_filter(None, DEFAULT);
        let (sub, _) = subscriber(file, filter);
        std::thread::Builder::new()
            .name("zk-worker".into())
            .spawn(move || {
                tracing::subscriber::with_default(sub, || {
                    tracing::info!(target: "zookeepr::perf", "visible-line");
                    tracing::debug!(target: "zookeepr::perf", "hidden-line");
                });
            })
            .expect("spawn")
            .join()
            .expect("join");
        let text = fs::read_to_string(dir.0.join(LOG_FILE)).expect("log");
        let line = text.lines().next().expect("one record");
        assert!(line.contains("visible-line") && line.contains("zk-worker"), "{text}");
        assert!(line.contains(" INFO ") && line.contains("zookeepr::perf"), "{text}");
        // RFC 3339 UTC: `YYYY-MM-DDTHH:MM:SS.ffffffZ` first.
        let stamp = line.split_whitespace().next().expect("stamp");
        assert!(
            stamp.len() > 20 && &stamp[10..11] == "T" && stamp.ends_with('Z'),
            "{line}"
        );
        assert!(!text.contains("hidden-line"), "{text}");
        assert!(!text.contains('\u{1b}'), "no ANSI escapes: {text}");
    }

    #[test]
    fn panic_payload_text() {
        let s: Box<dyn Any + Send> = Box::new("static");
        assert_eq!(panic_message(s.as_ref()), "static");
        let s: Box<dyn Any + Send> = Box::new(String::from("owned"));
        assert_eq!(panic_message(s.as_ref()), "owned");
        let s: Box<dyn Any + Send> = Box::new(7u8);
        assert_eq!(panic_message(s.as_ref()), "<non-string panic payload>");
    }

    #[test]
    fn error_text() {
        let e = LogError::Io(io::Error::other("disk"));
        assert_eq!(e.to_string(), "cannot open app.log: disk");
        assert_eq!(LogError::AlreadySet.to_string(), "logging is already initialised");
    }
}
