//! IO shell of `zookeepr ssh-ask` and of the askpass program: the socket, a thread per caller, stdio. What is decided is in
//! the parent module.
//!
//! The listener lives as long as its stdin, which is one connection's sign-in in the app, and takes its socket away. No
//! message here holds an answer or says why a line could not be read: such an error quotes the line.

use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use zeroize::Zeroizing;
use zookeepr_proto::layout::SOCKET_MAX_BYTES;
use zookeepr_proto::ssh_ask::{ANSWER, Asked, FromAsk, HINT_VAR, SOCKET_VAR, TOKEN_VAR, ToAsk};

use super::{LINE_MAX, TAIL, Waiting, cut, is_socket_name, question, socket_name};
use crate::ipc::platform::{self, Listener, Stream};
use crate::ipc::server::check_peer;
use crate::layout::{prepare_run_dir, resolve_current};

const THREAD_STACK: usize = 128 << 10;
/// A socket of a listener that was killed goes once it is this old: a younger one may be about to listen.
const STALE: Duration = Duration::from_secs(60);

/// When `ssh` started this process to ask the user: asks, prints the answer and gives the exit code. `None` for any other
/// start.
pub fn asked(args: &[OsString]) -> Option<i32> {
    let (socket, token) = (std::env::var_os(SOCKET_VAR)?, std::env::var(TOKEN_VAR).ok()?);
    let [_, prompt] = args else { return None };
    let asked = Asked {
        token,
        prompt: cut(&prompt.to_string_lossy()).to_owned(),
        hint: std::env::var(HINT_VAR).ok(),
    };
    Some(match ask(Path::new(&socket), &asked) {
        Ok(true) => 0,
        // `ssh` takes any failure as "no answer".
        Ok(false) => 1,
        Err(err) => {
            eprintln!("zookeepr: cannot ask: {err}");
            1
        }
    })
}

/// Whether the user answered; the answer is on stdout then.
fn ask(socket: &Path, asked: &Asked) -> io::Result<bool> {
    let mut stream = platform::sys_connect(socket)?;
    let mut line = serde_json::to_vec(asked)?;
    line.push(b'\n');
    stream.write_all(&line)?;
    // `ssh` itself takes at most 1 KiB.
    let mut answer = Zeroizing::new(Vec::with_capacity(8 << 10));
    let mut byte = Zeroizing::new([0u8; 1]);
    while answer.last() != Some(&b'\n') && answer.len() < answer.capacity() {
        match stream.read(&mut byte[..]) {
            Ok(1) => answer.push(byte[0]),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Ok(_) | Err(_) => return Ok(false),
        }
    }
    let Some(text) = answer.strip_prefix(&[ANSWER]).filter(|text| text.ends_with(b"\n")) else {
        return Ok(false);
    };
    // std writes a whole line past its buffer.
    let mut out = io::stdout().lock();
    out.write_all(text)?;
    out.flush()?;
    Ok(true)
}

/// `zookeepr ssh-ask`: passes questions on until stdin ends; the exit code.
pub fn listen() -> i32 {
    match serve() {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("zookeepr: ssh-ask: {err}");
            1
        }
    }
}

/// The bound socket's file, removed with it.
struct SocketFile(PathBuf);

impl Drop for SocketFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

type Open = Arc<Mutex<Waiting<Stream>>>;

fn serve() -> io::Result<()> {
    let layout = resolve_current().map_err(|err| io::Error::other(err.to_string()))?;
    prepare_run_dir(&layout).map_err(|err| io::Error::other(err.to_string()))?;
    sweep(&layout.run);
    let (listener, file) = bind(&layout.run)?;
    let token = token()?;
    let socket = file.0.to_str().ok_or(io::ErrorKind::InvalidInput)?.to_owned();
    say(&FromAsk::Ready {
        socket,
        token: token.clone(),
    })?;
    let open = Open::default();
    let callers = Arc::clone(&open);
    thread::Builder::new()
        .name("zk-ask-accept".to_owned())
        .stack_size(THREAD_STACK)
        .spawn(move || accept(&listener, &token, &callers))?;
    answers(&open)
}

