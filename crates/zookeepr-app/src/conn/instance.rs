//! Single instance (M1.U21; D9, PLAN §States "Second launch"): the first app holds `app.lock` in the app state
//! dir for its lifetime; a second launch in the same `ZOOKEEPR_HOME` finds it held, asks the running app to show
//! itself with `app.activate` through the native core (a `cli`-role `core connect`, so it never becomes the
//! core's current app connection), and exits. The lock is an OS file lock, so a crashed app frees it (AC-CORE-39).

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Write as _};
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;
use zookeepr_proto::frame::{Origin, Payload, read_frame};
use zookeepr_proto::handshake::Role;
use zookeepr_proto::msg::{APP_ACTIVATE, ActivateResult, DaemonMsg, Reply, decode_daemon_msg};

use super::{Launch, Wire};

/// `app.lock` in the app state dir (D52).
pub const LOCK_FILE: &str = "app.lock";
/// How long a second launch waits for the running app's core to answer.
pub const ACTIVATE_TIMEOUT: Duration = Duration::from_millis(1500);

/// The held `app.lock`; released when dropped or when the process dies.
#[derive(Debug)]
pub struct AppLock(#[allow(dead_code)] File);

/// Who this launch is.
#[derive(Debug)]
pub enum Instance {
    /// The first app in this home.
    Primary(AppLock),
    /// Another app holds the lock.
    Secondary,
}

/// Takes `app.lock` in `state_dir` without waiting.
pub fn acquire(state_dir: &Path) -> io::Result<Instance> {
    std::fs::create_dir_all(state_dir)?;
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(state_dir.join(LOCK_FILE))?;
    match file.try_lock() {
        Ok(()) => {
            // The pid is informative only; the lock is what counts.
            let _ = file.set_len(0).and_then(|()| writeln!(file, "{}", std::process::id()));
            Ok(Instance::Primary(AppLock(file)))
        }
        Err(TryLockError::WouldBlock) => Ok(Instance::Secondary),
        Err(TryLockError::Error(err)) => Err(err),
    }
}

/// Sends `app.activate {}` through the core `launch` reaches; returns the result's `shown` (whether an app was
/// attached to receive it).
pub fn activate(launch: &Launch, timeout: Duration) -> Result<bool, String> {
    let mut child = launch
        .start()
        .map_err(|e| format!("cannot start {}: {e}", launch.program.display()))?;
    let (Some(stdin), Some(mut stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("the bridge has no stdio pipes".to_owned());
    };
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let wire = Wire::new(tx);
    // Only `hello` until the core answers: the bridge sends what it got before the core's first byte again to the
    // core that replaces one that closed unanswered, so the request goes out after the `welcome`.
    wire.hello(Role::Cli);
    let mut wire = Some(wire);
    let writer = thread::spawn(move || {
        let mut stdin = stdin;
        for bytes in rx {
            if stdin.write_all(&bytes).and_then(|()| stdin.flush()).is_err() {
                break;
            }
        }
        // Keeping stdin open until the answer arrives: the bridge ends at its EOF.
        stdin
    });
    let (answer_tx, answer_rx) = mpsc::channel::<Result<bool, String>>();
    thread::spawn(move || {
        let answer = loop {
            match read_frame(&mut stdout, Origin::Daemon) {
                Ok(Some(frame)) => {
                    let Ok(Payload::Msg(bytes)) = frame.parse_payload() else {
                        continue;
                    };
                    match decode_daemon_msg(bytes) {
                        Ok(DaemonMsg::Welcome(_)) => {
                            // The last frame: dropping the wire ends the writer, which keeps stdin open.
                            if let Some(wire) = wire.take() {
                                wire.request(1, APP_ACTIVATE, json!({}));
                            }
                        }
                        Ok(DaemonMsg::Response(r)) if r.id == 1 => {
                            break match r.reply {
                                Reply::Ok(v) => serde_json::from_value::<ActivateResult>(v)
                                    .map(|r| r.shown)
                                    .map_err(|e| e.to_string()),
                                Reply::Err(err) => Err(err.message),
                                Reply::Op(_) => Err("unexpected long operation".to_owned()),
                            };
                        }
                        Ok(DaemonMsg::Refused(r)) => break Err(format!("the core refused: {:?}", r.code)),
                        _ => {}
                    }
                }
                Ok(None) => break Err("the bridge closed before answering".to_owned()),
                Err(err) => break Err(err.to_string()),
            }
        };
        let _ = answer_tx.send(answer);
    });
    let deadline = Instant::now() + timeout;
    let answer = answer_rx
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .unwrap_or_else(|_| Err("no answer from the core".to_owned()));
    // The kill ends the bridge (also one stuck in its autostart) and with its stdout the reader, whose wire kept
    // the writer waiting when no `welcome` came; then stdin closes.
    let _ = child.kill();
    let _ = child.wait();
    drop(writer.join());
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lock_is_exclusive_per_state_dir_and_freed_on_drop() {
        let root = std::env::temp_dir().join(format!("zk-applock-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        let first = acquire(&a).expect("lock a");
        assert!(matches!(first, Instance::Primary(_)));
        assert!(matches!(acquire(&a).expect("lock a again"), Instance::Secondary));
        assert!(
            matches!(acquire(&b).expect("lock b"), Instance::Primary(_)),
            "another home is independent"
        );
        drop(first);
        assert!(matches!(acquire(&a).expect("relock a"), Instance::Primary(_)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn activate_reports_a_missing_bridge() {
        let launch = Launch::native("/nonexistent/zookeepr".into());
        assert!(activate(&launch, Duration::from_millis(50)).is_err());
    }
}
