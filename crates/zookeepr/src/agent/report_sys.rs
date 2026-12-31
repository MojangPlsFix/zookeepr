//! IO shell of `zookeepr agent report-session` (D41, User decisions 2026-12-19), the command the session hooks and
//! extensions run: outside a zookeepr terminal (no `ZOOKEEPR_TERMINAL_ID` or `ZOOKEEPR_SOCKET`) it exits at once,
//! before reading anything (a hook that waits on its stdin first stalls the harness); a hook's stdin is read up to
//! [`MAX_INPUT`] bytes and until it is idle for [`IDLE`]; the report goes to the terminal's daemon (never
//! autostarted) within [`TIMEOUT`]. Silent, and it always exits 0. The decisions are [`super::report`].

use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use zookeepr_proto::agent::AGENT_REPORT_SESSION;
use zookeepr_proto::ids::TerminalId;

use super::harness::Harness;
use super::report;

/// The most of a hook's stdin that is read.
const MAX_INPUT: usize = 64 * 1024;
/// A hook's stdin that sends nothing for this long is taken as complete.
const IDLE: Duration = Duration::from_millis(500);
/// The longest the report may take to reach the daemon.
const TIMEOUT: Duration = Duration::from_millis(500);

/// stdin until EOF, [`MAX_INPUT`] bytes or [`IDLE`] without data. The reader thread is left behind when stdin
/// stays open; the process ends soon after.
fn read_stdin() -> Vec<u8> {
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        let mut chunk = [0u8; 8192];
        while let Ok(n @ 1..) = stdin.read(&mut chunk) {
            if tx.send(chunk[..n].to_vec()).is_err() {
                return;
            }
        }
    });
    let mut input = Vec::new();
    while input.len() < MAX_INPUT {
        match rx.recv_timeout(IDLE) {
            Ok(chunk) => input.extend_from_slice(&chunk),
            Err(_) => break,
        }
    }
    input.truncate(MAX_INPUT);
    input
}

/// Runs `zookeepr agent report-session`; `args` follow `report-session`. Always returns 0.
pub fn run(args: &[String]) -> i32 {
    let terminal = std::env::var("ZOOKEEPR_TERMINAL_ID")
        .ok()
        .and_then(|t| t.parse::<TerminalId>().ok());
    let socket = std::env::var_os("ZOOKEEPR_SOCKET")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let (Some(terminal), Some(socket), Some(args)) = (terminal, socket, report::parse(args)) else {
        return 0;
    };
    let seq = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |at| u64::try_from(at.as_nanos()).unwrap_or(u64::MAX));
    let sent = if args.reads_stdin() {
        let parent = Harness::from_key(&args.harness)
            .and_then(|harness| harness.spec().parent_session_env)
            .and_then(|name| std::env::var(name).ok());
        report::from_hook(&args, &read_stdin(), terminal, seq, parent.as_deref())
    } else {
        let argv = std::env::var(report::ARGV_ENV).ok();
        Some(report::from_args(&args, argv.as_deref(), terminal, seq))
    };
    if let Some(sent) = sent {
        let at = Instant::now();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(crate::usage::reporter_sys::request(
                &socket,
                AGENT_REPORT_SESSION,
                &sent,
            ));
        });
        // The result changes nothing: the next session start reports again.
        let _ = rx.recv_timeout(TIMEOUT.saturating_sub(at.elapsed()));
    }
    0
}
