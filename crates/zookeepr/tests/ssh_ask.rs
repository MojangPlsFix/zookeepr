//! `zookeepr ssh-ask` and the askpass program (DECISIONS "Questions of a server's ssh"; AC-SSH-27, 28, 31, 32): the
//! listener as the app runs it, a caller as `ssh` starts one, and on Linux the test bed's real `ssh` and `sshd`.

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use zookeepr_proto::ssh_ask::{FromAsk, HINT_VAR, SOCKET_VAR, Secret, TOKEN_VAR, ToAsk, VERB};
use zookeepr_testkit::{Must as _, PATIENCE, outside_terminal};

const EXE: &str = env!("CARGO_BIN_EXE_zookeepr");
/// Nothing may come for this long where nothing should.
const QUIET: Duration = Duration::from_millis(100);

struct Home(PathBuf);

impl Home {
    fn new() -> Home {
        static N: AtomicU32 = AtomicU32::new(0);
        // Short: a socket lies in it.
        let base = if cfg!(windows) {
            std::env::temp_dir()
        } else {
            PathBuf::from("/tmp")
        };
        let dir = base.join(format!(
            "zka{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).must("a home");
        Home(dir)
    }

    fn zookeepr(&self) -> Command {
        let mut cmd = Command::new(EXE);
        outside_terminal(&mut cmd).env("ZOOKEEPR_HOME", &self.0);
        cmd
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A listener, as the app starts one.
struct Ask {
    child: Child,
    stdin: Option<ChildStdin>,
    told: Receiver<FromAsk>,
    socket: PathBuf,
    token: String,
    _home: Home,
}

impl Ask {
    fn start() -> Ask {
        let home = Home::new();
        let mut child = home
            .zookeepr()
            .arg(VERB)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .must("start the listener");
        let stdin = child.stdin.take();
        let out = BufReader::new(child.stdout.take().must("stdout"));
        let (tell, told) = channel();
        std::thread::spawn(move || {
            for line in out.lines().map_while(Result::ok) {
                let _ = tell.send(serde_json::from_str(&line).must("a message"));
            }
        });
        let Ok(FromAsk::Ready { socket, token }) = told.recv_timeout(PATIENCE) else {
            panic!("the listener does not say where it is")
        };
        Ask {
            child,
            stdin,
            told,
            socket: socket.into(),
            token,
            _home: home,
        }
    }

    /// `ssh`'s environment.
    fn serve(&self, cmd: &mut Command) {
        cmd.env("SSH_ASKPASS", EXE)
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env(SOCKET_VAR, &self.socket)
            .env(TOKEN_VAR, &self.token);
    }

    /// The askpass program with `prompt`.
    fn caller(&self, prompt: &str) -> Command {
        let mut cmd = Command::new(EXE);
        self.serve(outside_terminal(&mut cmd));
        cmd.arg(prompt)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    }

    fn asked(&self) -> (u64, String, Option<String>) {
        match self.told.recv_timeout(PATIENCE) {
            Ok(FromAsk::Ask { id, prompt, hint }) => (id, prompt, hint),
            other => panic!("no question: {other:?}"),
        }
    }

    fn send(&mut self, message: &ToAsk) {
        let stdin = self.stdin.as_mut().must("still open");
        stdin.write_all(&message.line()).must("write to the listener");
    }

    fn answer(&mut self, id: u64, text: &str) {
        self.send(&ToAsk::Answer {
            id,
            text: Secret::new(text.to_owned()),
        });
    }
}

impl Drop for Ask {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.wait();
    }
}

fn printed(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// AC-SSH-27: two at once, answered in the other order; each prints its own answer and nobody another one.
#[test]
fn each_caller_gets_its_own_answer() {
    let mut ask = Ask::start();
    let first = ask.caller("dev@build's password: ").spawn().must("ask");
    let (a, prompt, hint) = ask.asked();
    assert_eq!((prompt.as_str(), hint), ("dev@build's password: ", None));
    let second = ask
        .caller("(dev@build) Código:\n> ")
        .env(HINT_VAR, "none")
        .spawn()
        .must("ask");
    let (b, prompt, hint) = ask.asked();
    assert_eq!(
        (prompt.as_str(), hint.as_deref()),
        ("(dev@build) Código:\n> ", Some("none"))
    );
    let odd = "pä\"ss \\n '$(x)% ";
    ask.answer(b, odd);
    let second = second.wait_with_output().must("the second");
    assert!(second.status.success());
    assert_eq!(printed(&second), format!("{odd}\n"));
    ask.answer(b, "again");
    ask.answer(a, "");
    let first = first.wait_with_output().must("the first");
    assert!(first.status.success(), "an empty answer is one");
    assert_eq!(printed(&first), "\n");
    assert!(
        ask.told.recv_timeout(QUIET).is_err(),
        "an answered question is not reported gone"
    );
}

/// AC-SSH-27: no answer is a failure, whoever goes first.
#[test]
fn a_question_without_an_answer_fails_its_caller() {
    let mut ask = Ask::start();
    let refused = ask.caller("one").spawn().must("ask");
    let (id, ..) = ask.asked();
    ask.send(&ToAsk::Refuse { id });
    let out = refused.wait_with_output().must("refused");
    assert_eq!((out.status.code(), printed(&out).as_str()), (Some(1), ""));

    // `ssh` was killed, or a security key was touched.
    let mut left = ask.caller("two").spawn().must("ask");
    let (id, ..) = ask.asked();
    left.kill().must("kill the caller");
    left.wait().must("reap");
    assert_eq!(ask.told.recv_timeout(PATIENCE), Ok(FromAsk::Gone { id }));

    // The connection is over.
    let late = ask.caller("three").spawn().must("ask");
    ask.asked();
    let (socket, caller) = (ask.socket.clone(), ask.caller("four"));
    drop(ask);
    let out = late.wait_with_output().must("the app went");
    assert_eq!((out.status.code(), printed(&out).as_str()), (Some(1), ""));
    // AC-SSH-31: and so is its socket.
    assert!(!socket.exists());
    let out = { caller }.output().must("ask nobody");
    assert_eq!((out.status.code(), printed(&out).as_str()), (Some(1), ""));
}

/// AC-SSH-31: without the token there is no question and no answer.
#[test]
fn a_stranger_gets_nothing_and_causes_nothing() {
    let ask = Ask::start();
    for token in ["", "0123456789abcdef0123456789abcdef"] {
        let out = ask
            .caller("password: ")
            .env(TOKEN_VAR, token)
            .output()
            .must("a stranger");
        assert_eq!((out.status.code(), printed(&out).as_str()), (Some(1), ""), "{token:?}");
        assert!(!String::from_utf8_lossy(&out.stderr).contains(&ask.token));
    }
    assert!(ask.told.recv_timeout(QUIET).is_err(), "nothing reaches the app");
}

/// AC-SSH-31: the socket and its directory are the user's alone, and each connection has its own.
#[cfg(unix)]
#[test]
fn only_the_user_can_open_the_socket() {
    use std::os::unix::fs::PermissionsExt as _;
    let (one, other) = (Ask::start(), Ask::start());
    let mode = |path: &std::path::Path| std::fs::metadata(path).must("its mode").permissions().mode() & 0o777;
    assert_eq!(mode(&one.socket), 0o600);
    assert_eq!(mode(one.socket.parent().must("a directory")), 0o700);
    assert!(one.socket != other.socket && one.token != other.token);
    assert!(one.token.len() >= 32);
}

/// The socket of a listener that was killed goes with the next one; one that listens stays, however old.
#[cfg(unix)]
#[test]
fn what_a_killed_listener_left_is_swept() {
    let mut ask = Ask::start();
    let run = ask.socket.parent().must("a directory").to_owned();
    let dead = run.join("ask-aaaaa");
    drop(std::os::unix::net::UnixListener::bind(&dead).must("bind"));
    let old = std::time::SystemTime::now() - Duration::from_secs(120);
    for socket in [&dead, &ask.socket] {
        let set = Command::new("touch")
            .arg("-d")
            .arg(format!(
                "@{}",
                old.duration_since(std::time::UNIX_EPOCH).must("a time").as_secs()
            ))
            .arg(socket)
            .status();
        assert!(set.must("touch").success());
    }
    let next = ask
        ._home
        .zookeepr()
        .arg(VERB)
        .stdin(Stdio::null())
        .output()
        .must("the next");
    assert!(next.status.success(), "{next:?}");
    assert!(!dead.exists() && ask.socket.exists());
    let caller = ask.caller("still there").spawn().must("ask");
    let (id, ..) = ask.asked();
    ask.answer(id, "yes");
    assert_eq!(printed(&caller.wait_with_output().must("answered")), "yes\n");
}

/// The answer passes no other process's arguments or environment, and no file (AC-SSH-32).
#[cfg(target_os = "linux")]
#[test]
fn an_answer_is_in_no_file_argument_or_variable() {
    const SENTINEL: &str = "zk-sentinel-5e1f";
    let mut ask = Ask::start();
    let caller = ask.caller("password: ").spawn().must("ask");
    let (id, ..) = ask.asked();
    ask.answer(id, SENTINEL);
    let out = caller.wait_with_output().must("answered");
    assert_eq!(printed(&out), format!("{SENTINEL}\n"));
    for part in ["cmdline", "environ"] {
        let of_listener = std::fs::read(format!("/proc/{}/{part}", ask.child.id())).must(part);
        assert!(!String::from_utf8_lossy(&of_listener).contains(SENTINEL));
    }
    let mut dirs = vec![ask._home.0.clone()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).must("list").flatten() {
            let path = entry.path();
            match path.is_dir() {
                true => dirs.push(path),
                false => {
                    let text = std::fs::read(&path).unwrap_or_default();
                    assert!(!String::from_utf8_lossy(&text).contains(SENTINEL), "{}", path.display());
                }
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod with_ssh {
    use zookeepr_testkit::sshd::HOST;
    use zookeepr_testkit::{Sshd, eventually, skip_without};

    use super::*;

    macro_rules! sshd {
        () => {
            match Sshd::start() {
                Ok(sshd) => sshd,
                Err(why) => return skip_without("sshd", &why),
            }
        };
    }

    fn sign_in(sshd: &Sshd, ask: &Ask) -> Child {
        let mut ssh = sshd.ssh();
        ask.serve(&mut ssh);
        ssh.args(["-T", "--", HOST, "echo in"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .must("start ssh")
    }

    /// AC-SSH-27: `ssh` asks for the passphrase again after a wrong one.
    #[test]
    fn a_locked_key_opens_with_the_answer() {
        let (sshd, mut ask) = (sshd!(), Ask::start());
        sshd.lock_key("open sesame");
        let ssh = sign_in(&sshd, &ask);
        for text in ["wrong", "open sesame"] {
            let (id, prompt, _) = ask.asked();
            assert!(prompt.starts_with("Enter passphrase for key '"), "{prompt}");
            ask.answer(id, text);
        }
        let out = ssh.wait_with_output().must("ssh");
        assert_eq!(printed(&out), "in\n", "{out:?}");
    }

    /// AC-SSH-28: the fingerprint is the answer, and `ssh` writes the host down.
    #[test]
    fn an_unknown_host_is_trusted_by_its_fingerprint() {
        let (sshd, mut ask) = (sshd!(), Ask::start());
        sshd.forget_host();
        let refused = sign_in(&sshd, &ask);
        let (id, prompt, _) = ask.asked();
        assert!(prompt.contains(&sshd.fingerprint()), "{prompt}");
        ask.send(&ToAsk::Refuse { id });
        assert!(!refused.wait_with_output().must("ssh").status.success());
        assert_eq!(std::fs::read_to_string(sshd.known_hosts()).must("known hosts"), "");

        let ssh = sign_in(&sshd, &ask);
        let (id, ..) = ask.asked();
        ask.answer(id, &sshd.fingerprint());
        assert_eq!(printed(&ssh.wait_with_output().must("ssh")), "in\n");
        let known = std::fs::read_to_string(sshd.known_hosts()).must("known hosts");
        assert!(known.starts_with(HOST), "{known}");
    }

    /// AC-SSH-29: a changed key asks nothing.
    #[test]
    fn a_changed_host_asks_nobody() {
        let (sshd, ask) = (sshd!(), Ask::start());
        sshd.change_host_key();
        let out = sign_in(&sshd, &ask).wait_with_output().must("ssh");
        assert!(!out.status.success());
        assert!(ask.told.recv_timeout(QUIET).is_err());
    }

    /// Whoever kills `ssh` leaves its askpass program behind; it ends with the listener.
    #[test]
    fn a_killed_ssh_leaves_nobody_asking() {
        let (sshd, ask) = (sshd!(), Ask::start());
        sshd.lock_key("open sesame");
        let mut ssh = sign_in(&sshd, &ask);
        ask.asked();
        let socket = ask.socket.display().to_string();
        let askers = || {
            let procs = std::fs::read_dir("/proc").must("/proc").flatten();
            procs
                .filter(|p| {
                    let env = std::fs::read(p.path().join("environ")).unwrap_or_default();
                    String::from_utf8_lossy(&env).contains(&socket)
                })
                .count()
        };
        assert_eq!(askers(), 2, "ssh and its askpass program");
        ssh.kill().must("kill ssh");
        ssh.wait().must("reap");
        drop(ask);
        eventually("the askpass program to end", PATIENCE, || askers() == 0);
    }
}
