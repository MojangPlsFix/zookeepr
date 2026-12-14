//! Windows PTY on ConPTY through `windows-sys` (D20, PLAN §PTY layer, docs/spikes/c-conpty.md).
//!
//! ConPTY comes from the bundled `conpty\conpty.dll`, loaded by absolute path from the directory of the running
//! executable (the daemon's versioned dir), only when `conpty\x64\OpenConsole.exe` is there too: without it the
//! DLL silently falls back to the inbox console host. When the bundle is missing or does not load, kernel32's
//! inbox ConPTY runs instead with the `conpty_inbox` warning ("status degraded": inbox conhost answers DA1, DSR
//! and CPR itself and drops `OSC 7501;?` replies). The pseudo console is created with flags 0.
//!
//! A program starts suspended, joins its terminal's kill-on-close Job Object (with breakaway allowed, so a
//! daemon started from inside a terminal can leave it) and only then runs, so everything it starts is in the
//! job. The job closes when the terminal is gone and its threads ended, or when the daemon dies: everything
//! still in it is killed. A bare name is found on the child's `PATH` with `PATHEXT`; a `.cmd`/`.bat` runs through
//! `cmd.exe /d /s /c` with BatBadBut-safe escaping ([`win_plan::batch_line`]).
//!
//! Threads: the reader blocks in `ReadFile` on the output pipe; the writer writes each input item whole (Ctrl+C
//! is the byte `0x03`, which the console host turns into a `CTRL_C_EVENT`); the waiter waits for the direct
//! child, then closes the pseudo console while the reader keeps draining (close-while-draining: the console
//! host flushes its last output, then the pipe ends), and cancels the read with `CancelSynchronousIo` if the end
//! has not come within [`EXIT_DRAIN`].
//!
//! A kill closes the pseudo console (every attached process gets `CTRL_CLOSE_EVENT`), then terminates the job
//! after [`KILL_GRACE`] if the program still runs.
//!
//! Derived from herdr-core crates/herdr-core/src/platform/windows_pty.rs, windows_foreground.rs and
//! windows_env.rs, Apache-2.0; modified.
#![allow(unsafe_code)]

use std::ffi::{OsStr, OsString, c_void};
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, Once, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, FILETIME, GetLastError, HANDLE, HMODULE};
use windows_sys::Win32::Security::{TOKEN_DUPLICATE, TOKEN_QUERY};
use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows_sys::Win32::System::Console::{COORD, HPCON, SetConsoleCtrlHandler};
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Environment::{
    CreateEnvironmentBlock, DestroyEnvironmentBlock, ExpandEnvironmentStringsForUserW,
};
use windows_sys::Win32::System::IO::CancelSynchronousIo;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation,
    QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::{
    CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, GetExitCodeProcess, GetProcessTimes, INFINITE,
    InitializeProcThreadAttributeList, OpenProcess, OpenProcessToken, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
    PROCESS_BASIC_INFORMATION, PROCESS_INFORMATION, PROCESS_NAME_WIN32, PROCESS_QUERY_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ, QueryFullProcessImageNameW, ResumeThread, STARTF_USESTDHANDLES,
    STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
};

use super::win_plan::{self, ProcInfo};
use super::{EXIT_DRAIN, Escalation, Exit, Foreground, KILL_GRACE, READ_BUFFER, Size, Spawn, escalation};

/// Stack size of the reader, writer, waiter and console-close threads.
const THREAD_STACK: usize = 128 * 1024;

/// How often the waiter repeats `CancelSynchronousIo` until the reader has left `ReadFile`.
const CANCEL_RETRY: Duration = Duration::from_millis(10);

/// Most processes of a job [`Pty::foreground`] looks at.
const JOB_PROCESSES: usize = 64;

type CreatePc = unsafe extern "system" fn(COORD, HANDLE, HANDLE, u32, *mut HPCON) -> i32;
type ResizePc = unsafe extern "system" fn(HPCON, COORD) -> i32;
type ClosePc = unsafe extern "system" fn(HPCON);
type Export = unsafe extern "system" fn() -> isize;

/// The ConPTY entry points in use.
struct ConPty {
    create: CreatePc,
    resize: ResizePc,
    close: ClosePc,
    /// kernel32's inbox ConPTY ("status degraded").
    inbox: bool,
}

/// ConPTY, loaded once per process: the bundle beside the executable, else the inbox one.
static API: LazyLock<Result<ConPty, String>> = LazyLock::new(load);

fn conpty() -> io::Result<&'static ConPty> {
    API.as_ref().map_err(|error| io::Error::other(error.clone()))
}

