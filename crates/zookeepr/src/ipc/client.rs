//! The CLI side of the management envelope (D11, D43, PLAN §Command table): `zookeepr core status`, `core stop`
//! and `core restart [--if-idle]`. None of them autostarts a daemon, except `core stop` while terminals run in a PTY
//! holder whose core is gone (a core adopts and stops them); `core restart` starts the CLI's own build once the old
//! daemon has exited. Results are the stdout JSON envelope; exit codes 0 ok, 1 command error,
//! 3 transport error. A socket the caller may not reach is `sandbox_denied` (D43), never "no core".

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::frame::{Kind, Origin, read_frame, write_frame};
use zookeepr_proto::handshake::PROTO;
use zookeepr_proto::layout::{Env, Layout};
use zookeepr_proto::mgmt::{CORE_RESTART, CORE_STATUS, CORE_STOP};
use zookeepr_proto::msg::{DaemonMsg, Reply, decode_daemon_msg};

use super::holder;
use super::launch::policy::EXIT_TRANSPORT;
use super::launch::{self, Caller, LaunchError, decide};
use super::platform::Stream;
use super::server::CoreLock;
use crate::core::info::VERSION;

/// How long `core stop`/`core restart` wait for the old daemon to exit and the new one to answer.
const WAIT: Duration = Duration::from_secs(15);

/// Poll interval while waiting for `core.lock` or the new socket.
const POLL: Duration = Duration::from_millis(10);

/// A management command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoreCmd {
    Status,
    Stop,
    Restart { if_idle: bool },
}

/// One management connection.
struct Mgmt {
    sock: Stream,
}

impl Mgmt {
    /// Connects and says `hello` as `cli`. A `refused` handshake is fine: the management envelope still works.
    fn connect(env: &Env, socket: &Path) -> io::Result<Mgmt> {
        let mut mgmt = Mgmt {
            sock: launch::connect_socket(env, socket)?,
        };
        let hello = json!({"hello":{"proto":PROTO,"client":"cli","build":VERSION}});
        mgmt.send(&hello)?;
        match mgmt.recv_payload()? {
            Some(payload) if is_handshake_reply(&payload) => Ok(mgmt),
            other => Err(io::Error::other(format!("unexpected handshake reply {other:?}"))),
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
                Err(err) => return Err(io::Error::other(err.to_string())),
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

/// Waits until no process holds `core.lock` (the old daemon has exited), up to [`WAIT`].
fn wait_lock_free(layout: &Layout) -> bool {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Ok(Some(lock)) = CoreLock::try_acquire(&layout.core_lock()) {
            drop(lock);
            return true;
        }
        if Instant::now() >= deadline {
            return false;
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

/// The answer of `cmd` when nothing took the connection: the launcher's table (D43) first, so a blocked socket, and
/// for a managed caller a missing or refused one, is `sandbox_denied`; else there is no core.
fn unreachable_core(env: &Env, layout: &Layout, cmd: CoreCmd, err: &io::Error) -> i32 {
    let caller = Caller::from_socket_var(env.get("ZOOKEEPR_SOCKET"));
    match decide(caller, err, &layout.socket.to_string_lossy()) {
        Err(blocked @ LaunchError::SandboxDenied(_)) => print_err(&blocked.body(), EXIT_TRANSPORT),
        _ if cmd == CoreCmd::Status => print_ok(&json!({"running":false})),
        _ => transport(format!("no core is running ({err})")),
    }
}

/// Runs a management command against the instance at `layout`; returns the exit code.
pub fn run(layout: &Layout, cmd: CoreCmd) -> i32 {
    let env = launch::caller_env();
    let mut mgmt = match Mgmt::connect(&env, &layout.socket) {
        Ok(mgmt) => mgmt,
        // Terminals a PTY holder kept after its core died: a core adopts them first, so they stop like any other
        // (their records say `stopped`, never resumed).
        Err(_) if cmd == CoreCmd::Stop && holder::any_live(layout) => match start_own_build(layout)
            .map_err(io::Error::other)
            .and_then(|()| Mgmt::connect(&env, &layout.socket))
        {
            Ok(mgmt) => mgmt,
            Err(err) => return transport(format!("cannot start a core to stop the held terminals ({err})")),
        },
        Err(err) => return unreachable_core(&env, layout, cmd, &err),
    };
    let (method, params) = match cmd {
        CoreCmd::Status => (CORE_STATUS, json!({})),
        CoreCmd::Stop => (CORE_STOP, json!({})),
        CoreCmd::Restart { if_idle } => (CORE_RESTART, json!({"if_idle":if_idle})),
    };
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
    if !wait_lock_free(layout) {
        return transport("the core did not exit");
    }
    if cmd != CoreCmd::Stop
        && let Err(err) = start_own_build(layout)
    {
        return transport(format!("cannot start the new core: {err}"));
    }
    print_ok(&result)
}

#[cfg(test)]
mod tests {
    use super::is_handshake_reply;

    #[test]
    fn any_welcome_or_refused_answers_hello_whatever_is_in_it() {
        assert!(is_handshake_reply(br#"{"welcome":{"env":7}}"#));
        assert!(is_handshake_reply(br#"{"refused":"reshaped","zz_future":1}"#));
        for other in [br#"{"id":1,"ok":{}}"#.as_slice(), br#"["welcome"]"#, b"welcome"] {
            assert!(!is_handshake_reply(other), "{}", String::from_utf8_lossy(other));
        }
    }
}
