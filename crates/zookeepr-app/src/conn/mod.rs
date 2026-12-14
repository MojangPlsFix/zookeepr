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
//! layout: both ship side by side). WSL environments are reached with `wsl.exe -d <distro> --exec <deployed
//! zookeepr> core connect` once their core is deployed (M1.W2); until then they stay "not deployed".
//!
//! Every bridge (and the `app.activate` helper) starts through [`Launch::start`]: its stderr lines go to `app.log`
//! as `bridge[<env>] <line>` (M1.D2), and on Windows it runs windowless in the app's bridge job (M1.T13).

pub mod env;
pub mod instance;
pub mod mirror;

use std::collections::VecDeque;
use std::ffi::OsString;
use std::future::poll_fn;
use std::io::{BufRead as _, BufReader, BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Poll, Waker};
use std::thread;

use zookeepr_proto::frame::{CloseReason, Frame, Kind, Origin, PaintBegin, Payload, SizeMsg, encode_msg, read_frame};
use zookeepr_proto::handshake::{Handshake, Hello, PROTO, Role};
use zookeepr_proto::msg::{DaemonMsg, Request, decode_daemon_msg};

/// The `build` this app reports in `hello`.
pub const BUILD: &str = env!("CARGO_PKG_VERSION");
/// Reader and writer threads (PLAN §Threading model).
const THREAD_STACK: usize = 128 << 10;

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
}

impl Launch {
    /// `<zookeepr> core connect` for the native environment.
    pub fn native(zookeepr: PathBuf) -> Launch {
        Launch {
            label: "native".to_owned(),
            program: zookeepr,
            args: vec!["core".into(), "connect".into()],
            env: Vec::new(),
            clear_env: false,
        }
    }

    /// `wsl.exe -d <distro> --exec <zookeepr> core connect`, for a distro whose core is deployed at `zookeepr`.
    pub fn wsl(distro: &str, zookeepr: &str) -> Launch {
        Launch {
            label: distro.to_owned(),
            program: "wsl.exe".into(),
            args: ["-d", distro, "--exec", zookeepr, "core", "connect"]
                .into_iter()
                .map(OsString::from)
                .collect(),
            env: Vec::new(),
            clear_env: false,
        }
    }

    /// The command, with piped stdio.
    pub fn command(&self) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.args);
        if self.clear_env {
            cmd.env_clear();
        }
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
    /// EOF, a read error or an undecodable frame: the link is over.
    Ended(String),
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
    pub pid: u32,
}

impl Link {
    /// Spawns `launch` and its reader and writer threads; items reach `inbox` tagged `env`/`link`.
    pub fn spawn(launch: &Launch, inbox: &Inbox, env: usize, link: u64) -> std::io::Result<Link> {
        let mut child = launch.start()?;
        let pid = child.id();
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::other("the bridge has no stdio pipes"));
        };
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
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
            .spawn(move || read_loop(child, stdout, &inbox, env, link))?;
        Ok(Link {
            wire: Wire::new(tx),
            pid,
        })
    }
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
        Payload::Msg(bytes) => {
            return decode_daemon_msg(bytes).map(Item::Msg).map_err(|bad| bad.error.message);
        }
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

    #[test]
    fn wsl_launch_execs_the_deployed_core() {
        let launch = Launch::wsl("Ubuntu", "/home/u/.local/share/zookeepr/bin/zookeepr");
        assert_eq!(launch.program, PathBuf::from("wsl.exe"));
        assert_eq!(
            launch.args,
            [
                "-d",
                "Ubuntu",
                "--exec",
                "/home/u/.local/share/zookeepr/bin/zookeepr",
                "core",
                "connect"
            ]
            .map(OsString::from)
        );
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
        let batch = gpui::block_on(inbox.next());
        assert_eq!(batch.len(), 2);
        let other = inbox.clone();
        let t = thread::spawn(move || other.push(item(3)));
        let batch = gpui::block_on(inbox.next());
        t.join().unwrap();
        assert_eq!(batch, vec![item(3)]);
        assert!(inbox.drain().is_empty());
    }
}
