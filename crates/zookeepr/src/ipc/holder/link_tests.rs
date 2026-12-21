use std::cell::Cell;
use std::path::PathBuf;
use std::sync::mpsc::RecvTimeoutError;

use zookeepr_proto::layout::{Platform, ProviderRoots, SkillRoots, SocketSource};

use super::*;
use crate::pty::Spawn;

thread_local! {
    /// The prefix of the thread whose next start from this test thread fails.
    static FAIL_START: Cell<Option<&'static str>> = const { Cell::new(None) };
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
    fn lost(&self, _names: &[String]) {
        lock(&self.0).push("lost");
    }

    fn resume(&self) {
        lock(&self.0).push("resume");
    }
}

/// A connected pair of sockets in a directory of its own (removed on drop).
struct Pair {
    dir: PathBuf,
    core: Stream,
    holder: Stream,
}

impl Pair {
    fn new() -> Pair {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("zk-link-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("h");
        let listener = platform::sys_bind_owner_only(&path).expect("bind");
        let core = platform::sys_connect(&path).expect("connect");
        let holder = platform::sys_accept(&listener).expect("accept");
        Pair { dir, core, holder }
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn link(stream: &Stream) -> Link {
    Link {
        key: "abc123".to_owned(),
        build: "test".to_owned(),
        current: AtomicBool::new(true),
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

/// The names the daemon heard lost.
#[derive(Default)]
struct Names(Arc<Mutex<Vec<String>>>);

impl Events for Names {
    fn lost(&self, names: &[String]) {
        lock(&self.0).extend(names.iter().cloned());
    }

    fn resume(&self) {}
}

fn unclaimed(link: &Arc<Link>, id: u32, name: &str, ended: bool) -> Held {
    let (tx, rx) = mpsc::sync_channel(CHANNEL);
    lock(&link.slots).insert(
        id,
        Slot {
            name: name.to_owned(),
            tx,
            unclaimed: true,
            ended,
        },
    );
    Held {
        link: Arc::clone(link),
        id,
        name: name.to_owned(),
        pid: 100 + id,
        size: Size { cols: 80, rows: 24 },
        exit: None,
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
    // Its record becomes lost, not exited; the one whose end came first was not lost.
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
        lock(&link.slots).get(&3).is_some_and(|slot| slot.ended),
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
            ended: false,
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

#[test]
fn a_spawn_whose_thread_cannot_start_leaves_no_program() {
    for thread_name in IO_THREADS {
        let pair = Pair::new();
        let link = Arc::new(link(&pair.core));
        let holders = holders(&link);
        let mut holder = platform::sys_try_clone(&pair.holder).expect("clone");
        let answering = Arc::clone(&link);
        let answer = thread::spawn(move || {
            let spawn = proto::read(&mut holder).expect("a frame").expect("not closed");
            assert_eq!(spawn.kind, proto::SPAWN);
            let pid = proto::Spawned { pid: 4242 };
            on_frame(&answering, parse_frame(&proto::json(proto::SPAWNED, spawn.id, &pid)));
            (holder, spawn.id)
        });
        let spec = Spawn {
            argv: vec!["sh".into()],
            cwd: pair.dir.clone(),
            env: Vec::new(),
            size: Size { cols: 80, rows: 24 },
        };
        let (exited, got) = exit_callback();
        FAIL_START.set(Some(thread_name));
        let started = Remote::spawn(&holders, "t_new", &spec, |_| {}, exited, Vec::new());
        FAIL_START.set(None);
        assert!(started.is_err(), "{thread_name}");
        let (mut holder, id) = answer.join().expect("answer");
        assert_cleaned_up(&link, &mut holder, id, &got);
    }
}

#[test]
fn an_adoption_whose_thread_cannot_start_ends_the_program() {
    for thread_name in IO_THREADS {
        let pair = Pair::new();
        let link = Arc::new(link(&pair.core));
        let held = unclaimed(&link, 4, "t_held", false);
        let mut holder = platform::sys_try_clone(&pair.holder).expect("clone");
        let (exited, got) = exit_callback();
        FAIL_START.set(Some(thread_name));
        let adopted = Remote::adopt(held, |_| {}, exited, Vec::new());
        FAIL_START.set(None);
        assert!(adopted.is_err(), "{thread_name}");
        assert_cleaned_up(&link, &mut holder, 4, &got);
    }
}

#[test]
fn a_core_handing_over_keeps_the_program_of_a_failed_start() {
    let pair = Pair::new();
    let link = Arc::new(link(&pair.core));
    let held = unclaimed(&link, 5, "t_kept", false);
    link.leaving.store(true, Ordering::Release);
    let mut holder = platform::sys_try_clone(&pair.holder).expect("clone");
    FAIL_START.set(Some("pty-w-"));
    let adopted = Remote::adopt(held, |_| {}, |_| {}, Vec::new());
    FAIL_START.set(None);
    assert!(adopted.is_err());
    assert_eq!(sent(&link, &mut holder), []);
    // The handover names it, so its record stays running and the next core adopts it.
    assert!(lock(&link.slots).contains_key(&5));
}