fn load() -> Result<ConPty, String> {
    let beside = std::env::current_exe()
        .map_err(|error| format!("no executable path: {error}"))
        .and_then(|exe| {
            exe.parent()
                .map(|dir| dir.join("conpty"))
                .ok_or_else(|| "no executable dir".to_owned())
        });
    let result = beside.and_then(|dir| load_bundled(&dir));
    // Debug builds only: test binaries have no `conpty\` beside them, so they use the fetched bundle (build.rs).
    #[cfg(debug_assertions)]
    let result = match (result, option_env!("ZOOKEEPR_CONPTY_DEV_DIR")) {
        (Err(_), Some(dev)) => load_bundled(Path::new(dev)),
        (result, _) => result,
    };
    result.or_else(|why| {
        tracing::warn!(%why, "bundled ConPTY unavailable; using the inbox ConPTY (conpty_inbox, status degraded)");
        load_inbox()
    })
}

fn load_bundled(dir: &Path) -> Result<ConPty, String> {
    let console = dir.join("x64").join("OpenConsole.exe");
    if !console.is_file() {
        return Err(format!("{} is missing", console.display()));
    }
    let dll = dir.join("conpty.dll");
    // SAFETY: `wide` is a NUL-terminated absolute path that outlives the call; the search flags keep conpty.dll's
    // own imports to its directory and System32. A loaded module stays loaded for the life of the process.
    let module = unsafe {
        LoadLibraryExW(
            wide(dll.as_os_str()).as_ptr(),
            null_mut(),
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    };
    if module.is_null() {
        return Err(format!("cannot load {}: {}", dll.display(), io::Error::last_os_error()));
    }
    entry_points(module, false)
}

fn load_inbox() -> Result<ConPty, String> {
    // SAFETY: the name is a NUL-terminated wide string; kernel32 is loaded in every process and never unloaded.
    let module = unsafe { GetModuleHandleW(wide(OsStr::new("kernel32.dll")).as_ptr()) };
    if module.is_null() {
        return Err(format!("kernel32.dll: {}", io::Error::last_os_error()));
    }
    entry_points(module, true)
}

fn entry_points(module: HMODULE, inbox: bool) -> Result<ConPty, String> {
    let get = |name: &std::ffi::CStr| -> Result<Export, String> {
        // SAFETY: `module` is a loaded module that stays loaded; `name` is a NUL-terminated C string.
        unsafe { GetProcAddress(module, name.as_ptr().cast()) }.ok_or_else(|| format!("no {name:?} export"))
    };
    let (create, resize, close) = (
        get(c"CreatePseudoConsole")?,
        get(c"ResizePseudoConsole")?,
        get(c"ClosePseudoConsole")?,
    );
    // SAFETY: these exports have exactly these signatures (consoleapi.h), in conpty.dll as in kernel32.
    unsafe {
        Ok(ConPty {
            create: std::mem::transmute::<Export, CreatePc>(create),
            resize: std::mem::transmute::<Export, ResizePc>(resize),
            close: std::mem::transmute::<Export, ClosePc>(close),
            inbox,
        })
    }
}

/// `conpty_inbox` when terminals run on the inbox ConPTY.
pub(super) fn warnings() -> Vec<String> {
    match conpty() {
        Ok(api) if api.inbox => vec!["conpty_inbox".to_owned()],
        _ => Vec::new(),
    }
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(Some(0)).collect()
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// # Safety
/// `handle` must be a valid handle the caller owns and closes nowhere else.
unsafe fn owned(handle: HANDLE) -> OwnedHandle {
    // SAFETY: per the contract above.
    unsafe { OwnedHandle::from_raw_handle(handle) }
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    handle.as_raw_handle()
}

/// A program running on its own pseudo console. Dropping it cancels the terminal's IO and closes the console
/// (the hangup); the waiter still reports the exit.
pub struct Pty {
    shared: Arc<Shared>,
}

struct Shared {
    pid: u32,
    process: OwnedHandle,
    /// Kill-on-close: closing the last handle (this one, when the terminal and its threads are gone) kills
    /// whatever is still in it.
    job: OwnedHandle,
    /// Write end of the console's input pipe.
    input: OwnedHandle,
    /// Read end of the console's output pipe.
    output: OwnedHandle,
    console: Console,
    cancelled: AtomicBool,
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    /// The direct child exited.
    exited: bool,
    reader_done: bool,
}

/// The pseudo console, closed once.
struct Console {
    api: &'static ConPty,
    hpc: Mutex<Option<HPCON>>,
}

impl Console {
    fn create(api: &'static ConPty, size: Size, input: &OwnedHandle, output: &OwnedHandle) -> io::Result<Console> {
        let mut hpc: HPCON = 0;
        // SAFETY: both pipe ends are valid for the call (the console host duplicates them) and `hpc` is writable.
        let result = unsafe { (api.create)(coord(size), raw(input), raw(output), 0, &raw mut hpc) };
        if result < 0 {
            return Err(io::Error::other(format!(
                "CreatePseudoConsole failed: HRESULT {result:#010x}"
            )));
        }
        Ok(Console {
            api,
            hpc: Mutex::new(Some(hpc)),
        })
    }

    fn handle(&self) -> MutexGuard<'_, Option<HPCON>> {
        self.hpc.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn resize(&self, size: Size) -> io::Result<()> {
        let hpc = self.handle();
        // A closed console has no size left to set.
        let Some(hpc) = *hpc else { return Ok(()) };
        // SAFETY: `hpc` is open: closing takes it out under this lock, which is held across the call.
        let result = unsafe { (self.api.resize)(hpc, coord(size)) };
        if result < 0 {
            return Err(io::Error::other(format!(
                "ResizePseudoConsole failed: HRESULT {result:#010x}"
            )));
        }
        Ok(())
    }

    /// Closes the console once, on a thread of its own: `ClosePseudoConsole` may wait for the console host to
    /// flush its output, which the reader keeps draining meanwhile.
    fn close(&self) {
        let Some(hpc) = self.handle().take() else { return };
        let close = self.api.close;
        // SAFETY: `hpc` was taken out above, so it is open and closed exactly once, here.
        let run = move || unsafe { close(hpc) };
        if let Err(error) = thread::Builder::new()
            .name("pty-c".into())
            .stack_size(THREAD_STACK)
            .spawn(run)
        {
            tracing::warn!(%error, "no thread for ClosePseudoConsole; closing inline");
            // SAFETY: as above; the thread was not started, so this is the only close.
            unsafe { close(hpc) };
        }
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        self.close();
    }
}

fn coord(size: Size) -> COORD {
    let clamp = |cells: u16| i16::try_from(cells).unwrap_or(i16::MAX);
    COORD {
        X: clamp(size.cols),
        Y: clamp(size.rows),
    }
}

impl Pty {
    /// Starts `spec` on a new pseudo console.
    ///
    /// `output` gets every chunk the console writes, on the reader thread. `exited` is called once, on the waiter
    /// thread, after the last `output` call: when the direct child has exited and the output pipe ended, or at
    /// most [`super::EXIT_DRAIN`] after the exit. The writer thread writes each `input` item whole, in order; it
    /// stops at the first item after the terminal is cancelled (exit or drop), or when the console is gone while
    /// it is blocked. A writer waiting for the next item stops when `input` ends. The threads are named
    /// `pty-r-<pid>`, `pty-w-<pid>` and `pty-x-<pid>` (reader, writer, waiter).
    ///
    /// Fails, with no process left running, when the program or `cwd` is missing or the console cannot be set up.
    pub fn spawn<O, E, I>(spec: &Spawn, output: O, exited: E, input: I) -> io::Result<Pty>
    where
        O: FnMut(&[u8]) + Send + 'static,
        E: FnOnce(Exit) + Send + 'static,
        I: IntoIterator + Send + 'static,
        I::Item: AsRef<[u8]>,
    {
        let Some((program, args)) = spec.argv.split_first() else {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty argv"));
        };
        let api = conpty()?;
        let (application, mut line) = command_line(program, args, &spec.env)?;
        let block = env_block(&spec.env)?;
        let cwd = wide(spec.cwd.as_os_str());
        accept_ctrl_c();
        let (in_read, in_write) = pipe()?;
        let (out_read, out_write) = pipe()?;
        let console = Console::create(api, spec.size, &in_read, &out_write)?;
        // The console host holds its own duplicates: from here on its end of each pipe is the only one.
        drop((in_read, out_write));
        let job = kill_on_close_job()?;
        let (process, pid) = start(&console, &job, &application, &mut line, &block, &cwd)?;
        let shared = Arc::new(Shared {
            pid,
            process,
            job,
            input: in_write,
            output: out_read,
            console,
            cancelled: AtomicBool::new(false),
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
        });
        // 128 KiB stacks (PLAN §Threading model, M1.T7); the reader's 64 KiB buffer is on the heap.
        let reader = thread::Builder::new()
            .name(format!("pty-r-{pid}"))
            .stack_size(THREAD_STACK)
            .spawn({
                let shared = Arc::clone(&shared);
                move || read(shared, output)
            })
            .map_err(|error| shared.abort(error))?;
        thread::Builder::new()
            .name(format!("pty-w-{pid}"))
            .stack_size(THREAD_STACK)
            .spawn({
                let shared = Arc::clone(&shared);
                move || write(&shared, input)
            })
            .map_err(|error| shared.abort(error))?;
        thread::Builder::new()
            .name(format!("pty-x-{pid}"))
            .stack_size(THREAD_STACK)
            .spawn({
                let shared = Arc::clone(&shared);
                move || wait(&shared, reader, exited)
            })
            .map_err(|error| shared.abort(error))?;
        Ok(Pty { shared })
    }

    /// Process id of the direct child.
    pub fn pid(&self) -> u32 {
        self.shared.pid
    }

    /// Sets the console size; the console host reports it to its clients.
    pub fn resize(&self, size: Size) -> io::Result<()> {
        self.shared.console.resize(size)
    }

    /// The process in front ([`win_plan::in_front`] over the terminal's job): its image name, command line and
    /// current directory, read from the process itself. `_proc` is the Unix `/proc` root and unused here. Only
    /// ever called on demand.
    pub fn foreground(&self, _proc: &Path) -> io::Result<Foreground> {
        let procs = job_processes(&self.shared.job);
        read_process(win_plan::in_front(self.shared.pid, &procs))
    }

    /// Starts killing the program: the console closes now (`CTRL_CLOSE_EVENT` to everything attached). The caller
    /// drives [`Kill::poll`] with its clock for the job's termination after [`KILL_GRACE`].
    pub fn kill(&self, now: Instant) -> Kill {
        Kill::start(Arc::clone(&self.shared), now)
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        self.shared.cancel();
        self.shared.console.close();
    }
}

/// A kill in progress: the console was closed; the job is terminated at [`Kill::deadline`] unless the program
/// has exited.
pub struct Kill {
    shared: Arc<Shared>,
    deadline: Instant,
    done: bool,
}

impl Kill {
    fn start(shared: Arc<Shared>, now: Instant) -> Kill {
        shared.console.close();
        Kill {
            shared,
            deadline: now + KILL_GRACE,
            done: false,
        }
    }

    /// When [`Kill::poll`] escalates.
    pub fn deadline(&self) -> Instant {
        self.deadline
    }

    /// Advances the kill to `now`: from the deadline on, a program that is still running has its whole job
    /// terminated (exit code 1). A program that already exited never does. Returns `true` once nothing is left
    /// to do.
    pub fn poll(&mut self, now: Instant) -> bool {
        if self.done {
            return true;
        }
        let state = self.shared.lock();
        match escalation(state.exited, now, self.deadline) {
            Escalation::Wait => return false,
            Escalation::Kill => self.shared.terminate(),
            Escalation::Done => {}
        }
        self.done = true;
        true
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until `done` holds or `deadline` passes.
    fn wait_until<'a>(
        &self,
        mut state: MutexGuard<'a, State>,
        deadline: Instant,
        done: impl Fn(&State) -> bool,
    ) -> MutexGuard<'a, State> {
        while !done(&state) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        state
    }

    fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    /// Ends every process in the terminal's job.
    fn terminate(&self) {
        // SAFETY: the job handle is open for the life of `self`. Failure means the job is already empty.
        unsafe { TerminateJobObject(raw(&self.job), 1) };
    }

    /// Undoes a spawn whose threads could not all start: ends the program and its console.
    fn abort(&self, error: io::Error) -> io::Error {
        self.cancel();
        self.terminate();
        self.console.close();
        error
    }
}

/// An anonymous pipe: (read end, write end), neither inheritable.
fn pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
    let (mut read, mut write) = (null_mut(), null_mut());
    // SAFETY: both out-pointers are writable; on success each handle is new and owned only here.
    unsafe {
        check(CreatePipe(&raw mut read, &raw mut write, null(), 0))?;
        Ok((owned(read), owned(write)))
    }
}

