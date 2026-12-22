//! Per-environment connections over `zookeepr core connect` children: attach manager, LRU mirrors, reconnect
//! (M1.U12, M1.U15) and the single-instance lock (M1.U21).
//!
//! The app reaches every environment, native included, through a child `zookeepr core connect` speaking the
//! framed protocol on its stdio (D14, PLAN §Processes): it has no socket code. The child autostarts a missing core,
//! so every reconnect attempt is also spawn-if-absent. Per environment there is one reader thread (frames from the
//! child's stdout, decoded, queued on the shared [`Inbox`]) and one writer thread (encoded frames to its stdin);
//! the UI thread owns everything else ([`env::EnvConn`]). Decisions live in `vm/conn_state.rs` and
//! `vm/attach_plan.rs`.
//!
//! The `zookeepr` binary is the one next to the app's executable, else the first on `PATH` (PLAN §Repository
//! layout: both ship side by side). A WSL environment's link first runs the deploy's `check` (and, when the binary
//! is missing or corrupt, `deploy`) call on its starter thread, then `wsl.exe -d <distro> --exec <root>/core/
//! <ver>-<hash8>/zookeepr core connect` (M1.W2, `wsl_deploy.rs`); a failed deploy ends the link like a lost bridge.
//!
//! Every bridge (and the `app.activate` helper) starts through [`Launch::start`]: its stderr lines go to `app.log`
//! as `bridge[<env>] <line>` (M1.D2), and on Windows it runs windowless in the app's bridge job (M1.T13).

pub mod env;
pub mod instance;
pub mod mirror;
pub mod paste_path;
#[cfg(test)]
mod upgrade;

use std::collections::VecDeque;
use std::ffi::OsString;
use std::future::poll_fn;
use std::io::{BufRead as _, BufReader, BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Poll, Waker};
use std::thread;

use zookeepr_proto::frame::{CloseReason, Frame, Kind, Origin, PaintBegin, Payload, SizeMsg, encode_msg, read_frame};
use zookeepr_proto::handshake::{Handshake, Hello, PROTO, Role};
use zookeepr_proto::msg::{DaemonMsg, Request, decode_daemon_msg};

use crate::wsl_deploy::{Deploy, FileMemo};

/// The `build` this app reports in `hello`: its product version. What a link's core is held against is the build
/// of the `zookeepr` its bridge runs ([`Item::Build`]).
pub const BUILD: &str = env!("CARGO_PKG_VERSION");
/// Reader and writer threads (PLAN §Threading model).
const THREAD_STACK: usize = 128 << 10;

/// The build a native link's bridge starts: `<ver>+<hash8>` of `zookeepr`, the key its launcher names the
/// versioned copy after (D11), hashed once per file version for the app's life. `None` (logged) when it cannot be
/// read.
fn native_build(zookeepr: &Path) -> Option<String> {
    static BUILDS: FileMemo<String> = FileMemo::new();
    BUILDS
        .get(zookeepr, |path| crate::wsl_deploy::core_build_of(path, BUILD))
        .inspect_err(|err| tracing::warn!(target: "bridge", "cannot read {} for its build: {err}", zookeepr.display()))
        .ok()
}

/// The `zookeepr` executable's file name on this OS.
pub fn bin_name() -> &'static str {
    if cfg!(windows) { "zookeepr.exe" } else { "zookeepr" }
}

/// The `zookeepr` binary: next to the app's executable, else the first on `path` (`PATH`).
pub fn locate_zookeepr(app_exe: Option<&Path>, path: Option<OsString>) -> Option<PathBuf> {
    let beside = app_exe
        .and_then(Path::parent)
        .map(|dir| dir.join(bin_name()))
        .filter(|p| p.is_file());
    beside.or_else(|| {
        path.and_then(|path| {
            std::env::split_paths(&path)
                .map(|dir| dir.join(bin_name()))
                .find(|p| p.is_file())
        })
    })
}

/// The environment id and path an "Add project…" path goes to (M2.P7): a WSL UNC path to its distro with the Linux
/// path, other Windows paths to the native core, anything else to `selected` ([`crate::wsl::project_target`]).
pub fn project_target(path: &str, selected: &str) -> (String, String) {
    crate::wsl::project_target(path, selected)
}

