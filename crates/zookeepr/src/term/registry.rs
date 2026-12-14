//! The daemon's terminals (M1.T9 wiring): `terminal.new|list|read|kill|close`, `terminal.attach`, and the attach
//! frames of every connection routed to the terminal's [`Session`].
//!
//! Terminals live in this run's memory only; their workspace records, persistence and resume belong to the
//! workspace model. Lock order: the registry lock is never held while a session is called (sessions take their VT
//! lock, and their sink runs under it), so every call clones the entry out first.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::Instant;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::frame::{CloseReason, Frame, Kind, Payload};
use zookeepr_proto::handshake::Role;
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::msg::{
    AttachResult, Display, EventBody, InputRejected, RecordKind, Settings, TerminalAttach, TerminalClosed,
    TerminalInfo, TerminalKind, TerminalNew, TerminalRead, TerminalTarget, TerminalText,
};
use zookeepr_vt::{Colors, Hooks, Rgb};

use super::attach::{Key, Outlet};
use super::session::{Session, Sink, VtEvent};
use super::spawn::{self, EnvFacts, Lookup, Os, Program, ShellFacts};
use super::{Facts, Host, owner};
use crate::core::settings;
use crate::env::{Probe, shell_integration};
use crate::model::random_ids;
use crate::pty::{Exit, Size, Spawn};

/// Every terminal of this daemon.
pub struct Terminals {
    host: Arc<dyn Host>,
    facts: Facts,
    inner: Mutex<Inner>,
    /// Terminals whose program runs.
    running: Arc<AtomicU32>,
    /// The shell-integration dir once its scripts were written (first shell of the run).
    scripts: OnceLock<Option<PathBuf>>,
    /// The login-shell `PATH`, once probed.
    login_path: OnceLock<Option<String>>,
}

#[derive(Default)]
struct Inner {
    /// In tab (creation) order.
    entries: Vec<Arc<Entry>>,
    /// Attach streams of every connection.
    streams: HashMap<Key, Arc<Entry>>,
    /// The last stream id given out on each connection.
    last_stream: HashMap<u64, u32>,
    last_key: u64,
}

struct Entry {
    /// The terminal's timer key.
    key: u64,
    id: TerminalId,
    session: Session,
    info: Arc<Mutex<Info>>,
}

