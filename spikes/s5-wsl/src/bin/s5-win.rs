//! M0.S5, the Windows console side:
//!
//! - `deploy`: the D54 deploy over the `wsl.exe` pipe (`deploy.sh`), with fault injection: `--truncate-at <n>`
//!   closes stdin after n bytes, `--kill-at <n>` kills `wsl.exe` after n bytes.
//! - `pump`: `wsl.exe -d <distro> --exec env ZOOKEEPR_SOCKET=<sock> <bin> core connect` against `s5 echo <sock>`:
//!   small-message round trips, then a bulk round trip checked byte for byte.
//! - `probe <pid>…`, `procs <exe>`: parent chain, job membership and windows of processes.
//! - `closewin <pid>`: WM_CLOSE to the visible windows of a process and its console host (closing a WSL window).
//! - `jobrun [--breakaway] -- <exe> <args…>`: runs a program inside a `KILL_ON_JOB_CLOSE` job that denies breakaway
//!   (or allows it with `--breakaway`), the way a launcher like VS Code may, waits for it, then closes the job.

#[cfg(not(windows))]
fn main() {
    eprintln!("s5-win runs on Windows");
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
    use std::io::{Read, Write};
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use super::win;

    const WSL: &str = r"C:\Windows\System32\wsl.exe";
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const SCRIPT: &str = include_str!("../../deploy.sh");

    fn opt(args: &[String], name: &str) -> Option<String> {
        args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
    }

    pub fn main() -> i32 {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let rest = &args[1.min(args.len())..];
        match args.first().map(String::as_str) {
            Some("deploy") => deploy(rest),
            Some("pump") => pump(rest),
            Some("probe") => probe(rest),
            Some("procs") => procs(rest),
            Some("closewin") => closewin(rest),
            Some("jobrun") => jobrun(rest),
            _ => {
                eprintln!("usage: s5-win deploy|pump|probe|procs|closewin …");
                2
            }
        }
    }

    fn wsl_sh(distro: &str, user: Option<&str>, argv: &[&str]) -> Command {
        let mut c = Command::new(WSL);
        c.args(["-d", distro]);
        if let Some(u) = user {
            c.args(["-u", u]);
        }
        c.args(["--exec", "/bin/sh", "-c", SCRIPT, "sh"]).args(argv);
        c.creation_flags(CREATE_NO_WINDOW);
        c
    }

    fn deploy(args: &[String]) -> i32 {
        let (Some(distro), Some(file), Some(sha), Some(key)) =
            (opt(args, "--distro"), opt(args, "--file"), opt(args, "--sha"), opt(args, "--key"))
        else {
            eprintln!("deploy --distro D --file F --sha S --key K [--root R] [--truncate-at N|--kill-at N] [--force]");
            return 2;
        };
        let user = opt(args, "--user");
        let root = opt(args, "--root").unwrap_or_else(|| ".local/share/zookeepr".to_owned());
        let bytes = std::fs::read(&file).expect("read the bundled binary");
        let n = bytes.len().to_string();
        let force = args.iter().any(|a| a == "--force");

        let t0 = Instant::now();
        let out = wsl_sh(&distro, user.as_deref(), &["check", &root, &key, &n, &sha]).stdin(Stdio::null()).output().expect("wsl.exe");
        let check = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        println!(
            "check: {check} (exit {:?}, {} ms){}",
            out.status.code(),
            t0.elapsed().as_millis(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
        if check == "ok" && !force {
            return 0;
        }

        let cut = opt(args, "--truncate-at").or(opt(args, "--kill-at")).and_then(|v| v.parse::<usize>().ok());
        let kill = opt(args, "--kill-at").is_some();
        let t1 = Instant::now();
        let mut child = wsl_sh(&distro, user.as_deref(), &["deploy", &root, &key, &n, &sha])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("wsl.exe");
        let mut stdin = child.stdin.take().expect("stdin");
        let end = cut.unwrap_or(bytes.len()).min(bytes.len());
        let mut sent = 0;
        for chunk in bytes[..end].chunks(64 << 10) {
            if stdin.write_all(chunk).is_err() {
                break;
            }
            sent += chunk.len();
        }
        let _ = stdin.flush();
        if kill {
            std::thread::sleep(Duration::from_millis(300));
            let _ = child.kill();
            println!("deploy: killed wsl.exe after {sent} bytes");
        }
        drop(stdin);
        let out = child.wait_with_output().expect("wait");
        println!(
            "deploy: sent {sent}/{} bytes, exit {:?}, {} ms, stdout {:?}, stderr {:?}",
            bytes.len(),
            out.status.code(),
            t1.elapsed().as_millis(),
            String::from_utf8_lossy(&out.stdout).trim(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
        i32::from(!out.status.success())
    }

    fn splitmix(mut z: u64) -> u64 {
        z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    const BLOCK: usize = 64 << 10;

    /// Block `k` of the bulk stream (64 KiB, position-derived).
    fn block(k: u64, out: &mut [u8]) {
        for (i, w) in out.chunks_exact_mut(8).enumerate() {
            w.copy_from_slice(&splitmix((k << 13) | i as u64).to_le_bytes());
        }
    }

    fn pump(args: &[String]) -> i32 {
        let (Some(distro), Some(bin), Some(sock)) = (opt(args, "--distro"), opt(args, "--bin"), opt(args, "--sock"))
        else {
            eprintln!("pump --distro D --bin B --sock P [--mib 1024] [--msgs 10000] [--size 64]");
            return 2;
        };
        let mib: u64 = opt(args, "--mib").and_then(|v| v.parse().ok()).unwrap_or(1024);
        let msgs: usize = opt(args, "--msgs").and_then(|v| v.parse().ok()).unwrap_or(10_000);
        let size: usize = opt(args, "--size").and_then(|v| v.parse().ok()).unwrap_or(64);

        let t0 = Instant::now();
        let mut child = Command::new(WSL)
            .args(["-d", &distro, "--exec", "env", &format!("ZOOKEEPR_SOCKET={sock}"), &bin, "core", "connect"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("wsl.exe");
        let mut tx = child.stdin.take().expect("stdin");
        let mut rx = child.stdout.take().expect("stdout");

        // Small messages, one in flight at a time.
        let mut rtt = Vec::with_capacity(msgs);
        let mut out = vec![0u8; size];
        let mut back = vec![0u8; size];
        let mut bad = 0usize;
        for i in 0..msgs + 100 {
            for (j, b) in out.iter_mut().enumerate() {
                *b = (i * 31 + j) as u8;
            }
            let t = Instant::now();
            tx.write_all(&out).expect("write");
            tx.flush().ok();
            rx.read_exact(&mut back).expect("read echo");
            let dt = t.elapsed();
            if i == 0 {
                println!("pump: first echo {} ms after spawning wsl.exe", t0.elapsed().as_millis());
            }
            if back != out {
                bad += 1;
            }
            if i >= 100 {
                rtt.push(dt);
            }
        }
        rtt.sort();
        let pct = |p: f64| rtt[((rtt.len() as f64 * p) as usize).min(rtt.len() - 1)].as_secs_f64() * 1e3;
        println!(
            "pump: {msgs} x {size} B round trips: p50 {:.3} ms, p95 {:.3} ms, p99 {:.3} ms, max {:.3} ms, mismatched {bad}",
            pct(0.50),
            pct(0.95),
            pct(0.99),
            rtt.last().map_or(0.0, |d| d.as_secs_f64() * 1e3)
        );

        // Bulk: a writer thread streams `mib` MiB; this thread reads and checks every byte.
        let blocks = mib * 1024 * 1024 / BLOCK as u64;
        let total = blocks * BLOCK as u64;
        let t1 = Instant::now();
        let writer = std::thread::spawn(move || {
            let mut buf = vec![0u8; BLOCK];
            for k in 0..blocks {
                block(k, &mut buf);
                tx.write_all(&buf).expect("bulk write");
            }
            tx.flush().ok();
            tx // closed by the caller after the read side is done
        });
        let mut expect = vec![0u8; BLOCK];
        let mut buf = vec![0u8; 256 << 10];
        let (mut got, mut corrupt, mut k, mut pos) = (0u64, 0u64, 0u64, BLOCK);
        while got < total {
            let n = rx.read(&mut buf).expect("bulk read");
            if n == 0 {
                break;
            }
            let mut s = &buf[..n];
            while !s.is_empty() {
                if pos == BLOCK {
                    block(k, &mut expect);
                    k += 1;
                    pos = 0;
                }
                let m = s.len().min(BLOCK - pos);
                corrupt += s[..m].iter().zip(&expect[pos..pos + m]).filter(|(a, b)| a != b).count() as u64;
                pos += m;
                s = &s[m..];
            }
            got += n as u64;
        }
        let secs = t1.elapsed().as_secs_f64();
        let tx = writer.join().expect("writer");
        println!(
            "pump: bulk {} MiB sent, {} bytes received, {} corrupt bytes, {:.2} s, {:.1} MB/s ({:.1} MiB/s) each way",
            mib,
            got,
            corrupt,
            secs,
            got as f64 / secs / 1e6,
            got as f64 / secs / (1024.0 * 1024.0)
        );
        drop(tx);
        let status = child.wait().expect("wait");
        println!("pump: bridge exited {:?} after stdin EOF", status.code());
        i32::from(got != total || corrupt != 0 || bad != 0)
    }

    fn describe(procs: &[win::Proc], pid: u32) {
        let wins: Vec<String> = win::windows_of(&win::console_family(procs, pid))
            .into_iter()
            .filter(|w| w.3)
            .map(|w| format!("{}:{}", w.1, w.2))
            .collect();
        println!(
            "{} | in any job: {} | visible windows: {}",
            win::chain(procs, pid, 5),
            win::yn(win::in_job(pid, None)),
            if wins.is_empty() { "none".to_owned() } else { wins.join(",") }
        );
    }

    fn probe(args: &[String]) -> i32 {
        let procs = win::snapshot();
        for pid in args.iter().filter_map(|a| a.parse::<u32>().ok()) {
            describe(&procs, pid);
        }
        0
    }

    fn procs(args: &[String]) -> i32 {
        let want = args.first().map(|s| s.to_ascii_lowercase()).unwrap_or_default();
        let procs = win::snapshot();
        for p in procs.iter().filter(|p| p.exe.to_ascii_lowercase().contains(&want)) {
            describe(&procs, p.pid);
        }
        0
    }

    fn jobrun(args: &[String]) -> i32 {
        let Some(sep) = args.iter().position(|a| a == "--") else {
            eprintln!("jobrun [--breakaway] [--close-after <s>] -- <exe> <args…>");
            return 2;
        };
        let flags = 0x2000 | if args[..sep].iter().any(|a| a == "--breakaway") { 0x800 } else { 0 };
        let job = win::job_with(flags).expect("job");
        let mut cmd = Command::new(&args[sep + 1]);
        cmd.args(&args[sep + 2..]);
        let mut child = win::spawn_in(&job, &mut cmd).expect("spawn in job");
        println!("jobrun: pid {} in a job with limits {}", child.id(), win::decode_limits(flags));
        let close_after = opt(&args[..sep], "--close-after").and_then(|v| v.parse::<u64>().ok());
        let start = Instant::now();
        loop {
            if let Ok(Some(status)) = child.try_wait() {
                println!("jobrun: child exited {:?}; closing the job", status.code());
                break;
            }
            if close_after.is_some_and(|s| start.elapsed() >= Duration::from_secs(s)) {
                println!("jobrun: closing the job while the child runs (the launcher goes away)");
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        drop(job);
        0
    }

    fn closewin(args: &[String]) -> i32 {
        let procs = win::snapshot();
        let mut n = 0;
        for pid in args.iter().filter_map(|a| a.parse::<u32>().ok()) {
            for w in win::windows_of(&win::console_family(&procs, pid)).into_iter().filter(|w| w.3) {
                if win::close_window(w.0) {
                    println!("WM_CLOSE -> {:#x} (pid {}, {})", w.0, w.1, w.2);
                    n += 1;
                }
            }
        }
        i32::from(n == 0)
    }
}
