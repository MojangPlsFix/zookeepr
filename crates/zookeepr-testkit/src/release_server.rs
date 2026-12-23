//! A stand-in for zookeepr's releases on GitHub (D55): the list `zookeepr update check` reads and the files
//! `zookeepr update fetch` downloads, over plain HTTP on 127.0.0.1. A process looks there when its `ZOOKEEPR_UPDATE_URL`
//! is [`ReleaseServer::url`].

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value;

use crate::Must as _;

/// The variable that names the server.
pub const URL_VAR: &str = "ZOOKEEPR_UPDATE_URL";

#[derive(Clone)]
struct Reply {
    status: u16,
    body: Vec<u8>,
    /// The length it announces.
    length: usize,
}

#[derive(Default)]
struct State {
    replies: BTreeMap<String, Reply>,
    seen: Vec<String>,
}

pub struct ReleaseServer {
    at: SocketAddr,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
}

impl ReleaseServer {
    /// A server without any release: every request answers 404.
    pub fn start() -> ReleaseServer {
        let listener = TcpListener::bind("127.0.0.1:0").must("bind the release server");
        let server = ReleaseServer {
            at: listener.local_addr().must("its address"),
            state: Arc::default(),
            stop: Arc::default(),
        };
        let (state, stop) = (server.state.clone(), server.stop.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let state = state.clone();
                std::thread::spawn(move || serve(stream, &state));
            }
        });
        server
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.at)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Answers `path` with `status` and `body`.
    pub fn answer(&self, path: &str, status: u16, body: impl Into<Vec<u8>>) {
        let body = body.into();
        let length = body.len();
        self.lock()
            .replies
            .insert(path.to_owned(), Reply { status, body, length });
    }

    /// The release list, as GitHub's API answers it.
    pub fn list(&self, releases: &Value) {
        self.answer("/releases", 200, releases.to_string());
    }

    /// File `name` of release `version`.
    pub fn file(&self, version: &str, name: &str, body: impl Into<Vec<u8>>) {
        self.answer(&format!("/download/v{version}/{name}"), 200, body);
    }

    /// The connection ends in the middle of file `name` from now on.
    pub fn cut_short(&self, version: &str, name: &str) {
        let path = format!("/download/v{version}/{name}");
        let mut state = self.lock();
        let reply = state.replies.get_mut(&path).must(format!("{path} is not served"));
        reply.body.truncate(reply.length / 2);
    }

    /// The heads of all requests so far.
    pub fn requests(&self) -> Vec<String> {
        self.lock().seen.clone()
    }
}

impl Drop for ReleaseServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Ends the accept loop.
        let _ = TcpStream::connect(self.at);
    }
}

fn serve(mut stream: TcpStream, state: &Mutex<State>) {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(1) => head.push(byte[0]),
            _ => return,
        }
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let path = head.split(' ').nth(1).unwrap_or_default();
    let path = path.split('?').next().unwrap_or_default().to_owned();
    let reply = {
        let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
        state.seen.push(head);
        state.replies.get(&path).cloned()
    };
    let Reply { status, body, length } = reply.unwrap_or(Reply {
        status: 404,
        body: Vec::new(),
        length: 0,
    });
    let head = format!("HTTP/1.1 {status} x\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n");
    // The client may have given up; its test sees that.
    let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&body));
}