struct Info {
    /// `terminal.new --title`: shown instead of the program's title.
    user_title: Option<String>,
    /// The title the program set (OSC 0/2); empty when none or after a reset.
    vt_title: String,
    /// The program's file name, shown when there is no other title.
    program: String,
    cwd: String,
    kind: TerminalKind,
    exit: Option<Exit>,
    /// `terminal.close` removed it: its end publishes nothing.
    removed: bool,
    /// When the session asked for its coalesced reports to be flushed.
    flush: Option<Instant>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn not_found(id: &TerminalId) -> ErrorBody {
    ErrorBody::new(ErrorCode::TerminalNotFound, format!("no terminal {id}"))
}

impl Terminals {
    pub fn new(host: Arc<dyn Host>, facts: Facts) -> Terminals {
        Terminals {
            host,
            facts,
            inner: Mutex::default(),
            running: Arc::new(AtomicU32::new(0)),
            scripts: OnceLock::new(),
            login_path: OnceLock::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        lock(&self.inner)
    }

    fn find(&self, id: &TerminalId) -> Result<Arc<Entry>, ErrorBody> {
        self.lock()
            .entries
            .iter()
            .find(|entry| entry.id == *id)
            .cloned()
            .ok_or_else(|| not_found(id))
    }

    fn record(&self, entry: &Entry) -> TerminalInfo {
        record(&entry.id, &lock(&entry.info), &self.facts)
    }

    /// `terminal.new`: starts the program (no argv: the default or configured shell, with shell integration
    /// when it is on) at the app's last grid, with its display colours.
    pub fn create(
        &self,
        params: TerminalNew,
        settings: &Settings,
        display: Option<&Display>,
    ) -> Result<TerminalInfo, ErrorBody> {
        let spawn_failed = |message: String| ErrorBody::new(ErrorCode::SpawnFailed, message);
        let id = self.fresh_id();
        let cwd = params.cwd.map_or_else(|| self.facts.home.clone(), PathBuf::from);
        let argv: Vec<OsString> = params.argv.iter().map(OsString::from).collect();
        let (program, kind) = if argv.is_empty() {
            (Program::Shell, TerminalKind::Shell)
        } else {
            (Program::Argv(&argv), TerminalKind::Command)
        };
        if !cwd.is_dir() {
            return Err(spawn_failed(format!(
                "the working directory {} does not exist",
                cwd.display()
            )));
        }
        let passwd = passwd_shell();
        let shell = ShellFacts {
            os: Os::HOST,
            configured: settings::configured_shell(settings),
            passwd_shell: passwd.as_deref(),
        };
        let base = spawn::with_login_path(Os::HOST, crate::pty::base_env(), self.login_path().map(OsStr::new));
        let mut env = spawn::env(
            base,
            &EnvFacts {
                os: Os::HOST,
                terminal: &id,
                env: &self.facts.env,
                socket: &self.facts.socket,
                bin_dir: &self.facts.bin_dir,
            },
        );
        let shell_dir = if settings.shell_integration {
            self.scripts()
        } else {
            None
        };
        let mut launch = spawn::launch_integrated(program, &shell, &Files, shell_dir, &mut env)
            .map_err(|err| spawn_failed(err.to_string()))?;
        let command = launch.argv.first().cloned().unwrap_or_default();
        let resolved = spawn::resolve(Os::HOST, &command, &env, &executable)
            .ok_or_else(|| spawn_failed(format!("{}: command not found", command.to_string_lossy())))?;
        if let Some(first) = launch.argv.first_mut() {
            *first = resolved.into_os_string();
        }
        let program = program_name(&launch.argv);
        let (cols, rows) = settings::new_grid(display);
        let spec = Spawn {
            argv: launch.argv,
            cwd: cwd.clone(),
            env,
            size: Size { cols, rows },
        };
        let info = Arc::new(Mutex::new(Info {
            user_title: params.title,
            vt_title: String::new(),
            program,
            cwd: cwd.to_string_lossy().into_owned(),
            kind,
            exit: None,
            removed: false,
            flush: None,
        }));
        let key = {
            let mut inner = self.lock();
            inner.last_key += 1;
            inner.last_key
        };
        let sink = Arc::new(Report {
            key,
            info: Arc::clone(&info),
            host: Arc::clone(&self.host),
            running: Arc::clone(&self.running),
            facts: self.facts.clone(),
        });
        // Counted before the spawn: a program that exits at once is uncounted by its sink.
        self.running.fetch_add(1, Ordering::AcqRel);
        let session = Session::spawn(id.clone(), &spec, Hooks::new(), sink).map_err(|err| {
            self.running.fetch_sub(1, Ordering::AcqRel);
            spawn_failed(format!("{}: {err}", command.to_string_lossy()))
        })?;
        self.host.set_live(self.running.load(Ordering::Acquire));
        if let Some(display) = display
            && let Err(err) = session.vt().set_colors(&colors(display))
        {
            tracing::warn!(terminal = %id, %err, "cannot apply the display colours");
        }
        let entry = Arc::new(Entry { key, id, session, info });
        let record = self.record(&entry);
        self.lock().entries.push(entry);
        self.host.publish(&upsert(&record));
        Ok(record)
    }

    fn fresh_id(&self) -> TerminalId {
        let mut ids = random_ids();
        loop {
            let id = TerminalId::from_u32(ids());
            if self.find(&id).is_err() {
                return id;
            }
        }
    }

    /// The user's login-shell `PATH`, probed on first use when the facts ask for it.
    fn login_path(&self) -> Option<&str> {
        self.login_path
            .get_or_init(|| self.facts.login_path.then(|| Probe::detect().login_path).flatten())
            .as_deref()
    }

    fn scripts(&self) -> Option<&Path> {
        self.scripts
            .get_or_init(|| {
                let dir = self.facts.shell_dir.clone()?;
                shell_integration::ensure(&dir)
                    .inspect_err(|err| tracing::warn!(%err, dir = %dir.display(), "shell integration disabled"))
                    .ok()
                    .map(|()| dir)
            })
            .as_deref()
    }

    /// Runs `read` on terminal `id`'s VT under its lock: what the daemon shows (tests compare mirrors with it).
    pub fn with_vt<R>(&self, id: &TerminalId, read: impl FnOnce(&zookeepr_vt::Terminal) -> R) -> Option<R> {
        let entry = self.find(id).ok()?;
        let vt = entry.session.vt();
        Some(read(&vt))
    }

    /// `terminal.list`: every terminal in tab order.
    pub fn list(&self) -> Vec<TerminalInfo> {
        let entries = self.lock().entries.clone();
        entries.iter().map(|entry| self.record(entry)).collect()
    }

    /// `terminal.read`: the last lines of the daemon VT, its size, screen and cursor. Never resizes.
    pub fn read(&self, params: &TerminalRead) -> Result<TerminalText, ErrorBody> {
        let entry = self.find(&params.id)?;
        let vt = entry.session.vt();
        let internal = |err: zookeepr_vt::Error| ErrorBody::new(ErrorCode::Internal, err.to_string());
        let (cols, rows) = vt.size().map_err(internal)?;
        let (x, y) = vt.cursor().map_err(internal)?;
        Ok(TerminalText {
            terminal: entry.id.clone(),
            cols,
            rows,
            alt_screen: vt.is_alt_screen().map_err(internal)?,
            cursor: [x, y],
            text: vt.read_text(params.line_count()).map_err(internal)?,
        })
    }

    /// `terminal.kill`: hangup now, `SIGKILL` after the grace; the tab stays and its streams close `killed`.
    pub fn kill(&self, params: &TerminalTarget) -> Result<(), ErrorBody> {
        let entry = self.find(&params.id)?;
        if entry.session.exit().is_some() {
            return Err(ErrorBody::new(
                ErrorCode::NotRunning,
                format!("terminal {} is not running", entry.id),
            ));
        }
        kill(&entry.session);
        Ok(())
    }

    /// `terminal.close`: kills the program and removes the tab; its streams close `killed` now.
    pub fn close(&self, params: &TerminalTarget) -> Result<TerminalClosed, ErrorBody> {
        let entry = {
            let mut inner = self.lock();
            let at = inner
                .entries
                .iter()
                .position(|entry| entry.id == params.id)
                .ok_or_else(|| not_found(&params.id))?;
            let entry = inner.entries.remove(at);
            inner.streams.retain(|_, other| !Arc::ptr_eq(other, &entry));
            entry
        };
        lock(&entry.info).removed = true;
        entry.session.close_streams(&CloseReason::Killed);
        if entry.session.exit().is_none() {
            kill(&entry.session);
        }
        self.host.publish(&EventBody::Remove {
            kind: RecordKind::Terminal,
            id: entry.id.to_string(),
        });
        Ok(TerminalClosed { closed: true })
    }

    /// `terminal.attach` from connection `conn`: `reply` gets the new stream id first, then the stream's frames
    /// follow it. Only an app's `owner:true` sets the size.
    pub fn attach(
        &self,
        conn: u64,
        role: Option<Role>,
        outlet: Arc<dyn Outlet>,
        params: &TerminalAttach,
        cell: (u32, u32),
        reply: impl FnOnce(AttachResult) -> bool,
    ) -> Result<(), ErrorBody> {
        let entry = self.find(&params.id)?;
        let key = {
            let mut inner = self.lock();
            let last = inner.last_stream.entry(conn).or_insert(0);
            let stream = last
                .checked_add(1)
                .ok_or_else(|| ErrorBody::new(ErrorCode::Internal, "this connection used every stream id"))?;
            *last = stream;
            let key = Key { conn, stream };
            inner.streams.insert(key, Arc::clone(&entry));
            key
        };
        if reply(AttachResult { stream: key.stream }) {
            let size = Size {
                cols: params.cols,
                rows: params.rows,
            };
            entry
                .session
                .attach(key, outlet, owner::is_owner(role, params.owner), size, cell);
        }
        Ok(())
    }

    /// A stream frame from connection `conn`. Frames on a stream that is not (or no longer) attached are dropped.
    pub fn frame(&self, conn: u64, frame: Frame, cell: (u32, u32)) {
        let key = Key {
            conn,
            stream: frame.stream(),
        };
        let Some(entry) = self.lock().streams.get(&key).cloned() else {
            return;
        };
        let session = &entry.session;
        if frame.kind() == Kind::Data {
            if session.attached(key).is_some() {
                // A refusal is reported by the session as `input_rejected`.
                let _ = session.input(key.stream, frame.into_payload());
            }
            return;
        }
        match frame.parse_payload() {
            Ok(Payload::Credit(n)) => session.credit(key, n),
            Ok(Payload::Resize(size)) => {
                session.resize(key, size, cell);
            }
            Ok(Payload::Focus(focused)) if session.attached(key).is_some() => session.focus(focused),
            Ok(Payload::Close(_)) => {
                session.detach(key);
                self.lock().streams.remove(&key);
            }
            _ => {}
        }
    }

    /// Connection `conn` is gone: its streams end.
    pub fn disconnect(&self, conn: u64) {
        let mut ended: Vec<Arc<Entry>> = Vec::new();
        {
            let mut inner = self.lock();
            inner.last_stream.remove(&conn);
            inner.streams.retain(|key, entry| {
                if key.conn == conn && !ended.iter().any(|seen| Arc::ptr_eq(seen, entry)) {
                    ended.push(Arc::clone(entry));
                }
                key.conn != conn
            });
        }
        for entry in ended {
            entry.session.detach_conn(conn);
        }
    }

    /// The timer reached the coalescing deadline terminal `key` asked for: its reports due then go out.
    pub fn flush(&self, key: u64) {
        let entry = self.lock().entries.iter().find(|entry| entry.key == key).cloned();
        if let Some(entry) = entry {
            let due = lock(&entry.info).flush.take();
            if let Some(at) = due {
                entry.session.flush(at);
            }
        }
    }

    /// The daemon stops: every stream closes with `reason` and every terminal is hung up.
    pub fn hang_up(&self, reason: &CloseReason) {
        let entries = {
            let mut inner = self.lock();
            inner.streams.clear();
            std::mem::take(&mut inner.entries)
        };
        for entry in &entries {
            lock(&entry.info).removed = true;
            entry.session.close_streams(reason);
        }
        // Dropping the sessions hangs their programs up.
        drop(entries);
    }
}

/// Starts killing `session`'s program; a helper thread sends `SIGKILL` once the grace has passed.
fn kill(session: &Session) {
    let mut kill = session.kill(Instant::now());
    let spawned = thread::Builder::new()
        .name(format!("zk-kill-{}", session.pid()))
        .stack_size(64 << 10)
        .spawn(move || {
            if let Some(wait) = kill.deadline().checked_duration_since(Instant::now()) {
                thread::sleep(wait);
            }
            kill.poll(Instant::now());
        });
    if let Err(err) = spawned {
        tracing::warn!(%err, "cannot start the kill timer; the program got only the hangup");
    }
}

fn record(id: &TerminalId, info: &Info, facts: &Facts) -> TerminalInfo {
    let title = info
        .user_title
        .as_deref()
        .or(Some(info.vt_title.as_str()).filter(|title| !title.is_empty()))
        .unwrap_or(&info.program);
    TerminalInfo {
        id: id.clone(),
        title: title.to_owned(),
        env: facts.env.to_string(),
        cwd: info.cwd.clone(),
        kind: info.kind,
        running: info.exit.is_none(),
        exit_code: info.exit.and_then(|exit| exit.code),
        persistence: facts.persistence,
    }
}

fn upsert(record: &TerminalInfo) -> EventBody {
    EventBody::Upsert {
        kind: RecordKind::Terminal,
        value: serde_json::to_value(record).unwrap_or_default(),
    }
}

/// The file name of the program `argv` runs.
fn program_name(argv: &[OsString]) -> String {
    argv.first()
        .map(Path::new)
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The display facts as VT colours; palette entries the app did not send keep their defaults.
fn colors(display: &Display) -> Colors {
    let rgb = |c: &zookeepr_proto::msg::Rgb| Rgb {
        r: c.0[0],
        g: c.0[1],
        b: c.0[2],
    };
    let mut colors = Colors {
        foreground: rgb(&display.fg),
        background: rgb(&display.bg),
        cursor: rgb(&display.cursor),
        ..Colors::ZOOKEEPR_OLED
    };
    for (slot, color) in colors.ansi.iter_mut().zip(&display.palette) {
        *slot = rgb(color);
    }
    colors
}

/// Whether `path` is a file someone may execute.
#[cfg(unix)]
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

/// Whether `path` is a file (Windows runs any file; [`spawn::resolve`] picks the `PATHEXT` ones).
#[cfg(windows)]
fn executable(path: &Path) -> bool {
    path.is_file()
}

/// The login shell in the user's passwd entry.
#[cfg(unix)]
fn passwd_shell() -> Option<PathBuf> {
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    crate::env::probe::parse_passwd_shell(&passwd, rustix::process::getuid().as_raw()).map(PathBuf::from)
}

/// Windows has no passwd shell.
#[cfg(windows)]
fn passwd_shell() -> Option<PathBuf> {
    None
}

/// The real file system for the shell choice.
struct Files;

impl Lookup for Files {
    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn find(&self, name: &str) -> Option<PathBuf> {
        std::env::var("PATH")
            .ok()
            .and_then(|path| crate::env::sys::find_in_path(&path, name))
            .or_else(|| spawn::standard_install(name, &|key| std::env::var_os(key)).filter(|path| path.is_file()))
    }
}

/// A terminal's sink: input refusals, notifications and activity become events; the end, title and cwd update
/// its record (published as an `upsert`).
struct Report {
    key: u64,
    info: Arc<Mutex<Info>>,
    host: Arc<dyn Host>,
    running: Arc<AtomicU32>,
    facts: Facts,
}

impl Report {
    /// Updates the record with `change` and publishes it, unless the tab was removed.
    fn update(&self, terminal: &TerminalId, change: impl FnOnce(&mut Info)) {
        let record = {
            let mut info = lock(&self.info);
            change(&mut info);
            (!info.removed).then(|| record(terminal, &info, &self.facts))
        };
        if let Some(record) = record {
            self.host.publish(&upsert(&record));
        }
    }
}

impl Sink for Report {
    fn input_rejected(&self, rejected: InputRejected) {
        self.host.publish(&EventBody::InputRejected(rejected));
    }

    fn exited(&self, terminal: &TerminalId, exit: Exit) {
        let live = self.running.fetch_sub(1, Ordering::AcqRel).saturating_sub(1);
        self.host.set_live(live);
        self.update(terminal, |info| info.exit = Some(exit));
    }

    fn event(&self, terminal: &TerminalId, event: VtEvent) {
        match event {
            VtEvent::Title(title) => self.update(terminal, |info| info.vt_title = title),
            VtEvent::Cwd(cwd) => self.update(terminal, |info| info.cwd = cwd),
            VtEvent::Notify(notify) => self.host.publish(&EventBody::Notify(notify)),
            VtEvent::Activity => self.host.publish(&EventBody::Activity {
                terminal: terminal.clone(),
            }),
            // Shell-integration marks feed the agent status machine, not the wire.
            VtEvent::Mark(_) => {}
        }
    }

    fn flush_at(&self, _terminal: &TerminalId, at: Instant) {
        lock(&self.info).flush = Some(at);
        self.host.flush_at(self.key, at);
    }
}