/// A job that kills everything in it when its last handle closes and lets members break away explicitly.
fn kill_on_close_job() -> io::Result<OwnedHandle> {
    // SAFETY: no name and default security; the new handle is owned only here.
    let job = unsafe { CreateJobObjectW(null(), null()) };
    if job.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `job` is a new, valid handle.
    let job = unsafe { owned(job) };
    // SAFETY: an all-zero JOBOBJECT_EXTENDED_LIMIT_INFORMATION is valid (no limits).
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
    // SAFETY: `limits` is a valid JOBOBJECT_EXTENDED_LIMIT_INFORMATION of the given size.
    check(unsafe {
        SetInformationJobObject(
            raw(&job),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    })?;
    Ok(job)
}

/// Starts the program on `console`, suspended; puts it in `job`; then lets it run. Its std handles are null, so
/// it gets the console's and never the daemon's.
fn start(
    console: &Console,
    job: &OwnedHandle,
    application: &[u16],
    line: &mut [u16],
    block: &[u16],
    cwd: &[u16],
) -> io::Result<(OwnedHandle, u32)> {
    let Some(hpc) = *console.handle() else {
        return Err(io::Error::other("the pseudo console is closed"));
    };
    let mut size = 0usize;
    // SAFETY: a size query: no list is written, `size` gets the bytes one attribute needs.
    unsafe { InitializeProcThreadAttributeList(null_mut(), 1, 0, &raw mut size) };
    let mut storage = vec![0u64; size.div_ceil(size_of::<u64>())];
    let list = storage.as_mut_ptr().cast::<c_void>();
    // SAFETY: `storage` holds at least `size` bytes, 8-aligned, and outlives every use of `list`.
    check(unsafe { InitializeProcThreadAttributeList(list, 1, 0, &raw mut size) })?;
    let attributes = AttributeList(list);
    // SAFETY: `list` is initialised; the attribute's value is the console handle itself, as ConPTY requires.
    check(unsafe {
        UpdateProcThreadAttribute(
            attributes.0,
            0,
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
            hpc as *const c_void,
            size_of::<HPCON>(),
            null_mut(),
            null(),
        )
    })?;
    // SAFETY: an all-zero STARTUPINFOEXW is valid; the fields that matter are set below.
    let mut startup: STARTUPINFOEXW = unsafe { zeroed() };
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.lpAttributeList = attributes.0;
    // SAFETY: an all-zero PROCESS_INFORMATION is a valid out-parameter.
    let mut info: PROCESS_INFORMATION = unsafe { zeroed() };
    // SAFETY: every string is NUL-terminated and outlives the call, `line` is writable as CreateProcessW requires,
    // `block` is a double-NUL-terminated UTF-16 environment block, and no handle is inherited.
    check(unsafe {
        CreateProcessW(
            application.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            0,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED,
            block.as_ptr().cast(),
            cwd.as_ptr(),
            &raw const startup.StartupInfo,
            &raw mut info,
        )
    })?;
    drop(attributes);
    // SAFETY: both handles are new and owned only here.
    let (process, thread) = unsafe { (owned(info.hProcess), owned(info.hThread)) };
    // SAFETY: both handles are valid; the child has not run a single instruction yet.
    let joined = check(unsafe { AssignProcessToJobObject(raw(job), raw(&process)) })
        // SAFETY: `thread` is the child's suspended main thread.
        .and_then(|()| match unsafe { ResumeThread(raw(&thread)) } {
            u32::MAX => Err(io::Error::last_os_error()),
            _ => Ok(()),
        });
    if let Err(error) = joined {
        // SAFETY: `process` is valid; ending a child that never ran.
        unsafe { TerminateProcess(raw(&process), 1) };
        return Err(error);
    }
    Ok((process, info.dwProcessId))
}

/// An initialised attribute list, deleted on drop (its storage is freed by its owner afterwards).
struct AttributeList(*mut c_void);

impl Drop for AttributeList {
    fn drop(&mut self) {
        // SAFETY: the list was initialised by InitializeProcThreadAttributeList and its storage is still alive.
        unsafe { DeleteProcThreadAttributeList(self.0) };
    }
}

/// `CreateProcessW`'s application name and command line for `program` with `args` in the child environment
/// `env`: the file found on its `PATH` with `PATHEXT`, a batch file through the System32 `cmd.exe`.
fn command_line(program: &OsStr, args: &[OsString], env: &[(OsString, OsString)]) -> io::Result<(Vec<u16>, Vec<u16>)> {
    let var = |name: &str| {
        env.iter()
            .rev()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.to_string_lossy())
    };
    let name = program
        .to_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the program name is not Unicode"))?;
    let path = var("PATH").unwrap_or_default();
    let pathext = var("PATHEXT").filter(|exts| !exts.trim().is_empty());
    let pathext = pathext.as_deref().unwrap_or(win_plan::DEFAULT_PATHEXT);
    let file = win_plan::resolve(name, &path, pathext, |candidate| Path::new(candidate).is_file())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{name}: not found")))?;
    let args: Vec<Vec<u16>> = args.iter().map(|arg| arg.encode_wide().collect()).collect();
    let file16: Vec<u16> = file.encode_utf16().collect();
    let (application, mut line) = if win_plan::is_batch(&file) {
        let cmd: Vec<u16> = system_dir()?.join("cmd.exe").as_os_str().encode_wide().collect();
        let line = win_plan::batch_line(&cmd, &file16, &args)?;
        (cmd, line)
    } else {
        let line = win_plan::command_line(&file16, &args)?;
        (file16, line)
    };
    let mut application = application;
    application.push(0);
    line.push(0);
    Ok((application, line))
}

