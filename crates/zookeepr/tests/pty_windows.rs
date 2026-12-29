//! Real ConPTY tests (M1.T6, M1.X1 Windows half): the bundled ConPTY runs `cmd /c echo`, a `.cmd` found through
//! `PATHEXT` gets hostile arguments literally (BatBadBut), Ctrl+C is the byte `0x03`, a kill closes the console and
//! terminates the job, the kill-on-close job ends what a terminal left behind, the exit waits for the final output
//! but not for a descendant holding the console, the foreground (also a child that left the job), and
//! `terminal.new` + `terminal.attach` through `term::registry`, and the console buffer is exactly the visible grid
//! (M5.T1). Each test uses its own temp dir; waits poll in 5 ms steps up to a deadline.
#![cfg(windows)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use zookeepr::pty::{Exit, Processes, Pty, Size, Spawn};
use zookeepr::term::registry::Terminals;
use zookeepr::term::{Facts, Host, Records};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::frame::{Frame, Kind, Origin, SizeMsg, read_frame};
use zookeepr_proto::handshake::{Persistence, Role};
use zookeepr_proto::model::{AgentStatus, Creator, EnvId, EnvPath, TermId, TermState, TerminalRec};
use zookeepr_proto::msg::{EventBody, Settings, TerminalAttach, TerminalNew, TerminalRead, TerminalTarget};

#[path = "pty_windows/grown.rs"]
mod grown;
#[path = "pty_windows/left.rs"]
mod left;

const SIZE: Size = Size::new(120, 30);
const PATIENCE: Duration = Duration::from_secs(20);
const DA1: &[u8] = b"\x1b[c";
const DA1_REPLY: &[u8] = b"\x1b[?62;22c";

struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("zk-conpty-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Temp(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        zookeepr_testkit::remove::remove_left(&self.0);
    }
}

fn spec(dir: &Path, argv: &[&str], extra_path: Option<&Path>) -> Spawn {
    let mut env: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    if let Some(dir) = extra_path {
        for (key, value) in &mut env {
            if key.eq_ignore_ascii_case("PATH") {
                let mut path = dir.as_os_str().to_owned();
                path.push(";");
                path.push(&*value);
                *value = path;
            }
        }
    }
    Spawn {
        argv: argv.iter().map(OsString::from).collect(),
        cwd: dir.to_path_buf(),
        env,
        size: SIZE,
    }
}

/// A raw terminal: output collected, DA1 answered as the VT would, the exit reported once.
struct Term {
    pty: Option<Pty>,
    output: Arc<Mutex<Vec<u8>>>,
    /// Set when `exited` ran; any output after it is a bug.
    late: Arc<Mutex<bool>>,
    input: Option<Sender<Vec<u8>>>,
    exit: Receiver<(Exit, Instant)>,
}

impl Term {
    fn start(spec: &Spawn) -> Term {
        let output = Arc::new(Mutex::new(Vec::new()));
        let late = Arc::new(Mutex::new(false));
        let exited_flag = Arc::new(Mutex::new(false));
        let (input, input_rx) = mpsc::channel::<Vec<u8>>();
        let (exit_tx, exit) = mpsc::channel();
        let pty = Pty::spawn(
            spec,
            {
                let output = Arc::clone(&output);
                let late = Arc::clone(&late);
                let exited = Arc::clone(&exited_flag);
                let input = input.clone();
                move |chunk: &[u8]| {
                    if *exited.lock().unwrap() {
                        *late.lock().unwrap() = true;
                    }
                    if chunk.windows(DA1.len()).any(|w| w == DA1) {
                        let _ = input.send(DA1_REPLY.to_vec());
                    }
                    output.lock().unwrap().extend_from_slice(chunk);
                }
            },
            {
                let exited = Arc::clone(&exited_flag);
                move |exit| {
                    *exited.lock().unwrap() = true;
                    let _ = exit_tx.send((exit, Instant::now()));
                }
            },
            input_rx,
        )
        .unwrap();
        Term {
            pty: Some(pty),
            output,
            late,
            input: Some(input),
            exit,
        }
    }

