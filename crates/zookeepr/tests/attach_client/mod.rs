//! A test client of the in-process daemon over its real socket, keeping a `zookeepr-vt` mirror per attach stream
//! the way the app does (M1.T9, M1.T10): `PAINT_BEGIN` replaces the mirror with a fresh one at the painted size,
//! paint and live `DATA` are parsed into it, `SIZE_APPLIED` resizes it, and live bytes are credited (or not).
//!
//! Frames are read by a background thread, so every wait has a deadline without ever cutting a frame. Every
//! protocol rule a viewer can check on its own is asserted as frames arrive: no live byte before the first
//! `PAINT_END`, no `PAINT_BEGIN` before the outstanding `PAINT_END`, matching `paint_seq`s, no frame after `CLOSE`.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::io::{BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use zookeepr::core::info::{DaemonInfo, env_info};
use zookeepr::ipc::clock::DaemonClock;
use zookeepr::ipc::server::{Config, CoreLock, Lifecycle, Server};
use zookeepr::layout::{RealFacts, current_platform, prepare_run_dir};
use zookeepr_proto::frame::{
    CloseReason, Frame, Kind, LIVE_BACKLOG_MAX, Origin, PaintBegin, Payload, SizeMsg, read_frame,
};
use zookeepr_proto::handshake::{PROTO, Persistence};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::layout::{Env, Inputs, Layout, resolve};
use zookeepr_proto::mgmt::StartClass;
use zookeepr_proto::msg::{DaemonMsg, Event, Reply, decode_daemon_msg};
use zookeepr_vt::{Cell, Hooks, Terminal};

/// Deadline for anything whose timing is not under test.
pub const PATIENCE: Duration = Duration::from_secs(30);

/// The cells of a viewer's mirror in pixels. Pictures show only where they have a size.
const CELL: (u32, u32) = (10, 20);

/// A shell that runs each line it reads, with no echo and no prompt. It sets the title `ready` once echo is off,
/// so input sent after that is never echoed.
pub const EVAL: &str = "stty -echo; printf '\\033]2;ready\\007'; while read -r cmd; do eval \"$cmd\"; done";

/// A temp `ZOOKEEPR_HOME` with its layout, plus a working directory for terminals.
pub struct Home {
    root: PathBuf,
    pub layout: Layout,
}

impl Home {
    pub fn new() -> Home {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "zkat-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("work")).expect("home");
        let mut env = Env::new();
        env.insert("ZOOKEEPR_HOME", root.to_str().expect("utf-8 temp dir"));
        let layout = resolve(&Inputs {
            platform: current_platform(),
            env: &env,
            cwd: "/",
            facts: &RealFacts::new(),
        })
        .expect("layout");
        std::fs::create_dir_all(&layout.state).expect("state dir");
        prepare_run_dir(&layout).expect("run dir");
        Home { root, layout }
    }

    /// The terminals' working directory.
    pub fn work(&self) -> PathBuf {
        self.root.join("work")
    }

    pub fn serve(&self) -> Server {
        Server::start(self.lock(), self.config()).expect("serve")
    }

    /// [`Home::serve`] with the daemon's timer thread (idle exit, coalesced VT reports).
    pub fn serve_daemon(&self) -> Server {
        let life = Lifecycle {
            clock: Arc::new(DaemonClock::real()),
            live_terminals: 0,
            pending: 0,
        };
        Server::start_daemon(self.lock(), self.config(), life).expect("serve")
    }

    fn lock(&self) -> CoreLock {
        CoreLock::try_acquire(&self.layout.core_lock())
            .expect("lock")
            .expect("free")
    }

    fn config(&self) -> Config {
        let home = self.work();
        let info = DaemonInfo {
            proto: PROTO,
            build: "0.0.0-test".to_owned(),
            pid: std::process::id(),
            started_ms: 1,
            env: env_info(self.layout.platform, None, home.to_str().expect("utf-8"), None, 1000),
            start_class: StartClass::Clean,
            rebooted: false,
            safe_mode: false,
            logout_ends: false,
            persistence: Persistence::Durable,
            features: Vec::new(),
            warnings: Vec::new(),
            paths: Map::new(),
        };
        Config {
            socket: self.layout.socket.clone(),
            queue_cap: 8 << 20,
            info,
        }
    }

