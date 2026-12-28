//! The process that draws an SVG ([`crate::svg`]): this program once more, which reads the text from its input and writes the
//! pixels to its output. It has an end in time and in memory, whatever stands in the text.

use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{OnceLock, mpsc};
use std::time::Duration;

use crate::svg::{Drawing, Fit, TEXT_MAX, draw};

/// What this program is started with to draw.
pub const FLAG: &str = "--draw-svg";
const TIME_MAX: Duration = Duration::from_secs(8);
const MEMORY_MAX: usize = 1 << 30;
/// For what `usvg` reads by calling itself.
const STACK: usize = 64 << 20;
/// What it says before the pixels: that it worked, its size, whether it needs a ground, and the pixels each way.
const HEAD: usize = 1 + 8 + 1 + 8;
const DRAWN: u8 = b'+';
const REFUSED: u8 = b'-';

const FAILED: &str = "it cannot be drawn";
const TOO_LONG: &str = "it takes too long to draw";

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

/// Draws `text` to `fit` in a process of its own, or says in a line why not. It takes its time: on a background thread.
pub fn drawn(text: &str, fit: &Fit) -> Result<Drawing, String> {
    drawn_within(text, fit, TIME_MAX)
}

fn drawn_within(text: &str, fit: &Fit, time: Duration) -> Result<Drawing, String> {
    if text.len() > TEXT_MAX {
        return Err("it is too large to be drawn".to_owned());
    }
    let failed = |err: io::Error| {
        tracing::warn!("an SVG was not drawn: {err}");
        FAILED.to_owned()
    };
    let mut command = Command::new(program().map_err(failed)?);
    command
        .arg(FLAG)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let (mut child, _job) = spawn(&mut command).map_err(failed)?;
    let (Some(mut input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(FAILED.to_owned());
    };
    let mut question = Vec::with_capacity(12 + text.len());
    question.extend(fit.scale.to_le_bytes());
    question.extend(fit.width.to_le_bytes());
    question.extend(fit.height.to_le_bytes());
    question.extend(text.as_bytes());
    let (done, over) = mpsc::channel::<()>();
    let (answer, late) = std::thread::scope(|scope| {
        // Ends the process when its time is over, by which the pipes end.
        let watch = scope.spawn(move || {
            let late = over.recv_timeout(time) == Err(mpsc::RecvTimeoutError::Timeout);
            if late {
                let _ = child.kill();
            }
            let _ = child.wait();
            late
        });
        // It reads everything before it says a word. One that ended meanwhile says why it does not answer.
        let _ = input.write_all(&question);
        drop(input);
        let mut answer = Vec::new();
        let read = output.take(1 << 30).read_to_end(&mut answer);
        drop(done);
        (read.map(|_| answer), watch.join().unwrap_or(false))
    });
    if late {
        return Err(TOO_LONG.to_owned());
    }
    answer
        .ok()
        .and_then(|answer| read(answer))
        .unwrap_or_else(|| Err(FAILED.to_owned()))
}

/// Starts it with an end to its memory.
#[cfg(windows)]
fn spawn(command: &mut Command) -> io::Result<(Child, std::os::windows::io::OwnedHandle)> {
    let job = crate::win_job::limited_job(MEMORY_MAX)?;
    Ok((crate::win_job::spawn_in(&job, command)?, job))
}

/// Starts it; it sets its own limits ([`limit`]).
#[cfg(not(windows))]
fn spawn(command: &mut Command) -> io::Result<(Child, ())> {
    Ok((command.spawn()?, ()))
}

#[cfg(target_os = "linux")]
fn limit() {
    use rustix::process::{Resource, Rlimit, setrlimit};
    let most = |most: u64| Rlimit {
        current: Some(most),
        maximum: Some(most),
    };
    // The addresses it may use, which are more than the memory; the time as a second end; and nothing left on the disk.
    let _ = setrlimit(Resource::As, most(2 * MEMORY_MAX as u64));
    let _ = setrlimit(Resource::Cpu, most(2 * TIME_MAX.as_secs()));
    let _ = setrlimit(Resource::Core, most(0));
}

#[cfg(not(target_os = "linux"))]
fn limit() {}

/// The answer as it came; `None` for one that is cut short.
fn read(mut answer: Vec<u8>) -> Option<Result<Drawing, String>> {
    if *answer.first()? == REFUSED {
        return Some(Err(String::from_utf8_lossy(&answer[1..]).into_owned()));
    }
    let word = |at: usize| answer.get(at..at + 4)?.try_into().ok();
    let size = (f32::from_le_bytes(word(1)?), f32::from_le_bytes(word(5)?));
    let ground = *answer.get(9)? != 0;
    let (width, height) = (u32::from_le_bytes(word(10)?), u32::from_le_bytes(word(14)?));
    answer.drain(..HEAD);
    let whole = u64::from(width) * u64::from(height) * 4 == answer.len() as u64;
    let sound = size.0.is_finite() && size.1.is_finite() && size.0 > 0.0 && size.1 > 0.0 && width > 0;
    (whole && sound).then_some(Ok(Drawing {
        size,
        ground,
        width,
        height,
        pixels: answer,
    }))
}

/// The other side: draws what comes in and ends.
pub fn serve() -> ! {
    limit();
    let drawing = std::thread::Builder::new().stack_size(STACK).spawn(|| {
        let mut question = Vec::new();
        io::stdin().lock().read_to_end(&mut question).ok()?;
        let word = |at: usize| question.get(at..at + 4)?.try_into().ok();
        let fit = Fit {
            scale: f32::from_le_bytes(word(0)?),
            width: u32::from_le_bytes(word(4)?),
            height: u32::from_le_bytes(word(8)?),
        };
        Some(draw(std::str::from_utf8(question.get(12..)?).ok()?, &fit))
    });
    let drawing = drawing.ok().and_then(|thread| thread.join().ok()).flatten();
    let mut out = io::stdout().lock();
    let written = match drawing {
        Some(Ok(drawing)) => {
            let mut head = vec![DRAWN];
            head.extend(drawing.size.0.to_le_bytes());
            head.extend(drawing.size.1.to_le_bytes());
            head.push(u8::from(drawing.ground));
            head.extend(drawing.width.to_le_bytes());
            head.extend(drawing.height.to_le_bytes());
            out.write_all(&head).and_then(|()| out.write_all(&drawing.pixels))
        }
        Some(Err(why)) => out.write_all(&[REFUSED]).and_then(|()| out.write_all(why.as_bytes())),
        None => std::process::exit(1),
    };
    std::process::exit(i32::from(written.and_then(|()| out.flush()).is_err()))
}
