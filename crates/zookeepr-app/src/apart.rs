//! This program once more, for work on a file that anybody may have written: whatever that file does to it, it ends in time and
//! in memory, and the app goes on. It talks over its input and its output.

use std::io;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, mpsc};
use std::time::Duration;

/// The memory it gets.
pub const MEMORY_MAX: usize = 1 << 30;
/// Its stack, for readers that call themselves.
const STACK: usize = 64 << 20;

static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

/// The program that is started, where this one is another: a test.
pub fn set_program(path: PathBuf) {
    let _ = PROGRAM.set(path);
}

fn program() -> io::Result<PathBuf> {
    if let Some(path) = PROGRAM.get() {
        return Ok(path.clone());
    }
    // The one that runs, also after an update put another in its place.
    if cfg!(target_os = "linux") {
        return Ok("/proc/self/exe".into());
    }
    std::env::current_exe()
}

/// The process. It ends when this is dropped.
pub struct Apart {
    child: Arc<Mutex<Child>>,
    /// `None` once it was told everything.
    pub input: Option<ChildStdin>,
    pub output: ChildStdout,
    #[cfg(windows)]
    _job: std::os::windows::io::OwnedHandle,
}

/// Ends the process while another thread waits for its answer.
#[derive(Clone)]
pub struct End(Arc<Mutex<Child>>);

fn locked(child: &Mutex<Child>) -> MutexGuard<'_, Child> {
    child.lock().unwrap_or_else(PoisonError::into_inner)
}

impl End {
    pub fn now(&self) {
        let _ = locked(&self.0).kill();
    }
}

impl Apart {
    /// Starts it to do what `flag` says.
    pub fn start(flag: &str) -> io::Result<Apart> {
        let mut command = Command::new(program()?);
        command
            .arg(flag)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        let job = crate::win_job::limited_job(MEMORY_MAX)?;
        #[cfg(windows)]
        let mut child = crate::win_job::spawn_in(&job, &mut command)?;
        // Elsewhere it sets its own limits ([`serve`]).
        #[cfg(not(windows))]
        let mut child = command.spawn()?;
        let (input, output) = (child.stdin.take(), child.stdout.take());
        let apart = output.map(|output| Apart {
            child: Arc::new(Mutex::new(child)),
            input,
            output,
            #[cfg(windows)]
            _job: job,
        });
        apart.ok_or_else(|| io::ErrorKind::BrokenPipe.into())
    }

    pub fn end(&self) -> End {
        End(Arc::clone(&self.child))
    }

    /// Does `act` with it; `None` when that took longer than `time`, and it is ended then.
    pub fn within<R>(&mut self, time: Duration, act: impl FnOnce(&mut Apart) -> R) -> Option<R> {
        let (done, over) = mpsc::channel::<()>();
        let end = self.end();
        std::thread::scope(|scope| {
            let watch = scope.spawn(move || {
                let late = over.recv_timeout(time) == Err(mpsc::RecvTimeoutError::Timeout);
                if late {
                    end.now();
                }
                late
            });
            let result = act(self);
            drop(done);
            (!watch.join().unwrap_or(false)).then_some(result)
        })
    }
}

impl Drop for Apart {
    fn drop(&mut self) {
        let mut child = locked(&self.child);
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// The other side: does `work` with its limits set, and ends.
pub fn serve(work: impl FnOnce() -> Option<()> + Send + 'static) -> ! {
    limit();
    let work = std::thread::Builder::new().stack_size(STACK).spawn(work);
    let done = work.ok().and_then(|thread| thread.join().ok()).flatten();
    std::process::exit(i32::from(done.is_none()))
}

#[cfg(target_os = "linux")]
fn limit() {
    use rustix::process::{Resource, Rlimit, setrlimit};
    let most = |most: u64| Rlimit {
        current: Some(most),
        maximum: Some(most),
    };
    // The addresses it may use, which are more than the memory; and nothing left on the disk.
    let _ = setrlimit(Resource::As, most(2 * MEMORY_MAX as u64));
    let _ = setrlimit(Resource::Core, most(0));
}

#[cfg(not(target_os = "linux"))]
fn limit() {}

/// Ends this process unless what is returned is dropped within `time`: the app that would end it may be gone.
#[must_use]
pub fn deadline(time: Duration) -> mpsc::Sender<()> {
    let (done, over) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        if over.recv_timeout(time) == Err(mpsc::RecvTimeoutError::Timeout) {
            std::process::exit(1);
        }
    });
    done
}