    /// A raw connection that has said `hello` as `role` and read the welcome.
    pub fn raw(&self, role: &str) -> UnixStream {
        let mut sock = UnixStream::connect(&self.layout.socket).expect("connect");
        sock.set_read_timeout(Some(PATIENCE)).expect("timeout");
        write_msg(&mut sock, &json!({"hello":{"proto":PROTO,"client":role,"build":"t"}}));
        let frame = read_frame(&mut sock, Origin::Daemon).expect("read").expect("welcome");
        assert!(matches!(decode_daemon_msg(frame.payload()), Ok(DaemonMsg::Welcome(_))));
        sock
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub fn write_msg(sock: &mut UnixStream, msg: &Value) {
    let bytes = serde_json::to_vec(msg).expect("json");
    sock.write_all(&Frame::new(0, Kind::Msg, bytes).expect("frame").to_bytes())
        .expect("send");
}

/// `printf` source for `bytes`: every byte as an octal escape, so any split sequence passes through the shell.
pub fn printf(bytes: &[u8]) -> String {
    let escaped: String = bytes.iter().map(|b| format!("\\{b:03o}")).collect();
    format!("printf '{escaped}'\n")
}

/// What a viewer must agree on with the daemon: every active cell, the cursor, the active screen, the title and
/// the text of history plus screen.
#[derive(Debug, PartialEq, Eq)]
pub struct Screen {
    pub size: (u16, u16),
    pub cells: Vec<Cell>,
    pub cursor: (u16, u16),
    pub alt: bool,
    pub title: String,
    pub text: String,
}

pub fn screen(t: &Terminal) -> Screen {
    let (cols, rows) = t.size().expect("size");
    let cells = (0..u32::from(rows))
        .flat_map(|y| (0..cols).map(move |x| (x, y)))
        .map(|(x, y)| t.cell(x, y).expect("cell"))
        .collect();
    Screen {
        size: (cols, rows),
        cells,
        cursor: t.cursor().expect("cursor"),
        alt: t.is_alt_screen().expect("alt"),
        title: t.title().expect("title"),
        text: t.read_text(1_000_000).expect("text"),
    }
}

/// [`screen`] without the history text: what a recovery paint (no history) must reproduce.
pub fn visible(t: &Terminal) -> Screen {
    Screen {
        text: String::new(),
        ..screen(t)
    }
}

/// The daemon's screen of terminal `id`.
pub fn daemon(server: &Server, id: &TerminalId) -> Screen {
    server.terminals().with_vt(id, screen).expect("terminal")
}

/// One attach stream as the app keeps it.
pub struct Viewer {
    pub stream: u32,
    pub mirror: Option<Terminal>,
    pub painting: bool,
    pub paints: Vec<PaintBegin>,
    pub paint_ends: usize,
    /// Paint bytes of the current or last paint.
    pub paint_bytes: usize,
    /// Live bytes received, in total.
    pub live: usize,
    /// Live bytes received and not credited yet.
    pub uncredited: usize,
    /// The most uncredited live bytes ever held.
    pub peak_uncredited: usize,
    /// Credit every live byte as it arrives.
    pub crediting: bool,
    pub sizes: Vec<SizeMsg>,
    pub closed: Option<Option<CloseReason>>,
    /// Frame kinds in arrival order.
    pub kinds: Vec<Kind>,
    /// The last live bytes (up to 4 KiB).
    pub tail: Vec<u8>,
}

impl Viewer {
    pub fn new(stream: u32) -> Viewer {
        Viewer {
            stream,
            mirror: None,
            painting: false,
            paints: Vec::new(),
            paint_ends: 0,
            paint_bytes: 0,
            live: 0,
            uncredited: 0,
            peak_uncredited: 0,
            crediting: true,
            sizes: Vec::new(),
            closed: None,
            kinds: Vec::new(),
            tail: Vec::new(),
        }
    }

    /// The last complete line of live output, without its line end.
    pub fn last_line(&self) -> String {
        let text = String::from_utf8_lossy(&self.tail);
        let mut lines = text.rsplit("\r\n");
        lines.next();
        lines.next().unwrap_or_default().to_owned()
    }

    pub fn mirror(&self) -> &Terminal {
        self.mirror.as_ref().expect("painted")
    }

    /// Whether a paint completed and no paint is outstanding.
    pub fn live_now(&self) -> bool {
        self.paint_ends > 0 && !self.painting
    }

    /// How many paints stood in for a dropped backlog.
    pub fn recoveries(&self) -> usize {
        self.paints.iter().filter(|p| p.recovery).count()
    }

    /// Applies one frame; returns the live bytes to credit now.
    pub fn apply(&mut self, frame: &Frame) -> Option<u32> {
        assert!(
            self.closed.is_none(),
            "stream {}: {:?} after CLOSE",
            self.stream,
            frame.kind()
        );
        self.kinds.push(frame.kind());
        match frame.parse_payload().expect("payload") {
            Payload::PaintBegin(begin) => {
                assert!(!self.painting, "PAINT_BEGIN before the outstanding PAINT_END");
                assert_eq!(begin.paint_seq, self.paints.len() as u64 + 1, "paint_seq");
                let mut mirror = Terminal::new(begin.cols, begin.rows, Hooks::new()).expect("mirror");
                mirror.enable_pictures().expect("pictures");
                mirror.resize(begin.cols, begin.rows, CELL.0, CELL.1).expect("cells");
                self.mirror = Some(mirror);
                self.painting = true;
                self.paint_bytes = 0;
                self.paints.push(begin);
            }
            Payload::PaintEnd(end) => {
                assert!(self.painting, "PAINT_END without PAINT_BEGIN");
                assert_eq!(Some(end.paint_seq), self.paints.last().map(|p| p.paint_seq));
                self.painting = false;
                self.paint_ends += 1;
            }
            Payload::Data(bytes) => {
                let mirror = self.mirror.as_mut().expect("no live byte precedes the first paint");
                mirror.write(bytes);
                if self.painting {
                    self.paint_bytes += bytes.len();
                } else {
                    assert!(bytes.len() <= 64 << 10, "live DATA chunk of {} bytes", bytes.len());
                    self.live += bytes.len();
                    self.tail.extend_from_slice(bytes);
                    let over = self.tail.len().saturating_sub(4096);
                    self.tail.drain(..over);
                    self.uncredited += bytes.len();
                    self.peak_uncredited = self.peak_uncredited.max(self.uncredited);
                    if self.crediting {
                        let n = self.uncredited;
                        self.uncredited = 0;
                        return Some(u32::try_from(n).expect("credit"));
                    }
                }
            }
            Payload::SizeApplied(size) => {
                assert!(!self.painting, "SIZE_APPLIED inside a paint");
                let mirror = self.mirror.as_mut().expect("painted");
                mirror.resize(size.cols, size.rows, CELL.0, CELL.1).expect("resize");
                self.sizes.push(size);
            }
            Payload::Close(reason) => self.closed = Some(reason),
            other => panic!("unexpected {other:?}"),
        }
        None
    }
}

enum In {
    Msg(DaemonMsg),
    Stream(Frame),
}

/// A welcomed connection with a frame reader thread.
pub struct Client {
    sock: UnixStream,
    rx: Receiver<In>,
    next_id: u64,
    pub viewers: BTreeMap<u32, Viewer>,
    /// Frames on streams with no viewer (detached or never attached).
    pub stray: Vec<(u32, Kind)>,
    /// Events received (after `events.subscribe`).
    pub events: Vec<Event>,
}

impl Client {
    pub fn connect(home: &Home, role: &str) -> Client {
        let sock = home.raw(role);
        let mut reader = BufReader::with_capacity(256 << 10, sock.try_clone().expect("clone"));
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            while let Ok(Some(frame)) = read_frame(&mut reader, Origin::Daemon) {
                let item = if frame.kind() == Kind::Msg {
                    In::Msg(decode_daemon_msg(frame.payload()).expect("daemon message"))
                } else {
                    In::Stream(frame)
                };
                if tx.send(item).is_err() {
                    return;
                }
            }
        });
        Client {
            sock,
            rx,
            next_id: 0,
            viewers: BTreeMap::new(),
            stray: Vec::new(),
            events: Vec::new(),
        }
    }

