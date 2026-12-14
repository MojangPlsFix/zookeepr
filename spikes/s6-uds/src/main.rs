//! M0.S6 spike: `uds_windows` AF_UNIX on Windows. Subcommands are driven by `run-gate.ps1`.
//!
//! ```text
//! s6-uds info
//! s6-uds echo --path P [--bytes N] [--chunk N] [--jitter]
//! s6-uds pathlen --prefix DIR --suffix \REST [--lens 105,106,…] | --user NAME
//! s6-uds prep-dir --dir D --mode owner|open
//! s6-uds acl-check --path P [--dir]
//! s6-uds serve --path P [--path P2 …] [--harden-file] [--seconds N]
//! s6-uds connect --path P
//! s6-uds bindtest --path P
//! ```
//! Global: `--out FILE` also appends every output line to FILE (used when running as another user).

#[cfg(not(windows))]
fn main() {
    eprintln!("s6-uds only runs on Windows");
    std::process::exit(2);
}

#[cfg(windows)]
mod acl;
#[cfg(windows)]
mod echo;

#[cfg(windows)]
fn main() {
    win::main();
}

#[cfg(windows)]
mod win {
    use std::fs::OpenOptions;
    use std::io::{Read, Write};
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use uds_windows::{UnixListener, UnixStream};

    use crate::{acl, echo};

    static OUT: Mutex<Option<std::fs::File>> = Mutex::new(None);

    fn say(line: impl AsRef<str>) {
        let line = line.as_ref();
        println!("{line}");
        let _ = std::io::stdout().flush();
        if let Some(f) = OUT.lock().unwrap().as_mut() {
            let _ = writeln!(f, "{line}");
        }
    }

    struct Args(Vec<String>);
    impl Args {
        fn get(&self, k: &str) -> Option<&str> {
            self.0.iter().position(|a| a == k).and_then(|i| self.0.get(i + 1)).map(String::as_str)
        }
        fn all(&self, k: &str) -> Vec<&str> {
            self.0.windows(2).filter(|w| w[0] == k).map(|w| w[1].as_str()).collect()
        }
        fn has(&self, k: &str) -> bool {
            self.0.iter().any(|a| a == k)
        }
        fn req(&self, k: &str) -> &str {
            self.get(k).unwrap_or_else(|| {
                eprintln!("missing {k}");
                std::process::exit(2)
            })
        }
    }

    pub fn main() {
        let raw: Vec<String> = std::env::args().skip(1).collect();
        let Some(cmd) = raw.first().cloned() else {
            eprintln!("usage: s6-uds <info|echo|pathlen|prep-dir|acl-check|serve|connect> …");
            std::process::exit(2);
        };
        let a = Args(raw);
        if let Some(out) = a.get("--out") {
            *OUT.lock().unwrap() = OpenOptions::new().create(true).append(true).open(out).ok();
        }
        let code = match cmd.as_str() {
            "info" => info(),
            "echo" => echo_cmd(&a),
            "pathlen" => pathlen(&a),
            "prep-dir" => prep_dir(&a),
            "acl-check" => acl_check(&a),
            "serve" => serve(&a),
            "connect" => connect(&a),
            "bindtest" => bindtest(&a),
            other => {
                eprintln!("unknown command {other}");
                2
            }
        };
        std::process::exit(code);
    }

    /// The token's SID is authoritative; `USERNAME` is inherited from the parent when launched with `-Credential`.
    fn who() -> String {
        let user = std::env::var("USERNAME").unwrap_or_default();
        let sid = acl::current_user_sid().unwrap_or_else(|e| format!("<{e}>"));
        format!("env-user={user} token-sid={sid}")
    }

    fn info() -> i32 {
        say(format!("user: {}", who()));
        let la = std::env::var("LOCALAPPDATA").unwrap_or_default();
        say(format!("LOCALAPPDATA: {la} ({} UTF-8 bytes)", la.len()));
        say(format!("pid: {}", std::process::id()));
        0
    }

    fn echo_cmd(a: &Args) -> i32 {
        let cfg = echo::Cfg {
            path: PathBuf::from(a.req("--path")),
            total: a.get("--bytes").map_or(1 << 30, |s| s.parse().expect("--bytes")),
            chunk: a.get("--chunk").map_or(64 << 10, |s| s.parse().expect("--chunk")),
            jitter: a.has("--jitter"),
        };
        let r = match echo::run(&cfg) {
            Ok(r) => r,
            Err(e) => {
                say(format!("ECHO error: {e}"));
                return 1;
            }
        };
        let mib = cfg.total as f64 / (1024.0 * 1024.0);
        let ok = r.ok(cfg.total);
        say(format!(
            "ECHO bytes={} chunk={} jitter={} sent={} server_in={} server_out={} received={} mismatch_at={:?}",
            cfg.total, cfg.chunk, cfg.jitter, r.sent, r.server_in, r.server_out, r.received, r.mismatch_at
        ));
        say(format!(
            "ECHO elapsed={:.3}s payload={:.1} MiB/s (each direction), moved={:.1} MiB/s (both directions)",
            r.secs,
            mib / r.secs,
            2.0 * mib / r.secs
        ));
        say(format!("ECHO VERDICT {}", if ok { "PASS" } else { "FAIL" }));
        if ok { 0 } else { 1 }
    }