/// Hands the app's answers to who waits for them, until the app closes stdin.
fn answers(open: &Open) -> io::Result<()> {
    let mut stdin = io::stdin().lock();
    // Longer than std's own buffer of stdin, which nobody wipes and which a read this long goes past.
    let mut buf = Zeroizing::new(vec![0u8; 32 << 10]);
    let mut filled = 0;
    loop {
        if filled == buf.len() {
            return Err(io::Error::other("a line is too long"));
        }
        match stdin.read(&mut buf[filled..]) {
            Ok(0) => return Ok(()),
            Ok(n) => filled += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
        while let Some(end) = buf[..filled].iter().position(|&b| b == b'\n') {
            obey(open, &buf[..end]);
            buf.copy_within(end + 1..filled, 0);
            filled -= end + 1;
            buf[filled..].fill(0);
        }
    }
}

fn obey(open: &Open, line: &[u8]) {
    match serde_json::from_slice(line) {
        Ok(ToAsk::Answer { id, text }) => {
            if let Some(caller) = take(open, id) {
                answer(caller, text.reveal());
            }
        }
        Ok(ToAsk::Refuse { id }) => {
            if let Some(caller) = take(open, id) {
                let _ = platform::sys_shutdown(&caller);
            }
        }
        Err(_) => eprintln!("zookeepr: ssh-ask: a line is not a message"),
    }
}

fn take(open: &Open, id: u64) -> Option<Stream> {
    open.lock().unwrap_or_else(PoisonError::into_inner).take(id)
}

/// Writes one answer; a caller that is gone gets none.
fn answer(mut caller: Stream, text: &str) {
    let mut line = Zeroizing::new(Vec::with_capacity(text.len() + 2));
    line.push(ANSWER);
    line.extend_from_slice(text.as_bytes());
    line.push(b'\n');
    let _ = caller.write_all(&line);
}

fn accept(listener: &Listener, token: &str, open: &Open) {
    loop {
        let stream = match platform::sys_accept(listener) {
            Ok(stream) => stream,
            Err(err) => {
                eprintln!("zookeepr: ssh-ask: accept: {err}");
                thread::sleep(Duration::from_millis(100));
                continue;
            }
        };
        if let Err(refused) = check_peer(platform::sys_peer_uid(&stream), platform::sys_euid()) {
            eprintln!("zookeepr: ssh-ask: refused a caller: {refused:?}");
            continue;
        }
        let (token, open) = (token.to_owned(), Arc::clone(open));
        let caller = move || {
            if let Err(err) = caller(stream, &token, &open) {
                eprintln!("zookeepr: ssh-ask: a caller: {err}");
            }
        };
        let started = thread::Builder::new()
            .name("zk-ask".to_owned())
            .stack_size(THREAD_STACK)
            .spawn(caller);
        if let Err(err) = started {
            eprintln!("zookeepr: ssh-ask: {err}");
        }
    }
}

/// One caller: its question goes to the app, and so does the news that it hung up without an answer.
fn caller(stream: Stream, token: &str, open: &Open) -> io::Result<()> {
    let mut reader = BufReader::new(platform::sys_try_clone(&stream)?.take(LINE_MAX));
    let mut line = Vec::new();
    reader.read_until(b'\n', &mut line)?;
    let Some(Asked { prompt, hint, .. }) = question(&line, token) else {
        eprintln!("zookeepr: ssh-ask: refused a caller without the token");
        return platform::sys_shutdown(&stream);
    };
    let mut hung_up = platform::sys_try_clone(&stream)?;
    let id = open.lock().unwrap_or_else(PoisonError::into_inner).ask(stream);
    say(&FromAsk::Ask { id, prompt, hint })?;
    // It says nothing more, so this ends when it does.
    let _ = hung_up.read(&mut [0]);
    match take(open, id) {
        Some(_) => say(&FromAsk::Gone { id }),
        None => Ok(()),
    }
}

/// One line to the app.
fn say(message: &FromAsk) -> io::Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    let mut out = io::stdout().lock();
    out.write_all(&line)?;
    out.flush()
}

/// A socket of its own in the run dir, for this user alone.
fn bind(run: &Path) -> io::Result<(Listener, SocketFile)> {
    for _ in 0..16 {
        let mut random = [0; TAIL];
        fill(&mut random)?;
        let path = run.join(socket_name(random));
        if path.as_os_str().len() > SOCKET_MAX_BYTES {
            return Err(io::Error::other(format!("{} is too long for a socket", path.display())));
        }
        if path.symlink_metadata().is_ok() {
            continue;
        }
        return platform::sys_bind_owner_only(&path).map(|listener| (listener, SocketFile(path)));
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// 128 random bits as text.
fn token() -> io::Result<String> {
    let mut random = [0; 16];
    fill(&mut random)?;
    Ok(random.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn fill(bytes: &mut [u8]) -> io::Result<()> {
    getrandom::fill(bytes).map_err(|err| io::Error::other(err.to_string()))
}

/// Removes the sockets of listeners that were killed.
fn sweep(run: &Path) {
    for entry in std::fs::read_dir(run).into_iter().flatten().flatten() {
        let old = || {
            let modified = entry.metadata().and_then(|meta| meta.modified()).ok()?;
            Some(modified.elapsed().ok()? > STALE)
        };
        if entry.file_name().to_str().is_some_and(is_socket_name)
            && old() == Some(true)
            && platform::sys_connect(&entry.path()).is_err_and(|err| err.kind() == io::ErrorKind::ConnectionRefused)
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}