    fn pty(&self) -> &Pty {
        self.pty.as_ref().unwrap()
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.output.lock().unwrap()).into_owned()
    }

    fn wait_text(&self, what: &str) {
        let deadline = Instant::now() + PATIENCE;
        while !self.text().contains(what) {
            assert!(Instant::now() < deadline, "{what:?} not in output:\n{}", self.text());
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn send(&self, bytes: &[u8]) {
        self.input.as_ref().unwrap().send(bytes.to_vec()).unwrap();
    }

    fn wait_exit(&self) -> (Exit, Instant) {
        let exit = self
            .exit
            .recv_timeout(PATIENCE)
            .unwrap_or_else(|_| panic!("no exit within {PATIENCE:?}; output:\n{}", self.text()));
        assert!(!*self.late.lock().unwrap(), "output after the exit");
        exit
    }

    /// Ends the terminal: drops the PTY and ends its input, so its threads finish and its job closes.
    fn finish(&mut self) {
        self.pty = None;
        self.input = None;
    }
}

fn running(pid: u32) -> bool {
    let out = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
}

fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !check() {
        assert!(Instant::now() < deadline, "{what} within {PATIENCE:?}");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn cmd_echo_runs_on_the_bundled_conpty() {
    // The test binary has `conpty\` beside it (build.rs), so the bundle loads and nothing is degraded.
    assert!(zookeepr::pty::warnings().is_empty(), "{:?}", zookeepr::pty::warnings());
    let temp = Temp::new();
    let term = Term::start(&spec(temp.path(), &["cmd", "/c", "echo zk-hello"], None));
    let (exit, _) = term.wait_exit();
    assert_eq!(
        exit,
        Exit {
            code: Some(0),
            signal: None
        }
    );
    assert!(term.text().contains("zk-hello"), "{}", term.text());
}

#[test]
fn a_cmd_file_on_path_gets_hostile_arguments_literally() {
    let temp = Temp::new();
    let script = "@echo off\r\n:loop\r\nif [%1]==[] goto :eof\r\necho %1>>\"%~dp0out.txt\"\r\nshift\r\ngoto loop\r\n";
    std::fs::write(temp.path().join("zkargs.cmd"), script).unwrap();
    let args = [
        "a b",
        "&echo INJECTED>pwned.txt",
        "x\"&echo INJECTED>pwned2.txt",
        "%PATH%",
        "100%",
        "a^b|c",
    ];
    let mut argv = vec!["zkargs"];
    argv.extend(args);
    let term = Term::start(&spec(temp.path(), &argv, Some(temp.path())));
    let (exit, _) = term.wait_exit();
    let out = std::fs::read_to_string(temp.path().join("out.txt")).unwrap_or_default();
    assert_eq!(exit.code, Some(0), "{out}\n{}", term.text());
    assert!(!temp.path().join("pwned.txt").exists(), "{out}");
    assert!(!temp.path().join("pwned2.txt").exists(), "{out}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines,
        [
            "\"a b\"",
            "\"&echo INJECTED>pwned.txt\"",
            "\"x\"\"&echo INJECTED>pwned2.txt\"",
            "\"%PATH%\"",
            "\"100%\"",
            "\"a^b|c\"",
        ],
        "{out}"
    );
}

#[test]
fn ctrl_c_is_the_byte_0x03() {
    let temp = Temp::new();
    let term = Term::start(&spec(temp.path(), &["ping", "-n", "60", "127.0.0.1"], None));
    term.wait_text("127.0.0.1");
    let sent = Instant::now();
    term.send(b"\x03");
    let (exit, at) = term.wait_exit();
    assert!(at - sent < Duration::from_secs(10), "{:?}", at - sent);
    assert_ne!(exit.code, Some(0), "{}", term.text());
}

#[test]
fn a_kill_closes_the_console_then_terminates_the_job() {
    let temp = Temp::new();
    let term = Term::start(&spec(temp.path(), &["ping", "-n", "60", "127.0.0.1"], None));
    term.wait_text("127.0.0.1");
    let started = Instant::now();
    let mut kill = term.pty().kill(started);
    eventually("the kill to finish", || kill.poll(Instant::now()));
    let (_, at) = term.wait_exit();
    assert!(at - started < Duration::from_secs(5), "{:?}", at - started);
}

#[test]
fn the_kill_on_close_job_ends_what_the_terminal_left_behind() {
    let temp = Temp::new();
    let pid_file = temp.path().join("pid.txt");
    // A grandchild on a console of its own: closing the pseudo console does not reach it, only the job does.
    let command = format!(
        "$p = Start-Process ping -ArgumentList '-n','120','127.0.0.1' -WindowStyle Hidden -PassThru; \
         Set-Content -Encoding ascii -Path '{}' -Value $p.Id",
        pid_file.display()
    );
    let mut term = Term::start(&spec(
        temp.path(),
        &["powershell", "-NoLogo", "-NoProfile", "-Command", &command],
        None,
    ));
    let (exit, _) = term.wait_exit();
    assert_eq!(exit.code, Some(0), "{}", term.text());
    let pid: u32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
    assert!(running(pid), "the grandchild runs while the terminal exists");
    term.finish();
    eventually("the job to end the grandchild", || !running(pid));
}

#[test]
fn the_exit_waits_for_the_last_output_but_not_for_a_console_holder() {
    let temp = Temp::new();
    // The console host still flushes when cmd exits. Every console write is a round trip between cmd and the console
    // host, which under CPU load waits for the scheduler (tens of ms; 2000 `echo`s took minutes in a plain console
    // window), so the output is a few dozen writes, not thousands.
    let lines: String = (1..=300).map(|i| format!("zk-line {i}\r\n")).collect();
    std::fs::write(temp.path().join("lines.txt"), lines).unwrap();
    let term = Term::start(&spec(temp.path(), &["cmd", "/c", "type lines.txt"], None));
    let (exit, _) = term.wait_exit();
    assert_eq!(exit.code, Some(0));
    assert!(term.text().contains("zk-line 300\r\n"), "the final output was lost");

    // `start /b` leaves ping attached to the console after cmd exits: the console closes at the exit.
    let holder = Term::start(&spec(
        temp.path(),
        &["cmd", "/c", "start /b ping -n 60 127.0.0.1"],
        None,
    ));
    let started = Instant::now();
    let (_, at) = holder.wait_exit();
    assert!(at - started < Duration::from_secs(10), "{:?}", at - started);
}

#[test]
fn the_foreground_is_the_newest_program_the_shell_started() {
    let temp = Temp::new();
    let term = Term::start(&spec(temp.path(), &["cmd", "/q"], None));
    term.wait_text(">");
    let shell = term.pty().foreground(Path::new(""), &Processes::default()).unwrap();
    assert!(shell.comm.eq_ignore_ascii_case("cmd"), "{shell:?}");
    assert_eq!(shell.pid, term.pty().pid());
    term.send(b"ping -n 60 127.0.0.1\r");
    let mut found = None;
    eventually("ping in front", || {
        found = term
            .pty()
            .foreground(Path::new(""), &Processes::default())
            .ok()
            .filter(|fg| fg.comm.eq_ignore_ascii_case("ping"));
        found.is_some()
    });
    let fg = found.unwrap();
    assert_eq!(fg.cmdline[1..], ["-n", "60", "127.0.0.1"], "{fg:?}");
    assert_eq!(
        std::fs::canonicalize(&fg.cwd).unwrap(),
        std::fs::canonicalize(temp.path()).unwrap(),
        "{fg:?}"
    );
    let mut kill = term.pty().kill(Instant::now());
    eventually("the kill", || kill.poll(Instant::now()));
    term.wait_exit();
}

/// A ping that `parent` started and that left its job, as a packaged app's children do (pwsh from the Store);
/// terminated on drop, since the job's kill-on-close does not reach it.
struct Escaped {
    process: std::os::windows::io::OwnedHandle,
    pid: u32,
}

impl Escaped {
    #[allow(unsafe_code)]
    fn start(parent: u32) -> Escaped {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::Threading::{
            CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, CreateProcessW, DeleteProcThreadAttributeList,
            EXTENDED_STARTUPINFO_PRESENT, InitializeProcThreadAttributeList, OpenProcess,
            PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, PROCESS_CREATE_PROCESS, PROCESS_INFORMATION, STARTUPINFOEXW,
            UpdateProcThreadAttribute,
        };
        // SAFETY: plain calls on valid arguments; every handle returned is owned right away; the attribute list
        // lives in `storage` until it is deleted, after CreateProcessW.
        unsafe {
            let parent = OpenProcess(PROCESS_CREATE_PROCESS, 0, parent);
            assert!(!parent.is_null(), "{}", std::io::Error::last_os_error());
            let parent = OwnedHandle::from_raw_handle(parent);
            let mut size = 0usize;
            InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &raw mut size);
            let mut storage = vec![0u64; size.div_ceil(8)];
            let list = storage.as_mut_ptr().cast();
            assert_ne!(InitializeProcThreadAttributeList(list, 1, 0, &raw mut size), 0);
            let handle = parent.as_raw_handle();
            assert_ne!(
                UpdateProcThreadAttribute(
                    list,
                    0,
                    PROC_THREAD_ATTRIBUTE_PARENT_PROCESS as usize,
                    (&raw const handle).cast(),
                    size_of_val(&handle),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                ),
                0
            );
            let mut startup: STARTUPINFOEXW = std::mem::zeroed();
            startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            startup.lpAttributeList = list;
            let mut line: Vec<u16> = "ping -n 60 127.0.0.1\0".encode_utf16().collect();
            let mut info: PROCESS_INFORMATION = std::mem::zeroed();
            let ok = CreateProcessW(
                std::ptr::null(),
                line.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_BREAKAWAY_FROM_JOB | CREATE_NO_WINDOW,
                std::ptr::null(),
                std::ptr::null(),
                &raw const startup.StartupInfo,
                &raw mut info,
            );
            let error = std::io::Error::last_os_error();
            DeleteProcThreadAttributeList(list);
            assert_ne!(ok, 0, "{error}");
            drop(OwnedHandle::from_raw_handle(info.hThread));
            Escaped {
                process: OwnedHandle::from_raw_handle(info.hProcess),
                pid: info.dwProcessId,
            }
        }
    }
}

impl Drop for Escaped {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        use std::os::windows::io::AsRawHandle;
        // SAFETY: the process handle is open.
        unsafe { windows_sys::Win32::System::Threading::TerminateProcess(self.process.as_raw_handle(), 1) };
    }
}

