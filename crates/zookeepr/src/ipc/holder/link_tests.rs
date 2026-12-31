use std::cell::Cell;
use std::path::PathBuf;
use std::sync::mpsc::RecvTimeoutError;

use zookeepr_proto::frame::{CloseReason, Decoder, Origin, Payload};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::layout::{Platform, ProviderRoots, SkillRoots, SocketSource};
use zookeepr_proto::msg::{InputRejected, Scrollback};
use zookeepr_vt::Hooks;

use super::*;
use crate::pty::Spawn;
use crate::term::attach::{Key, Outlet};
use crate::term::{Session, Sink, VtEvent};

thread_local! {
    /// The prefix of the thread whose next start from this test thread fails.
    static FAIL_START: Cell<Option<&'static str>> = const { Cell::new(None) };
}

/// Runs `run` while the OS refuses this thread the next start of a thread named `prefix…`.
pub(crate) fn with_failing_start<T>(prefix: &'static str, run: impl FnOnce() -> T) -> T {
    FAIL_START.set(Some(prefix));
    let ran = run();
    FAIL_START.set(None);
    ran
}

/// A terminal a holder runs that nobody claimed yet, and the sockets of its link.
pub(crate) fn held_terminal(name: &str) -> (Held, Pair) {
    let pair = Pair::new();
    let held = unclaimed(&Arc::new(link(&pair.core)), 1, name, false);
    (held, pair)
}

/// Terminal `name` as a starting core takes it over from a holder whose welcome says it runs, or ended with `exit`.
pub(crate) fn welcomed_terminal(name: &str, exit: Option<i32>) -> (Held, Pair) {
    let pair = Pair::new();
    let holders = holders(&Arc::new(link(&pair.core)));
    lock(&holders.links).clear();
    let mut bytes = welcome(vec![listed(name, exit)]);
    bytes.extend(proto::frame(proto::TAIL, 1, &[]));
    let mut holder = platform::sys_try_clone(&pair.holder).expect("clone");
    let welcoming = thread::spawn(move || {
        let hello = proto::read(&mut holder).expect("a frame").expect("not closed");
        assert_eq!(hello.kind, proto::HELLO);
        holder.write_all(&bytes).expect("welcome");
    });
    let core = platform::sys_try_clone(&pair.core).expect("clone");
    let taken = holders.take_over("abc123", core, "token").expect("taken over");
    welcoming.join().expect("holder");
    let Reached::Taken(mut held) = taken else {
        panic!("another wire version");
    };
    (held.remove(0), pair)
}

/// The holder's `exited` frame for `held`, ended with `code`.
pub(crate) fn report_exit(held: &Held, code: i32) {
    let exit = ExitMsg {
        code: Some(code),
        signal: None,
    };
    on_frame(&held.link, parse_frame(&proto::json(proto::EXITED, held.id, &exit)));
}

/// Stands in for the OS refusing thread `name`.
pub(super) fn thread_start(name: &str) -> io::Result<()> {
    match FAIL_START.get() {
        Some(prefix) if name.starts_with(prefix) => Err(io::Error::other("injected thread start failure")),
        _ => Ok(()),
    }
}

/// The delivery and the writer thread of a held terminal.
const IO_THREADS: [&str; 2] = ["pty-r-", "pty-w-"];