/// `%SystemRoot%\System32`, from the system rather than the environment.
fn system_dir() -> io::Result<PathBuf> {
    let mut buf = [0u16; 512];
    // SAFETY: `buf` is writable for its whole length.
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if len == 0 || len >= buf.len() {
        return Err(io::Error::last_os_error());
    }
    Ok(PathBuf::from(OsString::from_wide(&buf[..len])))
}

fn env_block(env: &[(OsString, OsString)]) -> io::Result<Vec<u16>> {
    let pairs: Vec<(Vec<u16>, Vec<u16>)> = env
        .iter()
        .map(|(name, value)| (name.encode_wide().collect(), value.encode_wide().collect()))
        .collect();
    win_plan::env_block(&pairs)
}

/// Lets programs take Ctrl+C: a process that ignores it (e.g. started in a new process group) passes the
/// ignore flag to every child, and then `0x03` would interrupt nothing.
fn accept_ctrl_c() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: a NULL handler with FALSE only clears this process's ignore-Ctrl+C flag.
        unsafe { SetConsoleCtrlHandler(None, 0) };
    });
}

/// The reader thread.
fn read(shared: Arc<Shared>, mut output: impl FnMut(&[u8])) {
    let done = ReaderDone { shared };
    let mut buf = vec![0u8; READ_BUFFER];
    loop {
        let mut n = 0u32;
        // SAFETY: the output pipe stays open while `done.shared` lives; `buf` is writable for its length.
        let ok = unsafe {
            ReadFile(
                raw(&done.shared.output),
                buf.as_mut_ptr(),
                buf.len() as u32,
                &raw mut n,
                null_mut(),
            )
        };
        // Broken pipe: the console host is gone. Aborted: the waiter cancelled the read.
        if ok == 0 {
            return;
        }
        // After a drop the reader keeps draining, unseen, so a closing console host never blocks on the pipe.
        if n > 0 && !done.shared.cancelled() {
            output(&buf[..n as usize]);
        }
    }
}

