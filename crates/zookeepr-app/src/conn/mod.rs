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
//! A server's link runs one `ssh`, which puts the binary there and then is the bridge (`ssh_deploy.rs`).
//!
//! Every bridge (and the `app.activate` helper) starts through [`Launch::start`]: its stderr lines go to `app.log`
//! as `bridge[<env>] <line>` (M1.D2), and on Windows it runs windowless in the app's bridge job (M1.T13).

pub mod ask;
pub mod env;
mod inbox;
pub mod instance;
mod launch;
pub mod local_files;
pub mod mirror;
pub mod paste_path;
#[cfg(test)]
mod upgrade;

use std::hash::{BuildHasher as _, RandomState};
use std::io::{BufReader, BufWriter, Write as _};
use std::process::{ChildStdin, ChildStdout};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, LazyLock};
use std::thread;

use zookeepr_proto::app_ask::ANSWERS;
use zookeepr_proto::frame::{CloseReason, Frame, Kind, Origin, PaintBegin, Payload, SizeMsg, encode_msg, read_frame};
use zookeepr_proto::handshake::{Handshake, Hello, LOCAL_APP, PROTO, Role, SSH_APP};
use zookeepr_proto::model::EnvId;
use zookeepr_proto::msg::{DaemonMsg, Request, decode_daemon_msg};

use crate::ssh_deploy::{Session, Told};
use crate::vm::server::End;
pub use inbox::Inbox;
pub use launch::{Before, Launch, bin_name, locate_zookeepr, wsl_launch};
use launch::{Failed, Opened, Process, native_build};

/// The `build` this app reports in `hello`: its product version. What a link's core is held against is the build
/// of the `zookeepr` its bridge runs ([`Item::Build`]).
pub const BUILD: &str = env!("CARGO_PKG_VERSION");
/// Makes the id in an environment's `hello`s, another one in every run of the app: a core closes the older connection that
/// said the same. Two environments can reach one core (a server listed under two addresses), so each has its own.
static RUN: LazyLock<RandomState> = LazyLock::new(RandomState::new);
/// Reader and writer threads (PLAN §Threading model).
const THREAD_STACK: usize = 128 << 10;

/// The environment id and path an "Add project…" path goes to (M2.P7): a WSL UNC path to its distro with the Linux
/// path, other Windows paths to the native core, anything else to `selected` ([`crate::wsl::project_target`]). A
/// `windows_server` that is selected takes every path: a drive is its own there.
pub fn project_target(path: &str, selected: &str, windows_server: bool) -> (String, String) {
    if windows_server {
        return (selected.to_owned(), path.to_owned());
    }
    crate::wsl::project_target(path, selected)
}

/// A file the app chose (the Edit modal's `Choose image…`, M2.U5) as environment `env` reads it: a WSL distro gets
/// its Linux path over the distro's reported `automount_root` (`C:\x.png` → `/mnt/c/x.png`,
/// [`crate::wsl::windows_to_linux`]); a path it cannot map, and any path for another environment, stay as they are
/// (a server cannot read a file of this computer, so its icon is not chosen this way).
pub fn env_file_path(path: &str, env: &str, automount_root: Option<&str>) -> String {
    let root = automount_root.unwrap_or(crate::vm::wsl_id::DEFAULT_AUTOMOUNT_ROOT);
    match env.parse() {
        Ok(EnvId::Wsl(distro)) => crate::wsl::windows_to_linux(path, &distro, root).unwrap_or_else(|_| path.to_owned()),
        Ok(EnvId::Native | EnvId::Ssh(_)) | Err(_) => path.to_owned(),
    }
}

/// The distros that run now (boots nothing), `None` when that cannot be told.
pub use crate::wsl::running_distros;

/// The WSL registrations, now and after every change of them (read from the registry, which boots nothing).
pub use crate::wsl::watch_app as watch_distros;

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
    /// zookeepr is not on the server, and [`Link::answer_set_up`] has to say whether it may be.
    New,
    /// The program is being sent to a server, or to a distro without a percentage: how much of it is, in percent.
    Installing(u8),
    /// Why the link of a server is about to end, just before [`Item::Ended`]: whether it is tried again depends on it.
    Why(End),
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

