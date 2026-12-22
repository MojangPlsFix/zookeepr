//! The PTY contract every Unix keeps, with nothing but `/bin/sh` and no `/proc`: output, input, size, exit code and a
//! kill (AC-PTY-04, -07, -12 shapes). `pty_unix` tests the Linux PTY in depth; this one also runs in the macOS spike
//! (`.github/workflows/macos-spike.yml`).
#![cfg(unix)]

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use zookeepr::pty::{Exit, Pty, Size, Spawn};

const DEADLINE: Duration = Duration::from_secs(10);

enum Event {
    Output(Vec<u8>),
    Exited(Exit),
}

struct Term {
    pty: Pty,
    input: Sender<Vec<u8>>,
    events: Receiver<Event>,
    seen: String,
    exit: Option<Exit>,
}

impl Term {
    fn sh(script: &str) -> Term {
        let (sink, events) = mpsc::channel();
        let (input, items) = mpsc::channel::<Vec<u8>>();
        let spec = Spawn {
            argv: ["/bin/sh", "-c", script].map(Into::into).to_vec(),
            cwd: PathBuf::from("/"),
            env: vec![("PATH".into(), "/usr/bin:/bin".into())],
            size: Size { cols: 80, rows: 24 },
        };
        let output = sink.clone();
        let pty = Pty::spawn(
            &spec,
            move |chunk| drop(output.send(Event::Output(chunk.to_vec()))),
            move |exit| drop(sink.send(Event::Exited(exit))),
            items,
        )
        .expect("spawn");
        Term {
            pty,
            input,
            events,
            seen: String::new(),
            exit: None,
        }
    }

    /// Takes events until `done`.
    fn wait(&mut self, what: &str, done: impl Fn(&Term) -> bool) {
        let deadline = Instant::now() + DEADLINE;
        while !done(self) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(left) {
                Ok(Event::Output(chunk)) => self.seen.push_str(&String::from_utf8_lossy(&chunk)),
                Ok(Event::Exited(exit)) => self.exit = Some(exit),
                Err(err) => panic!("no {what} ({err}): {:?}", self.seen),
            }
        }
    }

    fn wait_for(&mut self, text: &str) {
        self.wait(text, |term| term.seen.contains(text));
    }
}

#[test]
fn a_program_talks_on_its_terminal_and_exits() {
    let mut term = Term::sh("stty size; read line; stty size; echo \"got $line\"; exit 7");
    term.wait_for("24 80");
    term.pty.resize(Size { cols: 100, rows: 30 }).expect("resize");
    term.input.send(b"hello\n".to_vec()).expect("the writer runs");
    term.wait_for("30 100");
    term.wait_for("got hello");
    term.wait("exit", |term| term.exit.is_some());
    assert_eq!(
        term.exit,
        Some(Exit {
            code: Some(7),
            signal: None
        })
    );
}

#[test]
fn a_kill_hangs_up_and_then_kills() {
    let mut term = Term::sh("echo up; read line");
    term.wait_for("up");
    let _hangup = term.pty.kill(Instant::now());
    term.wait("exit", |term| term.exit.is_some());
    assert_eq!(term.exit.and_then(|exit| exit.signal), Some(1), "SIGHUP");

    // A program that ignores the hangup gets SIGKILL at the kill's deadline.
    let mut term = Term::sh("trap '' HUP; echo up; while :; do read line; done");
    term.wait_for("up");
    let mut kill = term.pty.kill(Instant::now());
    assert!(!kill.poll(Instant::now()), "still running, before the deadline");
    assert!(kill.poll(kill.deadline()));
    term.wait("exit", |term| term.exit.is_some());
    assert_eq!(term.exit.and_then(|exit| exit.signal), Some(9), "SIGKILL");
}