    /// Non-ASCII component of exactly `bytes` UTF-8 bytes: cycles 2-, 3-, 4-byte characters, `x` for the remainder.
    fn component(bytes: usize) -> String {
        let cyc = ['\u{e9}', '\u{65e5}', '\u{1F600}', 'a'];
        let mut s = String::new();
        let mut left = bytes;
        let mut i = 0;
        while left > 0 {
            let c = cyc[i % cyc.len()];
            i += 1;
            if c.len_utf8() <= left {
                s.push(c);
                left -= c.len_utf8();
            } else {
                s.push('x');
                left -= 1;
            }
        }
        s
    }

    /// Bind, connect, one byte each way, check the file is listed under its exact name. Returns a one-line result.
    fn try_path(sock: &Path) -> Result<String, String> {
        let dir = sock.parent().unwrap();
        std::fs::create_dir_all(dir).map_err(|e| format!("mkdir: {e}"))?;
        let _ = std::fs::remove_file(sock);
        let l = UnixListener::bind(sock).map_err(|e| format!("bind: {e}"))?;
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().map_err(|e| format!("accept: {e}"))?;
            let mut b = [0u8; 1];
            s.read_exact(&mut b).map_err(|e| format!("srv read: {e}"))?;
            s.write_all(&[b[0] ^ 0xff]).map_err(|e| format!("srv write: {e}"))?;
            Ok::<(), String>(())
        });
        let mut c = UnixStream::connect(sock).map_err(|e| format!("connect: {e}"))?;
        c.write_all(&[0x5a]).map_err(|e| format!("cli write: {e}"))?;
        let mut b = [0u8; 1];
        c.read_exact(&mut b).map_err(|e| format!("cli read: {e}"))?;
        t.join().map_err(|_| "server panicked".to_string())??;
        if b[0] != 0xa5 {
            return Err("echo mismatch".into());
        }
        let name = sock.file_name().unwrap();
        let listed = std::fs::read_dir(dir)
            .map_err(|e| format!("read_dir: {e}"))?
            .filter_map(Result::ok)
            .any(|e| e.file_name() == name);
        let meta = std::fs::symlink_metadata(sock).map_err(|e| format!("stat: {e}"))?;
        drop(c);
        let _ = std::fs::remove_file(sock);
        Ok(format!("bind=OK connect=OK roundtrip=OK listed_by_read_dir={listed} is_file_or_reparse={}", meta.file_type().is_symlink() || meta.is_file()))
    }

    fn pathlen(a: &Args) -> i32 {
        let mut bad = 0;
        let (prefix, suffix) = (a.get("--prefix").unwrap_or(r"C:\Users"), a.get("--suffix").unwrap_or(r"\AppData\Local\zookeepr\run\core.sock"));
        let cases: Vec<(String, PathBuf)> = if let Some(u) = a.get("--user") {
            vec![(format!("user={u:?}"), PathBuf::from(format!(r"{prefix}\{u}{suffix}")))]
        } else {
            let lens: Vec<usize> = a
                .get("--lens")
                .unwrap_or("105,106,107,108,109,110")
                .split(',')
                .map(|s| s.parse().expect("--lens"))
                .collect();
            lens.into_iter()
                .filter_map(|l| {
                    let u = l.checked_sub(prefix.len() + 1 + suffix.len()).filter(|u| *u > 0)?;
                    Some((format!("target_len={l}"), PathBuf::from(format!(r"{prefix}\{}{suffix}", component(u)))))
                })
                .collect()
        };
        for (label, p) in cases {
            let s = p.to_str().unwrap();
            let bytes = s.len();
            let chars = s.chars().count();
            // Expectation from uds_windows 1.2.1: path.len() >= 108 (sun_path size) is rejected, i.e. 107 bytes + NUL is the max.
            let expect_ok = bytes + 1 <= 108;
            let res = try_path(&p);
            let top = {
                let rest = s.strip_prefix(prefix).unwrap().trim_start_matches('\\');
                PathBuf::from(prefix).join(rest.split('\\').next().unwrap())
            };
            let verdict = match (&res, expect_ok) {
                (Ok(_), true) | (Err(_), false) => "as-expected",
                _ => {
                    bad += 1;
                    "UNEXPECTED"
                }
            };
            say(format!(
                "PATHLEN {label} utf8_bytes={bytes} bytes_with_nul={} chars={chars} path_escaped={} => {} [{verdict}]",
                bytes + 1,
                s.escape_default(),
                match &res {
                    Ok(m) => m.clone(),
                    Err(e) => format!("FAIL {e}"),
                }
            ));
            if top != Path::new(prefix) {
                let _ = std::fs::remove_dir_all(&top);
            }
        }
        say(format!("PATHLEN VERDICT {}", if bad == 0 { "PASS" } else { "FAIL" }));
        i32::from(bad != 0)
    }

    fn prep_dir(a: &Args) -> i32 {
        let dir = PathBuf::from(a.req("--dir"));
        let sid = match acl::current_user_sid() {
            Ok(s) => s,
            Err(e) => {
                say(format!("PREP sid error: {e}"));
                return 1;
            }
        };
        let sddl = match a.req("--mode") {
            "owner" => acl::owner_only_dir_sddl(&sid),
            "open" => acl::open_dir_sddl(&sid),
            m => {
                eprintln!("bad --mode {m}");
                return 2;
            }
        };
        if let Some(p) = dir.parent() {
            if let Err(e) = std::fs::create_dir_all(p) {
                say(format!("PREP mkdir parent: {e}"));
                return 1;
            }
        }
        match acl::create_dir_with_sddl(&dir, &sddl) {
            Ok(()) => {
                say(format!("PREP dir={} sddl_applied={sddl}", dir.display()));
                0
            }
            Err(e) => {
                say(format!("PREP create_dir_with_sddl: {e}"));
                1
            }
        }
    }

    fn acl_check(a: &Args) -> i32 {
        let path = PathBuf::from(a.req("--path"));
        let sid = acl::current_user_sid().unwrap_or_default();
        let sddl = match acl::sddl_of(&path) {
            Ok(s) => s,
            Err(e) => {
                say(format!("ACL {}: read error: {e}", path.display()));
                return 1;
            }
        };
        say(format!("ACL {} user_sid={sid} sddl={sddl}", path.display()));
        match acl::verify_owner_only(&sddl, &sid, a.has("--dir")) {
            Ok(()) => {
                say(format!("ACL {} VERDICT PASS (only {sid} is allowed)", path.display()));
                0
            }
            Err(why) => {
                say(format!("ACL {} VERDICT FAIL {why}", path.display()));
                1
            }
        }
    }

    fn serve(a: &Args) -> i32 {
        let paths = a.all("--path");
        let secs: u64 = a.get("--seconds").map_or(120, |s| s.parse().expect("--seconds"));
        let sid = acl::current_user_sid().unwrap_or_default();
        for p in paths {
            let p = PathBuf::from(p);
            let _ = std::fs::remove_file(&p);
            let l = match UnixListener::bind(&p) {
                Ok(l) => l,
                Err(e) => {
                    say(format!("SERVE bind {} failed: {e}", p.display()));
                    return 1;
                }
            };
            let hard = if a.has("--harden-file") {
                match acl::set_protected_dacl(&p, &acl::owner_only_file_sddl(&sid)) {
                    Ok(()) => "file DACL set".to_string(),
                    Err(e) => format!("file DACL FAILED: {e}"),
                }
            } else {
                "file DACL inherited".to_string()
            };
            say(format!("SERVE bound {} ({hard}) sddl={}", p.display(), acl::sddl_of(&p).unwrap_or_else(|e| format!("<{e}>"))));
            std::thread::spawn(move || {
                for c in l.incoming() {
                    match c {
                        Ok(mut s) => {
                            say(format!("SERVE accepted on {}", p.display()));
                            let _ = s.write_all(format!("zk-s6-hello pid={}\n", std::process::id()).as_bytes());
                        }
                        Err(e) => say(format!("SERVE accept error on {}: {e}", p.display())),
                    }
                }
            });
        }
        say("SERVE READY");
        std::thread::sleep(Duration::from_secs(secs));
        0
    }

    /// Bind without removing an existing file first: what a second core (or one restarted over a stale file) sees.
    fn bindtest(a: &Args) -> i32 {
        match UnixListener::bind(a.req("--path")) {
            Ok(_) => say("BINDTEST RESULT ok"),
            Err(e) => say(format!("BINDTEST RESULT err os_error={:?} kind={:?} msg={e}", e.raw_os_error(), e.kind())),
        }
        0
    }

    fn connect(a: &Args) -> i32 {
        let path = a.req("--path");
        say(format!("CONNECT as {} to {path}", who()));
        let t = Instant::now();
        match UnixStream::connect(path) {
            Ok(mut s) => {
                let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
                let mut buf = [0u8; 64];
                let n = s.read(&mut buf).unwrap_or(0);
                say(format!(
                    "CONNECT RESULT ok in {:?} banner={:?}",
                    t.elapsed(),
                    String::from_utf8_lossy(&buf[..n]).trim_end()
                ));
                0
            }
            Err(e) => {
                say(format!(
                    "CONNECT RESULT denied-or-failed os_error={:?} kind={:?} msg={e}",
                    e.raw_os_error(),
                    e.kind()
                ));
                10
            }
        }
    }
}