/// A file the app chose (the Edit modal's `Choose image…`, M2.U5) as environment `env` reads it: a WSL distro gets
/// its Linux path over the distro's reported `automount_root` (`C:\x.png` → `/mnt/c/x.png`,
/// [`crate::wsl::windows_to_linux`]); a path it cannot map, and any path for the native environment, stay as they are.
pub fn env_file_path(path: &str, env: &str, automount_root: Option<&str>) -> String {
    let root = automount_root.unwrap_or(crate::vm::wsl_id::DEFAULT_AUTOMOUNT_ROOT);
    match crate::vm::wsl_id::distro_of(env) {
        Some(distro) => crate::wsl::windows_to_linux(path, distro, root).unwrap_or_else(|_| path.to_owned()),
        None => path.to_owned(),
    }
}

/// A distro's launch (M1.W2): deploy the bundled `linux/zookeepr` beside this executable, then bridge. With
/// `ZOOKEEPR_HOME` set, under the distro's isolated instance root for that (absolute) home (D52).
pub fn wsl_launch(distro: &str) -> Launch {
    let exe = std::env::current_exe().ok();
    wsl_launch_in(distro, exe.as_deref(), std::env::var_os("ZOOKEEPR_HOME"))
}

/// [`wsl_launch`] of the app at `exe` run with `ZOOKEEPR_HOME` = `home`.
fn wsl_launch_in(distro: &str, exe: Option<&Path>, home: Option<OsString>) -> Launch {
    let home = home
        .filter(|h| !h.is_empty())
        .map(|h| std::path::absolute(&h).unwrap_or_else(|_| PathBuf::from(h)));
    let home = home.as_deref().map(|h| h.to_string_lossy());
    Launch::wsl(Deploy::wsl(
        distro,
        crate::wsl_deploy::bundled_core(exe),
        home.as_deref(),
    ))
}

/// Whether distro `name` runs now ([`crate::wsl::distro_running`]: boots nothing), `None` when that cannot be told.
pub fn distro_running(name: &str) -> Option<bool> {
    crate::wsl::distro_running(name)
}

/// The WSL registrations, now and after every change of them (read from the registry, which boots nothing).
pub use crate::wsl::watch_app as watch_distros;

/// How to start one environment's bridge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    /// The environment's name in `app.log` (`bridge[<label>]`): `native` or the distro.
    pub label: String,
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// Variables set on top of (or, with `clear_env`, instead of) the app's environment.
    pub env: Vec<(OsString, OsString)>,
    pub clear_env: bool,
    /// WSL: deploy the core first (M1.W2); `program` then runs with the deploy's bridge argv.
    pub deploy: Option<Deploy>,
    /// Native: the `zookeepr` the bridge runs, whose build its core's `welcome.build` is held against (M5.D1).
    /// `None` for a bridge that is no `zookeepr` (a test's stand-in): no build is known, so never a restart.
    pub zookeepr: Option<PathBuf>,
}

impl Launch {
    /// For a distro's launch (one that deploys), whether that distro runs now (one `wsl.exe -l --running -q`, which
    /// boots nothing); `None` for any other launch or when the query fails. Asked off the UI thread when the bridge
    /// ended, so a terminated distro is not booted again by the reconnect (D37).
    pub fn distro_running(&self) -> Option<bool> {
        self.deploy.as_ref().and_then(|d| distro_running(&d.label))
    }

    /// `<zookeepr> core connect` for the native environment.
    pub fn native(zookeepr: PathBuf) -> Launch {
        Launch {
            label: "native".to_owned(),
            program: zookeepr.clone(),
            args: vec!["core".into(), "connect".into()],
            env: Vec::new(),
            clear_env: false,
            deploy: None,
            zookeepr: Some(zookeepr),
        }
    }

    /// A distro's bridge: `deploy` runs first (check, deploy when needed), then `wsl.exe -d <distro> --exec
    /// [env ZOOKEEPR_HOME=<root>] <root>/core/<ver>-<hash8>/zookeepr core connect`.
    pub fn wsl(deploy: Deploy) -> Launch {
        Launch {
            label: deploy.label.clone(),
            program: deploy.program.clone(),
            args: Vec::new(),
            env: Vec::new(),
            clear_env: false,
            deploy: Some(deploy),
            zookeepr: None,
        }
    }

