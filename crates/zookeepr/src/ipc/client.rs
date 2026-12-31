//! The CLI side of the management envelope (D11, D43, PLAN §Command table): `zookeepr core status`, `core stop`
//! and `core restart [--if-idle]`. None of them autostarts a daemon, except `core stop` while terminals run in a PTY
//! holder whose core is gone (a core adopts and stops them); with no core and no holder `core stop --no-resume` stops what
//! the next core would bring back on the records themselves. `core restart` starts the CLI's own build once the old daemon has
//! exited. Results are the stdout JSON envelope; exit codes 0 ok, 1 command error, 3 transport error. A socket the caller may not reach is `sandbox_denied` (D43), never "no core".

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::errors::{ERRORS_CLEAR, ErrorsCleared};
use zookeepr_proto::frame::{Kind, Origin, ReadError, read_frame, write_frame};
use zookeepr_proto::handshake::PROTO;
use zookeepr_proto::layout::{Env, Layout};
use zookeepr_proto::mgmt::{CORE_RESTART, CORE_STATUS, CORE_STOP, CORE_STOP_RESUME};
use zookeepr_proto::msg::{DaemonMsg, Reply, decode_daemon_msg};

use super::daemon::workspace_json;
use super::holder;
use super::launch::policy::EXIT_TRANSPORT;
use super::launch::{self, Caller, LaunchError, decide};
use super::platform::Stream;
use super::server::CoreLock;
use crate::core::dispatch::StopKind;
use crate::core::info::VERSION;
use crate::core::lifecycle::final_state;
use crate::model::{Service, random_ids};
use crate::store::{self, RealFs, SystemClock};

/// How long `core stop`/`core restart` wait for the old daemon to exit and the new one to answer.
const WAIT: Duration = Duration::from_secs(15);

/// Poll interval while waiting for `core.lock` or the new socket.
const POLL: Duration = Duration::from_millis(10);

/// What the next start does with what `core stop` ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    /// It brings it back, as after a reboot.
    Resume,
    /// It resumes nothing by itself.
    Nothing,
    /// As [`Then::Nothing`]: zookeepr leaves this computer, which the apps are told.
    Removed,
}

/// A management command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoreCmd {
    Status,
    Stop(Then),
    Restart { if_idle: bool },
}

/// One management connection.
struct Mgmt {
    sock: Stream,
    /// The core can bring back what a stop ended ([`CORE_STOP_RESUME`]).
    resumes: bool,
}

