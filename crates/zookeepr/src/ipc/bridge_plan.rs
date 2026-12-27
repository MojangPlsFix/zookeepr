//! The bridge's decisions (M1.W3, D7, D43, PLAN §Attach bridge EOF semantics), free of IO: what ended a pump
//! direction and what that means for the process, the exit code, and the one-line JSON error on stderr.
//!
//! Either end closing is the normal way a bridge ends: the first direction to finish decides, and a peer that
//! vanished mid-write (`EPIPE`, `ECONNRESET`) counts as closed, not as a failure. Anything else is a transport
//! error (exit 3). A core that closes before sending a byte never served the connection (a killed core's
//! listener still queues connects for a moment): the launcher runs again, within its start wait.

use std::io;

use zookeepr_proto::error::{ErrorBody, ErrorCode};

use super::launch::versions::is_version_dir;

/// Exit code of a command-line usage error.
pub const EXIT_USAGE: u8 = 2;
/// Exit code of a transport error: no daemon, autostart failed, or the connection broke (D43).
pub const EXIT_TRANSPORT: u8 = 3;

/// A pump direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    /// stdin → socket.
    ToSocket,
    /// socket → stdout.
    ToStdout,
}

impl Dir {
    fn name(self) -> &'static str {
        match self {
            Dir::ToSocket => "stdin to socket",
            Dir::ToStdout => "socket to stdout",
        }
    }
}

/// How a direction ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// The source reported end of file.
    Eof,
    /// A read or write failed.
    Io { kind: io::ErrorKind, message: String },
}

impl End {
    pub fn from_io(err: &io::Error) -> End {
        End::Io {
            kind: err.kind(),
            message: err.to_string(),
        }
    }
}

/// What the first direction to end means for the bridge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// An end closed: shut down and exit 0.
    Closed,
    /// The core closed the connection before sending a byte: connect again (the launcher autostarts its
    /// successor) and send it what stdin sent; without another connection it is a close.
    Unanswered,
    /// The transport broke: report the message and exit 3.
    Failed(String),
    /// The launcher could not reach or start a core after an unanswered close: report its error and exit 3.
    Unreachable(ErrorBody),
}

/// Whether `kind` is a peer that went away rather than a fault.
pub fn is_disconnect(kind: io::ErrorKind) -> bool {
    matches!(
        kind,
        io::ErrorKind::BrokenPipe
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::NotConnected
            | io::ErrorKind::UnexpectedEof
    )
}

/// The verdict for direction `dir` having ended with `end`, `answered` when the core had sent a byte.
pub fn decide(dir: Dir, end: &End, answered: bool) -> Verdict {
    match end {
        End::Eof if dir == Dir::ToStdout && !answered => Verdict::Unanswered,
        End::Io { kind, .. } if is_disconnect(*kind) && dir == Dir::ToStdout && !answered => Verdict::Unanswered,
        End::Eof => Verdict::Closed,
        End::Io { kind, .. } if is_disconnect(*kind) => Verdict::Closed,
        End::Io { message, .. } => Verdict::Failed(format!("{} failed: {message}", dir.name())),
    }
}

/// What to tell stderr (if anything) and the process exit code for a verdict.
pub fn report(verdict: &Verdict) -> (Option<ErrorBody>, u8) {
    match verdict {
        Verdict::Closed | Verdict::Unanswered => (None, 0),
        Verdict::Failed(message) => (Some(failure_body(message)), EXIT_TRANSPORT),
        Verdict::Unreachable(body) => (Some(body.clone()), EXIT_TRANSPORT),
    }
}

/// `core connect` takes no arguments (the handshake's `client` role is the app's or CLI's own business).
pub fn check_args(args: &[String]) -> Result<Option<&str>, ErrorBody> {
    match args {
        [] => Ok(None),
        [flag, folder] if flag == "--program" && is_version_dir(folder) && !folder.contains(['/', '\\', ':']) => {
            Ok(Some(folder))
        }
        _ => Err(ErrorBody::bad_request(format!(
            "core connect takes only --program <version folder>, got {args:?}"
        ))),
    }
}

/// The error body of a transport failure after the connection was up.
pub fn failure_body(message: &str) -> ErrorBody {
    ErrorBody::new(ErrorCode::Unavailable, message)
}

