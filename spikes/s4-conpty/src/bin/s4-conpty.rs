//! s4-conpty: ROADMAP M0.S4 ConPTY host.
//!
//! Creates a pseudo console through the bundled `conpty.dll` (loaded by absolute path; `OpenConsole.exe` at
//! `<dir>\x64\`) or the inbox kernel32 `CreatePseudoConsole`, starts pwsh 7 (or `zk-probe` directly) in it and acts
//! as the outer terminal: the reader thread scans the output for OSC/CSI sequences and answers DA1, DSR, CPR and
//! `OSC 7501;?` the way zookeepr's libghostty-vt `WRITE_PTY` would. Replies are distinguishable from answers the
//! console host makes itself: DA1 `CSI ? 62 ; 22 c` (libghostty-vt's), CPR is the sentinel `CSI 17 ; 42 R`.
//!
//! Scenario `pwsh`: pwsh starts with a prompt integration emitting OSC 7 and OSC 133 A/B/C/D; the host types a
//! command line that runs `zk-probe` and then emits OSC 7501 and OSC 9 reports, waits for the next prompt and types
//! `exit`. Scenario `direct`: `zk-probe` is the pseudo console's only client.
//!
//! Writes `<out>\<label>.report.txt` (also printed), `<label>.transcript.bin` (raw ConPTY output) and
//! `<label>.probe.txt` (zk-probe's result). Exit 0 = gate PASS, 1 = FAIL, 2 = error.
//!
//! Usage: `s4-conpty --label NAME (--inbox | --conpty-dir DIR) --probe zk-probe.exe --out DIR
//!         [--scenario pwsh --shell pwsh.exe | --scenario direct]`

#[cfg(not(windows))]
fn main() {
    eprintln!("s4-conpty drives Windows ConPTY; build it for x86_64-pc-windows-msvc");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    std::process::exit(win::main());
}

#[cfg(windows)]
mod win {
    use s4_conpty::vt::{self, Scanner, Seq};
    use std::ffi::{OsStr, c_void};
    use std::fmt::Write as _;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::ptr::{null, null_mut};
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
    use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
    use windows_sys::Win32::System::Console::{COORD, HPCON};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
        TerminateJobObject,
    };
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleFileNameW, GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
        LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows_sys::Win32::System::Pipes::CreatePipe;
    use windows_sys::Win32::System::Threading::{
        CREATE_SUSPENDED, CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
        GetCurrentProcessId, GetExitCodeProcess, InitializeProcThreadAttributeList, OpenProcess,
        PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW, ResumeThread, STARTF_USESTDHANDLES,
        STARTUPINFOEXW, UpdateProcThreadAttribute, WaitForSingleObject,
    };

    /// libghostty-vt's DA1 answer (M1.X1 asserts it).
    const DA1_REPLY: &[u8] = b"\x1b[?62;22c";
    const DSR_REPLY: &[u8] = b"\x1b[0n";
    /// Sentinel position: the console host's own CPR answer would carry its real cursor.
    const CPR_REPLY: &[u8] = b"\x1b[17;42R";
    /// libghostty-vt 1.1.0's probe reply minus the terminator, which follows the query's (docs/spikes/a-ghostty.md).
    const OSC7501_REPLY: &[u8] = b"\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth";
    const ROUND_TRIP_LIMIT_MS: f64 = 2000.0;
    const COLS: i16 = 120;
    const ROWS: i16 = 30;

    /// pwsh prompt integration (the D21 shape: `prompt` wrapped after profiles; `PSConsoleHostReadLine` wrapped
    /// once PSReadLine is loaded so OSC 133;C marks command start).
    const INTEGRATION: &str = r#"
