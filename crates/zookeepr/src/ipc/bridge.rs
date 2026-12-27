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
//!
//! A core that closes the connection before sending a byte never served it: a killed core's listener can still
//! queue a connect after its client connections closed (the kernel releases them first), so a bridge started at
//! the old connection's EOF may reach it. The launcher then runs again and what stdin sent is sent again on the
//! new connection, so the app's attempt reaches the core that replaces it. That is only ever the `hello`: the app
//! sends nothing else until the core answered it (`conn::env`, `conn::instance`), so a request a dying core may
//! have recorded never reaches its successor too.

use std::io::{self, Read, Write};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::Instant;

use zookeepr_proto::error::ErrorBody;

use super::bridge_plan::{self, Dir, EXIT_TRANSPORT, EXIT_USAGE, End, Verdict};
use super::launch;
use super::platform::{self, Stream};

/// Relay buffer of each direction; one frame's DATA chunk (`DATA_CHUNK`).
const BUF: usize = 64 << 10;

/// Runs `zookeepr core connect`; `args` are the arguments after `connect`: none, or
/// `--program <folder>`, the versioned copy to start where no core runs. Returns the exit
/// code: 0 when an end closed, 3 when the daemon cannot be reached or autostarted or the connection broke
/// (one JSON line on stderr), 2 on a usage error.
pub fn run(args: &[String]) -> ExitCode {
    let newer = match bridge_plan::check_args(args) {
        Ok(newer) => newer,
        Err(body) => return fail(&body, EXIT_USAGE),
    };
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
    // An SSH login with administrator rights starts nothing of a newer version itself: only its core, without them.
    let newer = newer.map(|folder| layout.core.join(folder).join(launch::copy::exe_name()));
    let exe = newer.filter(|program| program.is_file()).unwrap_or(exe);
    let env = launch::caller_env();
    let first = Instant::now();
    let sock = match launch::connect(&layout, &env, &exe) {
        Ok(sock) => sock,
        Err(err) => return fail(&err.body(), EXIT_TRANSPORT),
    };
    launch::keep_login(&layout, &env, &exe, &sock);
    let relaunch = || {
        launch::policy::relaunches(first.elapsed()).then(|| {
            // The old core is still going away: give it a poll interval, as the launcher's own waits do.
            thread::sleep(launch::policy::POLL);
            launch::connect(&layout, &env, &exe).map_err(|err| err.body())
        })
    };
    finish(&relay(io::stdin(), io::stdout(), sock, relaunch))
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

/// [`relay`] without another connection: a core that closes before answering ends the bridge as a close.
pub fn pump<I, O>(stdin: I, stdout: O, sock: Stream) -> Verdict
where
    I: Read + Send + 'static,
    O: Write + Send + 'static,
{
    relay(stdin, stdout, sock, || None)
}

/// Where stdin's bytes go: the current connection, and what went to connections whose core has not answered.
struct Upstream {
    sock: Stream,
    /// The connection's number; a report about an earlier one is stale.
    link: u32,
    /// Set by the connection's reader at the core's first byte.
    answered: Arc<AtomicBool>,
    /// Everything stdin sent while no core answered, sent again on the next connection; `None` once one answered.
    sent: Option<Vec<u8>>,
}

/// How one direction ended: stdin's end (`link` none) or connection `link`'s, and whether its core had answered.
struct Report {
    dir: Dir,
    link: Option<u32>,
    end: End,
    answered: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Relays `stdin` → `sock` and `sock` → `stdout` until either direction ends, then shuts the socket down in both
/// directions and returns what the first end meant. A core that closes before its first byte is replaced by
/// `relaunch`'s connection, which gets everything stdin sent so far; `None` ends the bridge as a close. The
/// threads are not joined: the one still blocked in a read of `stdin` ends with that handle or with the process.
pub fn relay<I, O, R>(stdin: I, stdout: O, sock: Stream, mut relaunch: R) -> Verdict
where
    I: Read + Send + 'static,
    O: Write + Send + 'static,
    R: FnMut() -> Option<Result<Stream, ErrorBody>>,
{
    let (tx, rx) = mpsc::channel();
    let stdout = Arc::new(Mutex::new(stdout));
    let mut link = 0;
    let started = (|| -> io::Result<(Arc<Mutex<Upstream>>, Arc<Stream>)> {
        let answered = Arc::new(AtomicBool::new(false));
        let shut = Arc::new(platform::sys_try_clone(&sock)?);
        spawn_out(
            link,
            &sock,
            Arc::clone(&stdout),
            Arc::clone(&answered),
            Arc::clone(&shut),
            tx.clone(),
        )?;
        let upstream = Arc::new(Mutex::new(Upstream {
            sock,
            link,
            answered,
            sent: Some(Vec::new()),
        }));
        spawn_in(stdin, Arc::clone(&upstream), tx.clone())?;
        Ok((upstream, shut))
    })();
    let (upstream, mut shut) = match started {
        Ok(started) => started,
        Err(err) => return Verdict::Failed(format!("cannot start the pump: {err}")),
    };
    let verdict = loop {
        let Ok(report) = rx.recv() else {
            break Verdict::Failed("the pump threads ended without a result".to_owned());
        };
        if report.link.is_some_and(|l| l != link) {
            continue;
        }
        match bridge_plan::decide(report.dir, &report.end, report.answered) {
            Verdict::Unanswered => match relaunch() {
                Some(Ok(sock)) => {
                    link += 1;
                    match reconnect(link, sock, &upstream, &stdout, &tx) {
                        Ok(next) => shut = next,
                        Err(err) => break Verdict::Failed(format!("cannot start the pump: {err}")),
                    }
                }
                Some(Err(body)) => break Verdict::Unreachable(body),
                None => break Verdict::Closed,
            },
            verdict => break verdict,
        }
    };
    // Already shut by the direction that ended; this also covers the threads dying without a report.
    let _ = platform::sys_shutdown(&shut);
    verdict
}

/// Makes `sock` connection `link`: stdin's bytes go to it, starting with what the unanswered ones got, and its
/// reader copies to `stdout`. Returns the handle that shuts it down.
fn reconnect<O: Write + Send + 'static>(
    link: u32,
    mut sock: Stream,
    upstream: &Mutex<Upstream>,
    stdout: &Arc<Mutex<O>>,
    tx: &mpsc::Sender<Report>,
) -> io::Result<Arc<Stream>> {
    let answered = Arc::new(AtomicBool::new(false));
    let shut = Arc::new(platform::sys_try_clone(&sock)?);
    spawn_out(
        link,
        &sock,
        Arc::clone(stdout),
        Arc::clone(&answered),
        Arc::clone(&shut),
        tx.clone(),
    )?;
    let mut up = lock(upstream);
    if let Some(sent) = &up.sent {
        // A failed write shows as this connection's end, which its reader reports.
        let _ = sock.write_all(sent);
    }
    up.sock = sock;
    up.link = link;
    up.answered = answered;
    Ok(shut)
}

/// Starts connection `link`'s reader: copies the socket to `stdout` (marking `answered` at the first byte) until
/// it ends, reports how, then shuts the socket down in both directions (waking stdin's side and the daemon's
/// reader and writer). Reporting first keeps the other direction's reaction to the shutdown from being taken for
/// the cause.
fn spawn_out<O: Write + Send + 'static>(
    link: u32,
    sock: &Stream,
    stdout: Arc<Mutex<O>>,
    answered: Arc<AtomicBool>,
    shut: Arc<Stream>,
    tx: mpsc::Sender<Report>,
) -> io::Result<()> {
    let mut from = platform::sys_try_clone(sock)?;
    thread::Builder::new()
        .name("zk-bridge-out".to_owned())
        .spawn(move || {
            let end = copy(&mut from, &mut *lock(&stdout), || {
                answered.store(true, Ordering::Release)
            });
            let report = Report {
                dir: Dir::ToStdout,
                link: Some(link),
                end,
                answered: answered.load(Ordering::Acquire),
            };
            // The receiver is gone once the first direction reported; the second report is not needed.
            let _ = tx.send(report);
            let _ = platform::sys_shutdown(&shut);
        })
        .map(drop)
}