/// What the daemon heard, in order, with what the sessions did.
#[derive(Default)]
struct Recorder(Arc<Mutex<Vec<&'static str>>>);

impl Events for Recorder {
    fn lost(&self, _lost: &Lost) -> bool {
        lock(&self.0).push("lost");
        true
    }

    fn resume(&self) {
        lock(&self.0).push("resume");
    }
}

/// A connected pair of sockets in a directory of its own (removed on drop).
pub(crate) struct Pair {
    core: Stream,
    holder: Stream,
    /// The last: Windows keeps the socket's file while an end is open.
    dir: Dir,
}

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Pair {
    fn new() -> Pair {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("zk-link-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("h");
        let dir = Dir(dir);
        let listener = platform::sys_bind_owner_only(&path).expect("bind");
        let core = platform::sys_connect(&path).expect("connect");
        let holder = platform::sys_accept(&listener).expect("accept");
        Pair { core, holder, dir }
    }
}

fn link(stream: &Stream) -> Link {
    Link {
        pid: 0,
        key: "abc123".to_owned(),
        build: "test".to_owned(),
        unit: None,
        current: AtomicBool::new(true),
        clears: false,
        writer: Mutex::new(platform::sys_try_clone(stream).expect("clone")),
        reader: platform::sys_try_clone(stream).expect("clone"),
        slots: Mutex::default(),
        next: AtomicU32::new(2),
        waiting: Mutex::default(),
        acks: Mutex::default(),
        handover: Mutex::new(Handover::Open),
        changed: Condvar::new(),
        dead: AtomicBool::new(false),
        leaving: Arc::default(),
    }
}

/// The names the daemon heard lost, while the computer shuts down.
#[derive(Default)]
struct Names(Arc<Mutex<Vec<String>>>);

impl Events for Names {
    fn lost(&self, lost: &Lost) -> bool {
        lock(&self.0).extend(lost.names.iter().cloned());
        false
    }

    fn resume(&self) {
        lock(&self.0).push("resumed".to_owned());
    }
}

fn unclaimed(link: &Arc<Link>, id: u32, name: &str, ended: bool) -> Held {
    let (tx, rx) = mpsc::sync_channel(CHANNEL);
    let end = Arc::new(OnceLock::new());
    if ended {
        let _ = end.set(Exit {
            code: Some(0),
            signal: None,
        });
    }
    lock(&link.slots).insert(
        id,
        Slot {
            name: name.to_owned(),
            tx,
            unclaimed: true,
            end: Arc::clone(&end),
        },
    );
    Held {
        link: Arc::clone(link),
        id,
        name: name.to_owned(),
        pid: 100 + id,
        size: Size::new(80, 24),
        end,
        tail: Vec::new(),
        raw_offset: 0,
        saved_offset: 0,
        screen: None,
        previous: Previous::Crash,
        rx,
    }
}

#[test]
fn a_holder_that_dies_before_the_adoption_loses_its_unclaimed_terminals() {
    let pair = Pair::new();
    let link = Arc::new(link(&pair.core));
    let waiting = unclaimed(&link, 1, "t_waiting", false);
    let ended = unclaimed(&link, 2, "t_ended", true);
    let names = Names::default();
    let heard = Arc::clone(&names.0);
    let events: OnceLock<Arc<dyn Events>> = OnceLock::new();
    let _ = events.set(Arc::new(names));
    let reader = platform::sys_try_clone(&pair.core).expect("clone");
    let reading = Arc::clone(&link);
    let read_thread = thread::spawn(move || read(&reading, reader, &events));
    platform::sys_shutdown(&pair.holder).expect("shutdown");
    read_thread.join().expect("reader");
    // Its record becomes lost, not exited; the one whose end came first was not lost. Nothing resumes in a shutdown.
    assert_eq!(*lock(&heard), ["t_waiting"]);
    // Adopting it now fails as a loss instead of showing a terminal that then records an ordinary end.
    let adopted = Remote::adopt(waiting, |_| {}, |_| {}, Vec::new());
    assert_eq!(adopted.err().map(|err| err.kind()), Some(io::ErrorKind::NotConnected));
    drop(ended);
}

#[test]
fn an_end_that_came_before_the_adoption_is_delivered_once_adopted() {
    let pair = Pair::new();
    let link = Arc::new(link(&pair.core));
    let held = unclaimed(&link, 3, "t_quick", false);
    let exit = ExitMsg {
        code: Some(3),
        signal: None,
    };
    on_frame(&link, parse_frame(&proto::json(proto::EXITED, 3, &exit)));
    assert!(
        lock(&link.slots).get(&3).is_some_and(|slot| slot.end.get().is_some()),
        "kept until adopted"
    );
    let (ended, got) = mpsc::channel();
    let remote = Remote::adopt(
        held,
        |_| {},
        move |exit| {
            let _ = ended.send(exit);
        },
        Vec::new(),
    )
    .expect("adopted");
    let exit = got.recv_timeout(Duration::from_secs(5)).expect("the end");
    assert_eq!(exit.code, Some(3));
    assert!(lock(&link.slots).get(&3).is_none(), "nothing more comes for it");
    drop(remote);
}

#[test]
fn a_drained_holder_that_exits_is_no_loss() {
    // AC-ERR-08: after an update the old holder ends with its last terminal.
    let lost_with = |current: bool, terminals: u32| {
        let pair = Pair::new();
        let link = Arc::new(link(&pair.core));
        link.current.store(current, Ordering::Release);
        let _held: Vec<Held> = (0..terminals).map(|id| unclaimed(&link, id, "t", false)).collect();
        let recorder = Recorder::default();
        let log = Arc::clone(&recorder.0);
        let events: OnceLock<Arc<dyn Events>> = OnceLock::new();
        let _ = events.set(Arc::new(recorder));
        let reader = platform::sys_try_clone(&pair.core).expect("clone");
        platform::sys_shutdown(&pair.holder).expect("shutdown");
        read(&link, reader, &events);
        !lock(&log).is_empty()
    };
    assert!(!lost_with(false, 0));
    assert!(lost_with(false, 1), "it still ran one");
    assert!(lost_with(true, 0), "nobody told it to end");
}

fn parse_frame(bytes: &[u8]) -> Frame {
    proto::read(&mut &bytes[..]).expect("a frame").expect("not empty")
}

#[test]
fn a_lost_holders_sessions_end_before_the_resume_plans_them() {
    let pair = Pair::new();
    let link = Arc::new(link(&pair.core));
    let (tx, rx) = mpsc::sync_channel(CHANNEL);
    lock(&link.slots).insert(
        1,
        Slot {
            name: "t".to_owned(),
            tx,
            unclaimed: false,
            end: Arc::default(),
        },
    );
    let recorder = Recorder::default();
    let log = Arc::clone(&recorder.0);
    let events: OnceLock<Arc<dyn Events>> = OnceLock::new();
    let _ = events.set(Arc::new(recorder));
    // A busy session: it takes a moment to hear its end (a resume before that finds it live and skips it).
    let session_log = Arc::clone(&log);
    let session = thread::spawn(move || {
        for msg in rx {
            if let Msg::Exited(_, lost) = msg {
                assert!(lost.is_some(), "the end is not a loss");
                thread::sleep(Duration::from_millis(50));
                lock(&session_log).push("ended");
                // not-a-skip: the watched event arrived: the thread ends
                return;
            }
        }
    });
    let reader = platform::sys_try_clone(&pair.core).expect("clone");
    let reading = Arc::clone(&link);
    let read_thread = thread::spawn(move || read(&reading, reader, &events));
    // The holder dies.
    platform::sys_shutdown(&pair.holder).expect("shutdown");
    read_thread.join().expect("reader");
    session.join().expect("session");
    assert_eq!(*lock(&log), ["lost", "ended", "resume"]);
    assert!(link.dead.load(Ordering::Acquire));
}

/// Holders whose current link is `link`: no holder process is started.
fn holders(link: &Arc<Link>) -> Arc<Holders> {
    let p = |path: &str| PathBuf::from(path);
    let layout = Layout {
        platform: Platform::Linux,
        home: Some(p("/h")),
        config: p("/h/config"),
        state: p("/h/state"),
        run: p("/h/run"),
        socket: p("/h/run/core.sock"),
        socket_source: SocketSource::Home,
        data: p("/h"),
        core: p("/h/core"),
        instance8: "0badf00d".to_owned(),
        skills: SkillRoots {
            claude: p("/h/skills/claude"),
            agents: p("/h/skills/agents"),
        },
        providers: ProviderRoots {
            claude: p("/h/providers/claude"),
            codex: p("/h/providers/codex"),
            copilot: p("/h/providers/copilot"),
        },
        real_home: false,
        network: false,
    };
    let holders = Holders::new(layout, "test".to_owned());
    lock(&holders.links).push(Arc::clone(link));
    holders
}

/// The end a session would hear: disconnected once the callback was dropped uncalled.
fn exit_callback() -> (impl FnOnce(Exit) + Send + 'static, Receiver<Exit>) {
    let (ended, got) = mpsc::channel();
    (
        move |exit| {
            let _ = ended.send(exit);
        },
        got,
    )
}

/// The kind and terminal of every frame the core sent the holder and it has not read yet.
fn sent(link: &Link, holder: &mut Stream) -> Vec<(u8, u32)> {
    link.send(&proto::frame(proto::DRAIN, 0, &[])).expect("the end mark");
    std::iter::from_fn(|| {
        let frame = proto::read(holder).expect("a frame").expect("not closed");
        (frame.kind != proto::DRAIN).then_some((frame.kind, frame.id))
    })
    .collect()
}

/// Nothing of terminal `id` is left after its failed start: its program ended and forgotten, and no exit reaches
/// the session, not even one the holder sends late.
fn assert_cleaned_up(link: &Link, holder: &mut Stream, id: u32, got: &Receiver<Exit>) {
    assert_eq!(sent(link, holder), [(proto::KILL, id), (proto::RELEASE, id)]);
    assert!(lock(&link.slots).is_empty(), "a handover would keep it");
    assert!(lock(&link.acks).is_empty());
    let exit = ExitMsg {
        code: Some(0),
        signal: None,
    };
    on_frame(link, parse_frame(&proto::json(proto::EXITED, id, &exit)));
    assert_eq!(
        got.recv_timeout(Duration::from_secs(5)).map(|exit| exit.code),
        Err(RecvTimeoutError::Disconnected)
    );
}

/// Spawns `t_new` through `holders`, whose holder answers over `pair`; returns what the spawn made, the holder's end
/// of the socket and the terminal's id.
fn spawn_answered(
    pair: &Pair,
    holders: &Holders,
    link: &Arc<Link>,
    exited: impl FnOnce(Exit) + Send + 'static,
    fail: &'static str,
) -> (io::Result<Remote>, Stream, u32) {
    let mut holder = platform::sys_try_clone(&pair.holder).expect("clone");
    let answering = Arc::clone(link);
    let answer = thread::spawn(move || {
        let spawn = proto::read(&mut holder).expect("a frame").expect("not closed");
        assert_eq!(spawn.kind, proto::SPAWN);
        let pid = proto::Spawned { pid: 4242 };
        on_frame(&answering, parse_frame(&proto::json(proto::SPAWNED, spawn.id, &pid)));
        (holder, spawn.id)
    });
    let spec = Spawn {
        argv: vec!["sh".into()],
        cwd: pair.dir.0.clone(),
        env: Vec::new(),
        size: Size::new(80, 24),
    };
    let started = with_failing_start(fail, || {
        Remote::spawn(holders, "t_new", &spec, false, |_| {}, exited, Vec::new())
    });
    let (holder, id) = answer.join().expect("answer");
    (started, holder, id)
}

#[test]
fn a_spawn_whose_thread_cannot_start_leaves_no_program() {
    for thread_name in IO_THREADS {
        let pair = Pair::new();
        let link = Arc::new(link(&pair.core));
        let holders = holders(&link);
        let (exited, got) = exit_callback();
        let (started, mut holder, id) = spawn_answered(&pair, &holders, &link, exited, thread_name);
        assert!(started.is_err(), "{thread_name}");
        assert_cleaned_up(&link, &mut holder, id, &got);
    }
}

#[test]
fn an_adoption_whose_thread_cannot_start_keeps_the_running_program() {
    for thread_name in IO_THREADS {
        let pair = Pair::new();
        let link = Arc::new(link(&pair.core));
        let held = unclaimed(&link, 4, "t_held", false);
        let mut holder = platform::sys_try_clone(&pair.holder).expect("clone");
        let adopted = with_failing_start(thread_name, || Remote::adopt(held, |_| {}, |_| {}, Vec::new()));
        assert!(adopted.is_err(), "{thread_name}");
        assert_eq!(sent(&link, &mut holder), [], "{thread_name}");
    }
}

#[test]
fn an_adoption_whose_thread_cannot_start_releases_an_ended_program() {
    let pair = Pair::new();
    let link = Arc::new(link(&pair.core));
    let held = unclaimed(&link, 4, "t_ended", true);
    let mut holder = platform::sys_try_clone(&pair.holder).expect("clone");
    let (exited, got) = exit_callback();
    let adopted = with_failing_start("pty-r-", || Remote::adopt(held, |_| {}, exited, Vec::new()));
    assert!(adopted.is_err());
    assert_cleaned_up(&link, &mut holder, 4, &got);
}

#[test]
fn a_core_handing_over_keeps_the_program_of_a_failed_start() {
    let pair = Pair::new();
    let link = Arc::new(link(&pair.core));
    let holders = holders(&link);
    link.leaving.store(true, Ordering::Release);
    let (started, mut holder, id) = spawn_answered(&pair, &holders, &link, |_| {}, "pty-w-");
    assert!(started.is_err());
    assert_eq!(sent(&link, &mut holder), []);
    // The handover names it, so its record stays running and the next core adopts it.
    assert!(lock(&link.slots).contains_key(&id));
}

#[test]
fn a_link_whose_reader_cannot_start_is_not_used() {
    let pair = Pair::new();
    let spare = Arc::new(link(&pair.core));
    let holders = holders(&spare);
    lock(&holders.links).clear();
    let mut holder = platform::sys_try_clone(&pair.holder).expect("clone");
    let welcoming = thread::spawn(move || {
        let hello = proto::read(&mut holder).expect("a frame").expect("not closed");
        assert_eq!(hello.kind, proto::HELLO);
        holder.write_all(&welcome(Vec::new())).expect("welcome");
    });
    let core = platform::sys_try_clone(&pair.core).expect("clone");
    let taken = with_failing_start("zk-hold-", || holders.take_over("abc123", core, "token"));
    welcoming.join().expect("holder");
    assert!(taken.is_err());
    // Listed, it would be current with nobody reading it: every spawn would wait for an answer that never comes.
    assert!(lock(&holders.links).is_empty());
}

/// A holder's welcome listing running `terminals` (their tails not included).
fn welcome(terminals: Vec<proto::Held>) -> Vec<u8> {
    let welcome = proto::Welcome {
        version: proto::VERSION,
        build: "test".to_owned(),
        pid: 1,
        instance: "i".to_owned(),
        previous: Previous::Crash,
        draining: false,
        clears: false,
        terminals,
        next_id: 2,
    };
    proto::json(proto::WELCOME, 0, &welcome)
}

/// Terminal 1, `name`, as a welcome lists it: running, or ended with `exit`.
fn listed(name: &str, exit: Option<i32>) -> proto::Held {
    proto::Held {
        id: 1,
        name: name.to_owned(),
        pid: 101,
        cols: 80,
        rows: 24,
        cell: (0, 0),
        exit: exit.map(|code| ExitMsg {
            code: Some(code),
            signal: None,
        }),
        raw_offset: 0,
        saved_offset: 0,
        screen: false,
    }
}

/// A holder `abc123` of a run dir of its own: its record, and a socket that answers one `hello` with `answer`.
struct Running {
    pair: Pair,
    holders: Arc<Holders>,
    answering: thread::JoinHandle<platform::Listener>,
}

impl Running {
    fn new(record: &str, answer: Vec<u8>) -> Running {
        let pair = Pair::new();
        let spare = Arc::new(link(&pair.core));
        let mut holders = holders(&spare);
        let holders_mut = Arc::get_mut(&mut holders).expect("unshared");
        holders_mut.layout.run = pair.dir.0.clone();
        lock(&holders.links).clear();
        std::fs::write(super::super::record_path(&holders.layout, "abc123"), record).expect("record");
        let listener =
            platform::sys_bind_owner_only(&super::super::socket_path(&holders.layout, "abc123")).expect("bind");
        let answering = thread::spawn(move || {
            // The takeover's connection, unless the record stops it before one is made.
            let mut stream = platform::sys_accept(&listener).expect("accept");
            if proto::read(&mut stream).expect("a frame").is_some() {
                stream.write_all(&answer).expect("answer");
            }
            listener
        });
        Running {
            pair,
            holders,
            answering,
        }
    }

    fn record(&self) -> PathBuf {
        super::super::record_path(&self.holders.layout, "abc123")
    }
}

const RECORD: &str = r#"{"version":1,"token":"token"}"#;

/// The answers and failures after which a holder lives but cannot be taken over: its terminals must not be given up.
#[test]
fn a_live_holder_that_cannot_be_taken_over_stops_the_start() {
    let mut with_tail = welcome(vec![listed("t_live", None)]);
    with_tail.extend(proto::frame(proto::TAIL, 1, &[]));
    let cases = [
        ("no reader thread", RECORD, with_tail, Some("zk-hold-")),
        ("no tail", RECORD, welcome(vec![listed("t_live", None)]), None),
        ("no welcome", RECORD, Vec::new(), None),
        ("unreadable record", "{", Vec::new(), None),
    ];
    for (case, record, answer, fail) in cases {
        let running = Running::new(record, answer);
        let connect = || running.holders.connect_all(None).map(|found| found.held.len());
        let found = match fail {
            Some(thread_name) => with_failing_start(thread_name, connect),
            None => connect(),
        };
        let err = found.expect_err(case).to_string();
        assert!(err.contains("abc123"), "{case}: {err}");
        assert!(running.record().exists(), "{case}: the holder was forgotten");
    }
}

#[test]
fn a_holder_that_is_gone_is_forgotten() {
    let running = Running::new("{", Vec::new());
    // Its listener closes: connecting is refused.
    drop(platform::sys_connect(&running.pair.dir.0.join("h-abc123")).expect("connect"));
    drop(running.answering.join().expect("holder"));
    let found = running.holders.connect_all(None).expect("start");
    assert!(found.held.is_empty() && found.old.is_empty());
    assert!(!super::super::record_path(&running.holders.layout, "abc123").exists());
}

/// A dying holder drops its connections before its listener: the first look still finds it listening.
#[test]
fn a_holder_that_dies_during_the_takeover_is_forgotten() {
    let Running {
        pair: _pair,
        holders,
        answering,
    } = Running::new(RECORD, Vec::new());
    let dying = thread::spawn(move || {
        let listener = answering.join().expect("holder");
        drop(platform::sys_accept(&listener).expect("the first look"));
    });
    let found = holders.connect_all(None).expect("start");
    dying.join().expect("dying holder");
    assert!(found.held.is_empty() && found.old.is_empty());
    assert!(!super::super::record_path(&holders.layout, "abc123").exists());
}

/// A core whose run dir moved (`XDG_RUNTIME_DIR` differs) sees no holder in its own: one still listening where the
/// last core ran stops the start.
#[test]
fn a_holder_left_under_the_last_cores_run_dir_stops_the_start() {
    let running = Running::new(RECORD, Vec::new());
    let last = running.pair.dir.0.clone();
    let mut layout = running.holders.layout.clone();
    layout.run = last.join("elsewhere");
    let holders = Holders::new(layout, "test".to_owned());
    let err = holders
        .connect_all(Some(&last))
        .map(drop)
        .expect_err("start")
        .to_string();
    assert!(err.contains(&last.display().to_string()), "{err}");
    // The same run dir, or one with nothing listening, does not.
    assert!(holders.connect_all(Some(&last.join("elsewhere"))).is_ok());
    assert!(holders.connect_all(Some(&last.join("gone"))).is_ok());
}

/// A session's client: the frames of its stream, and the writer's notices the test runs.
struct Client {
    frames: Sender<Vec<u8>>,
    written: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
}

impl Outlet for Client {
    fn send(&self, frames: Vec<u8>) -> bool {
        self.frames.send(frames).is_ok()
    }

    fn after_written(&self, done: Box<dyn FnOnce() + Send>) -> bool {
        lock(&self.written).push(done);
        true
    }
}

struct Exits(Sender<Exit>);

impl Sink for Exits {
    fn input_rejected(&self, _rejected: InputRejected) {}
    fn exited(&self, _terminal: &TerminalId, exit: Exit) {
        let _ = self.0.send(exit);
    }
    fn event(&self, _terminal: &TerminalId, _event: VtEvent) {}
    fn flush_at(&self, _terminal: &TerminalId, _at: Instant) {}
}

/// A window that takes its size while a taken over program is made to draw anew keeps it.
#[test]
fn a_nudge_ends_with_the_size_asked_for_last() {
    let (held, mut pair) = held_terminal("t_1");
    let old = held.size;
    let remote = Remote::adopt(held, |_| {}, |_| {}, std::iter::empty()).expect("adopted");
    let mut resized = || {
        let frame = proto::read(&mut pair.holder).expect("a frame").expect("not closed");
        assert_eq!(frame.kind, proto::RESIZE);
        let size: proto::Size = serde_json::from_slice(&frame.payload).expect("a size");
        (size.cols, size.rows)
    };
    remote.nudge();
    assert_eq!(resized(), (old.cols, old.rows - 1));
    let new = Size::new(old.cols + 9, old.rows + 9);
    remote.resize(new).expect("sent");
    assert_eq!([resized(), resized()], [(new.cols, new.rows); 2]);
}

#[test]
fn a_panic_of_a_held_terminals_delivery_ends_it_as_lost() {
    // AC-CORE-21, for a program a holder runs.
    let pair = Pair::new();
    let link = Arc::new(link(&pair.core));
    let held = unclaimed(&link, 6, "t_6", false);
    let mut holder = platform::sys_try_clone(&pair.holder).expect("clone");
    let hooks = Hooks::new().on_unknown_osc(|_: zookeepr_vt::UnknownOsc<'_>| panic!("injected reader fault"));
    let (exits, exited) = mpsc::channel();
    let session = Session::adopt(
        TerminalId::from_u32(6),
        held,
        Scrollback::default(),
        hooks,
        Arc::new(Exits(exits)),
        Arc::default(),
        false,
    )
    .expect("adopted");
    let (frames, sent_frames) = mpsc::channel();
    let client = Arc::new(Client {
        frames,
        written: Mutex::default(),
    });
    let key = Key { conn: 1, stream: 1 };
    session.attach(key, client.clone(), true, Size::new(80, 24));
    for written in std::mem::take(&mut *lock(&client.written)) {
        written();
    }
    let output = |bytes: &[u8]| on_frame(&link, parse_frame(&proto::frame(proto::OUTPUT, 6, bytes)));
    output(b"\x1b]7577;boom\x07");
    output(b"more");
    let tx = lock(&link.slots).get(&6).expect("still held").tx.clone();
    let (ack, acked) = mpsc::channel();
    let _ = tx.send(Msg::Barrier(ack));
    acked
        .recv_timeout(Duration::from_secs(5))
        .expect("the terminal is still delivered to");
    // The adoption's nudge, then the program is ended: nobody parses its output any more.
    let kill = std::iter::from_fn(|| proto::read(&mut holder).expect("a frame"))
        .find(|frame| frame.kind != proto::RESIZE)
        .expect("not closed");
    assert_eq!((kill.kind, kill.id), (proto::KILL, 6));
    let exit = ExitMsg {
        code: None,
        signal: Some(1),
    };
    on_frame(&link, parse_frame(&proto::json(proto::EXITED, 6, &exit)));
    assert_eq!(
        exited.recv_timeout(Duration::from_secs(5)).expect("its end").signal,
        Some(1)
    );
    let mut decoder = Decoder::new(Origin::Daemon);
    let close = loop {
        if let Some(frame) = decoder.next_frame().expect("frames") {
            if let Payload::Close(reason) = frame.parse_payload().expect("a payload") {
                break reason;
            }
            continue;
        }
        decoder.feed(&sent_frames.recv_timeout(Duration::from_secs(5)).expect("CLOSE"));
    };
    assert_eq!(close, Some(CloseReason::Lost));
    let release = std::iter::from_fn(|| proto::read(&mut holder).expect("a frame"))
        .find(|frame| frame.kind != proto::RESIZE)
        .expect("not closed");
    assert_eq!((release.kind, release.id), (proto::RELEASE, 6));
    drop(session);
    assert_eq!(exited.try_iter().count(), 0, "a second exit");
}

/// A planned handover of terminals `t_1` and `t_2`, whose screens have `first` bytes and one, to a holder that listens on
/// while `lives`; `cut_at` is the frame at which its connection breaks off. Returns the terminals that stay running, and
/// the frames the holder got.
fn handed(first: usize, lives: bool, cut_at: Option<u8>) -> (Vec<String>, Vec<(u8, u32)>) {
    let pair = Pair::new();
    let link = Arc::new(link(&pair.core));
    let mut holders = holders(&link);
    let holders_mut = Arc::get_mut(&mut holders).expect("unshared");
    holders_mut.layout.run = pair.dir.0.clone();
    link.leaving.store(true, Ordering::Release);
    for (id, name) in [(1, "t_1"), (2, "t_2")] {
        drop(unclaimed(&link, id, name, false));
    }
    let socket = super::super::socket_path(&holders.layout, "abc123");
    let listener = lives.then(|| platform::sys_bind_owner_only(&socket).expect("bind"));
    let mut stream = platform::sys_try_clone(&pair.holder).expect("clone");
    let holder = thread::spawn(move || {
        let mut got = Vec::new();
        while let Some(frame) = proto::read(&mut stream).expect("a frame") {
            got.push((frame.kind, frame.id));
            if Some(frame.kind) == cut_at {
                break;
            }
            let answer = match frame.kind {
                proto::GOODBYE => proto::BYE,
                proto::DONE => proto::STORED,
                _ => continue,
            };
            stream.write_all(&proto::frame(answer, 0, &[])).expect("answer");
            if answer == proto::STORED {
                break;
            }
        }
        let _ = platform::sys_shutdown(&stream);
        got
    });
    let (reading, reader) = (Arc::clone(&link), platform::sys_try_clone(&pair.core).expect("clone"));
    let read_thread = thread::spawn(move || read(&reading, reader, &OnceLock::new()));
    let screens = |name: &str| {
        Some(Screen {
            cols: 80,
            rows: 24,
            paint: vec![b' '; if name == "t_1" { first } else { 1 }],
        })
    };
    let mut kept: Vec<String> = holders.hand_over(&|| {}, &screens).into_iter().collect();
    kept.sort();
    let mut got = holder.join().expect("holder");
    read_thread.join().expect("reader");
    got.sort_unstable();
    drop(listener);
    (kept, got)
}

/// AC-CORE-64: neither a screen over the limit nor a connection that breaks off at any step makes the next core end a program
/// that its holder still runs; a holder that died has nothing to adopt.
#[test]
fn a_handover_that_fails_costs_no_running_program() {
    let both = ["t_1", "t_2"];
    let (kept, got) = handed(proto::MAX_PAYLOAD, true, None);
    assert_eq!(kept, both);
    // An older holder drops the controller for a frame over the limit: it never gets one.
    let mut sound = [(proto::GOODBYE, 0), (proto::SCREEN, 2), (proto::DONE, 0)];
    sound.sort_unstable();
    assert_eq!(got, sound);
    for step in [proto::GOODBYE, proto::SCREEN, proto::DONE] {
        assert_eq!(handed(1, true, Some(step)).0, both, "cut at {step}");
        assert_eq!(handed(1, false, Some(step)).0, [""; 0], "the holder died at {step}");
    }
}

/// AC-CORE-64: a holder that no longer reads holds no restart up: the write to it ends, and its programs stay with it.
#[test]
fn a_holder_that_reads_nothing_holds_no_handover_up() {
    let pair = Pair::new();
    let link = Arc::new(link(&pair.core));
    let mut holders = holders(&link);
    let holders_mut = Arc::get_mut(&mut holders).expect("unshared");
    holders_mut.layout.run = pair.dir.0.clone();
    holders_mut.step_wait = Duration::from_millis(100);
    link.leaving.store(true, Ordering::Release);
    let _listener = platform::sys_bind_owner_only(&super::super::socket_path(&holders.layout, "abc123")).expect("bind");
    drop(unclaimed(&link, 1, "t_1", false));
    let (reading, reader) = (Arc::clone(&link), platform::sys_try_clone(&pair.core).expect("clone"));
    let read_thread = thread::spawn(move || read(&reading, reader, &OnceLock::new()));
    let mut holder = platform::sys_try_clone(&pair.holder).expect("clone");
    thread::spawn(move || {
        // It answers the goodbye and stands still.
        proto::read(&mut holder)?;
        holder.write_all(&proto::frame(proto::BYE, 0, &[]))
    });
    let (told, kept) = mpsc::channel();
    thread::spawn(move || {
        let screen = |_: &str| {
            Some(Screen {
                cols: 80,
                rows: 24,
                paint: vec![b' '; 16 << 20],
            })
        };
        told.send(holders.hand_over(&|| {}, &screen))
    });
    let kept = kept.recv_timeout(Duration::from_secs(20)).expect("the handover ends");
    assert!(kept.contains("t_1"));
    read_thread.join().expect("reader");
}