/// The sending half of a link: frames queued for its writer thread. Sending on a link that ended is a no-op.
#[derive(Clone, Debug)]
pub struct Wire {
    tx: Sender<Vec<u8>>,
    queued: Arc<AtomicUsize>,
    wheel: Arc<AtomicBool>,
    /// What the core does not get while the harness only looks at what the app asks for.
    #[cfg(feature = "ui-test")]
    kept: Arc<std::sync::Mutex<Option<Vec<String>>>>,
}

impl Wire {
    pub fn new(tx: Sender<Vec<u8>>) -> Wire {
        Wire {
            tx,
            queued: Arc::default(),
            wheel: Arc::default(),
            #[cfg(feature = "ui-test")]
            kept: Arc::default(),
        }
    }

    /// From here on nothing reaches the core; what it would have been asked comes back, each request with what it is about.
    #[cfg(feature = "ui-test")]
    pub fn keep(&self) -> Vec<String> {
        let mut kept = self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.replace(Vec::new()).unwrap_or_default()
    }

    /// The bytes no writer has taken off the queue yet: a server that stops reading makes them grow.
    pub fn queued(&self) -> usize {
        self.queued.load(Ordering::Relaxed)
    }

    fn send(&self, bytes: Vec<u8>) {
        #[cfg(feature = "ui-test")]
        if self.kept.lock().is_ok_and(|kept| kept.is_some()) {
            return;
        }
        self.queued.fetch_add(bytes.len(), Ordering::Relaxed);
        // The writer is gone only when the link ended; the reader reports that.
        let _ = self.tx.send(bytes);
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

    /// The `hello` of a connection that is not an environment's link.
    pub fn hello(&self, role: Role) {
        self.say_hello(role, None, Vec::new());
    }

    /// The `hello` of environment `env`'s link.
    pub fn hello_app(&self, env: &str) {
        let app = format!("{:016x}", RUN.hash_one(env));
        let local = matches!(env.parse(), Ok(EnvId::Native | EnvId::Wsl(_)));
        let features = [ANSWERS, if local { LOCAL_APP } else { SSH_APP }];
        self.say_hello(Role::App, Some(app), features.map(str::to_owned).to_vec());
    }

    fn say_hello(&self, client: Role, app: Option<String>, features: Vec<String>) {
        self.msg(&Handshake::Hello(Hello {
            proto: PROTO,
            client,
            build: BUILD.to_owned(),
            features,
            caller: None,
            app,
        }));
    }

    pub fn request(&self, id: u64, method: &str, params: serde_json::Value) {
        #[cfg(feature = "ui-test")]
        if let Ok(Some(kept)) = self.kept.lock().as_deref_mut() {
            kept.push(format!("{method} {params}"));
            return;
        }
        self.msg(&Request {
            id,
            m: method.to_owned(),
            p: params,
        });
    }

    /// One logical input (≤ 1 MiB) as a single DATA frame.
    pub fn data(&self, stream: u32, bytes: &[u8]) {
        self.input(stream, Kind::Data, bytes);
    }

    /// As [`Self::data`], for input the user did not type; typed, as far as a core knows that has no frame for it.
    pub fn wheel(&self, stream: u32, bytes: &[u8]) {
        let kind = if self.wheel.load(Ordering::Relaxed) {
            Kind::Wheel
        } else {
            Kind::Data
        };
        self.input(stream, kind, bytes);
    }

    /// Whether the core of this link knows [`Kind::Wheel`] (`welcome.features`).
    pub fn takes_wheel(&self, takes: bool) {
        self.wheel.store(takes, Ordering::Relaxed);
    }

    fn input(&self, stream: u32, kind: Kind, bytes: &[u8]) {
        if let Ok(frame) = Frame::new(stream, kind, bytes.to_vec()) {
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
    /// A server's `ssh`.
    ssh: Option<CloseOnDrop>,
}

/// Ends a server's `ssh` that is still signing in or installing when its link is dropped.
#[derive(Debug)]
struct CloseOnDrop(Arc<Session>);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        self.0.close();
    }
}

impl Link {
    /// A link over an already running wire (tests drive the wire directly): no bridge process.
    pub fn adopted(wire: Wire) -> Link {
        Link {
            wire,
            pid: Arc::default(),
            ssh: None,
        }
    }

