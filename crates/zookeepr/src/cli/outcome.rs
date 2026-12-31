//! What the CLI prints and returns (D43, PLAN §Conventions): the stdout envelope, the exit code of every
//! outcome, the caller context of the handshake, and the wait for a request's final reply under its method
//! deadline. Pure apart from the channel the connection's reader thread feeds.

use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::handshake::Caller;
use zookeepr_proto::ids::OpId;
use zookeepr_proto::msg::{DaemonMsg, Reply};
use zookeepr_proto::update::{AGENT_UPDATE, AgentUpdated};

pub const EXIT_OK: i32 = 0;
/// A command error, including a method deadline (`timeout`).
pub const EXIT_COMMAND: i32 = 1;
/// A usage error (clap); nothing was sent.
pub const EXIT_USAGE: i32 = 2;
/// A transport error: no socket, refused, connect timeout, `sandbox_denied`, `unavailable`, a protocol
/// mismatch.
pub const EXIT_TRANSPORT: i32 = 3;

/// The id of the CLI's one request on its connection.
pub const REQUEST_ID: u64 = 1;

/// `test-hooks` builds: a method deadline in milliseconds replacing the per-method one (AC-CLI-07 runs a long
/// operation past it without waiting 900 s).
pub const DEADLINE_HOOK: &str = "ZOOKEEPR_TEST_CLI_DEADLINE_MS";

/// The deadline a [`DEADLINE_HOOK`] value sets: a valid millisecond count, else `deadline`.
pub fn deadline_override(hook: Option<&str>, deadline: Duration) -> Duration {
    hook.and_then(|ms| ms.trim().parse().ok())
        .map_or(deadline, Duration::from_millis)
}

/// Whether an error is about reaching the daemon rather than the command itself.
pub fn is_transport(code: ErrorCode) -> bool {
    matches!(
        code,
        ErrorCode::Unavailable | ErrorCode::SandboxDenied | ErrorCode::ProtoMismatch | ErrorCode::BreakawayDenied
    )
}

/// The exit code of an outcome.
pub fn exit_code(outcome: &Result<Value, ErrorBody>) -> i32 {
    match outcome {
        Ok(_) => EXIT_OK,
        Err(err) if is_transport(err.code) => EXIT_TRANSPORT,
        Err(_) => EXIT_COMMAND,
    }
}

/// `{"ok":true,"result":…}` / `{"ok":false,"error":{code,message,hint?}}`.
pub fn envelope(outcome: &Result<Value, ErrorBody>) -> Value {
    match outcome {
        Ok(result) => json!({"ok": true, "result": result}),
        Err(err) => {
            let mut error = json!({"code": err.code, "message": err.message});
            if let Some(hint) = &err.hint {
                error["hint"] = Value::String(hint.clone());
            }
            json!({"ok": false, "error": error})
        }
    }
}

/// Why an answered request still failed: the updates of `agent update` that were refused or failed, one with its own
/// error, several as `update_failed`. The rows stay in the envelope's `result`.
pub fn failed_updates(method: &str, result: &Value) -> Option<ErrorBody> {
    if method != AGENT_UPDATE {
        return None;
    }
    let done = AgentUpdated::deserialize(result).ok()?;
    let failed: Vec<&ErrorBody> = done.results.iter().filter_map(|row| row.error.as_ref()).collect();
    match failed[..] {
        [] => None,
        [error] => Some(error.clone()),
        _ => {
            let messages: Vec<&str> = failed.iter().map(|error| error.message.as_str()).collect();
            Some(ErrorBody::new(
                ErrorCode::UpdateFailed,
                format!(
                    "{} of {} updates failed: {}",
                    failed.len(),
                    done.results.len(),
                    messages.join("; ")
                ),
            ))
        }
    }
}

/// The stdout text: compact on one line for pipes, pretty for a terminal; always newline-terminated.
pub fn render(value: &Value, pretty: bool) -> String {
    let mut out = if pretty {
        serde_json::to_string_pretty(value)
    } else {
        serde_json::to_string(value)
    }
    .unwrap_or_default();
    out.push('\n');
    out
}