impl Mgmt {
    /// Connects and says `hello` as `cli`. A `refused` handshake is fine: the management envelope still works.
    fn connect(env: &Env, socket: &Path) -> io::Result<Mgmt> {
        let mut mgmt = Mgmt {
            sock: launch::connect_socket(env, socket)?,
            resumes: false,
        };
        let hello = json!({"hello":{"proto":PROTO,"client":"cli","build":VERSION}});
        mgmt.send(&hello)?;
        match mgmt.recv_payload()? {
            Some(payload) if is_handshake_reply(&payload) => {
                mgmt.resumes = names_feature(&payload, CORE_STOP_RESUME);
                Ok(mgmt)
            }
            Some(payload) => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unexpected handshake reply: {}", excerpt(&payload)),
            )),
            None => Err(io::Error::other("the core closed the connection during the handshake")),
        }
    }

    fn send(&mut self, msg: &Value) -> io::Result<()> {
        let bytes = serde_json::to_vec(msg).map_err(io::Error::other)?;
        write_frame(&mut self.sock, 0, Kind::Msg, &bytes).map_err(|err| io::Error::other(err.to_string()))
    }

    /// The next stream-0 message; `None` at EOF.
    fn recv(&mut self) -> io::Result<Option<DaemonMsg>> {
        self.recv_payload()?
            .map(|payload| decode_daemon_msg(&payload).map_err(|bad| io::Error::other(bad.error.message)))
            .transpose()
    }

    /// The next stream-0 payload; `None` at EOF.
    fn recv_payload(&mut self) -> io::Result<Option<Vec<u8>>> {
        loop {
            match read_frame(&mut self.sock, Origin::Daemon) {
                Ok(Some(frame)) if frame.kind() == Kind::Msg => return Ok(Some(frame.payload().to_vec())),
                Ok(Some(_)) => {}
                Ok(None) => return Ok(None),
                Err(ReadError::Io(err)) => return Err(io::Error::other(err)),
                // A peer that answers with something else.
                Err(ReadError::Frame(err)) => return Err(io::Error::new(io::ErrorKind::InvalidData, err.to_string())),
            }
        }
    }

    /// Sends request 1 and returns its reply, skipping events.
    fn call(&mut self, method: &str, params: Value) -> io::Result<Reply> {
        self.send(&json!({"id":1,"m":method,"p":params}))?;
        loop {
            match self.recv()? {
                Some(DaemonMsg::Response(r)) if r.id == 1 => return Ok(r.reply),
                Some(_) => {}
                None => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "the core closed the connection",
                    ));
                }
            }
        }
    }

    fn status(&mut self) -> Option<Value> {
        match self.call(CORE_STATUS, json!({})) {
            Ok(Reply::Ok(status)) => Some(status),
            _ => None,
        }
    }

    /// The core's process.
    fn pid(&mut self) -> Option<u32> {
        self.status()?["pid"].as_u64()?.try_into().ok()
    }

    /// Blocks until the daemon closes the connection (it does so as the last step of its drain).
    fn wait_eof(&mut self) {
        while matches!(self.recv(), Ok(Some(_))) {}
    }
}

/// Whether the core answered `hello`. Nothing inside the answer is read: a management command needs none of it, and
/// a newer core's `welcome` this build cannot decode must not count as no core running.
fn is_handshake_reply(payload: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Map<String, Value>>(payload)
        .is_ok_and(|msg| msg.contains_key("welcome") || msg.contains_key("refused"))
}

/// Whether the answer to `hello` lists `feature`.
fn names_feature(payload: &[u8], feature: &str) -> bool {
    let answer: Value = serde_json::from_slice(payload).unwrap_or_default();
    ["/welcome/features", "/refused/features"].iter().any(|at| {
        let listed = answer.pointer(at).and_then(Value::as_array);
        listed.is_some_and(|listed| listed.iter().any(|name| name == feature))
    })
}

/// The start of `payload` as text, for an error message.
fn excerpt(payload: &[u8]) -> String {
    const MAX: usize = 200;
    let text = String::from_utf8_lossy(&payload[..payload.len().min(MAX)]);
    let more = if payload.len() > MAX { "…" } else { "" };
    format!("{text}{more}")
}

fn print_ok(result: &Value) -> i32 {
    println!("{}", json!({"ok":true,"result":result}));
    0
}

fn print_err(error: &ErrorBody, code: i32) -> i32 {
    println!("{}", json!({"ok":false,"error":error}));
    code
}

fn transport(message: impl Into<String>) -> i32 {
    print_err(&ErrorBody::new(ErrorCode::Unavailable, message), EXIT_TRANSPORT)
}

/// What stands where the core that was asked to go stood.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum After {
    /// No process holds `core.lock`.
    Nothing,
    /// Another command has started the next core already.
    Another,
}

/// Waits until the core with the process `old` has exited, up to [`WAIT`]. Without `old`, only a free lock says so.
fn wait_gone(env: &Env, layout: &Layout, old: Option<u32>) -> Option<After> {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Ok(Some(lock)) = CoreLock::try_acquire(&layout.core_lock()) {
            drop(lock);
            return Some(After::Nothing);
        }
        if old.is_some() {
            let serving = Mgmt::connect(env, &layout.socket).ok().and_then(|mut mgmt| mgmt.pid());
            if serving.is_some() && serving != old {
                return Some(After::Another);
            }
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(POLL);
    }
}

/// Starts this executable's build through the launcher (versioned copy, detached) once the old daemon is gone.
fn start_own_build(layout: &Layout) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|err| err.to_string())?;
    launch::start(layout, &launch::caller_env(), &exe)
        .map(drop)
        .map_err(|err| err.to_string())
}

