//! `zookeepr core connect`: stdio <-> socket pump with autostart, used for every environment (M1.W3).
//!
//! The app (and `wsl.exe -d <distro> --exec … core connect`) speaks the framed protocol on this process's
//! stdio; the bridge connects to the instance socket through the launcher (autostarting the daemon for an
//! unmanaged caller, D10/D43) and relays bytes verbatim in both directions: it never parses a frame, so the
//! handshake stays end-to-end and a newer bridge relays an older daemon's `welcome` unchanged.
//!
//! Two threads, one per direction, each blocked in a read. Whichever direction ends first (EOF on stdin, the
//! daemon closing the socket, or an error) shuts the socket down in both directions, which wakes the other
//! thread and the daemon's reader and writer, and the process exits: the closing of the socket and of the
//! inherited stdio is the exit itself, so a bridge never outlives either end. Failures are one JSON line on
//! stderr with exit code 3; a plain close of either end exits 0. Decisions are in [`super::bridge_plan`].

use std::io::{self, Read, Write};
use std::process::ExitCode;
use std::sync::{Arc, mpsc};
use std::thread;

use zookeepr_proto::error::ErrorBody;

use super::bridge_plan::{self, Dir, EXIT_TRANSPORT, EXIT_USAGE, End, Verdict};
use super::launch;
use super::platform::{self, Stream};

/// Relay buffer of each direction; one frame's DATA chunk (`DATA_CHUNK`).
const BUF: usize = 64 << 10;

/// Runs `zookeepr core connect`; `args` are the arguments after `connect` (there are none). Returns the exit
/// code: 0 when an end closed, 3 when the daemon cannot be reached or autostarted or the connection broke
/// (one JSON line on stderr), 2 on a usage error.
pub fn run(args: &[String]) -> ExitCode {
    if let Err(body) = bridge_plan::check_args(args) {
        return fail(&body, EXIT_USAGE);
    }
    let layout = match crate::layout::resolve_current() {
        Ok(layout) => layout,
        Err(err) => {
            let body = bridge_plan::failure_body(&format!("cannot resolve the instance: {err}"));
            return fail(&body, EXIT_TRANSPORT);
        }
    };
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(err) => {
            let body = bridge_plan::failure_body(&format!("cannot find this executable: {err}"));
            return fail(&body, EXIT_TRANSPORT);
        }
    };
    let sock = match launch::connect(&layout, &launch::caller_env(), &exe) {
        Ok(sock) => sock,
        Err(err) => return fail(&err.body(), EXIT_TRANSPORT),
    };
    finish(&pump(io::stdin(), io::stdout(), sock))
}

/// Writes the one error line and returns `code`.
fn fail(body: &ErrorBody, code: u8) -> ExitCode {
    // A closed stderr has nobody to tell.
    let _ = writeln!(io::stderr(), "{}", bridge_plan::error_line(body));
    ExitCode::from(code)
}

/// The exit code for how the pump ended; a failure also writes its one JSON line to stderr.
pub fn finish(verdict: &Verdict) -> ExitCode {
    match bridge_plan::report(verdict) {
        (Some(body), code) => fail(&body, code),
        (None, code) => ExitCode::from(code),
    }
}

/// Relays `stdin` → `sock` and `sock` → `stdout` until either direction ends, then shuts the socket down in both
/// directions and returns what the first end meant. The two threads are not joined: the one still blocked in a
/// read of `stdin` ends with that handle or with the process.
pub fn pump<I, O>(stdin: I, stdout: O, sock: Stream) -> Verdict
where
    I: Read + Send + 'static,
    O: Write + Send + 'static,
{
    let (tx, rx) = mpsc::channel();
    let started = (|| -> io::Result<Arc<Stream>> {
        let reader = platform::sys_try_clone(&sock)?;
        let shut = Arc::new(platform::sys_try_clone(&sock)?);
        spawn_dir(
            "zk-bridge-out",
            Dir::ToStdout,
            reader,
            stdout,
            Arc::clone(&shut),
            tx.clone(),
        )?;
        spawn_dir("zk-bridge-in", Dir::ToSocket, stdin, sock, Arc::clone(&shut), tx)?;
        Ok(shut)
    })();
    let shut = match started {
        Ok(shut) => shut,
        Err(err) => return Verdict::Failed(format!("cannot start the pump: {err}")),
    };
    let verdict = match rx.recv() {
        Ok((dir, end)) => bridge_plan::decide(dir, &end),
        Err(_) => Verdict::Failed("the pump threads ended without a result".to_owned()),
    };
    // Already shut by the direction that ended; this also covers the threads dying without a report.
    let _ = platform::sys_shutdown(&shut);
    verdict
}

/// Starts one direction: copies `from` to `to` until it ends, reports how it ended, then shuts the socket down in
/// both directions (waking the other direction and the daemon's reader and writer). Reporting first keeps the
/// other direction's reaction to the shutdown from being taken for the cause.
fn spawn_dir<R, W>(
    name: &str,
    dir: Dir,
    mut from: R,
    mut to: W,
    shut: Arc<Stream>,
    tx: mpsc::Sender<(Dir, End)>,
) -> io::Result<()>
where
    R: Read + Send + 'static,
    W: Write + Send + 'static,
{
    thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let end = copy(&mut from, &mut to);
            // The receiver is gone once the first direction reported; the second report is not needed.
            let _ = tx.send((dir, end));
            let _ = platform::sys_shutdown(&shut);
        })
        .map(drop)
}

/// Copies `from` to `to`, flushing after every chunk so a buffered sink (stdout) never holds bytes back.
fn copy<R: Read, W: Write>(from: &mut R, to: &mut W) -> End {
    let mut buf = vec![0u8; BUF];
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => return End::Eof,
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return End::from_io(&err),
        };
        if let Err(err) = to.write_all(&buf[..n]).and_then(|()| to.flush()) {
            return End::from_io(&err);
        }
    }
}