    /// The command, with piped stdio.
    pub fn command(&self) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.args);
        if self.clear_env {
            cmd.env_clear();
        }
        // A core started through the bridge, or a distro's Windows programs, would inherit the modules of the
        // PowerShell that started the app (`zookeepr`'s `term::spawn::is_stripped`).
        cmd.env_remove("PSModulePath");
        cmd.envs(self.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    }

    /// Starts the bridge: windowless in the app's bridge job on Windows (M1.T13), its stderr forwarded line by line
    /// to `app.log` as `bridge[<label>]` until the bridge (and every process holding its stderr) is gone.
    pub fn start(&self) -> std::io::Result<Child> {
        let mut cmd = self.command();
        #[cfg(windows)]
        let mut child = crate::win_job::spawn(&mut cmd)?;
        #[cfg(not(windows))]
        let mut child = cmd.spawn()?;
        if let Some(stderr) = child.stderr.take() {
            let label = self.label.clone();
            let forwarded = thread::Builder::new()
                .name(format!("zk-conn-e-{label}"))
                .stack_size(THREAD_STACK)
                .spawn(move || forward_stderr(&label, stderr));
            if let Err(err) = forwarded {
                let _ = child.kill();
                let _ = child.wait();
                return Err(err);
            }
        }
        Ok(child)
    }
}

/// Logs each line of a bridge's stderr (lossy UTF-8) at `warn` under the `bridge` target.
fn forward_stderr(label: &str, stderr: std::process::ChildStderr) {
    let mut reader = BufReader::new(stderr);
    let mut line = Vec::new();
    while matches!(reader.read_until(b'\n', &mut line), Ok(n) if n > 0) {
        if let Some(text) = crate::applog::bridge_line(label, &String::from_utf8_lossy(&line)) {
            tracing::warn!(target: "bridge", "{text}");
        }
        line.clear();
    }
}

/// One frame on an attach stream, decoded on the reader thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamFrame {
    Data(Vec<u8>),
    PaintBegin(PaintBegin),
    PaintEnd,
    SizeApplied(SizeMsg),
    Close(Option<CloseReason>),
}

/// What a reader thread delivers.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Msg(DaemonMsg),
    Stream {
        stream: u32,
        frame: StreamFrame,
    },
    /// EOF, a read error or a frame that breaks the protocol: the link is over.
    Ended(String),
    /// An event this build cannot read (a newer core's); it is skipped.
    BadEvent {
        ev: String,
        why: String,
    },
    /// The build of the core the link's bridge starts (`<ver>+<hash8>` of its `zookeepr`), queued before anything
    /// the bridge sends: what the core's `welcome.build` is held against (M5.D1).
    Build(String),
    /// The connect deadline of the link's attempt passed (a UI timer, not a reader thread); the link ends unless
    /// it was answered meanwhile.
    NoWelcome,
}

/// One item from environment `env`'s link number `link`.
#[derive(Clone, Debug, PartialEq)]
pub struct Incoming {
    pub env: usize,
    pub link: u64,
    pub item: Item,
}

#[derive(Default)]
struct InboxState {
    items: VecDeque<Incoming>,
    waker: Option<Waker>,
}

/// Items from every reader thread, for the UI thread. Pushing wakes the one waiting task; the UI drains whole
/// batches, so a burst of output costs one wake.
#[derive(Clone, Default)]
pub struct Inbox(Arc<Mutex<InboxState>>);

impl Inbox {
    fn lock(&self) -> std::sync::MutexGuard<'_, InboxState> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn push(&self, item: Incoming) {
        let waker = {
            let mut state = self.lock();
            state.items.push_back(item);
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Whether nothing waits for the UI.
    #[cfg(feature = "ui-test")]
    pub fn is_empty(&self) -> bool {
        self.lock().items.is_empty()
    }

    /// Everything queued, without waiting.
    pub fn drain(&self) -> Vec<Incoming> {
        self.lock().items.drain(..).collect()
    }

    /// The next non-empty batch.
    pub async fn next(&self) -> Vec<Incoming> {
        poll_fn(|cx| {
            let mut state = self.lock();
            if state.items.is_empty() {
                state.waker = Some(cx.waker().clone());
                Poll::Pending
            } else {
                Poll::Ready(state.items.drain(..).collect())
            }
        })
        .await
    }
}

/// The sending half of a link: frames queued for its writer thread. Sending on a link that ended is a no-op.
#[derive(Clone, Debug)]
pub struct Wire(Sender<Vec<u8>>);

impl Wire {
    pub fn new(tx: Sender<Vec<u8>>) -> Wire {
        Wire(tx)
    }