/// `body` as the single stderr line (no trailing newline): `{"code":…,"message":…[,"hint":…]}`.
pub fn error_line(body: &ErrorBody) -> String {
    serde_json::to_string(body)
        .unwrap_or_else(|_| r#"{"code":"internal","message":"cannot encode the error"}"#.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn io_end(kind: io::ErrorKind) -> End {
        End::from_io(&io::Error::new(kind, "boom"))
    }

    #[test]
    fn eof_closes_from_either_direction() {
        assert_eq!(decide(Dir::ToSocket, &End::Eof, true), Verdict::Closed);
        assert_eq!(decide(Dir::ToStdout, &End::Eof, true), Verdict::Closed);
        assert_eq!(
            decide(Dir::ToSocket, &End::Eof, false),
            Verdict::Closed,
            "stdin's end is the app's"
        );
    }

    /// A killed core's listener can queue a connect after its connections closed, then resets it: the bridge
    /// reached nobody and connects again instead of ending the app's attempt.
    #[test]
    fn a_core_that_closes_before_its_first_byte_is_connected_again() {
        assert_eq!(decide(Dir::ToStdout, &End::Eof, false), Verdict::Unanswered);
        assert_eq!(
            decide(Dir::ToStdout, &io_end(io::ErrorKind::ConnectionReset), false),
            Verdict::Unanswered
        );
        assert_eq!(
            decide(Dir::ToStdout, &io_end(io::ErrorKind::InvalidData), false),
            Verdict::Failed("socket to stdout failed: boom".to_owned()),
            "a broken transport still fails"
        );
        assert_eq!(report(&Verdict::Unanswered), (None, 0));
        let body = ErrorBody::new(ErrorCode::SandboxDenied, "no");
        assert_eq!(report(&Verdict::Unreachable(body.clone())), (Some(body), 3));
    }

    #[test]
    fn a_vanished_peer_is_a_close_not_a_failure() {
        for kind in [
            io::ErrorKind::BrokenPipe,
            io::ErrorKind::ConnectionReset,
            io::ErrorKind::ConnectionAborted,
            io::ErrorKind::NotConnected,
            io::ErrorKind::UnexpectedEof,
        ] {
            assert!(is_disconnect(kind), "{kind:?}");
            assert_eq!(decide(Dir::ToStdout, &io_end(kind), true), Verdict::Closed, "{kind:?}");
        }
    }

    #[test]
    fn other_io_errors_fail_and_name_the_direction() {
        for kind in [
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::InvalidData,
            io::ErrorKind::TimedOut,
            io::ErrorKind::Other,
        ] {
            assert!(!is_disconnect(kind), "{kind:?}");
        }
        assert_eq!(
            decide(Dir::ToSocket, &io_end(io::ErrorKind::PermissionDenied), true),
            Verdict::Failed("stdin to socket failed: boom".to_owned())
        );
        assert_eq!(
            decide(Dir::ToStdout, &io_end(io::ErrorKind::InvalidData), true),
            Verdict::Failed("socket to stdout failed: boom".to_owned())
        );
    }

    #[test]
    fn a_close_exits_0_silently_and_a_failure_exits_3_with_its_message() {
        assert_eq!(report(&Verdict::Closed), (None, 0));
        assert_eq!(
            report(&Verdict::Failed("x".to_owned())),
            (Some(ErrorBody::new(ErrorCode::Unavailable, "x")), 3)
        );
        assert_eq!(EXIT_TRANSPORT, 3);
        assert_eq!(EXIT_USAGE, 2);
    }

    #[test]
    fn arguments_are_refused_with_bad_request() {
        assert_eq!(check_args(&[]), Ok(None));
        let program = |folder: &str| ["--program".to_owned(), folder.to_owned()];
        assert_eq!(check_args(&program("1.2.3-0123abcd")), Ok(Some("1.2.3-0123abcd")));
        for folder in ["..", "newest", r"..\x-0123abcd", "../x-0123abcd", "c:x-0123abcd"] {
            assert!(check_args(&program(folder)).is_err(), "{folder}");
        }
        let err = check_args(&["--x".to_owned(), "y".to_owned()]).expect_err("refused");
        assert_eq!(err.code, ErrorCode::BadRequest);
        assert_eq!(
            err.message,
            r#"core connect takes only --program <version folder>, got ["--x", "y"]"#
        );
    }

    #[test]
    fn error_line_is_one_json_line_with_code_and_message() {
        let body = ErrorBody::new(ErrorCode::Unavailable, "line one\nline \"two\"").with_hint("retry");
        let line = error_line(&body);
        assert!(!line.contains('\n'), "{line:?}");
        let parsed: serde_json::Value = serde_json::from_str(&line).expect("json");
        assert_eq!(
            parsed,
            serde_json::json!({"code":"unavailable","message":"line one\nline \"two\"","hint":"retry"})
        );
        let bare = error_line(&failure_body("gone"));
        assert_eq!(bare, r#"{"code":"unavailable","message":"gone"}"#);
    }
}