    pub fn send(&mut self, frame: &Frame) {
        self.sock.write_all(&frame.to_bytes()).expect("send");
    }

    /// One logical input on `stream`.
    pub fn input(&mut self, stream: u32, bytes: &[u8]) {
        self.send(&Frame::new(stream, Kind::Data, bytes.to_vec()).expect("input"));
    }

    pub fn resize(&mut self, stream: u32, seq: u32, cols: u16, rows: u16) {
        self.send(&Frame::resize(stream, SizeMsg { seq, cols, rows }));
    }

    /// Detaches `stream`.
    pub fn detach(&mut self, stream: u32) {
        self.send(&Frame::close(stream, None));
        self.viewers.remove(&stream);
    }

    /// Credits what `stream` holds uncredited.
    pub fn credit_all(&mut self, stream: u32) {
        let viewer = self.viewers.get_mut(&stream).expect("viewer");
        let n = std::mem::take(&mut viewer.uncredited);
        if n > 0 {
            self.send(&Frame::credit(stream, u32::try_from(n).expect("credit")));
        }
    }

    fn handle(&mut self, item: In) -> Option<DaemonMsg> {
        match item {
            In::Msg(DaemonMsg::Event(event)) => {
                self.events.push(event);
                None
            }
            In::Msg(msg) => Some(msg),
            In::Stream(frame) => {
                let stream = frame.stream();
                match self.viewers.get_mut(&stream) {
                    Some(viewer) => {
                        if let Some(n) = viewer.apply(&frame) {
                            self.send(&Frame::credit(stream, n));
                        }
                    }
                    None => self.stray.push((stream, frame.kind())),
                }
                None
            }
        }
    }