    fn send(&self, bytes: Vec<u8>) {
        // The writer is gone only when the link ended; the reader reports that.
        let _ = self.0.send(bytes);
    }

    fn frame(&self, frame: Frame) {
        self.send(frame.to_bytes());
    }

    /// One MSG frame with `msg` as JSON.
    pub fn msg<T: serde::Serialize>(&self, msg: &T) {
        let mut out = Vec::new();
        if encode_msg(&mut out, msg).is_ok() {
            self.send(out);
        }
    }

    pub fn hello(&self, role: Role) {
        self.msg(&Handshake::Hello(Hello {
            proto: PROTO,
            client: role,
            build: BUILD.to_owned(),
            features: Vec::new(),
            caller: None,
        }));
    }

    pub fn request(&self, id: u64, method: &str, params: serde_json::Value) {
        self.msg(&Request {
            id,
            m: method.to_owned(),
            p: params,
        });
    }

    /// One logical input (≤ 1 MiB) as a single DATA frame.
    pub fn data(&self, stream: u32, bytes: &[u8]) {
        if let Ok(frame) = Frame::new(stream, Kind::Data, bytes.to_vec()) {
            self.frame(frame);
        }
    }

    pub fn credit(&self, stream: u32, n: u32) {
        self.frame(Frame::credit(stream, n));
    }

    pub fn resize(&self, stream: u32, size: SizeMsg) {
        self.frame(Frame::resize(stream, size));
    }

    /// Detach (empty `CLOSE`).
    pub fn close(&self, stream: u32) {
        self.frame(Frame::close(stream, None));
    }
}

/// A running bridge: dropping it closes the child's stdin, which ends the bridge (PLAN §Attach "Bridge EOF").
#[derive(Debug)]
pub struct Link {
    pub wire: Wire,
    /// The bridge's pid; 0 until it started (a WSL link starts it after the deploy, on its starter thread).
    pid: Arc<AtomicU32>,
}

impl Link {
    /// A link over an already running wire (tests drive the wire directly): no bridge process.
    pub fn adopted(wire: Wire) -> Link {
        Link {
            wire,
            pid: Arc::default(),
        }
    }

    /// The bridge's pid once it runs; `None` while a WSL link still deploys (or for an adopted wire).
    pub fn pid(&self) -> Option<u32> {
        Some(self.pid.load(Ordering::Acquire)).filter(|&pid| pid != 0)
    }