/// Starts stdin's side: copies stdin to the current connection until stdin ends, or a write to an answered
/// connection fails, then reports how and shuts that connection down. Until a core answers, every chunk is kept
/// for the next connection, and a failed write is left to the connection's reader to report.
fn spawn_in<I: Read + Send + 'static>(
    mut stdin: I,
    upstream: Arc<Mutex<Upstream>>,
    tx: mpsc::Sender<Report>,
) -> io::Result<()> {
    thread::Builder::new()
        .name("zk-bridge-in".to_owned())
        .spawn(move || {
            let mut buf = vec![0u8; BUF];
            let (link, end) = loop {
                let n = match stdin.read(&mut buf) {
                    Ok(0) => break (None, End::Eof),
                    Ok(n) => n,
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                    Err(err) => break (None, End::from_io(&err)),
                };
                let mut up = lock(&upstream);
                let answered = up.answered.load(Ordering::Acquire);
                if answered {
                    up.sent = None;
                } else if let Some(sent) = &mut up.sent {
                    sent.extend_from_slice(&buf[..n]);
                }
                if let Err(err) = up.sock.write_all(&buf[..n])
                    && answered
                {
                    break (Some(up.link), End::from_io(&err));
                }
            };
            let report = Report {
                dir: Dir::ToSocket,
                link,
                end,
                answered: true,
            };
            let _ = tx.send(report);
            let _ = platform::sys_shutdown(&lock(&upstream).sock);
        })
        .map(drop)
}

/// Copies `from` to `to`, flushing after every chunk so a buffered sink (stdout) never holds bytes back;
/// `on_data` runs before each chunk is written.
fn copy<R: Read, W: Write>(from: &mut R, to: &mut W, on_data: impl Fn()) -> End {
    let mut buf = vec![0u8; BUF];
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => return End::Eof,
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return End::from_io(&err),
        };
        on_data();
        if let Err(err) = to.write_all(&buf[..n]).and_then(|()| to.flush()) {
            return End::from_io(&err);
        }
    }
}
