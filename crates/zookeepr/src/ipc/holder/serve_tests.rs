use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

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
        unit: "zookeepr-holder-none".to_owned(),
    })
}

fn term(name: &str, pid: u32, generation: u64) -> Term {
    Term {
        flow: Flow::new(pid, None),
        name: name.to_owned(),
        pid,
        pty: None,
        input: None,
        size: Size::new(80, 24),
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

fn hello(version: u32, token: &str) -> proto::Hello {
    proto::Hello {
        version,
        token: token.to_owned(),
        build: "next".to_owned(),
        window: None,
    }
}

/// The next frame that is no terminal's output.
fn answer(out: &Outbox) -> Frame {
    match out.next() {
        Some(Next::Frame(frame)) => parse(&frame),
        _ => panic!("no answer"),
    }
}

fn spawn_frame(id: u32, name: &str) -> Frame {
    let spec = proto::Spawn {
        name: name.to_owned(),
        argv: vec![b"true".to_vec()],
        cwd: b"/".to_vec(),
        env: Vec::new(),
        cols: 80,
        rows: 24,
        cell: (0, 0),
        below: false,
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
        .claim(&pair.holder, &hello(proto::VERSION, "tok"))
        .expect("claim")
        .expect("a controller");
    let welcome: proto::Welcome = answer(&out).parse().expect("json");
    assert_eq!(welcome.terminals.iter().map(|t| t.id).collect::<Vec<_>>(), [2]);
    assert_eq!(welcome.next_id, 6, "the starting id stays reserved");
    assert_eq!(answer(&out).kind, proto::TAIL);
    // A core that still picks id 5 is refused, never handed the dead controller's program.
    holder.spawn(generation, &spawn_frame(5, "t_new")).expect("spawn");
    let said = answer(&out);
    assert_eq!((said.kind, said.id), (proto::SPAWN_FAILED, 5));
    // The same launch asked again by its own controller gets its pid.
    holder.lock().terms.insert(7, term("t_seven", 70, generation));
    holder.spawn(generation, &spawn_frame(7, "t_seven")).expect("spawn");
    let said = answer(&out);
    assert_eq!((said.kind, said.id), (proto::SPAWNED, 7));
    let spawned: proto::Spawned = said.parse().expect("json");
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
    let hello = hello(proto::VERSION + 1, "tok");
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
    let hello = hello(proto::VERSION + 1, "nope");
    let mut core = platform::sys_try_clone(&pair.core).expect("clone");
    core.write_all(&proto::json(proto::HELLO, 0, &hello)).expect("hello");
    let served = holder.serve(platform::sys_try_clone(&pair.holder).expect("clone"));
    assert_eq!(served.map_err(|err| err.kind()), Err(io::ErrorKind::PermissionDenied));
    let st = holder.lock();
    assert!(!st.draining && !st.foreign);
}

/// [`holder`], but reachable, so it outlives its controllers: its record and socket are files in `home`.
fn reachable(home: &Pair, terms: Vec<(u32, Term)>) -> Arc<Holder> {
    let mut holder = holder(terms);
    let own = Arc::get_mut(&mut holder).expect("not shared yet");
    own.record = home.dir.join("record");
    own.socket = home.dir.join("socket");
    std::fs::write(&own.record, "").expect("record");
    std::fs::write(&own.socket, "").expect("socket");
    holder
}

/// The next turn in `out`, written out.
fn turn(out: &Arc<Outbox>) -> Vec<u8> {
    let mut frames = Vec::new();
    match out.next() {
        Some(Next::Turn(flow, new)) => flow.turn(new, out, &mut frames),
        _ => panic!("no turn"),
    }
    frames
}

#[test]
fn what_a_quiet_terminal_prints_goes_before_every_flood() {
    let out = Arc::new(Outbox::default());
    let floods = [1, 2].map(|id| Flow::new(id, Some(Arc::clone(&out))));
    let shell = Flow::new(3, Some(Arc::clone(&out)));
    for flood in &floods {
        flood.output(&vec![b'x'; 100 << 10]);
    }
    assert_eq!([turn(&out), turn(&out)].map(|frames| parse(&frames).id), [1, 2]);
    shell.output(b"$ ");
    let echo = parse(&turn(&out));
    assert_eq!((echo.id, echo.payload.as_slice()), (3, b"$ ".as_slice()));
    // Once: what follows at once waits for its place in the round.
    shell.output(b"ls");
    let round: Vec<u32> = (0..4).map(|_| parse(&turn(&out)).id).collect();
    assert_eq!(round, [1, 2, 3, 1]);
    // An answer goes before any output.
    out.push(proto::frame(proto::WRITTEN, 2, &[]));
    assert_eq!(answer(&out).kind, proto::WRITTEN);
}

/// Prints `byte` in chunks until told to stop; returns how much.
fn flooding(flow: &Arc<Flow>, stop: &Arc<AtomicBool>) -> thread::JoinHandle<Vec<u8>> {
    let (flow, stop) = (Arc::clone(flow), Arc::clone(stop));
    thread::spawn(move || {
        let mut printed = Vec::new();
        while !stop.load(Ordering::Acquire) {
            let chunk: Vec<u8> = (printed.len()..printed.len() + 4096)
                .flat_map(|i| (i as u32).to_le_bytes())
                .take(4096)
                .collect();
            flow.output(&chunk);
            printed.extend(chunk);
        }
        printed
    })
}

/// A controller's connection to `holder`, served on a thread of its own as `Holder::serve` does.
fn controller(holder: &Arc<Holder>, pair: &Pair, says: &proto::Hello) -> (Stream, thread::JoinHandle<io::Result<()>>) {
    let mut core = platform::sys_try_clone(&pair.core).expect("clone");
    core.write_all(&proto::json(proto::HELLO, 0, says)).expect("hello");
    let (holder, stream) = (
        Arc::clone(holder),
        platform::sys_try_clone(&pair.holder).expect("clone"),
    );
    (core, thread::spawn(move || holder.serve(stream)))
}

/// Reads the welcome of one terminal and its tail: the output it starts from and the output so far.
fn welcomed(core: &mut Stream) -> (proto::Held, Vec<u8>) {
    let mut welcome: proto::Welcome = proto::read(core).unwrap().unwrap().parse().unwrap();
    let tail = proto::read(core).unwrap().unwrap();
    assert_eq!((welcome.terminals.len(), tail.kind), (1, proto::TAIL));
    (welcome.terminals.remove(0), tail.payload)
}

#[test]
fn a_flood_reaches_one_controller_after_another_without_a_gap() {
    let home = Pair::new("floods");
    let holder = reachable(&home, vec![(1, term("t_flood", 10, 0))]);
    let flow = Arc::clone(&holder.lock().terms[&1].flow);
    let stop = Arc::new(AtomicBool::new(false));
    let printing = flooding(&flow, &stop);
    let mut parts: Vec<(u64, Vec<u8>)> = Vec::new();
    let mut sealed = None;
    for round in 0..6 {
        let pair = Pair::new(&format!("flood{round}"));
        let (mut core, serving) = controller(&holder, &pair, &hello(proto::VERSION, "tok"));
        let (held, mut got) = welcomed(&mut core);
        assert_eq!(held.saved_offset, sealed.unwrap_or(held.saved_offset), "round {round}");
        while got.len() < 3 << 20 {
            let frame = proto::read(&mut core).unwrap().unwrap();
            assert_eq!((frame.kind, frame.id), (proto::OUTPUT, 10));
            got.extend(frame.payload);
        }
        // Every other controller hands over; the rest are killed in the middle of the flood.
        if round % 2 == 0 {
            core.write_all(&proto::json(proto::GOODBYE, 0, &Goodbye::Handover))
                .unwrap();
            loop {
                let frame = proto::read(&mut core).unwrap().unwrap();
                match frame.kind {
                    proto::OUTPUT => got.extend(frame.payload),
                    proto::BYE => break,
                    kind => panic!("frame {kind}"),
                }
            }
            sealed = Some(held.raw_offset + got.len() as u64);
        }
        platform::sys_shutdown(&core).unwrap();
        let _ = serving.join().unwrap();
        parts.push((held.raw_offset, got));
    }
    stop.store(true, Ordering::Release);
    let printed = printing.join().unwrap();
    for (start, got) in parts {
        assert!(printed[usize::try_from(start).unwrap()..].starts_with(&got));
    }
}

#[test]
fn a_terminal_the_core_is_slow_with_holds_back_no_other() {
    let pair = Pair::new("slow");
    let holder = reachable(&pair, vec![(1, term("t_flood", 1, 0)), (2, term("t_shell", 2, 0))]);
    let flows: Vec<Arc<Flow>> = [1, 2]
        .iter()
        .map(|id| Arc::clone(&holder.lock().terms[id].flow))
        .collect();
    let window = 64 << 10;
    let says = proto::Hello {
        window: Some(window),
        ..hello(proto::VERSION, "tok")
    };
    let (mut core, serving) = controller(&holder, &pair, &says);
    for _ in 0..3 {
        proto::read(&mut core).unwrap().unwrap();
    }
    let stop = Arc::new(AtomicBool::new(false));
    let printing = flooding(&flows[0], &stop);
    // Without credit the flood gets its window and no more, so what the other prints is read next.
    let mut got = 0;
    while got < window as usize {
        let frame = proto::read(&mut core).unwrap().unwrap();
        assert_eq!(frame.id, 1);
        got += proto::cost(frame.payload.len());
    }
    flows[1].output(b"$ ");
    let echo = proto::read(&mut core).unwrap().unwrap();
    assert_eq!((echo.id, echo.payload.as_slice()), (2, b"$ ".as_slice()));
    core.write_all(&proto::frame(proto::CREDIT, 1, &window.to_le_bytes()))
        .unwrap();
    assert_eq!(proto::read(&mut core).unwrap().unwrap().id, 1);
    platform::sys_shutdown(&core).unwrap();
    let _ = serving.join().unwrap();
    stop.store(true, Ordering::Release);
    printing.join().unwrap();
}

#[test]
fn a_controller_that_stops_reading_holds_back_only_the_floods() {
    let pair = Pair::new("stopped");
    let holder = reachable(&pair, vec![(1, term("t_flood", 10, 0)), (2, term("t_shell", 20, 0))]);
    let flows: Vec<Arc<Flow>> = [1, 2]
        .iter()
        .map(|id| Arc::clone(&holder.lock().terms[id].flow))
        .collect();
    let (core, serving) = controller(&holder, &pair, &hello(proto::VERSION, "tok"));
    while holder.lock().ctl.is_none() {
        thread::yield_now();
    }
    let stop = Arc::new(AtomicBool::new(false));
    let printing = flooding(&flows[0], &stop);
    // Until the socket is full too: then its reader stays where it is.
    let mut stuck = 0;
    while stuck < 5 {
        thread::sleep(Duration::from_millis(20));
        stuck = if flows[0].waits() { stuck + 1 } else { 0 };
    }
    // The other terminal's reader goes on, and so does the holder.
    flows[1].output(b"$ ");
    assert!(!flows[1].waits());
    // The controller is gone: the flood runs on.
    platform::sys_shutdown(&core).unwrap();
    let _ = serving.join().unwrap();
    stop.store(true, Ordering::Release);
    assert!(printing.join().unwrap().len() > 256 << 10);
}