    /// Spawns `launch` and its reader and writer threads; items reach `inbox` tagged `env`/`link`. A WSL launch
    /// deploys first on a starter thread (no pid until its bridge starts): frames sent meanwhile wait for the
    /// bridge, and a failed deploy or start arrives as [`Item::Ended`].
    pub fn spawn(launch: &Launch, inbox: &Inbox, env: usize, link: u64) -> std::io::Result<Link> {
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let pid = Arc::new(AtomicU32::new(0));
        let Some(deploy) = launch.deploy.clone() else {
            let child = launch.start()?;
            pid.store(child.id(), Ordering::Release);
            let zookeepr = launch.zookeepr.clone();
            pump(child, rx, inbox, env, link, move || {
                zookeepr.as_deref().and_then(native_build)
            })?;
            return Ok(Link {
                wire: Wire::new(tx),
                pid,
            });
        };
        let mut bridge = launch.clone();
        let inbox = inbox.clone();
        let started_pid = pid.clone();
        thread::Builder::new()
            .name(format!("zk-conn-p{env}"))
            .stack_size(THREAD_STACK)
            .spawn(move || {
                let started = deploy.ensure().and_then(|outcome| {
                    bridge.deploy = None;
                    bridge.args = deploy.bridge_args(&outcome);
                    let child = bridge
                        .start()
                        .map_err(|e| format!("cannot start {}: {e}", bridge.program.display()))?;
                    started_pid.store(child.id(), Ordering::Release);
                    tracing::info!(target: "deploy", "bridge[{}] link {link} started, pid {}", bridge.label, child.id());
                    pump(child, rx, &inbox, env, link, move || Some(outcome.build)).map_err(|e| e.to_string())
                });
                if let Err(why) = started {
                    tracing::warn!(target: "deploy", "{why}");
                    inbox.push(Incoming {
                        env,
                        link,
                        item: Item::Ended(why),
                    });
                }
            })?;
        Ok(Link {
            wire: Wire::new(tx),
            pid,
        })
    }
}

/// The writer and reader threads of a started bridge `child`: frames from `rx` to its stdin, frames from its
/// stdout to `inbox`, after the [`Item::Build`] that `build` (run on the reader thread) knows.
fn pump(
    mut child: Child,
    rx: mpsc::Receiver<Vec<u8>>,
    inbox: &Inbox,
    env: usize,
    link: u64,
    build: impl FnOnce() -> Option<String> + Send + 'static,
) -> std::io::Result<()> {
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(std::io::Error::other("the bridge has no stdio pipes"));
    };
    thread::Builder::new()
        .name(format!("zk-conn-w{env}"))
        .stack_size(THREAD_STACK)
        .spawn(move || {
            let mut out = BufWriter::new(stdin);
            while let Ok(bytes) = rx.recv() {
                let mut ok = out.write_all(&bytes).is_ok();
                // Coalesce what is already queued into one flush.
                while ok && let Ok(more) = rx.try_recv() {
                    ok = out.write_all(&more).is_ok();
                }
                if !ok || out.flush().is_err() {
                    break;
                }
            }
        })?;
    let inbox = inbox.clone();
    thread::Builder::new()
        .name(format!("zk-conn-r{env}"))
        .stack_size(THREAD_STACK)
        .spawn(move || {
            if let Some(build) = build() {
                inbox.push(Incoming {
                    env,
                    link,
                    item: Item::Build(build),
                });
            }
            read_loop(child, stdout, &inbox, env, link);
        })?;
    Ok(())
}

fn read_loop(mut child: Child, stdout: std::process::ChildStdout, inbox: &Inbox, env: usize, link: u64) {
    let mut reader = BufReader::with_capacity(64 << 10, stdout);
    let why = loop {
        match read_frame(&mut reader, Origin::Daemon) {
            Ok(Some(frame)) => match decode(&frame) {
                Ok(item) => inbox.push(Incoming { env, link, item }),
                Err(why) => break why,
            },
            Ok(None) => break "the bridge closed its output".to_owned(),
            Err(err) => break err.to_string(),
        }
    };
    drop(reader);
    // The bridge exits on its own once either side closed; reap it so no zombie is left.
    let _ = child.kill();
    let _ = child.wait();
    inbox.push(Incoming {
        env,
        link,
        item: Item::Ended(why),
    });
}

/// Decodes one daemon frame.
pub fn decode(frame: &Frame) -> Result<Item, String> {
    let stream = frame.stream();
    let payload = frame.parse_payload().map_err(|e| e.to_string())?;
    let frame = match payload {
        Payload::Msg(bytes) => return decode_msg(bytes),
        Payload::Data(bytes) => StreamFrame::Data(bytes.to_vec()),
        Payload::PaintBegin(paint) => StreamFrame::PaintBegin(paint),
        Payload::PaintEnd(_) => StreamFrame::PaintEnd,
        Payload::SizeApplied(size) => StreamFrame::SizeApplied(size),
        Payload::Close(reason) => StreamFrame::Close(reason),
        Payload::Credit(_) | Payload::Resize(_) | Payload::Focus(_) => {
            return Err(format!("unexpected {:?} frame from the core", frame.kind()));
        }
    };
    Ok(Item::Stream { stream, frame })
}

