//! M0.S5, the Linux side (static musl, runs inside the throwaway distro):
//!
//! - `echo <sock>`: a Unix-socket echo server, the far end of the `core connect` pump measurement.
//! - `keepalive <sock>`: the keeper's Linux half. Run by the Windows-side `wsl.exe -d <distro> --exec …`, it
//!   connects to `<sock>`, says who it is and blocks until EOF (the daemon going away), then exits, which ends the
//!   `wsl.exe` that keeps the distro running.
//! - `keeperd --sock <sock> --interop inherit|init [--wsl <path>]`: the daemon-owned keeper launcher of D7 as a
//!   stand-in for `core serve` (M1.W4 builds the real one): it launches the Windows-side keeper through interop,
//!   detached with `setsid -f`, accepts it, reports `persistence=durable|degraded`, and relaunches it with backoff
//!   when it goes away. `inherit` uses the caller's `WSL_INTEROP` (what a daemon started by a bridge or a shell
//!   inherits); `init` uses `/run/WSL/1_interop`, the distro init's interop server.

#[cfg(not(unix))]
fn main() {
    eprintln!("s5 runs inside WSL");
    std::process::exit(2);
}

#[cfg(unix)]
fn main() {
    std::process::exit(linux::main());
}

#[cfg(unix)]
mod linux {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    fn ts() -> String {
        let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        format!("{}.{:03}", d.as_secs(), d.subsec_millis())
    }

    macro_rules! log {
        ($($a:tt)*) => {{
            println!("{} {}", ts(), format!($($a)*));
            let _ = std::io::stdout().flush();
        }};
    }

    pub fn main() -> i32 {
        let args: Vec<String> = std::env::args().skip(1).collect();
        match (args.first().map(String::as_str), args.get(1)) {
            (Some("echo"), Some(sock)) => echo(sock),
            (Some("keepalive"), Some(sock)) => keepalive(sock),
            (Some("keeperd"), _) => keeperd(&args[1..]),
            _ => {
                eprintln!("usage: s5 echo <sock> | keepalive <sock> | keeperd --sock <p> --interop inherit|init");
                2
            }
        }
    }

