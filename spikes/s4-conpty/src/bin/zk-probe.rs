//! zk-probe: raw-mode terminal query probe (ROADMAP M0.S4, reused by M1.X1).
//!
//! Puts its terminal in raw mode (no echo, no line editing), then sends each query in turn, reads until the reply's
//! protocol terminator under a deadline and keeps reading for a grace period to catch duplicates. A query passes
//! with exactly one well-formed reply within the deadline.
//!
//! Queries: `da1` (`CSI c`), `dsr` (`CSI 5 n`), `cpr` (`CSI 6 n`), `osc7501` (`OSC 7501;? ST`), `osc7501-bel`
//! (`OSC 7501;? BEL`; the reply's terminator follows the query's).
//!
//! Output: one `probe query=… replies=N first_ms=… reply=… ok=0|1` line per query and a final
//! `probe result=PASS|FAIL` line (values escaped by `vt::escape`), printed after the terminal is restored and
//! written to `--out` when given. Exit 0 = all pass, 1 = a query failed, 2 = error.
//!
//! Usage: `zk-probe [--queries da1,dsr,cpr,osc7501,osc7501-bel] [--timeout-ms 2000] [--grace-ms 500] [--out FILE]`

use s4_conpty::vt::{self, Scanner, Seq};
use std::io::Write;
use std::time::{Duration, Instant};

struct Query {
    name: &'static str,
    bytes: &'static [u8],
    is_reply: fn(&Seq) -> bool,
}

fn da1_reply(s: &Seq) -> bool {
    matches!(s, Seq::Csi { body, fin: b'c' } if body.first() == Some(&b'?'))
}

fn dsr_reply(s: &Seq) -> bool {
    matches!(s, Seq::Csi { body, fin: b'n' } if body == b"0" || body == b"3")
}

fn cpr_reply(s: &Seq) -> bool {
    matches!(s, Seq::Csi { body, fin: b'R' }
        if body.split(|&b| b == b';').count() == 2
            && body.split(|&b| b == b';').all(|p| !p.is_empty() && p.iter().all(u8::is_ascii_digit)))
}

fn osc7501_reply(s: &Seq) -> bool {
    // The query itself is `7501;?`; a reply carries the capability list after `?:`.
    matches!(s, Seq::Osc { data, .. } if data.starts_with(b"7501;?:"))
}

const QUERIES: &[Query] = &[
    Query {
        name: "da1",
        bytes: b"\x1b[c",
        is_reply: da1_reply,
    },
    Query {
        name: "dsr",
        bytes: b"\x1b[5n",
        is_reply: dsr_reply,
    },
    Query {
        name: "cpr",
        bytes: b"\x1b[6n",
        is_reply: cpr_reply,
    },
    Query {
        name: "osc7501",
        bytes: b"\x1b]7501;?\x1b\\",
        is_reply: osc7501_reply,
    },
    Query {
        name: "osc7501-bel",
        bytes: b"\x1b]7501;?\x07",
        is_reply: osc7501_reply,
    },
];

struct Args {
    queries: Vec<&'static Query>,
    timeout: Duration,
    grace: Duration,
    out: Option<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        queries: QUERIES.iter().collect(),
        timeout: Duration::from_millis(2000),
        grace: Duration::from_millis(500),
        out: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut val = || it.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--queries" => {
                a.queries = val()?
                    .split(',')
                    .map(|n| {
                        QUERIES
                            .iter()
                            .find(|q| q.name == n)
                            .ok_or_else(|| format!("unknown query {n}"))
                    })
                    .collect::<Result<_, _>>()?;
            }
            "--timeout-ms" => a.timeout = Duration::from_millis(val()?.parse().map_err(|e| format!("{e}"))?),
            "--grace-ms" => a.grace = Duration::from_millis(val()?.parse().map_err(|e| format!("{e}"))?),
            "--out" => a.out = Some(val()?),
            _ => return Err(format!("unknown argument {flag}")),
        }
    }
    Ok(a)
}

