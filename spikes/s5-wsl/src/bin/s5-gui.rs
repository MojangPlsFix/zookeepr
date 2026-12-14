//! M0.S5 test GUI: the app half of the Windows chain (D10, PLAN §Detaching per OS), launchable from Explorer,
//! Windows Terminal or VS Code without arguments. It reads `s5-gui.cfg` beside the exe, records how it was
//! launched (parent chain, outer job and its limits), creates the app's `KILL_ON_JOB_CLOSE | BREAKAWAY_OK` job,
//! starts the bridges in it (`zookeepr.exe core connect` and/or `wsl.exe -d <distro> --exec …`), completes the
//! `hello`/`welcome` handshake through each, checks the job membership of the daemon and of every `wsl.exe`, holds
//! for `hold_secs` and exits, which closes the job and kills the bridges. Report: `<report_dir>\gui-<pid>.txt`.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("s5-gui runs on Windows");
    std::process::exit(2);
}

#[cfg(windows)]
#[path = "../win.rs"]
mod win;

#[cfg(windows)]
fn main() {
    std::process::exit(imp::main());
}

#[cfg(windows)]
mod imp {
    use std::collections::HashMap;
    use std::fs::{File, OpenOptions};
    use std::io::Write;
    use std::os::windows::io::OwnedHandle;
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use super::win;

    fn now_ms() -> u128 {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis()
    }

    struct Report(File);

    impl Report {
        fn line(&mut self, s: impl AsRef<str>) {
            let _ = writeln!(self.0, "{} {}", now_ms(), s.as_ref());
            let _ = self.0.flush();
        }
    }

    fn config() -> HashMap<String, String> {
        let exe = std::env::current_exe().unwrap_or_default();
        let path = exe.with_file_name("s5-gui.cfg");
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
            .collect()
    }