/// A `MSG` payload. An event that cannot be read is skipped; anything else that cannot be read ends the link.
fn decode_msg(bytes: &[u8]) -> Result<Item, String> {
    /// What makes a message an event, whatever it carries.
    #[derive(serde::Deserialize)]
    struct EventHead {
        ev: String,
        #[serde(rename = "seq")]
        _seq: u64,
    }
    match decode_daemon_msg(bytes) {
        Ok(msg) => Ok(Item::Msg(msg)),
        Err(bad) => serde_json::from_slice::<EventHead>(bytes)
            .map(|head| Item::BadEvent {
                ev: head.ev,
                why: bad.error.message.clone(),
            })
            .map_err(|_| bad.error.message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locate_prefers_the_binary_beside_the_app() {
        let root = std::env::temp_dir().join(format!("zk-locate-{}", std::process::id()));
        let (app_dir, path_dir) = (root.join("app"), root.join("path"));
        std::fs::create_dir_all(&app_dir).unwrap();
        std::fs::create_dir_all(&path_dir).unwrap();
        let exe = app_dir.join("zookeepr-app");
        let path = std::env::join_paths([root.join("missing"), path_dir.clone()]).unwrap();
        assert_eq!(locate_zookeepr(Some(&exe), Some(path.clone())), None);
        std::fs::write(path_dir.join(bin_name()), b"").unwrap();
        assert_eq!(
            locate_zookeepr(Some(&exe), Some(path.clone())),
            Some(path_dir.join(bin_name()))
        );
        std::fs::write(app_dir.join(bin_name()), b"").unwrap();
        assert_eq!(locate_zookeepr(Some(&exe), Some(path)), Some(app_dir.join(bin_name())));
        assert_eq!(locate_zookeepr(None, None), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The parent pid of a live process `pid` (`/proc/<pid>/stat`: the field after the state).
    #[cfg(target_os = "linux")]
    fn parent(pid: u32) -> Option<u32> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()
    }

    /// A native link knows its bridge's pid at once; a WSL link has none while it deploys and its bridge's once
    /// that started (not `0` for the link's whole life).
    #[cfg(target_os = "linux")]
    #[test]
    fn link_reports_the_bridge_pid_once_it_runs() {
        let dir = std::env::temp_dir().join(format!("zk-link-pid-{}", std::process::id()));
        let home = dir.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let inbox = Inbox::default();

        let mut native = Launch::native("/bin/sh".into());
        native.args = ["-c", "exec cat"].map(OsString::from).to_vec();
        let link = Link::spawn(&native, &inbox, 0, 1).unwrap();
        let pid = link.pid().expect("a native bridge has its pid at once");
        assert_eq!(parent(pid), Some(std::process::id()), "the pid is our bridge child");
        drop(link);

        // A "distro" that is a temp HOME under `env`; the bundle is a bridge stand-in (`cat`) that runs until stdin EOF.
        let bundle = dir.join("zookeepr");
        std::fs::write(&bundle, "#!/bin/sh\nexec cat\n").unwrap();
        let mut deploy = Deploy::wsl("Test", bundle, None);
        deploy.program = "env".into();
        deploy.prefix = vec![OsString::from(format!("HOME={}", home.display()))];
        let link = Link::spawn(&Launch::wsl(deploy), &inbox, 1, 1).unwrap();
        let start = std::time::Instant::now();
        let pid = loop {
            if let Some(pid) = link.pid() {
                break pid;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(20), "no bridge pid");
            let ended: Vec<Incoming> = inbox
                .drain()
                .into_iter()
                .filter(|i| i.env == 1 && matches!(i.item, Item::Ended(_)))
                .collect();
            assert!(ended.is_empty(), "the deploy failed: {ended:?}");
            thread::sleep(std::time::Duration::from_millis(10));
        };
        assert_eq!(
            parent(pid),
            Some(std::process::id()),
            "the pid is the bridge started after the deploy"
        );
        assert!(
            dir.join("home/.local/share/zookeepr/bin/zookeepr").exists(),
            "it started after the deploy"
        );
        drop(link);
        assert!(Link::adopted(Wire::new(mpsc::channel().0)).pid().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_distro_launch_is_isolated_only_under_a_set_zookeepr_home() {
        let exe = Path::new("/app/zookeepr-app");
        let bundled = crate::wsl_deploy::bundled_core(Some(exe));
        let home = std::env::temp_dir().join("zk-home");
        for (set, isolated) in [
            (None, None),
            (Some(OsString::new()), None),
            (Some(home.clone().into_os_string()), Some(home.to_string_lossy())),
        ] {
            assert_eq!(
                wsl_launch_in("Ubuntu", Some(exe), set),
                Launch::wsl(Deploy::wsl("Ubuntu", bundled.clone(), isolated.as_deref()))
            );
        }
    }

    #[test]
    fn added_paths_go_to_the_environment_that_reads_them() {
        assert_eq!(
            project_target(r"\\wsl$\Ubuntu\home\x", "native"),
            ("wsl:Ubuntu".into(), "/home/x".into())
        );
        assert_eq!(
            project_target("/srv/repo", "wsl:Arch"),
            ("wsl:Arch".into(), "/srv/repo".into())
        );
    }

    #[test]
    fn a_native_bridge_build_names_the_binary_it_runs() {
        assert_eq!(bin_name(), if cfg!(windows) { "zookeepr.exe" } else { "zookeepr" });
        let file = std::env::temp_dir().join(format!("zk-build-{}", std::process::id()));
        std::fs::write(&file, b"core").unwrap();
        let build = native_build(&file).expect("a readable binary");
        assert!(build.starts_with(&format!("{BUILD}+")), "{build}");
        assert_eq!(native_build(&file.join("missing")), None);
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn wsl_launch_execs_the_deployed_core() {
        let deploy = Deploy::wsl("Ubuntu", "/app/linux/zookeepr".into(), None);
        let launch = Launch::wsl(deploy.clone());
        assert_eq!(launch.label, "Ubuntu");
        assert_eq!(launch.program, crate::wsl_deploy::wsl_exe());
        assert_eq!(launch.deploy, Some(deploy.clone()));
        let outcome = crate::wsl_deploy::Outcome {
            root: "/home/u/.local/share/zookeepr".into(),
            key: "0.1.0-af6482d3".into(),
            build: "0.1.0+af6482d3".into(),
            deployed: false,
        };
        assert_eq!(
            deploy.bridge_args(&outcome),
            [
                "-d",
                "Ubuntu",
                "--exec",
                "/home/u/.local/share/zookeepr/core/0.1.0-af6482d3/zookeepr",
                "core",
                "connect"
            ]
            .map(OsString::from)
        );
        assert_eq!(Launch::native("/z".into()).deploy, None);
        assert_eq!(
            Launch::native("/z".into()).args,
            ["core", "connect"].map(OsString::from)
        );
    }

    #[test]
    fn decode_sorts_stream_frames() {
        let paint = PaintBegin {
            paint_seq: 1,
            cols: 10,
            rows: 2,
            history_lines: 0,
            recovery: false,
        };
        assert_eq!(
            decode(&Frame::paint_begin(7, &paint)),
            Ok(Item::Stream {
                stream: 7,
                frame: StreamFrame::PaintBegin(paint)
            })
        );
        assert_eq!(
            decode(&Frame::new(7, Kind::Data, b"hi".to_vec()).unwrap()),
            Ok(Item::Stream {
                stream: 7,
                frame: StreamFrame::Data(b"hi".to_vec())
            })
        );
        assert!(matches!(
            decode(&Frame::new(0, Kind::Msg, br#"{"id":1,"ok":{}}"#.to_vec()).unwrap()),
            Ok(Item::Msg(DaemonMsg::Response(_)))
        ));
    }

    /// Runs `future` on this thread, parked between polls: a push that wakes nobody hangs the test.
    fn block_on<T>(future: impl Future<Output = T>) -> T {
        struct Unpark(thread::Thread);
        impl std::task::Wake for Unpark {
            fn wake(self: Arc<Self>) {
                self.0.unpark();
            }
        }
        let waker = Waker::from(Arc::new(Unpark(thread::current())));
        let mut context = std::task::Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
                return value;
            }
            thread::park();
        }
    }

    #[test]
    fn inbox_batches_and_wakes() {
        let inbox = Inbox::default();
        let item = |link| Incoming {
            env: 0,
            link,
            item: Item::Ended(String::new()),
        };
        inbox.push(item(1));
        inbox.push(item(2));
        let batch = block_on(inbox.next());
        assert_eq!(batch.len(), 2);
        let other = inbox.clone();
        let t = thread::spawn(move || other.push(item(3)));
        let batch = block_on(inbox.next());
        t.join().unwrap();
        assert_eq!(batch, vec![item(3)]);
        assert!(inbox.drain().is_empty());
    }
}
