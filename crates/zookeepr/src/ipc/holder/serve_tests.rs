use std::path::PathBuf;

use super::*;

/// A connected pair of sockets in a directory of its own (removed on drop).
struct Pair {
    dir: PathBuf,
    core: Stream,
    holder: Stream,
}

impl Pair {
    fn new(name: &str) -> Pair {
        let dir = std::env::temp_dir().join(format!("zk-serve-{name}-{}", std::process::id()));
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

/// A holder whose record and socket paths are never touched (none of these tests empties it, so it never exits).
fn holder(terms: Vec<(u32, Term)>) -> Arc<Holder> {
    let state = State {
        terms: terms.into_iter().collect(),
        ..State::default()
    };
    Arc::new(Holder {
        state: Mutex::new(state),
        changed: Condvar::new(),
        token: "tok".to_owned(),
        instance: "i".to_owned(),
        socket: PathBuf::from("unused.sock"),
        record: PathBuf::from("unused.json"),
    })
}

fn term(name: &str, pid: u32, generation: u64) -> Term {
    Term {
        name: name.to_owned(),
        pid,
        pty: None,
        input: None,
        size: Size { cols: 80, rows: 24 },
        tail: Tail::default(),
        exit: None,
        screen: None,
        saved: 0,
        generation,
        orphan: false,
    }
}

fn ended(mut t: Term) -> Term {
    t.exit = Some(Exit {
        code: Some(0),
        signal: None,
    });
    t
}

fn parse(bytes: &[u8]) -> Frame {
    proto::read(&mut &bytes[..]).expect("a frame").expect("not empty")
}

fn spawn_frame(id: u32, name: &str) -> Frame {
    let spec = proto::Spawn {
        name: name.to_owned(),
        argv: vec![b"true".to_vec()],
        cwd: b"/".to_vec(),
        env: Vec::new(),
        cols: 80,
        rows: 24,
    };
    parse(&proto::json(proto::SPAWN, id, &spec))
}

#[test]
fn a_new_controller_never_gets_the_program_a_dead_controllers_spawn_holds() {
    let pair = Pair::new("reuse");
    // Controller 1 asked for terminal 5 and died before its program started (pid 0: not in the welcome).
    let holder = holder(vec![(5, term("t_old", 0, 1)), (2, term("t_two", 20, 1))]);
    {
        let mut st = holder.lock();
        st.generation = 1;
        st.next_id = 6;
    }
    let (generation, out) = holder
        .claim(&pair.holder, "next")
        .expect("claim")
        .expect("a controller");
    let welcome: proto::Welcome = parse(&out.pop().expect("the welcome")).parse().expect("json");
    assert_eq!(welcome.terminals.iter().map(|t| t.id).collect::<Vec<_>>(), [2]);
    assert_eq!(welcome.next_id, 6, "the starting id stays reserved");
    assert_eq!(parse(&out.pop().expect("a tail")).kind, proto::TAIL);
    // A core that still picks id 5 is refused, never handed the dead controller's program.
    holder.spawn(generation, &spawn_frame(5, "t_new")).expect("spawn");
    let answer = parse(&out.pop().expect("an answer"));
    assert_eq!((answer.kind, answer.id), (proto::SPAWN_FAILED, 5));
    // The same launch asked again by its own controller gets its pid.
    holder.lock().terms.insert(7, term("t_seven", 70, generation));
    holder.spawn(generation, &spawn_frame(7, "t_seven")).expect("spawn");
    let answer = parse(&out.pop().expect("an answer"));
    assert_eq!((answer.kind, answer.id), (proto::SPAWNED, 7));
    let spawned: proto::Spawned = answer.parse().expect("json");
    assert_eq!(spawned.pid, 70);
}

#[test]
fn an_orphan_is_forgotten_once_it_ended_and_a_known_end_is_kept() {
    let mut orphan = term("t_orphan", 30, 1);
    orphan.orphan = true;
    let holder = holder(vec![(3, orphan), (4, term("t_four", 40, 1)), (6, term("t_six", 60, 1))]);
    let exit = Exit {
        code: None,
        signal: Some(9),
    };
    holder.exited(3, exit);
    holder.exited(4, exit);
    let st = holder.lock();
    assert!(!st.terms.contains_key(&3), "the orphan is gone");
    assert_eq!(
        st.terms.get(&4).and_then(|t| t.exit),
        Some(exit),
        "kept for the next controller"
    );
}

#[test]
fn a_hello_of_another_version_hears_what_runs_and_the_holder_drains() {
    let pair = Pair::new("mismatch");
    let holder = holder(vec![
        (1, term("t_run", 10, 1)),
        (2, ended(term("t_end", 20, 1))),
        (3, term("t_more", 30, 1)),
        (4, term("t_starting", 0, 1)),
    ]);
    let serving = {
        let holder = Arc::clone(&holder);
        let stream = platform::sys_try_clone(&pair.holder).expect("clone");
        thread::spawn(move || holder.serve(stream))
    };
    let hello = proto::Hello {
        version: proto::VERSION + 1,
        token: "tok".to_owned(),
        build: "future".to_owned(),
    };
    let mut core = platform::sys_try_clone(&pair.core).expect("clone");
    core.write_all(&proto::json(proto::HELLO, 0, &hello)).expect("hello");
    let reply = proto::read(&mut core).expect("read").expect("a reply");
    assert_eq!(reply.kind, proto::MISMATCH);
    let mismatch: proto::Mismatch = reply.parse().expect("json");
    assert_eq!(mismatch.version, proto::VERSION);
    assert_eq!(mismatch.terminals, ["t_end", "t_more", "t_run"]);
    serving.join().expect("served").expect("no error");
    {
        let st = holder.lock();
        assert!(st.draining && st.foreign && st.ctl.is_none());
        let mut left: Vec<u32> = st.terms.keys().copied().collect();
        left.sort_unstable();
        assert_eq!(left, [1, 3, 4], "the ended one nobody will release is forgotten");
    }
    // From now on an end is forgotten as it comes.
    holder.exited(
        1,
        Exit {
            code: Some(0),
            signal: None,
        },
    );
    assert!(!holder.lock().terms.contains_key(&1));
}

#[test]
fn a_hello_with_the_wrong_token_hears_nothing() {
    let pair = Pair::new("token");
    let holder = holder(vec![(1, term("t_run", 10, 1))]);
    let hello = proto::Hello {
        version: proto::VERSION + 1,
        token: "nope".to_owned(),
        build: "future".to_owned(),
    };
    let mut core = platform::sys_try_clone(&pair.core).expect("clone");
    core.write_all(&proto::json(proto::HELLO, 0, &hello)).expect("hello");
    let served = holder.serve(platform::sys_try_clone(&pair.holder).expect("clone"));
    assert_eq!(served.map_err(|err| err.kind()), Err(io::ErrorKind::PermissionDenied));
    let st = holder.lock();
    assert!(!st.draining && !st.foreign);
}