/// Marks the reader finished, also when `output` panics. A panicked reader leaves nobody to consume the output, so
/// it ends its terminal (only that one): cancel, console close, and the job terminated after the grace if the
/// program still runs.
struct ReaderDone {
    shared: Arc<Shared>,
}

impl Drop for ReaderDone {
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        state.reader_done = true;
        self.shared.changed.notify_all();
        drop(state);
        if !thread::panicking() {
            return;
        }
        self.shared.cancel();
        let mut kill = Kill::start(Arc::clone(&self.shared), Instant::now());
        drop(
            self.shared
                .wait_until(self.shared.lock(), kill.deadline(), |state| state.exited),
        );
        kill.poll(Instant::now());
    }
}

/// The writer thread.
fn write<I>(shared: &Shared, input: I)
where
    I: IntoIterator,
    I::Item: AsRef<[u8]>,
{
    for item in input {
        let mut rest = item.as_ref();
        while !rest.is_empty() {
            if shared.cancelled() {
                return;
            }
            let chunk = rest.len().min(u32::MAX as usize) as u32;
            let mut n = 0u32;
            // SAFETY: the input pipe stays open while `shared` lives; `rest` is readable for `chunk` bytes.
            let ok = unsafe { WriteFile(raw(&shared.input), rest.as_ptr(), chunk, &raw mut n, null_mut()) };
            // The console host is gone (ERROR_NO_DATA / broken pipe).
            if ok == 0 {
                return;
            }
            rest = &rest[n as usize..];
        }
    }
}