    /// Request `m` → its reply, applying stream frames that arrive meanwhile.
    pub fn call(&mut self, m: &str, p: Value) -> Reply {
        self.next_id += 1;
        let id = self.next_id;
        write_msg(&mut self.sock, &json!({"id":id,"m":m,"p":p}));
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let item = self.rx.recv_timeout(left).unwrap_or_else(|err| panic!("{m}: {err}"));
            if let Some(DaemonMsg::Response(r)) = self.handle(item)
                && r.id == id
            {
                return r.reply;
            }
        }
    }

    pub fn ok(&mut self, m: &str, p: Value) -> Value {
        match self.call(m, p) {
            Reply::Ok(v) => v,
            other => panic!("{m}: {other:?}"),
        }
    }

    /// A terminal running `sh -c script` in `home`'s work dir.
    pub fn terminal(&mut self, home: &Home, script: &str) -> TerminalId {
        let made = self.ok("terminal.new", json!({"argv":["sh","-c",script],"cwd":home.work()}));
        serde_json::from_value(made["id"].clone()).expect("id")
    }

    /// A terminal running `prefix`, then [`EVAL`]; returns once the shell reads its input with echo off.
    pub fn shell(&mut self, home: &Home, server: &Server, prefix: &str) -> TerminalId {
        let id = self.terminal(home, &format!("{prefix}{EVAL}"));
        eventually("the shell", || {
            server
                .terminals()
                .with_vt(&id, |vt| vt.title().unwrap_or_default() == "ready")
                .unwrap_or(false)
        });
        id
    }

    /// Runs `cmd` in an [`EVAL`] shell through stream `ctrl` and waits until the daemon parsed its `out` bytes of
    /// output (`ctrl` received them live). No more than the core keeps for a viewer that stands still: beyond that a
    /// repaint takes their place, and they never come (D23).
    pub fn run(&mut self, ctrl: u32, cmd: &str, out: usize) {
        assert!(out <= LIVE_BACKLOG_MAX, "{out} bytes may be dropped for a repaint");
        let before = self.viewer(ctrl).live;
        self.input(ctrl, cmd.as_bytes());
        self.until_live(ctrl, before + out);
    }

    /// Attaches to `id`; the viewer credits by default.
    pub fn attach(&mut self, id: &TerminalId, cols: u16, rows: u16, owner: bool) -> u32 {
        self.next_id += 1;
        let request = self.next_id;
        let p = json!({"id":id,"cols":cols,"rows":rows,"owner":owner});
        write_msg(&mut self.sock, &json!({"id":request,"m":"terminal.attach","p":p}));
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let item = self.rx.recv_timeout(left).expect("attach reply");
            if let Some(DaemonMsg::Response(r)) = self.handle(item)
                && r.id == request
            {
                let Reply::Ok(v) = r.reply else {
                    panic!("attach: {:?}", r.reply)
                };
                let stream = u32::try_from(v["stream"].as_u64().expect("stream")).expect("u32");
                assert_ne!(stream, 0);
                self.viewers.insert(stream, Viewer::new(stream));
                return stream;
            }
        }
    }

    pub fn viewer(&self, stream: u32) -> &Viewer {
        &self.viewers[&stream]
    }

    pub fn viewer_mut(&mut self, stream: u32) -> &mut Viewer {
        self.viewers.get_mut(&stream).expect("viewer")
    }

    /// Applies frames until `done` holds; panics after [`PATIENCE`].
    pub fn until(&mut self, what: &str, mut done: impl FnMut(&Client) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        while !done(self) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(item) => {
                    self.handle(item);
                }
                Err(RecvTimeoutError::Timeout) => panic!("timed out waiting for {what}{}", self.standing()),
                Err(RecvTimeoutError::Disconnected) => panic!("connection closed waiting for {what}"),
            }
        }
    }

    /// Where every stream stands, for a wait that failed: what came, what is owed, and the screen it shows.
    fn standing(&self) -> String {
        let mut out = String::new();
        for (stream, v) in &self.viewers {
            let text = v.mirror.as_ref().map(|m| m.read_text(5));
            out += &format!(
                "\nstream {stream}: {} live bytes, {} uncredited (at most {}), {} paints ({} recoveries, {} ended), \
                 closed {:?}, last frame {:?}, last lines {text:?}",
                v.live,
                v.uncredited,
                v.peak_uncredited,
                v.paints.len(),
                v.recoveries(),
                v.paint_ends,
                v.closed,
                v.kinds.last(),
            );
        }
        out
    }

    /// Applies whatever arrives within `quiet`; returns whether anything did.
    pub fn drain_for(&mut self, quiet: Duration) -> bool {
        let mut any = false;
        while let Ok(item) = self.rx.recv_timeout(quiet) {
            self.handle(item);
            any = true;
        }
        any
    }

    /// Applies frames until stream `stream` has received `bytes` live bytes in total. A recovery paint meanwhile fails
    /// it at once: the bytes it stands for never come.
    pub fn until_live(&mut self, stream: u32, bytes: usize) {
        let recoveries = self.viewer(stream).recoveries();
        self.until(&format!("{bytes} live bytes on stream {stream}"), |c| {
            c.viewer(stream).live >= bytes || c.viewer(stream).recoveries() > recoveries
        });
        assert_eq!(
            self.viewer(stream).live,
            bytes,
            "live bytes on stream {stream}{}",
            self.standing()
        );
    }

    /// Applies frames until stream `stream` has a completed paint and no outstanding one.
    pub fn until_painted(&mut self, stream: u32) {
        self.until("PAINT_END", |c| c.viewer(stream).live_now());
    }
}

/// Polls `check` every 5 ms until it holds; panics after [`PATIENCE`].
pub fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// A deterministic xorshift generator for seeded interleavings.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// Uniform in `lo..=hi`.
    pub fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.next() % (hi - lo + 1)
    }
}

/// `path`'s file text, empty while it does not exist.
pub fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}
