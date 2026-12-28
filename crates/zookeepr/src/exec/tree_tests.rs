use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;

fn go(script: &str, timeout: Duration, stop: &AtomicBool) -> (Result<End, ExecError>, String) {
    let text = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&text);
    let output: Output = Arc::new(move |_, chunk| sink.lock().unwrap().extend_from_slice(chunk));
    let argv = ["/bin/sh", "-c", script].map(str::to_owned);
    let env = [("PATH".into(), "/usr/bin:/bin".into()), ("ONLY".into(), "this".into())];
    let tree = Tree {
        argv: &argv,
        env: &env,
        cwd: Path::new("/"),
        timeout,
        stop: &|| stop.load(Ordering::Acquire),
        note: None,
    };
    let end = run(&tree, &output);
    let text = String::from_utf8_lossy(&text.lock().unwrap()).into_owned();
    (end, text)
}

const LONG: Duration = Duration::from_secs(30);

/// Whether process `pid` (printed by the script), which was killed, goes: at once, or when the kernel gets to it.
fn gone(pid: &str) -> bool {
    let path = format!("/proc/{}/stat", pid.trim());
    let since = Instant::now();
    while std::fs::read_to_string(&path).is_ok_and(|stat| !stat.contains(") Z ")) {
        if since.elapsed() > LONG / 6 {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    true
}

#[test]
fn it_runs_without_input_in_its_own_environment() {
    let run = AtomicBool::new(false);
    let (end, text) = go("read x; echo \"$? $ONLY ${HOME-none} $PWD\"; exit 3", LONG, &run);
    assert_eq!((end, text.as_str()), (Ok(End::Exited(Some(3))), "1 this none /\n"));
    assert_eq!(go("kill -9 $$", LONG, &run).0, Ok(End::Exited(None)));
    // It has no terminal to ask on either.
    let (_, asked) = go("(echo hi > /dev/tty) 2>/dev/null || echo no tty", LONG, &run);
    assert_eq!(asked, "no tty\n");
}

/// Whatever it started ends with it, also a job in a process group of its own.
#[test]
fn its_processes_end_on_every_path() {
    let left = "sleep 60 & echo $!; ";
    let grouped = "set -m; sleep 60 & echo $!; ";
    let (run, stop) = (AtomicBool::new(false), AtomicBool::new(true));
    let short = Duration::from_millis(300);
    for start in [left, grouped] {
        let (end, pid) = go(&format!("{start} exit 0"), LONG, &run);
        assert_eq!(end, Ok(End::Exited(Some(0))));
        assert!(gone(&pid), "{start}: left after its exit");
        let (end, pid) = go(&format!("{start} wait"), short, &run);
        assert_eq!(end, Ok(End::TimedOut));
        assert!(gone(&pid), "{start}: left after its time");
    }
    let began = Instant::now();
    assert_eq!(go("sleep 60", LONG, &stop).0, Ok(End::Stopped));
    assert!(began.elapsed() < LONG / 2);
}

#[test]
fn a_program_that_cannot_start_is_an_error() {
    let stop = AtomicBool::new(false);
    let output: Output = Arc::new(|_, _| {});
    for argv in [vec![], vec!["/nonexistent/program".to_owned()]] {
        let tree = Tree {
            argv: &argv,
            env: &[],
            cwd: Path::new("/"),
            timeout: LONG,
            stop: &|| stop.load(Ordering::Acquire),
            note: None,
        };
        assert!(matches!(
            run(&tree, &output),
            Err(ExecError::NoProgram | ExecError::Spawn(_))
        ));
    }
}

/// One whose note cannot be kept never runs; a noted one runs under the id that was noted, without input.
#[test]
fn a_noted_program_starts_only_after_its_note() {
    let stop = AtomicBool::new(false);
    let text = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&text);
    let output: Output = Arc::new(move |_, chunk| sink.lock().unwrap().extend_from_slice(chunk));
    let argv = ["/bin/sh", "-c", "read x; echo \"$? $$ $1\"", "sh", "a  'b\""].map(str::to_owned);
    let noted = std::cell::Cell::new(0);
    let go = |note: Note<'_>| {
        text.lock().unwrap().clear();
        let tree = Tree {
            argv: &argv,
            env: &[],
            cwd: Path::new("/"),
            timeout: LONG,
            stop: &|| stop.load(Ordering::Acquire),
            note: Some(note),
        };
        let end = run(&tree, &output);
        (end, String::from_utf8(text.lock().unwrap().clone()).unwrap())
    };
    let (end, text) = go(&|pid| {
        noted.set(pid);
        Ok(())
    });
    assert_eq!(
        (end, text),
        (Ok(End::Exited(Some(0))), format!("1 {} a  'b\"\n", noted.get()))
    );
    let refused = go(&|_| Err("disk full".to_owned()));
    assert_eq!(refused, (Err(ExecError::Io("disk full".to_owned())), String::new()));
}