fn run(args: &Args) -> Result<(Vec<String>, bool), String> {
    let mut term = term::Term::open()?;
    let mut scanner = Scanner::new();
    let mut lines = Vec::new();
    let mut all_ok = true;
    for q in &args.queries {
        term.write(q.bytes)?;
        let t0 = Instant::now();
        let mut raw = Vec::new();
        let mut replies: Vec<Seq> = Vec::new();
        let mut first: Option<Duration> = None;
        let mut other = 0usize;
        loop {
            let deadline = t0 + first.map_or(args.timeout, |f| f + args.grace);
            if Instant::now() >= deadline {
                break;
            }
            let chunk = term.read(deadline)?;
            let at = t0.elapsed();
            raw.extend_from_slice(&chunk);
            scanner.feed(&chunk, |s| {
                if (q.is_reply)(&s) {
                    first.get_or_insert(at);
                    replies.push(s);
                } else {
                    other += 1;
                }
            });
        }
        let ok = replies.len() == 1 && first.is_some_and(|f| f <= args.timeout);
        all_ok &= ok;
        lines.push(format!(
            "probe query={} sent={} replies={} first_ms={} reply={} other_seqs={} raw={} ok={}",
            q.name,
            vt::escape(q.bytes),
            replies.len(),
            first.map_or("-".into(), |f| format!("{:.1}", f.as_secs_f64() * 1000.0)),
            replies.first().map_or("-".into(), |s| vt::escape(&vt::encode(s))),
            other,
            if raw.is_empty() { "-".into() } else { vt::escape(&raw) },
            u8::from(ok),
        ));
    }
    lines.push(format!(
        "probe result={} queries={} timeout_ms={} grace_ms={} platform={}",
        if all_ok { "PASS" } else { "FAIL" },
        args.queries.len(),
        args.timeout.as_millis(),
        args.grace.as_millis(),
        std::env::consts::OS,
    ));
    Ok((lines, all_ok))
}

fn main() {
    let code = match parse_args().and_then(|a| run(&a).map(|r| (a, r))) {
        Ok((args, (lines, ok))) => {
            let text = lines.join("\n") + "\n";
            print!("{text}");
            let _ = std::io::stdout().flush();
            if let Some(path) = &args.out
                && let Err(e) = std::fs::write(path, &text)
            {
                eprintln!("zk-probe: write {path}: {e}");
                std::process::exit(2);
            }
            if ok { 0 } else { 1 }
        }
        Err(e) => {
            eprintln!("zk-probe: {e}");
            2
        }
    };
    std::process::exit(code);
}

#[cfg(windows)]
mod term {
    use std::time::Instant;
    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
    use windows_sys::Win32::Storage::FileSystem::WriteFile;
    use windows_sys::Win32::System::Console::{
        ENABLE_PROCESSED_OUTPUT, ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
        FlushConsoleInputBuffer, GetConsoleMode, GetStdHandle, INPUT_RECORD, KEY_EVENT, ReadConsoleInputW,
        STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetConsoleMode,
    };
    use windows_sys::Win32::System::Threading::WaitForSingleObject;

    /// Console in raw VT mode: input mode is exactly `ENABLE_VIRTUAL_TERMINAL_INPUT` (no echo, no line input, no
    /// processed input), output gains VT processing. Both modes are restored on drop.
    pub struct Term {
        hin: HANDLE,
        hout: HANDLE,
        in_mode: u32,
        out_mode: u32,
        pending: Vec<u16>,
    }

    fn last_error(what: &str) -> String {
        format!("{what}: {}", std::io::Error::last_os_error())
    }

    impl Term {
        pub fn open() -> Result<Self, String> {
            unsafe {
                let hin = GetStdHandle(STD_INPUT_HANDLE);
                let hout = GetStdHandle(STD_OUTPUT_HANDLE);
                if hin.is_null() || hin == INVALID_HANDLE_VALUE || hout.is_null() || hout == INVALID_HANDLE_VALUE {
                    return Err("no console std handles".into());
                }
                let (mut in_mode, mut out_mode) = (0, 0);
                if GetConsoleMode(hin, &mut in_mode) == 0 {
                    return Err(last_error("stdin is not a console (GetConsoleMode)"));
                }
                if GetConsoleMode(hout, &mut out_mode) == 0 {
                    return Err(last_error("stdout is not a console (GetConsoleMode)"));
                }
                if SetConsoleMode(hin, ENABLE_VIRTUAL_TERMINAL_INPUT) == 0 {
                    return Err(last_error("SetConsoleMode(stdin)"));
                }
                let t = Self {
                    hin,
                    hout,
                    in_mode,
                    out_mode,
                    pending: Vec::new(),
                };
                if SetConsoleMode(
                    hout,
                    out_mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING,
                ) == 0
                {
                    return Err(last_error("SetConsoleMode(stdout)"));
                }
                // Typeahead (the Enter that started us) is not a reply.
                FlushConsoleInputBuffer(hin);
                Ok(t)
            }
        }