/// `hello.caller`: the managed terminal (`ZOOKEEPR_TERMINAL_ID`, when it is a terminal id) and the cwd.
pub fn caller(terminal: Option<&str>, cwd: Option<&Path>) -> Caller {
    Caller {
        terminal: terminal.and_then(|id| id.parse().ok()),
        cwd: cwd.and_then(Path::to_str).map(str::to_owned),
    }
}

/// The `timeout` of a method deadline; a long operation names its op id so the result can be fetched.
pub fn timeout(method: &str, deadline: Duration, op: Option<&OpId>) -> ErrorBody {
    let err = ErrorBody::new(
        ErrorCode::Timeout,
        format!("{method} did not finish within {} s", deadline.as_secs()),
    );
    match op {
        Some(op) => err.with_hint(format!("op {op}: zookeepr status shows the result")),
        None => err,
    }
}

fn closed(message: impl Into<String>) -> ErrorBody {
    ErrorBody::new(ErrorCode::Unavailable, message)
}

/// `err` of a request that the core got. When the core went away over a message it may be in the agent already: whoever sends
/// it again would send it twice.
pub fn unanswered(method: &str, err: ErrorBody) -> ErrorBody {
    if !matches!(method, "terminal.send" | "terminal.send_key" | "agent.send")
        || !matches!(err.code, ErrorCode::Unavailable | ErrorCode::Timeout)
    {
        return err;
    }
    ErrorBody::new(err.code, format!("{}: what you sent may have gone in", err.message))
        .with_hint("do not send it again before you looked at the terminal (`terminal output`)")
}

/// What the connection's reader thread passes on: a stream-0 message, or why the connection ended.
pub type Inbound = Result<DaemonMsg, String>;

/// What the CLI does with the first thing its connection's reader passed on, `got` (or the deadline passing
/// first), the request not yet sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opening {
    /// The core answered the `hello` (`welcome` or `refused`, which still answers the request): send it now, on
    /// this connection only, so a core that dies afterwards cannot have it run twice.
    Send,
    /// The core closed before sending a byte: connect again and send only `hello` again.
    Relaunch,
    Unavailable(String),
    TimedOut,
}

/// The [`Opening`] step for `got`, `answered` when the core had sent a byte, `elapsed` since the first connect.
pub fn opening(got: Result<Inbound, RecvTimeoutError>, answered: bool, elapsed: Duration) -> Opening {
    match got {
        Ok(Ok(_)) => Opening::Send,
        Ok(Err(_)) if !answered && crate::ipc::launch::policy::relaunches(elapsed) => Opening::Relaunch,
        Ok(Err(why)) => Opening::Unavailable(why),
        Err(RecvTimeoutError::Timeout) => Opening::TimedOut,
        Err(RecvTimeoutError::Disconnected) => Opening::Unavailable("the core closed the connection".to_owned()),
    }
}

/// Waits for the final reply to request [`REQUEST_ID`]: skips the handshake answer and events, remembers a long
/// operation's op id, and gives up with `timeout` once `deadline` has passed since `start`.
pub fn await_reply(
    rx: &Receiver<Inbound>,
    method: &str,
    start: Instant,
    deadline: Duration,
) -> Result<Value, ErrorBody> {
    let mut op = None;
    loop {
        let left = deadline.saturating_sub(start.elapsed());
        let msg = match rx.recv_timeout(left) {
            Ok(Ok(msg)) => msg,
            Ok(Err(why)) => return Err(closed(why)),
            Err(RecvTimeoutError::Timeout) => return Err(timeout(method, deadline, op.as_ref())),
            Err(RecvTimeoutError::Disconnected) => return Err(closed("the core closed the connection")),
        };
        match msg {
            DaemonMsg::Response(response) if response.id == REQUEST_ID => match response.reply {
                Reply::Ok(result) => return Ok(result),
                Reply::Err(err) => return Err(err),
                Reply::Op(id) => op = Some(id),
            },
            DaemonMsg::Welcome(_) | DaemonMsg::Refused(_) | DaemonMsg::Response(_) | DaemonMsg::Event(_) => {}
        }
    }
}

#[cfg(test)]
#[path = "outcome_tests.rs"]
mod tests;