#[test]
fn a_program_the_shell_started_outside_the_job_is_in_front() {
    let temp = Temp::new();
    let term = Term::start(&spec(temp.path(), &["cmd", "/q"], None));
    term.wait_text(">");
    let ping = Escaped::start(term.pty().pid());
    let fg = term.pty().foreground(Path::new(""), &Processes::default()).unwrap();
    assert_eq!(fg.pid, ping.pid, "{fg:?}");
    assert!(fg.comm.eq_ignore_ascii_case("ping"), "{fg:?}");
    drop(ping);
    eventually("the shell in front again", || {
        term.pty()
            .foreground(Path::new(""), &Processes::default())
            .is_ok_and(|fg| fg.pid == term.pty().pid())
    });
    let mut kill = term.pty().kill(Instant::now());
    eventually("the kill", || kill.poll(Instant::now()));
    term.wait_exit();
}

#[test]
fn resize_reaches_the_program() {
    let temp = Temp::new();
    let term = Term::start(&spec(temp.path(), &["cmd", "/q"], None));
    term.wait_text(">");
    term.pty().resize(Size::new(101, 33)).unwrap();
    term.send(b"mode con\r");
    term.wait_text("101");
    let mut kill = term.pty().kill(Instant::now());
    eventually("the kill", || kill.poll(Instant::now()));
    term.wait_exit();
}