/// The waiter thread: waits for the direct child, closes the console while the reader drains, and reports the
/// exit after the last output.
fn wait(shared: &Shared, reader: JoinHandle<()>, exited: impl FnOnce(Exit)) {
    // SAFETY: the process handle stays open while `shared` lives.
    unsafe { WaitForSingleObject(raw(&shared.process), INFINITE) };
    let deadline = Instant::now() + EXIT_DRAIN;
    let mut state = shared.lock();
    state.exited = true;
    shared.changed.notify_all();
    drop(state);
    // Close while draining: the console host flushes what the program wrote, exits, and the output pipe ends.
    // A descendant still attached gets CTRL_CLOSE_EVENT.
    shared.console.close();
    let state = shared.wait_until(shared.lock(), deadline, |state| state.reader_done);
    let mut done = state.reader_done;
    drop(state);
    shared.cancel();
    while !done {
        // SAFETY: the reader thread is alive (not done) and its handle is open while `reader` lives. Repeated
        // because a cancel issued before the reader enters ReadFile has no effect.
        unsafe { CancelSynchronousIo(reader.as_raw_handle()) };
        let state = shared.wait_until(shared.lock(), Instant::now() + CANCEL_RETRY, |state| state.reader_done);
        done = state.reader_done;
    }
    // A panic in `output` was already reported by the panic hook; the reader ended either way.
    let _ = reader.join();
    let mut code = 0u32;
    // SAFETY: the process handle is open and `code` writable.
    let exit = match unsafe { GetExitCodeProcess(raw(&shared.process), &raw mut code) } {
        0 => Exit {
            code: None,
            signal: None,
        },
        _ => Exit {
            code: Some(code as i32),
            signal: None,
        },
    };
    exited(exit);
}

