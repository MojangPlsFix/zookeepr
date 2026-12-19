use std::path::PathBuf;

use super::*;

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
        let dir = std::env::temp_dir().join(format!("zk-link-{}", std::process::id()));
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
