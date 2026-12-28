//! A Git server on 127.0.0.1: the bare repositories of a folder over HTTP, by git's own `http-backend`. It can want a sign-in,
//! send a client elsewhere, say nothing, and stop in the middle of what it sends.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use crate::{Must as _, procs};

/// What the server does with a request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Mood {
    #[default]
    Serves,
    /// 401: the repository is private.
    WantsSignIn,
    /// Answers nothing until the mood changes.
    Silent,
    /// Sends the first half of a pack, and the rest once the mood changes.
    StopsHalfway,
    /// Sends the client to this address, with the path of the repository behind it.
    Redirects(String),
}

#[derive(Default)]
struct State {
    mood: Mood,
    seen: Vec<String>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    moved: Condvar,
    stop: AtomicBool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits while the mood is `mood`.
    fn wait_while(&self, mood: &Mood) {
        let state = self.lock();
        let held = |state: &mut State| state.mood == *mood && !self.stop.load(Ordering::Acquire);
        drop(
            self.moved
                .wait_while(state, held)
                .unwrap_or_else(PoisonError::into_inner),
        );
    }
}

pub struct GitServer {
    at: SocketAddr,
    shared: Arc<Shared>,
}

impl GitServer {
    /// Serves the bare repositories in `root`.
    pub fn start(root: &Path) -> GitServer {
        let listener = TcpListener::bind("127.0.0.1:0").must("bind the git server");
        let at = listener.local_addr().must("its address");
        let shared = Arc::<Shared>::default();
        let (theirs, root) = (Arc::clone(&shared), root.to_owned());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if theirs.stop.load(Ordering::Acquire) {
                    break;
                }
                let (shared, root) = (Arc::clone(&theirs), root.clone());
                // The client may have given up; its test sees that.
                std::thread::spawn(move || serve(&stream, &shared, &root));
            }
        });
        GitServer { at, shared }
    }

    /// The address of `path` below the root.
    pub fn url(&self, path: &str) -> String {
        format!("http://{}/{path}", self.at)
    }

    pub fn mood(&self, mood: Mood) {
        self.shared.lock().mood = mood;
        self.shared.moved.notify_all();
    }

    /// The first line of every request so far.
    pub fn requests(&self) -> Vec<String> {
        self.shared.lock().seen.clone()
    }
}

impl Drop for GitServer {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.mood(Mood::Serves);
        // Ends the accept loop.
        let _ = TcpStream::connect(self.at);
    }
}

/// `%xx` decoded.
fn decoded(path: &str) -> String {
    let bytes = path.as_bytes();
    let (mut out, mut at) = (Vec::new(), 0);
    while at < bytes.len() {
        let pair = path
            .get(at + 1..at + 3)
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match pair.filter(|_| bytes[at] == b'%') {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn answer(mut stream: &TcpStream, status: &str, headers: &str) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\n{headers}content-length: 0\r\nconnection: close\r\n\r\n"
    )
}

fn serve(mut stream: &TcpStream, shared: &Shared, root: &PathBuf) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream);
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let line = line.trim_end().to_owned();
        if line.is_empty() {
            break;
        }
        lines.push(line);
    }
    let Some(first) = lines.first().cloned() else {
        return Ok(());
    };
    let header = |name: &str| {
        let mut rest = lines.iter().skip(1).filter_map(|line| line.split_once(':'));
        let found = rest.find(|(key, _)| key.eq_ignore_ascii_case(name));
        found.map_or("", |(_, value)| value.trim()).to_owned()
    };
    let mut body = vec![0; header("content-length").parse().unwrap_or(0)];
    reader.read_exact(&mut body)?;
    let mood = {
        let mut state = shared.lock();
        state.seen.push(first.clone());
        state.mood.clone()
    };
    let mut words = first.split(' ');
    let (method, target) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    match &mood {
        Mood::WantsSignIn => return answer(stream, "401 Unauthorized", "www-authenticate: Basic realm=\"git\"\r\n"),
        Mood::Redirects(to) => return answer(stream, "302 Found", &format!("location: {to}{target}\r\n")),
        Mood::Silent => shared.wait_while(&mood),
        Mood::Serves | Mood::StopsHalfway => {}
    }
    let mut git = Command::new("git");
    git.arg("http-backend")
        .env("GIT_PROJECT_ROOT", root)
        .env("GIT_HTTP_EXPORT_ALL", "1")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("REQUEST_METHOD", method)
        .env("PATH_INFO", decoded(path))
        .env("QUERY_STRING", query)
        .env("CONTENT_TYPE", header("content-type"))
        .env("CONTENT_LENGTH", body.len().to_string())
        .env("HTTP_CONTENT_ENCODING", header("content-encoding"))
        .env("GIT_PROTOCOL", header("git-protocol"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = procs::spawn_owned(&mut git)?;
    let pid = child.id();
    if let Some(mut stdin) = child.stdin.take() {
        // One that needs no input does not read it.
        let _ = stdin.write_all(&body);
    }
    let out = child.wait_with_output();
    procs::disown(pid);
    let out = out?.stdout;
    let end = out.windows(4).position(|four| four == b"\r\n\r\n").unwrap_or(0);
    let head = String::from_utf8_lossy(&out[..end]).into_owned();
    let content = out.get(end + 4..).unwrap_or_default();
    let status = head
        .lines()
        .find_map(|line| line.strip_prefix("Status: "))
        .unwrap_or("200 OK")
        .to_owned();
    let kept: String = head
        .lines()
        .filter(|line| !line.starts_with("Status: "))
        .map(|line| format!("{line}\r\n"))
        .collect();
    let length = content.len();
    write!(
        stream,
        "HTTP/1.1 {status}\r\n{kept}content-length: {length}\r\nconnection: close\r\n\r\n"
    )?;
    let pack = method == "POST" && content.windows(4).any(|four| four == b"PACK");
    let half = if pack && mood == Mood::StopsHalfway {
        length / 2
    } else {
        length
    };
    stream.write_all(&content[..half])?;
    stream.flush()?;
    if half < length {
        shared.wait_while(&mood);
        stream.write_all(&content[half..])?;
    }
    Ok(())
}