        pub fn write(&mut self, mut bytes: &[u8]) -> Result<(), String> {
            while !bytes.is_empty() {
                let mut n = 0u32;
                let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
                if unsafe { WriteFile(self.hout, bytes.as_ptr(), len, &mut n, std::ptr::null_mut()) } == 0 {
                    return Err(last_error("WriteFile(stdout)"));
                }
                bytes = &bytes[n as usize..];
            }
            Ok(())
        }

        /// Returns the characters of key-down events read before `deadline` (empty on timeout), UTF-8 encoded.
        pub fn read(&mut self, deadline: Instant) -> Result<Vec<u8>, String> {
            let ms = deadline.saturating_duration_since(Instant::now()).as_millis();
            let ms = u32::try_from(ms).unwrap_or(u32::MAX - 1);
            if unsafe { WaitForSingleObject(self.hin, ms) } != WAIT_OBJECT_0 {
                return Ok(Vec::new());
            }
            let mut recs: [INPUT_RECORD; 128] = unsafe { std::mem::zeroed() };
            let mut got = 0u32;
            if unsafe { ReadConsoleInputW(self.hin, recs.as_mut_ptr(), recs.len() as u32, &mut got) } == 0 {
                return Err(last_error("ReadConsoleInputW"));
            }
            for rec in &recs[..got as usize] {
                if u32::from(rec.EventType) != KEY_EVENT {
                    continue;
                }
                let k = unsafe { rec.Event.KeyEvent };
                let c = unsafe { k.uChar.UnicodeChar };
                if k.bKeyDown != 0 && c != 0 {
                    for _ in 0..k.wRepeatCount.max(1) {
                        self.pending.push(c);
                    }
                }
            }
            // Keep a trailing high surrogate for the next call.
            let keep = usize::from(self.pending.last().is_some_and(|&u| (0xD800..0xDC00).contains(&u)));
            let take = self.pending.len() - keep;
            let s = String::from_utf16_lossy(&self.pending[..take]);
            self.pending.drain(..take);
            Ok(s.into_bytes())
        }
    }

    impl Drop for Term {
        fn drop(&mut self) {
            unsafe {
                SetConsoleMode(self.hin, self.in_mode);
                SetConsoleMode(self.hout, self.out_mode);
            }
        }
    }
}

#[cfg(unix)]
mod term {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    use std::time::Instant;

    /// The controlling terminal (stdin/stdout) in raw mode through `stty`: no ICANON, no ECHO, reads return after
    /// at most 100 ms (`min 0 time 1`). The saved settings are restored on drop.
    pub struct Term {
        saved: String,
    }

    fn stty(args: &[&str]) -> Result<String, String> {
        let out = Command::new("stty")
            .args(args)
            .stdin(Stdio::inherit())
            .stderr(Stdio::inherit())
            .output()
            .map_err(|e| format!("stty: {e}"))?;
        if !out.status.success() {
            return Err(format!("stty {args:?} failed: {}", out.status));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }

    impl Term {
        pub fn open() -> Result<Self, String> {
            let saved = stty(&["-g"])?;
            stty(&["-icanon", "-echo", "min", "0", "time", "1"])?;
            Ok(Self { saved })
        }

        pub fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
            let mut out = std::io::stdout().lock();
            out.write_all(bytes)
                .and_then(|()| out.flush())
                .map_err(|e| format!("write stdout: {e}"))
        }

        pub fn read(&mut self, deadline: Instant) -> Result<Vec<u8>, String> {
            let mut buf = [0u8; 4096];
            while Instant::now() < deadline {
                let n = std::io::stdin()
                    .lock()
                    .read(&mut buf)
                    .map_err(|e| format!("read stdin: {e}"))?;
                if n > 0 {
                    return Ok(buf[..n].to_vec());
                }
            }
            Ok(Vec::new())
        }
    }

    impl Drop for Term {
        fn drop(&mut self) {
            let _ = stty(&[&self.saved]);
        }
    }
}
