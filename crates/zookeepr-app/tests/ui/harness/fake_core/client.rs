//! The seeding link to a FakeCore core ([`Client`]) and the reaper that kills each core once the test process is
//! gone.

use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Mutex,
    time::Instant,
};

use serde_json::{Value, json};
use zookeepr_app::conn::{Inbox, Item, Launch, Link};
use zookeepr_proto::{
    handshake::Role,
    msg::{DaemonMsg, Reply},
};

use super::{PATIENCE, POLL, lock};

/// The reapers, whose piped stdin stays open while this process lives.
static REAPERS: Mutex<Vec<Child>> = Mutex::new(Vec::new());

/// A `core connect` link used to seed a core; opening it starts the core as the app does.
pub struct Client {
    inbox: Inbox,
    link: Link,
    pub pid: u32,
    next: u64,
    /// The core's log, quoted when a reply never comes.
    log: PathBuf,
}

impl Client {
    pub fn open(launch: &Launch, log: PathBuf) -> Client {
        let inbox = Inbox::default();
        let link = Link::spawn(launch, &inbox, 0, 0).unwrap_or_else(|e| panic!("spawn {launch:?}: {e}"));
        link.wire.hello(Role::Cli);
        let pid = wait_for(&inbox, &log, "the core's welcome", |msg| match msg {
            DaemonMsg::Welcome(welcome) => Some(welcome.pid),
            _ => None,
        });
        Client {
            inbox,
            link,
            pid,
            next: 1,
            log,
        }
    }

    pub fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.link.wire.request(id, method, params.clone());
        let reply = wait_for(&self.inbox, &self.log, method, |msg| match msg {
            DaemonMsg::Response(r) if r.id == id => Some(r.reply.clone()),
            _ => None,
        });
        match reply {
            Reply::Ok(value) => value,
            other => panic!("{method} {params}: {other:?}"),
        }
    }

    /// Waits until terminal `id`'s program reported its status to the core.
    pub(super) fn await_status(&mut self, id: &str) {
        let start = Instant::now();
        loop {
            let list = self.call("terminal.list", json!({}));
            let listed = list.as_array().and_then(|tabs| tabs.iter().find(|t| t["id"] == id));
            if listed.is_some_and(|t| !t["status"].is_null()) {
                return;
            }
            assert!(
                start.elapsed() < PATIENCE,
                "FakeCore: {id} never reported its status: {list}"
            );
            std::thread::sleep(POLL);
        }
    }
}

fn wait_for<T>(inbox: &Inbox, log: &Path, what: &str, mut pick: impl FnMut(&DaemonMsg) -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        for incoming in inbox.drain() {
            match &incoming.item {
                Item::Msg(msg) => {
                    if let Some(found) = pick(msg) {
                        return found;
                    }
                }
                Item::Ended(why) => panic!("FakeCore link ended waiting for {what}: {why}"),
                Item::Stream { .. } | Item::BadEvent { .. } | Item::NoWelcome | Item::Build(_) => {}
            }
        }
        if start.elapsed() >= PATIENCE {
            let log = std::fs::read_to_string(log).unwrap_or_default();
            let lines: Vec<&str> = log.lines().collect();
            let tail = lines[lines.len().saturating_sub(20)..].join("\n");
            panic!("FakeCore: timed out waiting for {what}; core log tail:\n{tail}");
        }
        std::thread::sleep(POLL);
    }
}

/// Once this process is gone (however it ends), kills core `pid` by pid (its terminals go with it) and removes
/// `home`: a shell blocked reading a pipe whose only writer this process holds.
pub(super) fn reap_at_exit(pid: u32, home: &Path) {
    let mut reaper = Command::new(if cfg!(windows) { "cmd" } else { "/bin/sh" });
    #[cfg(unix)]
    reaper
        .args(["-c", r#"read _; kill -9 "$1"; rm -rf "$2""#, "sh", &pid.to_string()])
        .arg(home);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // `cmd /c "…"` strips the outer quotes; `set /p` returns at EOF.
        reaper.raw_arg(format!(
            r#"/d /c "set /p _= & taskkill /F /T /PID {pid} >nul 2>&1 & rmdir /s /q "{}" >nul 2>&1""#,
            home.display()
        ));
    }
    let reaper = reaper
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("FakeCore reaper: {e}"));
    lock(&REAPERS).push(reaper);
}