/// The live processes of `job`, as far as the first [`JOB_PROCESSES`] go.
fn job_processes(job: &OwnedHandle) -> Vec<ProcInfo> {
    #[repr(C)]
    struct Ids {
        assigned: u32,
        listed: u32,
        ids: [usize; JOB_PROCESSES],
    }
    let mut list = Ids {
        assigned: 0,
        listed: 0,
        ids: [0; JOB_PROCESSES],
    };
    // SAFETY: `list` is a JOBOBJECT_BASIC_PROCESS_ID_LIST with room for JOB_PROCESSES ids, of the given size.
    let ok = unsafe {
        QueryInformationJobObject(
            raw(job),
            JobObjectBasicProcessIdList,
            (&raw mut list).cast(),
            size_of::<Ids>() as u32,
            null_mut(),
        )
    };
    // SAFETY: reading this thread's last error.
    if ok == 0 && unsafe { GetLastError() } != ERROR_MORE_DATA {
        return Vec::new();
    }
    let listed = (list.listed as usize).min(JOB_PROCESSES);
    list.ids[..listed]
        .iter()
        .filter_map(|&pid| u32::try_from(pid).ok().and_then(proc_info))
        .collect()
}

/// An open process handle.
fn open(pid: u32, access: u32) -> io::Result<OwnedHandle> {
    // SAFETY: plain call; a non-null result is a new handle owned only here.
    let handle = unsafe { OpenProcess(access, 0, pid) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: as above.
    Ok(unsafe { owned(handle) })
}

fn basic_info(process: &OwnedHandle) -> io::Result<PROCESS_BASIC_INFORMATION> {
    // SAFETY: an all-zero PROCESS_BASIC_INFORMATION is a valid out-parameter.
    let mut basic: PROCESS_BASIC_INFORMATION = unsafe { zeroed() };
    // SAFETY: `basic` is writable for the given size.
    let status = unsafe {
        NtQueryInformationProcess(
            raw(process),
            ProcessBasicInformation,
            (&raw mut basic).cast(),
            size_of::<PROCESS_BASIC_INFORMATION>() as u32,
            null_mut(),
        )
    };
    if status < 0 {
        return Err(io::Error::other(format!(
            "NtQueryInformationProcess: NTSTATUS {status:#010x}"
        )));
    }
    Ok(basic)
}

fn image_path(process: &OwnedHandle) -> io::Result<String> {
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    // SAFETY: `path` is writable for `len` units.
    check(unsafe { QueryFullProcessImageNameW(raw(process), PROCESS_NAME_WIN32, path.as_mut_ptr(), &raw mut len) })?;
    Ok(String::from_utf16_lossy(&path[..len as usize]))
}

fn proc_info(pid: u32) -> Option<ProcInfo> {
    let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    let basic = basic_info(&process).ok()?;
    let mut times = [FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    }; 4];
    let [created, exited, kernel, user] = &mut times;
    // SAFETY: four writable FILETIMEs.
    check(unsafe { GetProcessTimes(raw(&process), created, exited, kernel, user) }).ok()?;
    let image = image_path(&process).ok()?;
    Some(ProcInfo {
        pid,
        parent: u32::try_from(basic.InheritedFromUniqueProcessId).unwrap_or(0),
        started: (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime),
        name: image.rsplit('\\').next().unwrap_or_default().to_owned(),
    })
}

/// `UNICODE_STRING` on x64.
#[repr(C)]
#[derive(Clone, Copy)]
struct UnicodeString {
    length: u16,
    maximum: u16,
    buffer: usize,
}

/// Where the x64 PEB keeps `ProcessParameters`, and where those keep `CurrentDirectory.DosPath` and
/// `CommandLine` (winternl.h layouts).
const PEB_PARAMETERS: usize = 0x20;
const PARAMETERS_CWD: usize = 0x38;
const PARAMETERS_COMMAND_LINE: usize = 0x70;

/// Reads a `T` from `address` in `process`.
fn read_remote<T: Copy>(process: &OwnedHandle, address: usize) -> io::Result<T> {
    let mut value = std::mem::MaybeUninit::<T>::uninit();
    let mut read = 0usize;
    // SAFETY: `value` is writable for size_of::<T>() bytes; the remote address is only read by the kernel.
    check(unsafe {
        ReadProcessMemory(
            raw(process),
            address as *const c_void,
            value.as_mut_ptr().cast(),
            size_of::<T>(),
            &raw mut read,
        )
    })?;
    if read != size_of::<T>() {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
    }
    // SAFETY: the kernel wrote all size_of::<T>() bytes; `T` is plain data (integers) here.
    Ok(unsafe { value.assume_init() })
}

