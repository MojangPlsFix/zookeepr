//! `zk-test-block [--ignore-hup] [<pipe>]`: the blocking child workload of the acceptance files (terminal-wsl.md
//! §Shared test fixtures). It blocks on a read of `<pipe>` until EOF, or forever without one, and exits 0 when
//! released or on SIGTERM/SIGHUP; `--ignore-hup` ignores SIGHUP. Without a pipe it also ends once nobody can read its
//! output any more, when that is a pipe (Unix): a test that is over takes with it what it had started. It replaces `sleep N` in every child workload.

use std::io::Read;

fn usage() -> ! {
    eprintln!("usage: zk-test-block [--ignore-hup] [<pipe>]");
    std::process::exit(2);
}

#[cfg(unix)]
fn watch_signals(ignore_hup: bool) {
    use signal_hook::consts::{SIGHUP, SIGTERM};
    use signal_hook::iterator::Signals;
    let mut signals = match Signals::new([SIGTERM, SIGHUP]) {
        Ok(signals) => signals,
        Err(err) => {
            eprintln!("zk-test-block: signals: {err}");
            std::process::exit(2);
        }
    };
    std::thread::spawn(move || {
        for signal in signals.forever() {
            if signal == SIGHUP && ignore_hup {
                continue;
            }
            std::process::exit(0);
        }
    });
}

#[cfg(not(unix))]
fn watch_signals(_ignore_hup: bool) {}

/// Returns when the other end of the output is closed, if that is a pipe.
#[cfg(unix)]
fn wait_for_reader() {
    use rustix::event::{PollFd, PollFlags, poll};
    let stdout = std::io::stdout();
    let is_pipe = rustix::fs::fstat(&stdout)
        .is_ok_and(|stat| rustix::fs::FileType::from_raw_mode(stat.st_mode) == rustix::fs::FileType::Fifo);
    if !is_pipe {
        return;
    }
    // No event is asked for: the end of the reader is always told.
    loop {
        match poll(&mut [PollFd::new(&stdout, PollFlags::empty())], None) {
            Ok(_) => std::process::exit(0),
            Err(rustix::io::Errno::INTR) => {}
            Err(_) => return,
        }
    }
}

#[cfg(not(unix))]
fn wait_for_reader() {}

fn main() {
    let mut ignore_hup = false;
    let mut pipe = None;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--ignore-hup" => ignore_hup = true,
            flag if flag.starts_with("--") => usage(),
            _ if pipe.is_none() => pipe = Some(arg),
            _ => usage(),
        }
    }
    watch_signals(ignore_hup);
    match pipe {
        Some(path) => {
            let mut file = match std::fs::File::open(&path) {
                Ok(file) => file,
                Err(err) => {
                    eprintln!("zk-test-block: {path}: {err}");
                    std::process::exit(2);
                }
            };
            let mut sink = [0u8; 256];
            while matches!(file.read(&mut sink), Ok(n) if n > 0) {}
        }
        None => {
            wait_for_reader();
            loop {
                std::thread::park();
            }
        }
    }
}