/// The daemon side the registry reports to.
#[derive(Default)]
struct Events(Mutex<Vec<EventBody>>);

impl Host for Events {
    fn publish(&self, body: &EventBody) {
        self.0.lock().unwrap().push(body.clone());
    }

    fn to_apps(&self, _: &EventBody) -> bool {
        false
    }

    fn to_current_app(&self, _: &EventBody) {}

    fn set_live(&self, _: &AtomicU32) {}

    fn flush_at(&self, _: u64, _: Instant) {}

    fn wall_ms(&self) -> u64 {
        0
    }

    fn watched(&self, _: &TermId) -> bool {
        false
    }
}

/// The terminals' records, in memory.
#[derive(Default)]
struct Book(Mutex<Vec<TerminalRec>>);

impl Book {
    fn edit(&self, id: &TermId, change: impl FnOnce(&mut TerminalRec)) -> Result<(), ErrorBody> {
        let mut recs = self.0.lock().unwrap();
        let rec = recs
            .iter_mut()
            .find(|rec| rec.id == *id)
            .ok_or_else(|| ErrorBody::new(ErrorCode::TerminalNotFound, format!("no terminal {id}")))?;
        change(rec);
        Ok(())
    }
}

impl Records for Book {
    fn place(&self, _: &str) -> zookeepr_proto::variables::Place {
        Default::default()
    }