    fn echo(path: &str) -> i32 {
        let _ = std::fs::remove_file(path);
        let listener = match UnixListener::bind(path) {
            Ok(l) => l,
            Err(e) => {
                log!("echo: bind {path}: {e}");
                return 1;
            }
        };
        log!("echo: listening on {path}, pid {}", std::process::id());
        for conn in listener.incoming() {
            let Ok(mut rd) = conn else { continue };
            std::thread::spawn(move || {
                let Ok(mut wr) = rd.try_clone() else { return };
                let mut buf = vec![0u8; 256 << 10];
                let mut total = 0u64;
                loop {
                    match rd.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if wr.write_all(&buf[..n]).is_err() {
                                break;
                            }
                            total += n as u64;
                        }
                    }
                }
                log!("echo: connection closed after {total} bytes");
            });
        }
        0
    }

    fn keepalive(path: &str) -> i32 {
        let mut sock = match UnixStream::connect(path) {
            Ok(s) => s,
            Err(e) => {
                log!("keepalive: connect {path}: {e}");
                return 1;
            }
        };
        let _ = writeln!(sock, "keeper {} {}", std::process::id(), std::os::unix::process::parent_id());
        let mut buf = [0u8; 64];
        loop {
            match sock.read(&mut buf) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) => {
                    log!("keepalive: read: {e}");
                    break;
                }
            }
        }
        log!("keepalive: daemon EOF, exiting");
        0
    }

    /// Interop works when the `WSLInterop` (or, with systemd, `WSLInterop-late`) binfmt entry is enabled and the
    /// interop socket exists.
    fn interop_problem(socket: Option<&str>) -> Option<String> {
        let enabled = std::fs::read_dir("/proc/sys/fs/binfmt_misc").ok().is_some_and(|dir| {
            dir.flatten().any(|e| {
                e.file_name().to_string_lossy().starts_with("WSLInterop")
                    && std::fs::read_to_string(e.path()).is_ok_and(|t| t.starts_with("enabled"))
            })
        });
        if !enabled {
            return Some("no enabled WSLInterop binfmt entry".to_owned());
        }
        match socket {
            None => Some("WSL_INTEROP is unset".to_owned()),
            Some(s) if !Path::new(s).exists() => Some(format!("interop socket {s} is gone")),
            Some(_) => None,
        }
    }

    fn accept_within(listener: &UnixListener, limit: Duration) -> Option<UnixStream> {
        let start = Instant::now();
        listener.set_nonblocking(true).ok()?;
        while start.elapsed() < limit {
            match listener.accept() {
                Ok((s, _)) => {
                    let _ = s.set_nonblocking(false);
                    return Some(s);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(20)),
                Err(_) => return None,
            }
        }
        None
    }

    fn keeperd(args: &[String]) -> i32 {
        let mut sock = None;
        let mut mode = "init".to_owned();
        let mut wsl = "/mnt/c/Windows/System32/wsl.exe".to_owned();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--sock" => sock = it.next().cloned(),
                "--interop" => mode = it.next().cloned().unwrap_or_default(),
                "--wsl" => wsl = it.next().cloned().unwrap_or_default(),
                _ => {}
            }
        }
        let Some(sock) = sock else {
            eprintln!("keeperd: --sock is required");
            return 2;
        };
        let interop = match mode.as_str() {
            "inherit" => std::env::var("WSL_INTEROP").ok(),
            "init" => Some("/run/WSL/1_interop".to_owned()),
            other => {
                eprintln!("keeperd: unknown --interop {other}");
                return 2;
            }
        };
        let distro = std::env::var("WSL_DISTRO_NAME").unwrap_or_default();
        let me = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let _ = std::fs::remove_file(&sock);
        let listener = match UnixListener::bind(&sock) {
            Ok(l) => l,
            Err(e) => {
                log!("keeperd: bind {sock}: {e}");
                return 1;
            }
        };
        log!(
            "keeperd: pid {} distro {distro} mode {mode} interop {:?} (inherited WSL_INTEROP {:?})",
            std::process::id(),
            interop,
            std::env::var("WSL_INTEROP").ok()
        );
        let backoff = [0u64, 1, 2, 5, 10, 30];
        let mut failures = 0usize;
        loop {
            std::thread::sleep(Duration::from_secs(backoff[failures.min(backoff.len() - 1)]));
            if let Some(why) = interop_problem(interop.as_deref()) {
                log!("keeperd: persistence=degraded ({why})");
                failures += 1;
                continue;
            }
            let t0 = Instant::now();
            let mut cmd = Command::new("setsid");
            cmd.arg("-f").arg(&wsl).args(["-d", &distro, "--exec", &me, "keepalive", &sock]);
            if let Some(i) = &interop {
                cmd.env("WSL_INTEROP", i);
            }
            let status = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
            if !status.as_ref().is_ok_and(|s| s.success()) {
                log!("keeperd: persistence=degraded (cannot launch the keeper: {status:?})");
                failures += 1;
                continue;
            }
            let Some(conn) = accept_within(&listener, Duration::from_secs(30)) else {
                log!("keeperd: persistence=degraded (keeper did not connect within 30 s)");
                failures += 1;
                continue;
            };
            let mut line = String::new();
            let mut reader = BufReader::new(conn);
            let _ = reader.read_line(&mut line);
            log!(
                "keeperd: persistence=durable; {} connected {} ms after launch",
                line.trim(),
                t0.elapsed().as_millis()
            );
            failures = 0;
            let mut buf = [0u8; 64];
            while matches!(reader.read(&mut buf), Ok(n) if n > 0) {}
            log!("keeperd: persistence=degraded (keeper disconnected); relaunching");
            failures += 1;
        }
    }
}