    /// [`Session::administrator`].
    pub fn administrator(&self) -> bool {
        self.ssh.as_ref().is_some_and(|ssh| ssh.0.administrator())
    }

    /// The user's answer to [`Item::New`].
    pub fn answer_set_up(&self, yes: bool) {
        if let Some(ssh) = &self.ssh {
            ssh.0.answer_set_up(yes);
        }
    }

    /// The bridge's pid once it runs; `None` while a WSL link still deploys (or for an adopted wire).
    pub fn pid(&self) -> Option<u32> {
        Some(self.pid.load(Ordering::Acquire)).filter(|&pid| pid != 0)
    }

    /// Spawns `launch` and its reader and writer threads; items reach `inbox` tagged `env`/`link`. A WSL or server launch
    /// deploys first on a starter thread (no pid until its bridge starts): frames sent meanwhile wait for the
    /// bridge, and a failed deploy or start arrives as [`Item::Ended`], a server's after its [`Item::Why`].
    pub fn spawn(launch: &Launch, inbox: &Inbox, env: usize, link: u64) -> std::io::Result<Link> {
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let wire = Wire::new(tx);
        let queued = Queued {
            rx,
            bytes: Arc::clone(&wire.queued),
        };
        let pid = Arc::new(AtomicU32::new(0));
        let Some(before) = &launch.deploy else {
            let (stdin, stdout, process) = Process::of(launch.start()?)?;
            pid.store(process.pid().unwrap_or_default(), Ordering::Release);
            let zookeepr = launch.zookeepr.clone();
            pump((stdin, stdout, process), queued, inbox, env, link, move || {
                zookeepr.as_deref().and_then(native_build)
            })?;
            return Ok(Link { wire, pid, ssh: None });
        };
        let session = Session::new(&launch.label);
        let ssh = matches!(before, Before::Server(_)).then(|| CloseOnDrop(Arc::clone(&session)));
        let is_server = ssh.is_some();
        let launch = launch.clone();
        let inbox = inbox.clone();
        let started_pid = pid.clone();
        thread::Builder::new()
            .name(format!("zk-conn-p{env}"))
            .stack_size(THREAD_STACK)
            .spawn(move || {
                let push = |item| inbox.push(Incoming { env, link, item });
                let started = launch
                    .open(&session, |told| {
                        push(match told {
                            Told::New => Item::New,
                            Told::Installing(percent) => Item::Installing(percent),
                        });
                    })
                    .and_then(|opened| {
                        let Opened {
                            stdin,
                            stdout,
                            process,
                            build,
                        } = opened;
                        let pid = process.pid().unwrap_or_default();
                        started_pid.store(pid, Ordering::Release);
                        tracing::info!(target: "deploy", "bridge[{}] link {link} started, pid {pid}", launch.label);
                        pump((stdin, stdout, process), queued, &inbox, env, link, move || Some(build)).map_err(|e| {
                            Failed {
                                text: e.to_string(),
                                end: is_server.then(|| End::Ssh(e.to_string())),
                            }
                        })
                    });
                if let Err(failed) = started {
                    tracing::warn!(target: "deploy", "{}", failed.text);
                    if let Some(end) = failed.end {
                        push(Item::Why(end));
                    }
                    push(Item::Ended(failed.text));
                }
            })?;
        Ok(Link { wire, pid, ssh })
    }
}

/// The frames of a [`Wire`], for its writer.
struct Queued {
    rx: mpsc::Receiver<Vec<u8>>,
    bytes: Arc<AtomicUsize>,
}

/// The writer and reader threads of a started bridge: frames from `queued` to its stdin, frames from its
/// stdout to `inbox`, after the [`Item::Build`] that `build` (run on the reader thread) knows.
fn pump(
    (stdin, stdout, process): (ChildStdin, ChildStdout, Process),
    queued: Queued,
    inbox: &Inbox,
    env: usize,
    link: u64,
    build: impl FnOnce() -> Option<String> + Send + 'static,
) -> std::io::Result<()> {
    thread::Builder::new()
        .name(format!("zk-conn-w{env}"))
        .stack_size(THREAD_STACK)
        .spawn(move || {
            let mut out = BufWriter::new(stdin);
            let write = |out: &mut BufWriter<ChildStdin>, bytes: Vec<u8>| {
                let ok = out.write_all(&bytes).is_ok();
                queued.bytes.fetch_sub(bytes.len(), Ordering::Relaxed);
                ok
            };
            while let Ok(bytes) = queued.rx.recv() {
                let mut ok = write(&mut out, bytes);
                // Coalesce what is already queued into one flush.
                while ok && let Ok(more) = queued.rx.try_recv() {
                    ok = write(&mut out, more);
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
            read_loop(process, stdout, &inbox, env, link);
        })?;
    Ok(())
}

fn read_loop(mut process: Process, stdout: ChildStdout, inbox: &Inbox, env: usize, link: u64) {
    let mut reader = BufReader::with_capacity(64 << 10, stdout);
    let mut answered = false;
    let why = loop {
        match read_frame(&mut reader, Origin::Daemon) {
            Ok(Some(frame)) => {
                if !answered {
                    answered = true;
                    process.answered();
                }
                match decode(&frame) {
                    Ok(item) => inbox.push(Incoming { env, link, item }),
                    Err(why) => break why,
                }
            }
            Ok(None) => break "the bridge closed its output".to_owned(),
            Err(err) => break err.to_string(),
        }
    };
    drop(reader);
    if let Some(end) = process.end() {
        inbox.push(Incoming {
            env,
            link,
            item: Item::Why(end),
        });
    }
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
        Payload::Credit(_) | Payload::Resize(_) | Payload::Focus(_) | Payload::Wheel(_) => {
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

    /// A core closes the older `app` connection with the same id, so this app says one on every link of an environment and
    /// another for the next, which may be the same core. Its management connections, which must not end the link, say none.
    #[test]
    fn every_link_of_an_environment_says_the_same_id() {
        let said = |hello: &dyn Fn(&Wire)| {
            let (tx, rx) = mpsc::channel();
            hello(&Wire::new(tx));
            let bytes: Vec<u8> = rx.recv().unwrap();
            let frame = read_frame(&mut &bytes[..], Origin::Client).unwrap().unwrap();
            let msg: serde_json::Value = serde_json::from_slice(frame.payload()).unwrap();
            msg["hello"].clone()
        };
        let app = |hello: &dyn Fn(&Wire)| said(hello)["app"].as_str().map(str::to_owned);
        let features = |hello: &dyn Fn(&Wire)| said(hello)["features"].clone();
        let first = app(&|wire| wire.hello_app("ssh:box"));
        assert!(first.as_ref().is_some_and(|id| !id.is_empty()), "{first:?}");
        assert_eq!(app(&|wire| wire.hello_app("ssh:box")), first);
        assert_ne!(app(&|wire| wire.hello_app("ssh:box-2")), first);
        assert_eq!(app(&|wire| wire.hello(Role::Cli)), None);
        // Only such a link is asked what a terminal wants of the app.
        assert_eq!(
            features(&|wire| wire.hello_app("ssh:box")),
            serde_json::json!([ANSWERS, SSH_APP])
        );
        for env in ["native", "wsl:Ubuntu"] {
            assert_eq!(
                features(&|wire| wire.hello_app(env)),
                serde_json::json!([ANSWERS, LOCAL_APP])
            );
        }
        assert_eq!(features(&|wire| wire.hello(Role::Cli)), serde_json::json!([]));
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
        use std::ffi::OsString;

        use crate::wsl_deploy::Deploy;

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

    /// What no writer takes off the queue is counted, in bytes.
    #[test]
    fn a_wire_counts_what_waits_on_it() {
        let (tx, rx) = mpsc::channel();
        let wire = Wire::new(tx);
        assert_eq!(wire.queued(), 0);
        wire.data(3, &[0; 5000]);
        wire.close(3);
        let waiting: usize = rx.try_iter().map(|bytes| bytes.len()).sum();
        assert!(waiting > 5000);
        assert_eq!(wire.queued(), waiting);
    }

    #[test]
    fn added_paths_go_to_the_environment_that_reads_them() {
        assert_eq!(
            project_target(r"\\wsl$\Ubuntu\home\x", "native", false),
            ("wsl:Ubuntu".into(), "/home/x".into())
        );
        assert_eq!(
            project_target("/srv/repo", "wsl:Arch", false),
            ("wsl:Arch".into(), "/srv/repo".into())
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
}