    /// Sends `hello` and waits up to 45 s for the first frame back.
    fn handshake(child: &mut Child, rep: &mut Report, what: &str) {
        let mut stdin = child.stdin.take().expect("stdin");
        let mut stdout = child.stdout.take().expect("stdout");
        let t = Instant::now();
        if let Err(e) = win::write_msg(&mut stdin, win::HELLO) {
            rep.line(format!("{what}: hello write failed: {e}"));
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let first = win::read_frame(&mut stdout);
            let _ = tx.send(first);
            // Keep draining so the daemon never blocks on us.
            let mut sink = [0u8; 4096];
            while std::io::Read::read(&mut stdout, &mut sink).is_ok_and(|n| n > 0) {}
        });
        match rx.recv_timeout(Duration::from_secs(45)) {
            Ok(Ok((_, kind, body))) => rep.line(format!(
                "{what}: first frame kind {kind} after {} ms: {}",
                t.elapsed().as_millis(),
                String::from_utf8_lossy(&body)
            )),
            Ok(Err(e)) => rep.line(format!("{what}: read failed after {} ms: {e}", t.elapsed().as_millis())),
            Err(_) => rep.line(format!("{what}: no frame within 45 s")),
        }
        // The bridge's stdin stays open for the app's lifetime.
        std::mem::forget(stdin);
    }

    fn membership(job: &OwnedHandle, rep: &mut Report, label: &str) {
        let procs = win::snapshot();
        let members = win::job_members(job).unwrap_or_default();
        let named: Vec<String> =
            members.iter().map(|&p| format!("{p} ({})", win::name_of(&procs, p))).collect();
        rep.line(format!("{label}: app job members: {}", named.join(", ")));
        for p in procs.iter().filter(|p| {
            p.exe.eq_ignore_ascii_case("wsl.exe") || p.exe.eq_ignore_ascii_case("zookeepr.exe")
        }) {
            rep.line(format!(
                "{label}: {} | in app job: {} | in any job: {}",
                win::chain(&procs, p.pid, 4),
                win::yn(win::in_job(p.pid, Some(job))),
                win::yn(win::in_job(p.pid, None)),
            ));
        }
    }

    pub fn main() -> i32 {
        let cfg = config();
        let dir = cfg.get("report_dir").cloned().unwrap_or_else(|| ".".to_owned());
        let _ = std::fs::create_dir_all(&dir);
        let me = std::process::id();
        let Ok(file) = OpenOptions::new().create(true).append(true).open(format!("{dir}\\gui-{me}.txt")) else {
            return 1;
        };
        let mut rep = Report(file);
        let procs = win::snapshot();
        rep.line(format!("gui: pid {me}, chain {}", win::chain(&procs, me, 7)));
        let in_any = win::in_job(me, None);
        rep.line(format!("gui: in a job at start: {}", win::yn(in_any)));
        match win::job_limits(None) {
            Ok(f) => rep.line(format!("gui: outer job limits {}", win::decode_limits(f))),
            Err(e) => rep.line(format!("gui: outer job limits: none ({e})")),
        }
        let job = match win::app_job() {
            Ok(j) => j,
            Err(e) => {
                rep.line(format!("gui: cannot create the app job: {e}"));
                return 1;
            }
        };
        rep.line(format!("gui: app job limits {}", win::decode_limits(win::job_limits(Some(&job)).unwrap_or(0))));
        let mut children = Vec::new();

        if let Some(exe) = cfg.get("native_exe") {
            let mut cmd = Command::new(exe);
            cmd.args(["core", "connect"]).stdin(Stdio::piped()).stdout(Stdio::piped());
            if let Some(h) = cfg.get("native_home") {
                cmd.env("ZOOKEEPR_HOME", h);
            }
            if let Ok(err) = File::create(format!("{dir}\\gui-{me}-native-bridge.err")) {
                cmd.stderr(err);
            }
            match win::spawn_in(&job, &mut cmd) {
                Ok(mut child) => {
                    let bridge = child.id();
                    rep.line(format!("native: bridge pid {bridge}"));
                    handshake(&mut child, &mut rep, "native");
                    let procs = win::snapshot();
                    for d in procs.iter().filter(|p| p.ppid == bridge && p.exe.eq_ignore_ascii_case("zookeepr.exe")) {
                        rep.line(format!(
                            "native: daemon pid {} (child of the bridge) | in app job: {} | in any job: {}",
                            d.pid,
                            win::yn(win::in_job(d.pid, Some(&job))),
                            win::yn(win::in_job(d.pid, None)),
                        ));
                    }
                    children.push(child);
                }
                Err(e) => rep.line(format!("native: bridge spawn failed: {e}")),
            }
        }

        if let (Some(distro), Some(sh)) = (cfg.get("wsl_distro"), cfg.get("wsl_cmd")) {
            let mut cmd = Command::new(r"C:\Windows\System32\wsl.exe");
            cmd.args(["-d", distro, "--exec", "/bin/sh", "-c", sh])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped());
            if let Ok(err) = File::create(format!("{dir}\\gui-{me}-wsl-bridge.err")) {
                cmd.stderr(err);
            }
            match win::spawn_in(&job, &mut cmd) {
                Ok(mut child) => {
                    rep.line(format!("wsl: bridge pid {}", child.id()));
                    handshake(&mut child, &mut rep, "wsl");
                    children.push(child);
                }
                Err(e) => rep.line(format!("wsl: bridge spawn failed: {e}")),
            }
            let wait: u64 = cfg.get("keeper_wait_secs").and_then(|v| v.parse().ok()).unwrap_or(10);
            std::thread::sleep(Duration::from_secs(wait));
        }

        membership(&job, &mut rep, "up");
        rep.line("gui: chain up");
        let hold: u64 = cfg.get("hold_secs").and_then(|v| v.parse().ok()).unwrap_or(20);
        std::thread::sleep(Duration::from_secs(hold));
        membership(&job, &mut rep, "exit");
        rep.line("gui: exiting; the app job closes with this process");
        drop(children);
        0
    }
}