$global:__zk_first = $true
function global:prompt {
    $ok = $?
    $code = $global:LASTEXITCODE
    if ($null -eq $code) { $code = 0 }
    if (-not $ok -and $code -eq 0) { $code = 1 }
    $e = [char]27; $a = [char]7
    $s = ''
    if (-not $global:__zk_first) { $s += "$e]133;D;$code$a" }
    $global:__zk_first = $false
    if (-not $global:__zk_rl -and (Test-Path Function:\PSConsoleHostReadLine)) {
        $global:__zk_rl = $function:PSConsoleHostReadLine
        function global:PSConsoleHostReadLine {
            $line = & $global:__zk_rl
            [Console]::Write("$([char]27)]133;C$([char]7)")
            $line
        }
    }
    $loc = $executionContext.SessionState.Path.CurrentLocation
    $s += "$e]7;file://$env:COMPUTERNAME/$($loc.ProviderPath -replace '\\', '/')$e\"
    $s += "$e]133;A$a"
    $s += "PS $loc> "
    $s += "$e]133;B$a"
    $s
}
"#;

    /// OSC payloads the typed command emits (exact) and the prompt emits (prefix).
    struct OscGate {
        name: &'static str,
        data: &'static [u8],
        exact: bool,
        required: bool,
    }
    const OSC_GATES: &[OscGate] = &[
        OscGate {
            name: "osc7",
            data: b"7;file://",
            exact: false,
            required: true,
        },
        OscGate {
            name: "osc133-A",
            data: b"133;A",
            exact: true,
            required: true,
        },
        OscGate {
            name: "osc133-B",
            data: b"133;B",
            exact: true,
            required: true,
        },
        OscGate {
            name: "osc133-C",
            data: b"133;C",
            exact: true,
            required: true,
        },
        OscGate {
            name: "osc133-D",
            data: b"133;D;",
            exact: false,
            required: true,
        },
        OscGate {
            name: "osc7501-working-st",
            data: b"7501;state=working:app=zk-s4",
            exact: true,
            required: true,
        },
        OscGate {
            name: "osc7501-done-bel",
            data: b"7501;state=done:app=zk-s4:msg=ZG9uZQ==",
            exact: true,
            required: true,
        },
        OscGate {
            name: "osc9-notify",
            data: b"9;zk-s4 notify",
            exact: true,
            required: true,
        },
        OscGate {
            name: "osc9;4-progress",
            data: b"9;4;1;42",
            exact: true,
            required: false,
        },
        OscGate {
            name: "osc9;9-cwd",
            data: b"9;9;C:\\zk-s4",
            exact: true,
            required: false,
        },
    ];

    #[derive(Clone, Copy)]
    struct H(HANDLE);
    unsafe impl Send for H {}
    unsafe impl Sync for H {}

    type CreatePc = unsafe extern "system" fn(COORD, HANDLE, HANDLE, u32, *mut HPCON) -> i32;
    type ClosePc = unsafe extern "system" fn(HPCON);

    enum Mode {
        Inbox,
        Bundled(PathBuf),
    }

    #[derive(PartialEq)]
    enum Scenario {
        Pwsh,
        Direct,
    }

    struct Args {
        label: String,
        mode: Mode,
        scenario: Scenario,
        shell: Option<PathBuf>,
        probe: PathBuf,
        out: PathBuf,
    }

    fn parse_args() -> Result<Args, String> {
        let (mut label, mut mode, mut scenario, mut shell, mut probe, mut out) =
            (None, None, Scenario::Pwsh, None, None, None);
        let mut it = std::env::args_os().skip(1);
        while let Some(flag) = it.next() {
            let flag = flag.to_string_lossy().into_owned();
            let mut val = || it.next().ok_or_else(|| format!("{flag} needs a value"));
            match flag.as_str() {
                "--label" => label = Some(val()?.to_string_lossy().into_owned()),
                "--inbox" => mode = Some(Mode::Inbox),
                "--conpty-dir" => mode = Some(Mode::Bundled(abs(val()?)?)),
                "--scenario" => {
                    scenario = match val()?.to_str() {
                        Some("pwsh") => Scenario::Pwsh,
                        Some("direct") => Scenario::Direct,
                        other => return Err(format!("unknown scenario {other:?}")),
                    }
                }
                "--shell" => shell = Some(abs(val()?)?),
                "--probe" => probe = Some(abs(val()?)?),
                "--out" => out = Some(abs(val()?)?),
                _ => return Err(format!("unknown argument {flag}")),
            }
        }
        let a = Args {
            label: label.ok_or("--label is required")?,
            mode: mode.ok_or("--inbox or --conpty-dir is required")?,
            scenario,
            shell,
            probe: probe.ok_or("--probe is required")?,
            out: out.ok_or("--out is required")?,
        };
        if a.scenario == Scenario::Pwsh && a.shell.is_none() {
            return Err("--scenario pwsh needs --shell".into());
        }
        Ok(a)
    }

    fn abs(p: std::ffi::OsString) -> Result<PathBuf, String> {
        std::path::absolute(&p).map_err(|e| format!("{}: {e}", p.to_string_lossy()))
    }

    fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
        s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
    }

    fn os_err(what: &str) -> String {
        format!("{what}: {}", std::io::Error::last_os_error())
    }

    fn module_path(h: *mut c_void) -> String {
        let mut buf = vec![0u16; 1024];
        let n = unsafe { GetModuleFileNameW(h, buf.as_mut_ptr(), buf.len() as u32) } as usize;
        String::from_utf16_lossy(&buf[..n])
    }

    struct Api {
        create: CreatePc,
        close: ClosePc,
        module: String,
    }

    fn load(mode: &Mode) -> Result<Api, String> {
        unsafe {
            let h = match mode {
                Mode::Inbox => GetModuleHandleW(wide("kernel32.dll").as_ptr()),
                Mode::Bundled(dir) => {
                    let console = dir.join("x64").join("OpenConsole.exe");
                    if !console.is_file() {
                        return Err(format!(
                            "{} is missing (conpty.dll would fall back silently)",
                            console.display()
                        ));
                    }
                    LoadLibraryExW(
                        wide(dir.join("conpty.dll")).as_ptr(),
                        null_mut(),
                        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
                    )
                }
            };
            if h.is_null() {
                return Err(os_err("loading the ConPTY module"));
            }
            let create = GetProcAddress(h, c"CreatePseudoConsole".as_ptr().cast()).ok_or("no CreatePseudoConsole")?;
            let close = GetProcAddress(h, c"ClosePseudoConsole".as_ptr().cast()).ok_or("no ClosePseudoConsole")?;
            Ok(Api {
                create: std::mem::transmute::<unsafe extern "system" fn() -> isize, CreatePc>(create),
                close: std::mem::transmute::<unsafe extern "system" fn() -> isize, ClosePc>(close),
                module: module_path(h),
            })
        }
    }

    #[derive(Default)]
    struct Log {
        transcript: Vec<u8>,
        first_output_ms: Option<f64>,
        oscs: Vec<(f64, Vec<u8>, bool)>,
        /// Queries seen in the output: (ms, escaped sequence, kind answered or "-").
        queries: Vec<(f64, String, &'static str)>,
        /// DEC private mode sets/resets seen in the output.
        modes: Vec<(f64, String)>,
        probe_start_ms: Option<f64>,
    }

    struct Shared {
        t0: Instant,
        input: Mutex<H>,
        log: Mutex<Log>,
    }

    impl Shared {
        fn ms(&self) -> f64 {
            self.t0.elapsed().as_secs_f64() * 1000.0
        }

        fn send(&self, mut bytes: &[u8]) -> Result<(), String> {
            let h = self.input.lock().unwrap();
            while !bytes.is_empty() {
                let mut n = 0u32;
                if unsafe { WriteFile(h.0, bytes.as_ptr(), bytes.len() as u32, &mut n, null_mut()) } == 0 {
                    return Err(os_err("WriteFile(pty input)"));
                }
                bytes = &bytes[n as usize..];
            }
            Ok(())
        }
    }

    enum Ev {
        Osc(Vec<u8>),
        Eof,
    }

    fn reader(out: H, sh: Arc<Shared>, tx: Sender<Ev>) {
        let mut sc = Scanner::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let mut n = 0u32;
            let ok = unsafe { ReadFile(out.0, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut()) };
            if ok == 0 || n == 0 {
                break;
            }
            let ms = sh.ms();
            let chunk = &buf[..n as usize];
            {
                let mut log = sh.log.lock().unwrap();
                log.transcript.extend_from_slice(chunk);
                log.first_output_ms.get_or_insert(ms);
            }
            let mut seqs = Vec::new();
            sc.feed(chunk, |s| seqs.push(s));
            for s in seqs {
                handle(&sh, &tx, ms, s);
            }
        }
        unsafe { CloseHandle(out.0) };
        let _ = tx.send(Ev::Eof);
    }

    fn handle(sh: &Shared, tx: &Sender<Ev>, ms: f64, s: Seq) {
        let reply: Option<(&'static str, Vec<u8>)> = match &s {
            Seq::Csi { body, fin: b'c' } if body.is_empty() || body == b"0" => Some(("da1", DA1_REPLY.to_vec())),
            Seq::Csi { body, fin: b'n' } if body == b"5" => Some(("dsr", DSR_REPLY.to_vec())),
            Seq::Csi { body, fin: b'n' } if body == b"6" => Some(("cpr", CPR_REPLY.to_vec())),
            Seq::Osc { data, st: true } if data == b"7501;?" => Some(("osc7501", [OSC7501_REPLY, b"\x1b\\"].concat())),
            Seq::Osc { data, st: false } if data == b"7501;?" => {
                Some(("osc7501-bel", [OSC7501_REPLY, b"\x07"].concat()))
            }
            _ => None,
        };
        if let Some((_, r)) = &reply
            && let Err(e) = sh.send(r)
        {
            eprintln!("s4-conpty: reply failed: {e}");
        }
        let mut log = sh.log.lock().unwrap();
        let query_like = match &s {
            Seq::Csi { body, fin } => matches!(fin, b'c' | b'n' | b't') || (*fin == b'p' && body.ends_with(b"$")),
            Seq::Osc { .. } => reply.is_some(),
        };
        if query_like {
            log.queries
                .push((ms, vt::escape(&vt::encode(&s)), reply.as_ref().map_or("-", |r| r.0)));
        }
        match s {
            Seq::Osc { data, st } => {
                log.oscs.push((ms, data.clone(), st));
                drop(log);
                let _ = tx.send(Ev::Osc(data));
            }
            Seq::Csi { body, fin } if body.first() == Some(&b'?') && matches!(fin, b'h' | b'l') => {
                log.modes.push((ms, vt::escape(&vt::encode(&Seq::Csi { body, fin }))));
            }
            Seq::Csi { .. } => {}
        }
    }

    /// Waits for an OSC whose payload satisfies `pred`; `None` on timeout or EOF.
    fn wait_osc(rx: &Receiver<Ev>, timeout: Duration, pred: impl Fn(&[u8]) -> bool) -> Option<()> {
        let deadline = Instant::now() + timeout;
        loop {
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(Ev::Osc(d)) if pred(&d) => return Some(()),
                Ok(Ev::Osc(_)) => {}
                Ok(Ev::Eof) | Err(_) => return None,
            }
        }
    }

    fn base64(bytes: &[u8]) -> String {
        const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for c in bytes.chunks(3) {
            let n = (u32::from(c[0]) << 16)
                | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
                | u32::from(*c.get(2).unwrap_or(&0));
            for i in 0..4 {
                if i <= c.len() {
                    s.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
                } else {
                    s.push('=');
                }
            }
        }
        s
    }

    fn quote(p: &Path) -> String {
        format!("\"{}\"", p.display())
    }

    /// Children of this process: the console host started by CreatePseudoConsole shows up here.
    fn child_processes() -> Vec<(u32, String)> {
        let mut v = Vec::new();
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return v;
            }
            let me = GetCurrentProcessId();
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut ok = Process32FirstW(snap, &mut e);
            while ok != 0 {
                if e.th32ParentProcessID == me {
                    let mut image = String::from_utf16_lossy(
                        &e.szExeFile[..e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len())],
                    );
                    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, e.th32ProcessID);
                    if !h.is_null() {
                        let mut buf = vec![0u16; 1024];
                        let mut len = buf.len() as u32;
                        if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) != 0 {
                            image = String::from_utf16_lossy(&buf[..len as usize]);
                        }
                        CloseHandle(h);
                    }
                    v.push((e.th32ProcessID, image));
                }
                ok = Process32NextW(snap, &mut e);
            }
            CloseHandle(snap);
        }
        v
    }

    struct Child {
        process: HANDLE,
        job: HANDLE,
        pid: u32,
    }

    /// Starts `cmdline` attached to `hpc`: suspended, assigned to a kill-on-close job, then resumed. Null std
    /// handles with `STARTF_USESTDHANDLES` so the child never inherits ours (CI redirects them).
    fn spawn(cmdline: &str, hpc: HPCON) -> Result<Child, String> {
        unsafe {
            let mut size = 0usize;
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
            let mut attrs = vec![0u64; size.div_ceil(8)];
            let list = attrs.as_mut_ptr().cast::<c_void>();
            if InitializeProcThreadAttributeList(list, 1, 0, &mut size) == 0 {
                return Err(os_err("InitializeProcThreadAttributeList"));
            }
            if UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                hpc as *const c_void,
                size_of::<HPCON>(),
                null_mut(),
                null(),
            ) == 0
            {
                DeleteProcThreadAttributeList(list);
                return Err(os_err("UpdateProcThreadAttribute"));
            }
            let mut si: STARTUPINFOEXW = std::mem::zeroed();
            si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            si.lpAttributeList = list;
            let mut cmd = wide(cmdline);
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let ok = CreateProcessW(
                null(),
                cmd.as_mut_ptr(),
                null(),
                null(),
                0,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED,
                null(),
                null(),
                &si.StartupInfo,
                &mut pi,
            );
            DeleteProcThreadAttributeList(list);
            if ok == 0 {
                return Err(os_err("CreateProcessW"));
            }
            let job = CreateJobObjectW(null(), null());
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if job.is_null()
                || SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                ) == 0
                || AssignProcessToJobObject(job, pi.hProcess) == 0
            {
                return Err(os_err("job object"));
            }
            ResumeThread(pi.hThread);
            CloseHandle(pi.hThread);
            Ok(Child {
                process: pi.hProcess,
                job,
                pid: pi.dwProcessId,
            })
        }
    }

    pub fn main() -> i32 {
        match parse_args().and_then(|a| run(&a)) {
            Ok(true) => 0,
            Ok(false) => 1,
            Err(e) => {
                eprintln!("s4-conpty: {e}");
                2
            }
        }
    }

    fn run(args: &Args) -> Result<bool, String> {
        std::fs::create_dir_all(&args.out).map_err(|e| format!("{}: {e}", args.out.display()))?;
        let probe_out = args.out.join(format!("{}.probe.txt", args.label));
        let _ = std::fs::remove_file(&probe_out);
        let api = load(&args.mode)?;
        let mut rep = String::new();
        let mode_name = match args.mode {
            Mode::Inbox => "inbox",
            Mode::Bundled(_) => "bundled",
        };
        let scenario_name = if args.scenario == Scenario::Pwsh {
            "pwsh"
        } else {
            "direct"
        };
        let _ = writeln!(
            rep,
            "s4 label={} mode={mode_name} scenario={scenario_name} module={} size={COLS}x{ROWS} flags=0",
            args.label,
            vt::escape(api.module.as_bytes())
        );

        let (mut in_r, mut in_w, mut out_r, mut out_w) = (null_mut(), null_mut(), null_mut(), null_mut());
        unsafe {
            if CreatePipe(&mut in_r, &mut in_w, null(), 0) == 0 || CreatePipe(&mut out_r, &mut out_w, null(), 0) == 0 {
                return Err(os_err("CreatePipe"));
            }
        }
        let t0 = Instant::now();
        let mut hpc: HPCON = 0;
        let hr = unsafe { (api.create)(COORD { X: COLS, Y: ROWS }, in_r, out_w, 0, &mut hpc) };
        let create_ms = t0.elapsed().as_secs_f64() * 1000.0;
        unsafe {
            CloseHandle(in_r);
            CloseHandle(out_w);
        }
        if hr < 0 {
            return Err(format!("CreatePseudoConsole failed: HRESULT 0x{:08x}", hr as u32));
        }
        let _ = writeln!(rep, "s4 create_pseudo_console_ms={create_ms:.1}");
        for (pid, image) in child_processes() {
            let _ = writeln!(rep, "s4 console_host pid={pid} image={}", vt::escape(image.as_bytes()));
        }

        let sh = Arc::new(Shared {
            t0,
            input: Mutex::new(H(in_w)),
            log: Mutex::new(Log::default()),
        });
        let (tx, rx) = mpsc::channel();
        let reader_thread = {
            let (sh, out) = (Arc::clone(&sh), H(out_r));
            std::thread::spawn(move || reader(out, sh, tx))
        };

        let probe_cmd = format!("{} --out {}", quote(&args.probe), quote(&probe_out));
        let cmdline = match args.scenario {
            Scenario::Pwsh => {
                let script: Vec<u8> = INTEGRATION.encode_utf16().flat_map(u16::to_le_bytes).collect();
                format!(
                    "{} -NoLogo -NoProfile -NoExit -EncodedCommand {}",
                    quote(args.shell.as_deref().unwrap()),
                    base64(&script)
                )
            }
            Scenario::Direct => probe_cmd,
        };
        if args.scenario == Scenario::Direct {
            sh.log.lock().unwrap().probe_start_ms = Some(sh.ms());
        }
        let child = spawn(&cmdline, hpc)?;
        let spawn_ms = sh.ms();
        let _ = writeln!(rep, "s4 child pid={} spawned_ms={spawn_ms:.1}", child.pid);

        let mut notes = Vec::new();
        if args.scenario == Scenario::Pwsh {
            match wait_osc(&rx, Duration::from_secs(60), |d| d == b"133;B") {
                Some(()) => {
                    let _ = writeln!(rep, "s4 first_prompt_ms={:.1}", sh.ms());
                    std::thread::sleep(Duration::from_millis(500));
                    sh.log.lock().unwrap().probe_start_ms = Some(sh.ms());
                    let line = format!(
                        "& '{}' --out '{}'; $e = [char]27; $a = [char]7; [Console]::Write(\"$e]7501;state=working:app=zk-s4$e\\$e]9;zk-s4 notify$a$e]9;4;1;42$a$e]9;4;0;0$a$e]9;9;C:\\zk-s4$a$e]7501;state=done:app=zk-s4:msg=ZG9uZQ==$a\")\r",
                        args.probe.display(),
                        probe_out.display()
                    );
                    sh.send(line.as_bytes())?;
                    if wait_osc(&rx, Duration::from_secs(90), |d| d.starts_with(b"133;D")).is_some() {
                        let _ = writeln!(rep, "s4 command_done_ms={:.1}", sh.ms());
                    } else {
                        notes.push("no OSC 133;D within 90 s of typing the command");
                    }
                    std::thread::sleep(Duration::from_millis(300));
                    sh.send(b"exit\r")?;
                }
                None => notes.push("no OSC 133;B (prompt) within 60 s"),
            }
        }

        let waited = unsafe { WaitForSingleObject(child.process, 60_000) };
        if waited != WAIT_OBJECT_0 {
            notes.push("child did not exit within 60 s; job terminated");
            unsafe { TerminateJobObject(child.job, 1) };
            unsafe { WaitForSingleObject(child.process, 5_000) };
        }
        let mut code = 0u32;
        unsafe { GetExitCodeProcess(child.process, &mut code) };
        let _ = writeln!(rep, "s4 child_exit code={code} at_ms={:.1}", sh.ms());

        // ClosePseudoConsole can block until output is drained; the reader keeps draining meanwhile.
        let (ctx, crx) = mpsc::channel();
        let (close, h) = (api.close, hpc);
        std::thread::spawn(move || {
            unsafe { close(h) };
            let _ = ctx.send(());
        });
        match crx.recv_timeout(Duration::from_secs(15)) {
            Ok(()) => {
                let _ = writeln!(rep, "s4 close_pseudo_console_done_ms={:.1}", sh.ms());
            }
            Err(_) => notes.push("ClosePseudoConsole did not return within 15 s"),
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut eof = false;
        while !eof {
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(Ev::Eof) => eof = true,
                Ok(Ev::Osc(_)) => {}
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
            }
        }
        if eof {
            let _ = reader_thread.join();
            let _ = writeln!(rep, "s4 reader_eof_ms={:.1}", sh.ms());
        } else {
            notes.push("reader saw no EOF within 10 s of ClosePseudoConsole");
        }
        unsafe {
            CloseHandle(in_w);
            CloseHandle(child.process);
            CloseHandle(child.job);
        }

        let log = sh.log.lock().unwrap();
        let _ = std::fs::write(args.out.join(format!("{}.transcript.bin", args.label)), &log.transcript);
        let _ = writeln!(
            rep,
            "s4 output_bytes={} first_output_ms={}",
            log.transcript.len(),
            log.first_output_ms.map_or("-".into(), |m| format!("{m:.1}"))
        );
        for (ms, data, st) in &log.oscs {
            let _ = writeln!(
                rep,
                "s4 osc t_ms={ms:.1} term={} data={}",
                if *st { "ST" } else { "BEL" },
                vt::escape(data)
            );
        }
        for (ms, seq, answered) in &log.queries {
            let _ = writeln!(rep, "s4 query t_ms={ms:.1} seq={seq} answered={answered}");
        }
        for (ms, seq) in &log.modes {
            let _ = writeln!(rep, "s4 mode t_ms={ms:.1} seq={seq}");
        }
        for n in &notes {
            let _ = writeln!(rep, "s4 note {}", vt::escape(n.as_bytes()));
        }

        let mut pass = notes.is_empty();
        if args.scenario == Scenario::Pwsh {
            for g in OSC_GATES {
                let hits: Vec<_> = log
                    .oscs
                    .iter()
                    .filter(|(_, d, _)| if g.exact { d == g.data } else { d.starts_with(g.data) })
                    .collect();
                let ok = !hits.is_empty();
                if g.required {
                    pass &= ok;
                }
                let _ = writeln!(
                    rep,
                    "gate {} {} count={} term={} first={}{}",
                    g.name,
                    if ok { "PASS" } else { "FAIL" },
                    hits.len(),
                    hits.first().map_or("-", |h| if h.2 { "ST" } else { "BEL" }),
                    hits.first().map_or("-".into(), |h| vt::escape(&h.1)),
                    if g.required { "" } else { " (informational)" }
                );
            }
        }

        let start = log.probe_start_ms.unwrap_or(f64::INFINITY);
        let probe = std::fs::read_to_string(&probe_out).unwrap_or_default();
        let mut probe_lines = 0;
        for line in probe.lines() {
            let _ = writeln!(rep, "{line}");
            let f: std::collections::HashMap<&str, &str> = vt::fields(line).collect();
            let Some(&q) = f.get("query") else { continue };
            probe_lines += 1;
            let replies: usize = f.get("replies").and_then(|v| v.parse().ok()).unwrap_or(0);
            let first: Option<f64> = f.get("first_ms").and_then(|v| v.parse().ok());
            let reply = f.get("reply").map(|v| vt::unescape(v)).unwrap_or_default();
            let forwarded = log
                .queries
                .iter()
                .filter(|(ms, _, kind)| *ms >= start && *kind == q)
                .count();
            let ours: Vec<u8> = match q {
                "da1" => DA1_REPLY.to_vec(),
                "dsr" => DSR_REPLY.to_vec(),
                "cpr" => CPR_REPLY.to_vec(),
                "osc7501-bel" => [OSC7501_REPLY, b"\x07"].concat(),
                _ => [OSC7501_REPLY, b"\x1b\\"].concat(),
            };
            let source = match (replies, forwarded > 0, reply == ours) {
                (0, ..) => "none",
                (_, true, true) => "terminal",
                (_, false, _) => "console-host",
                (_, true, false) => "mixed",
            };
            let ok = replies == 1 && first.is_some_and(|f| f <= ROUND_TRIP_LIMIT_MS) && source == "terminal";
            pass &= ok;
            let _ = writeln!(
                rep,
                "gate roundtrip-{q} {} replies={replies} first_ms={} forwarded_to_terminal={forwarded} source={source} reply={}",
                if ok { "PASS" } else { "FAIL" },
                first.map_or("-".into(), |f| format!("{f:.1}")),
                vt::escape(&reply)
            );
        }
        if probe_lines == 0 {
            pass = false;
            let _ = writeln!(
                rep,
                "gate roundtrip FAIL no zk-probe result at {}",
                vt::escape(probe_out.display().to_string().as_bytes())
            );
        }
        let _ = writeln!(
            rep,
            "s4 verdict={} label={}",
            if pass { "PASS" } else { "FAIL" },
            args.label
        );
        print!("{rep}");
        std::fs::write(args.out.join(format!("{}.report.txt", args.label)), &rep).map_err(|e| e.to_string())?;
        Ok(pass)
    }
}
