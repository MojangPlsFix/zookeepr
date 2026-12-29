//! A server's link from `ssh`'s start to the protocol's first message, and why it ends (DECISIONS "Linux servers over
//! SSH"; AC-SSH-12 to AC-SSH-26): the app's own code against the test bed's `sshd` (Linux), and `real_server.rs` against
//! a real server from both systems.
//!
//! The program that is installed is a shell script here, padded to a few MiB, that says one protocol message when it runs
//! as the bridge.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use zookeepr_app::conn::{Before, Inbox, Item, Launch, Link};
use zookeepr_app::ssh_deploy::Ssh;
use zookeepr_app::vm::server::{Destination, End, Server};
use zookeepr_proto::frame::encode_msg;
use zookeepr_proto::model::ServerKey;
use zookeepr_proto::msg::DaemonMsg;

#[cfg(target_os = "linux")]
#[path = "ssh_connect/bed.rs"]
mod bed;
#[path = "ssh_connect/real_server.rs"]
mod real_server;
#[cfg(target_os = "linux")]
#[path = "ssh_connect/windows_server.rs"]
mod windows_server;

const PATIENCE: Duration = Duration::from_secs(60);
const ROOT: &str = ".local/share/zookeepr";

/// A directory of this test, removed with it.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static N: AtomicU32 = AtomicU32::new(0);
        let name = format!("zk-ssh-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A program of `len` bytes that does `version` for `--version`; as the bridge it writes its environment beside itself,
/// says `{"id":1,"ok":{}}` and sends back what it gets until its input ends.
fn program(dir: &Path, version: &str, len: usize) -> PathBuf {
    let mut hello = Vec::new();
    encode_msg(&mut hello, &serde_json::json!({"id": 1, "ok": {}})).expect("a frame");
    let octal: String = hello.iter().map(|b| format!("\\{b:03o}")).collect();
    let mut bytes = format!(
        "#!/bin/sh\ncase \"$*\" in\n--version) {version}; exit ;;\n'core connect') env >\"$0.env\"; printf '{octal}'; \
         cat; exit 0 ;;\nesac\nexit 9\n"
    )
    .into_bytes();
    let mut x = 0x2545_f491_4f6c_dd1d_u64;
    while bytes.len() < len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        bytes.extend_from_slice(&x.to_le_bytes());
    }
    let path = dir.join("zookeepr");
    std::fs::write(&path, bytes).expect("write the program");
    path
}

/// A launch that signs in to `destination` without asking and puts `bundle` there, to which the user said yes.
fn launch(destination: &str, bundle: PathBuf) -> Launch {
    let server = Server {
        key: ServerKey::new("box").expect("a key"),
        destination: Destination::new(destination).expect("a destination"),
        name: None,
    };
    let mut launch = Launch::server(&server, false);
    let ssh = ssh_of(&mut launch);
    ssh.options = Vec::new();
    ssh.bundle = bundle;
    ssh.root = ROOT.to_owned();
    ssh.isolated = false;
    ssh.agreed = true;
    launch
}

fn ssh_of(launch: &mut Launch) -> &mut Ssh {
    match launch.deploy.as_mut() {
        Some(Before::Server(ssh)) => ssh,
        other => panic!("a server's launch: {other:?}"),
    }
}

/// How one attempt went until its first message or its end.
#[derive(Debug, Default)]
struct Attempt {
    /// It waits for the user's yes.
    asks: bool,
    installing: Vec<u8>,
    build: Option<String>,
    first: Option<DaemonMsg>,
    why: Option<End>,
    ended: Option<String>,
    link: Option<Link>,
}

impl Attempt {
    #[track_caller]
    fn connected(self) -> Attempt {
        assert!(self.first.is_some(), "{self:?}");
        self
    }

    /// The reason of an attempt that failed.
    #[cfg(target_os = "linux")]
    #[track_caller]
    fn failed(self) -> End {
        assert!(self.first.is_none() && self.ended.is_some(), "{self:?}");
        self.why.expect("a server's link says why")
    }
}

/// Runs `launch` until `until` holds, its first message came or it ended.
fn attempt_until(launch: &Launch, until: impl Fn(&Attempt) -> bool) -> Attempt {
    let inbox = Inbox::default();
    let mut attempt = Attempt {
        link: Some(Link::spawn(launch, &inbox, 0, 1).expect("start the link")),
        ..Attempt::default()
    };
    let start = Instant::now();
    loop {
        for incoming in inbox.drain() {
            match incoming.item {
                Item::New => attempt.asks = true,
                Item::Installing(percent) => attempt.installing.push(percent),
                Item::Build(build) => attempt.build = Some(build),
                Item::Msg(msg) => attempt.first = Some(msg),
                Item::Why(end) => attempt.why = Some(end),
                Item::Ended(text) => attempt.ended = Some(text),
                other => panic!("{other:?}"),
            }
        }
        if attempt.first.is_some() || attempt.ended.is_some() || until(&attempt) {
            return attempt;
        }
        assert!(start.elapsed() < PATIENCE, "nothing came: {attempt:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn attempt(launch: &Launch) -> Attempt {
    attempt_until(launch, |_| false)
}