    fn terminals(&self) -> Vec<TerminalRec> {
        self.0.lock().unwrap().clone()
    }

    fn update_all(&self, change: &mut dyn FnMut(&mut TerminalRec) -> bool) -> Result<(), ErrorBody> {
        self.0.lock().unwrap().iter_mut().for_each(|rec| _ = change(rec));
        Ok(())
    }

    fn add(&self, rec: TerminalRec) -> Result<EnvPath, ErrorBody> {
        let worktree = rec.worktree.clone();
        self.0.lock().unwrap().push(rec);
        Ok(worktree)
    }

    fn remove(&self, id: &TermId) -> Result<(), ErrorBody> {
        self.edit(id, |_| {})?;
        self.0.lock().unwrap().retain(|rec| rec.id != *id);
        Ok(())
    }

    fn close(&self, id: &TermId, _: u64) -> Result<(), ErrorBody> {
        self.remove(id)
    }

    fn end(&self, id: &TermId, state: TermState) -> Result<(), ErrorBody> {
        self.edit(id, |rec| {
            if rec.state == TermState::Running {
                rec.state = state;
            }
        })
    }

    fn update(&self, id: &TermId, change: &mut dyn FnMut(&mut TerminalRec)) -> Result<(), ErrorBody> {
        self.edit(id, change)
    }

    fn set_cwd(&self, _: &TermId, _: &str) {}

    fn command_finished(&self, _: &TermId) {}

    fn set_title(&self, id: &TermId, title: Option<&str>) -> Result<(), ErrorBody> {
        self.edit(id, |rec| rec.title_user = title.map(str::to_owned))
    }

    fn move_to(&self, id: &TermId, _: usize) -> Result<(), ErrorBody> {
        self.edit(id, |_| {})
    }

    fn move_to_worktree(&self, id: &TermId, worktree: &EnvPath) -> Result<(), ErrorBody> {
        self.edit(id, |rec| rec.worktree.clone_from(worktree))
    }

    fn set_status(&self, id: &TermId, status: &AgentStatus) {
        let _ = self.edit(id, |rec| rec.status = status.clone());
    }

    // Only Unix Codex panes report a session id.
    fn set_session(&self, _: &TermId, _: &str) {}
}

/// An attach stream's frames, decoded.
#[derive(Default)]
struct Collect(Mutex<Vec<u8>>);

impl zookeepr::term::attach::Outlet for Collect {
    fn send(&self, frames: Vec<u8>) -> bool {
        self.0.lock().unwrap().extend(frames);
        true
    }

    /// Runs `done` on another thread, as a client writer would: the session calls this under its own locks.
    fn after_written(&self, done: Box<dyn FnOnce() + Send>) -> bool {
        thread::spawn(done);
        true
    }
}