fn read_remote_string(process: &OwnedHandle, string: UnicodeString) -> io::Result<Vec<u16>> {
    let mut units = vec![0u16; usize::from(string.length) / 2];
    if units.is_empty() {
        return Ok(units);
    }
    let mut read = 0usize;
    // SAFETY: `units` is writable for `length` bytes.
    check(unsafe {
        ReadProcessMemory(
            raw(process),
            string.buffer as *const c_void,
            units.as_mut_ptr().cast(),
            usize::from(string.length),
            &raw mut read,
        )
    })?;
    units.truncate(read / 2);
    Ok(units)
}

/// `pid`'s program name, command line and current directory, read from its process parameters.
fn read_process(pid: u32) -> io::Result<Foreground> {
    let process = open(pid, PROCESS_QUERY_INFORMATION | PROCESS_VM_READ)?;
    let image = image_path(&process)?;
    let peb = basic_info(&process)?.PebBaseAddress as usize;
    let parameters: usize = read_remote(&process, peb + PEB_PARAMETERS)?;
    let cwd = read_remote_string(&process, read_remote(&process, parameters + PARAMETERS_CWD)?)?;
    let line = read_remote_string(&process, read_remote(&process, parameters + PARAMETERS_COMMAND_LINE)?)?;
    let cwd = String::from_utf16_lossy(&cwd);
    Ok(Foreground {
        pid,
        comm: win_plan::program_name(&image).to_owned(),
        cmdline: win_plan::split(&line),
        cwd: PathBuf::from(win_plan::trim_cwd(&cwd)),
    })
}

/// The daemon's environment refreshed from the registry ([`win_plan::refresh_env`]); the daemon's own when the
/// user's block cannot be built.
pub(super) fn refreshed_env() -> Vec<(OsString, OsString)> {
    match user_env() {
        Ok(fresh) => win_plan::refresh_env(std::env::vars_os(), fresh),
        Err(error) => {
            tracing::warn!(%error, "cannot read the Windows user environment; terminals inherit the daemon's");
            std::env::vars_os().collect()
        }
    }
}

/// The user and system variables as a new logon gets them (`CreateEnvironmentBlock` reads the registry and joins
/// the system and user `PATH`), with a `PATH` that still holds `%VAR%` references expanded.
fn user_env() -> io::Result<Vec<(OsString, OsString)>> {
    let mut token = null_mut();
    // SAFETY: `token` is writable; on success the handle is new and owned only here.
    check(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_DUPLICATE, &raw mut token) })?;
    // SAFETY: as above.
    let token = unsafe { owned(token) };
    let mut block: *mut c_void = null_mut();
    // SAFETY: `block` is writable; on success it points at a double-NUL-terminated UTF-16 block freed below.
    check(unsafe { CreateEnvironmentBlock(&raw mut block, raw(&token), 0) })?;
    let mut env = Vec::new();
    let mut at = block.cast::<u16>().cast_const();
    // SAFETY: the block is a sequence of NUL-terminated entries ending with an empty one; every read stays inside.
    unsafe {
        while *at != 0 {
            let len = (0..).take_while(|&i| *at.add(i) != 0).count();
            let entry = std::slice::from_raw_parts(at, len);
            // `=C:`-style names start with `=`: split at the first `=` after the first unit.
            if let Some(eq) = entry.iter().skip(1).position(|&unit| unit == u16::from(b'=')) {
                let (name, value) = (&entry[..=eq], &entry[eq + 2..]);
                env.push((OsString::from_wide(name), OsString::from_wide(value)));
            }
            at = at.add(len + 1);
        }
        DestroyEnvironmentBlock(block);
    }
    for (name, value) in &mut env {
        if name.eq_ignore_ascii_case("PATH") && value.encode_wide().any(|unit| unit == u16::from(b'%')) {
            // userenv can leave references to late-added variables such as ProgramFiles in PATH.
            *value = expand(value, &token)?;
        }
    }
    Ok(env)
}

fn expand(value: &OsStr, token: &OwnedHandle) -> io::Result<OsString> {
    let source = wide(value);
    let mut expanded = vec![0u16; 32 * 1024];
    // SAFETY: `source` is NUL-terminated and `expanded` writable for its length.
    check(unsafe {
        ExpandEnvironmentStringsForUserW(
            raw(token),
            source.as_ptr(),
            expanded.as_mut_ptr(),
            expanded.len() as u32,
        )
    })?;
    let len = expanded.iter().position(|&unit| unit == 0).unwrap_or(expanded.len());
    Ok(OsString::from_wide(&expanded[..len]))
}