/// Whether the launcher's table (D43) says that `err`, of a connection no core took, is the caller's sandbox.
fn blocked(env: &Env, layout: &Layout, err: &io::Error) -> Option<LaunchError> {
    let caller = Caller::from_socket_var(env.get("ZOOKEEPR_SOCKET"));
    match decide(caller, err, &layout.socket.to_string_lossy()) {
        Err(blocked @ LaunchError::SandboxDenied(_)) => Some(blocked),
        _ => None,
    }
}

/// The answer of `cmd` when nothing took the connection: the launcher's table (D43) first, so a blocked socket, and
/// for a managed caller a missing or refused one, is `sandbox_denied`; else there is no core.
fn unreachable_core(env: &Env, layout: &Layout, cmd: CoreCmd, err: &io::Error) -> i32 {
    match blocked(env, layout, err) {
        Some(blocked) => print_err(&blocked.body(), EXIT_TRANSPORT),
        None if cmd == CoreCmd::Status => print_ok(&json!({"running":false})),
        None => transport(format!("no core is running ({err})")),
    }
}

/// `core stop` with no core, under the locks a starting core and its launcher hold: what the next core would bring back
/// comes back, or becomes `stopped{user}` as a core's own stop would leave it (AC-RESUME-07). A core that is starting or still
/// ending holds one of them: this waits for it, and returns the connection to the one that serves by then.
fn stop_idle(env: &Env, layout: &Layout, then: Then) -> Option<Mgmt> {
    // No core ever ran here: there is nothing to stop, and nothing is created.
    if !layout.core_lock().exists() {
        return None;
    }
    let deadline = Instant::now() + WAIT;
    loop {
        let held = || -> io::Result<Option<_>> {
            let Some(launch) = launch::try_lock(&layout.spawn_lock())? else {
                return Ok(None);
            };
            Ok(CoreLock::try_acquire(&layout.core_lock())?.map(|core| (launch, core)))
        };
        match held() {
            Ok(Some(_locks)) => {
                if then != Then::Resume
                    && let Err(err) = stop_records(layout)
                {
                    eprintln!("zookeepr core stop: the next start may bring terminals back: {err}");
                }
                return None;
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(POLL),
            Ok(None) => return None,
            Err(err) => {
                eprintln!("zookeepr core stop: the next start may bring terminals back: {err}");
                return None;
            }
        }
        if let Ok(mgmt) = Mgmt::connect(env, &layout.socket) {
            return Some(mgmt);
        }
    }
}

/// The records after a stop without a core. The caller holds `core.lock`.
fn stop_records(layout: &Layout) -> Result<(), String> {
    let store = store::Env {
        fs: Arc::new(RealFs),
        clock: Arc::new(SystemClock::new()),
        pid: std::process::id(),
    };
    let model = Service::open_idle(store, workspace_json(layout), random_ids()).map_err(|err| err.to_string())?;
    let Some(mut model) = model else {
        return Ok(());
    };
    let stop = StopKind::Stop {
        resume: false,
        for_good: false,
        removed: false,
    };
    model
        .stop_terminals(|rec| final_state(stop, &rec.state, false))
        .map(drop)
        .map_err(|err| err.message)
}

/// Has the running core clear the kept errors; `None` when no core answers it.
pub fn clear_errors(layout: &Layout) -> Option<ErrorsCleared> {
    let mut mgmt = Mgmt::connect(&launch::caller_env(), &layout.socket).ok()?;
    match mgmt.call(ERRORS_CLEAR, json!({})).ok()? {
        Reply::Ok(done) => serde_json::from_value(done).ok(),
        Reply::Err(_) | Reply::Op(_) => None,
    }
}

/// Runs a management command against the instance at `layout`; returns the exit code.
pub fn run(layout: &Layout, cmd: CoreCmd) -> i32 {
    let then = match cmd {
        CoreCmd::Stop(then) => Some(then),
        _ => None,
    };
    let env = launch::caller_env();
    let mut mgmt = match Mgmt::connect(&env, &layout.socket) {
        Ok(mgmt) => mgmt,
        // Something answered: there is a core or another program on the socket, never "no core".
        Err(err) if err.kind() == io::ErrorKind::InvalidData => return transport(err.to_string()),
        // Terminals a PTY holder kept after its core died: a core adopts them first, so they stop like any other.
        Err(_) if then.is_some() && holder::any_live(layout) => match start_own_build(layout)
            .map_err(io::Error::other)
            .and_then(|()| Mgmt::connect(&env, &layout.socket))
        {
            Ok(mgmt) => mgmt,
            Err(err) => return transport(format!("cannot start a core to stop the held terminals ({err})")),
        },
        Err(err) => match then {
            Some(then) if blocked(&env, layout, &err).is_none() => match stop_idle(&env, layout, then) {
                Some(mgmt) => mgmt,
                None => return unreachable_core(&env, layout, cmd, &err),
            },
            _ => return unreachable_core(&env, layout, cmd, &err),
        },
    };
    if then == Some(Then::Resume) && !mgmt.resumes {
        eprintln!("zookeepr core stop: this core is older, so its terminals do not come back by themselves");
    }
    let (method, params) = match cmd {
        CoreCmd::Status => (CORE_STATUS, json!({})),
        // An open app does not start the core again by itself.
        CoreCmd::Stop(Then::Resume) => (CORE_STOP, json!({"resume":true,"for_good":true})),
        CoreCmd::Stop(Then::Nothing) => (CORE_STOP, json!({"for_good":true})),
        CoreCmd::Stop(Then::Removed) => (CORE_STOP, json!({"removed":true})),
        CoreCmd::Restart { if_idle } => (CORE_RESTART, json!({"if_idle":if_idle})),
    };
    let restarts = matches!(cmd, CoreCmd::Restart { .. });
    let old = if restarts { mgmt.pid() } else { None };
    let result = match mgmt.call(method, params) {
        Ok(Reply::Ok(result)) => result,
        Ok(Reply::Err(error)) => return print_err(&error, 1),
        Ok(Reply::Op(op)) => return transport(format!("unexpected long operation {op:?} for {method}")),
        Err(err) => return transport(err.to_string()),
    };
    if cmd == CoreCmd::Status {
        return print_ok(&result);
    }
    mgmt.wait_eof();
    let Some(after) = wait_gone(&env, layout, old) else {
        return transport("the core did not exit");
    };
    if restarts
        && after == After::Nothing
        && let Err(err) = start_own_build(layout)
    {
        return transport(format!("cannot start the new core: {err}"));
    }
    // A command of another build may have started its own.
    let serving = Mgmt::connect(&env, &layout.socket).ok().filter(|_| restarts);
    let build = serving.and_then(|mut mgmt| mgmt.status()?["build"].as_str().map(str::to_owned));
    if let Some(build) = build.filter(|build| build != launch::own_build()) {
        let why = format!("the core was restarted, but by a command of another build: {build} runs now");
        return print_err(&ErrorBody::new(ErrorCode::Conflict, why).with_hint("run it again"), 1);
    }
    print_ok(&result)
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::layout::{Inputs, resolve};

    use super::*;
    use crate::ipc::platform;
    use crate::layout::{RealFacts, current_platform};

    #[test]
    fn a_peer_that_answers_something_else_is_unavailable_not_a_stopped_core() {
        let dir = std::env::temp_dir().join(format!("zkm{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let env = Env::new().with("ZOOKEEPR_HOME", dir.to_str().expect("UTF-8"));
        let mut layout = resolve(&Inputs {
            platform: current_platform(),
            env: &env,
            cwd: dir.to_str().expect("UTF-8"),
            facts: &RealFacts::new(),
        })
        .expect("layout");
        layout.socket = dir.join("s");
        // What is written instead of `welcome`: another message, and bytes that are no frame.
        let mut frame = Vec::new();
        write_frame(&mut frame, 0, Kind::Msg, br#"{"hi":1}"#).expect("frame");
        let answers = [frame.clone(), vec![0xff; 16], frame];
        let listener = platform::sys_bind_owner_only(&layout.socket).expect("bind");
        // Not joined: a failed assertion must not wait for connections that never come.
        std::thread::spawn(move || {
            for answer in &answers {
                let mut peer = platform::sys_accept(&listener).expect("accept");
                read_frame(&mut peer, Origin::Client).expect("hello");
                std::io::Write::write_all(&mut peer, answer).expect("answer");
            }
        });
        // Status would say `running:false` (exit 0) for no core at all.
        assert_eq!(run(&layout, CoreCmd::Status), EXIT_TRANSPORT);
        assert_eq!(run(&layout, CoreCmd::Stop(Then::Resume)), EXIT_TRANSPORT);
        let err = Mgmt::connect(&env, &layout.socket).err().expect("refused").to_string();
        assert!(err.ends_with(r#"reply: {"hi":1}"#), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Another command may start the next core before `core restart` sees that the old one is gone: its lock is never free then.
    #[test]
    fn another_core_that_answers_says_that_the_old_one_is_gone() {
        let dir = std::env::temp_dir().join(format!("zkw{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let env = Env::new().with("ZOOKEEPR_HOME", dir.to_str().expect("UTF-8"));
        let mut layout = resolve(&Inputs {
            platform: current_platform(),
            env: &env,
            cwd: dir.to_str().expect("UTF-8"),
            facts: &RealFacts::new(),
        })
        .expect("layout");
        layout.socket = dir.join("s");
        std::fs::create_dir_all(layout.core_lock().parent().expect("a folder")).expect("state dir");
        let lock = CoreLock::try_acquire(&layout.core_lock()).expect("lock").expect("free");
        let listener = platform::sys_bind_owner_only(&layout.socket).expect("bind");
        // Not joined, as above. The old core still answers at first.
        std::thread::spawn(move || {
            for pid in [1, 2] {
                let mut peer = platform::sys_accept(&listener).expect("accept");
                let answers = [json!({"welcome":{}}), json!({"id":1,"ok":{"pid":pid}})];
                for answer in answers {
                    read_frame(&mut peer, Origin::Client).expect("asked");
                    let bytes = serde_json::to_vec(&answer).expect("JSON");
                    write_frame(&mut peer, 0, Kind::Msg, &bytes).expect("answer");
                }
            }
        });
        assert_eq!(wait_gone(&env, &layout, Some(1)), Some(After::Another));
        drop(lock);
        assert_eq!(wait_gone(&env, &layout, Some(1)), Some(After::Nothing));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_excerpt_is_cut_after_200_bytes() {
        assert_eq!(excerpt(&[b'a'; 200]), "a".repeat(200));
        assert_eq!(excerpt(&[b'a'; 201]), format!("{}…", "a".repeat(200)));
    }

    #[test]
    fn a_feature_is_read_from_either_answer_to_hello() {
        assert!(names_feature(br#"{"welcome":{"features":["a","b"]}}"#, "b"));
        assert!(names_feature(br#"{"refused":{"features":["b"]}}"#, "b"));
        for other in [
            br#"{"welcome":{"features":["a"]}}"#.as_slice(),
            br#"{"welcome":{}}"#,
            b"b",
        ] {
            assert!(!names_feature(other, "b"), "{}", String::from_utf8_lossy(other));
        }
    }

    #[test]
    fn any_welcome_or_refused_answers_hello_whatever_is_in_it() {
        assert!(is_handshake_reply(br#"{"welcome":{"env":7}}"#));
        assert!(is_handshake_reply(br#"{"refused":"reshaped","zz_future":1}"#));
        for other in [br#"{"id":1,"ok":{}}"#.as_slice(), br#"["welcome"]"#, b"welcome"] {
            assert!(!is_handshake_reply(other), "{}", String::from_utf8_lossy(other));
        }
    }
}