impl Collect {
    fn frames(&self) -> Vec<Frame> {
        let bytes = self.0.lock().unwrap().clone();
        let mut reader = &bytes[..];
        let mut frames = Vec::new();
        while let Ok(Some(frame)) = read_frame(&mut reader, Origin::Daemon) {
            frames.push(frame);
        }
        frames
    }

    fn data(&self) -> String {
        let bytes: Vec<u8> = self
            .frames()
            .iter()
            .filter(|frame| frame.kind() == Kind::Data)
            .flat_map(|frame| frame.payload().to_vec())
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

fn terminals(temp: &Temp) -> Terminals {
    let bin = temp.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    Terminals::new(
        Arc::new(Events::default()),
        Facts {
            env: EnvId::Native,
            home: temp.path().to_path_buf(),
            socket: temp.path().join("core.sock"),
            bin_dir: bin,
            shell_dir: None,
            probe: None,
            persistence: Persistence::Durable.into(),
            resume: None,
            files: None,
        },
        Arc::new(Book::default()),
    )
}

#[test]
fn terminal_new_and_attach_run_the_default_shell_through_the_registry() {
    let temp = Temp::new();
    let terms = terminals(&temp);
    let settings = Settings {
        shell_integration: false,
        ..Settings::default()
    };
    // No argv: the default shell, PowerShell 7 or Windows PowerShell.
    let info = terms
        .create(
            TerminalNew {
                cwd: Some(temp.path().to_string_lossy().into_owned()),
                ..TerminalNew::default()
            },
            Creator::App,
            &settings,
            None,
        )
        .unwrap();
    let id = info.id;
    let read = |terms: &Terminals| {
        terms
            .read(&TerminalRead {
                id: id.clone(),
                lines: None,
            })
            .unwrap()
            .text
    };
    eventually("a PowerShell prompt", || read(&terms).contains("PS "));
    let outlet = Arc::new(Collect::default());
    let mut stream = 0;
    terms
        .attach(
            1,
            Some(Role::App),
            outlet.clone(),
            &TerminalAttach {
                id: id.clone(),
                cols: 100,
                rows: 30,
                owner: true,
            },
            (8, 16),
            |result| {
                stream = result.stream;
                true
            },
        )
        .unwrap();
    assert_ne!(stream, 0);
    eventually("the paint", || {
        outlet.frames().iter().any(|f| f.kind() == Kind::PaintEnd)
    });
    let kinds: Vec<Kind> = outlet.frames().iter().map(Frame::kind).collect();
    assert_eq!(kinds.first(), Some(&Kind::PaintBegin), "{kinds:?}");
    terms.frame(
        1,
        Frame::new(stream, Kind::Data, b"Write-Output ('zk-' + 'attach')\r".to_vec()).unwrap(),
        (8, 16),
    );
    eventually("the command output live on the stream", || {
        outlet.data().contains("zk-attach")
    });
    eventually("the command output in the daemon VT", || {
        read(&terms).contains("zk-attach")
    });
    terms.close(&TerminalTarget { id: id.clone() }).unwrap();
    assert!(terms.list().is_empty());
}

#[test]
fn terminal_new_finds_a_cmd_shim_by_bare_name() {
    let temp = Temp::new();
    let terms = terminals(&temp);
    // `bin_dir` comes first on the child PATH (D22): a bare name finds `zkshim.cmd` there through PATHEXT.
    std::fs::write(temp.path().join("bin").join("zkshim.cmd"), "@echo zk-shim %1\r\n").unwrap();
    let info = terms
        .create(
            TerminalNew {
                cwd: Some(temp.path().to_string_lossy().into_owned()),
                argv: vec!["zkshim".into(), "a&b".into()],
                ..TerminalNew::default()
            },
            Creator::App,
            &Settings::default(),
            None,
        )
        .unwrap();
    eventually("the shim's output", || {
        terms
            .read(&TerminalRead {
                id: info.id.clone(),
                lines: None,
            })
            .unwrap()
            .text
            .contains("zk-shim \"a&b\"")
    });
}

/// AC-PTY-29 (ordering half): everything a program prints before it exits is delivered before the exit, as on
/// Linux where the reader reaches EOF first. The very last output here is an OSC 133 D mark, which conhost passes
/// through only when it renders. 50 runs, ten terminals at a time (load stretches the console host's final
/// flush), each checking what had arrived at the moment the exit was reported.
#[test]
fn the_last_output_arrives_before_the_exit_every_time() {
    const MARK: &[u8] = b"\x1b]133;D;0\x07";
    let temp = Temp::new();
    // Both a cmd builtin and a plain console program (the testkit's `zk-emit`, whose one write ends in the mark).
    let emit = Path::new(env!("CARGO_BIN_EXE_zookeepr")).with_file_name("zk-emit.exe");
    assert!(
        emit.is_file(),
        "{} is missing: build the testkit binaries",
        emit.display()
    );
    let emit = emit.to_string_lossy().into_owned();
    let cmd: [&str; 3] = ["cmd", "/c", "echo zk-first& echo \u{1b}]133;D;0\u{7}"];
    let direct: [&str; 3] = [&emit, "--text", "zk-first\\e]133;D;0\\x07"];
    let start = |run: usize| {
        let argv = if run.is_multiple_of(2) { &cmd } else { &direct };
        let output = Arc::new(Mutex::new(Vec::new()));
        let (input, input_rx) = mpsc::channel::<Vec<u8>>();
        let (seen_tx, seen) = mpsc::channel();
        let pty = Pty::spawn(
            &spec(temp.path(), argv, None),
            {
                let output = Arc::clone(&output);
                move |chunk: &[u8]| {
                    if chunk.windows(DA1.len()).any(|w| w == DA1) {
                        let _ = input.send(DA1_REPLY.to_vec());
                    }
                    output.lock().unwrap().extend_from_slice(chunk);
                }
            },
            {
                let output = Arc::clone(&output);
                move |exit: Exit| {
                    let got = output.lock().unwrap().windows(MARK.len()).any(|w| w == MARK);
                    let _ = seen_tx.send((exit, got));
                }
            },
            input_rx,
        )
        .unwrap();
        (run, pty, output, seen)
    };
    for wave in 0..5 {
        let terms: Vec<_> = (0..10).map(|n| start(wave * 10 + n)).collect();
        for (run, pty, output, seen) in terms {
            let (exit, got) = seen.recv_timeout(PATIENCE).expect("an exit");
            let text = String::from_utf8_lossy(&output.lock().unwrap()).into_owned();
            assert_eq!(exit.code, Some(0), "run {run}: {text:?}");
            assert!(got, "run {run}: the exit came before the final mark; output {text:?}");
            drop(pty);
        }
    }
}

/// What a session reported, in order.
#[derive(Default)]
struct Order(Mutex<Vec<&'static str>>, std::sync::Condvar);

impl zookeepr::term::Sink for Order {
    fn input_rejected(&self, _: zookeepr_proto::msg::InputRejected) {}

    fn exited(&self, _: &zookeepr_proto::ids::TerminalId, _: Exit) {
        self.0.lock().unwrap().push("exit");
        self.1.notify_all();
    }

    fn event(&self, _: &zookeepr_proto::ids::TerminalId, event: zookeepr::term::VtEvent) {
        if let zookeepr::term::VtEvent::Mark(zookeepr::term::Mark::CommandEnd { .. }) = event {
            self.0.lock().unwrap().push("mark");
        }
    }

    fn flush_at(&self, _: &zookeepr_proto::ids::TerminalId, _: Instant) {}
}

/// The same at the session level (the daemon's sink): the OSC 133 D mark event comes before the exit event,
/// 50 runs of a console program whose last write ends in the mark, ten sessions at a time.
#[test]
fn a_sessions_last_mark_comes_before_its_exit_every_time() {
    let temp = Temp::new();
    let emit = Path::new(env!("CARGO_BIN_EXE_zookeepr")).with_file_name("zk-emit.exe");
    assert!(
        emit.is_file(),
        "{} is missing: build the testkit binaries",
        emit.display()
    );
    let emit = emit.to_string_lossy().into_owned();
    let spec = spec(temp.path(), &[&emit, "--text", "zk-first\\e]133;D;0\\x07"], None);
    for wave in 0..5u32 {
        let sessions: Vec<_> = (0..10u32)
            .map(|n| {
                let order = Arc::new(Order::default());
                let id = zookeepr_proto::ids::TerminalId::from_u32(wave * 10 + n + 1);
                let session = zookeepr::term::Session::spawn(
                    id,
                    &spec,
                    zookeepr_proto::msg::Scrollback::default(),
                    zookeepr_vt::Hooks::new(),
                    order.clone(),
                )
                .unwrap();
                (wave * 10 + n, session, order)
            })
            .collect();
        for (run, session, order) in sessions {
            let log = order.0.lock().unwrap();
            let (log, timeout) = order
                .1
                .wait_timeout_while(log, PATIENCE, |log| !log.contains(&"exit"))
                .unwrap();
            assert!(!timeout.timed_out(), "run {run}: no exit");
            assert_eq!(*log, ["mark", "exit"], "run {run}");
            drop(log);
            drop(session);
        }
    }
}

/// ConPTY rows = visible rows (M5.T1): the pseudo console's screen buffer is exactly the grid the app shows, never
/// taller (conhost repaints every row it holds), and the daemon's VT has the same size: at spawn, where pwsh's very
/// first look at its window (read before anything could resize it) already gives `terminal.new`'s grid, at the
/// owner's attach and after each `RESIZE`. pwsh reports its window and buffer size on every line it reads.
#[test]
fn conpty_rows_are_the_visible_rows() {
    let temp = Temp::new();
    let terms = terminals(&temp);
    let script = "$p = { $w = $Host.UI.RawUI.WindowSize; $b = $Host.UI.RawUI.BufferSize; \
                  Write-Output ('zk-rows=' + $w.Width + 'x' + $w.Height + '/' + $b.Width + 'x' + $b.Height) }; \
                  & $p; while ($null -ne [Console]::ReadLine()) { & $p }";
    let argv = ["pwsh", "-NoLogo", "-NoProfile", "-Command", script];
    let new = TerminalNew {
        cwd: Some(temp.path().to_string_lossy().into_owned()),
        argv: argv.iter().map(|arg| (*arg).to_owned()).collect(),
        cols: Some(101),
        rows: Some(33),
        ..TerminalNew::default()
    };
    let id = terms.create(new, Creator::App, &Settings::default(), None).unwrap().id;
    let read = || {
        terms
            .read(&TerminalRead {
                id: id.clone(),
                lines: None,
            })
            .unwrap()
    };
    let sized = |cols: u16, rows: u16| {
        let window = format!("zk-rows={cols}x{rows}/");
        eventually(&format!("pwsh at {cols}x{rows}"), || read().text.contains(&window));
        let text = read();
        let buffer = format!("{window}{cols}x{rows}");
        assert!(
            text.text.contains(&buffer),
            "the console buffer is the visible grid:\n{}",
            text.text
        );
        assert_eq!((text.cols, text.rows), (cols, rows), "the daemon VT has the same size");
    };
    sized(101, 33);

    let outlet = Arc::new(Collect::default());
    let mut stream = 0;
    let attach = TerminalAttach {
        id: id.clone(),
        cols: 120,
        rows: 40,
        owner: true,
    };
    terms
        .attach(1, Some(Role::App), outlet.clone(), &attach, (8, 16), |result| {
            stream = result.stream;
            true
        })
        .unwrap();
    eventually("the paint", || {
        outlet.frames().iter().any(|f| f.kind() == Kind::PaintEnd)
    });
    let enter = || terms.frame(1, Frame::new(stream, Kind::Data, b"\r".to_vec()).unwrap(), (8, 16));
    enter();
    sized(120, 40);

    let size = SizeMsg {
        seq: 1,
        cols: 90,
        rows: 20,
    };
    terms.frame(1, Frame::resize(stream, size), (8, 16));
    eventually("SIZE_APPLIED", || {
        outlet.frames().iter().any(|f| f.kind() == Kind::SizeApplied)
    });
    enter();
    sized(90, 20);
    terms.close(&TerminalTarget { id }).unwrap();
}
