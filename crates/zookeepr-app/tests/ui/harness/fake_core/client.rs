//! The seeding link to a FakeCore core ([`Client`]) and the reaper that stops each core once the test process is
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
use crate::harness::zookeepr_bin;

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
        Client::open_as(Role::Cli, launch, log)
    }

    fn open_as(role: Role, launch: &Launch, log: PathBuf) -> Client {
        let inbox = Inbox::default();
        let link = Link::spawn(launch, &inbox, 0, 0).unwrap_or_else(|e| panic!("spawn {launch:?}: {e}"));
        link.wire.hello(role);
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

    /// Has the core count the changed lines of `worktrees` that have no count: it counts the one selected in a focused
    /// window, so each is, for a moment, in one that is not there. That one shows `current` until it is dropped: the
    /// core forgets the count of a worktree no window shows.
    pub(super) fn count_lines(launch: &Launch, log: PathBuf, worktrees: &[String], current: Option<&str>) -> Client {
        let mut app = Client::open_as(Role::App, launch, log);
        for id in worktrees {
            let start = Instant::now();
            while !app.counted(id) {
                app.show(Some(id), true);
                assert!(
                    start.elapsed() < PATIENCE,
                    "FakeCore: the lines of {id} were never counted"
                );
                std::thread::sleep(POLL);
            }
        }
        app.show(current, false);
        app
    }

    /// Shows `worktree` in a window that is not there; one with the focus has its changed lines counted.
    pub(super) fn show(&mut self, worktree: Option<&str>, focused: bool) {
        self.call(
            "app.view",
            json!({ "visible": true, "focused": focused, "selected_worktree": worktree }),
        );
    }

    fn counted(&mut self, worktree: &str) -> bool {
        let all = self.call("worktree.list", json!({}));
        let own = all.as_array().and_then(|all| all.iter().find(|w| w["id"] == worktree));
        own.is_some_and(|w| !w["status"]["lines"].is_null())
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
                Item::Ended(why) => panic!(
                    "FakeCore link ended waiting for {what} after {:?}: {why}; core log tail:
{}",
                    start.elapsed(),
                    tail(log)
                ),
                Item::Stream { .. }
                | Item::BadEvent { .. }
                | Item::NoWelcome
                | Item::Installing(_)
                | Item::Build(_)
                | Item::Why(_) => {}
            }
        }
        if start.elapsed() >= PATIENCE {
            panic!("FakeCore: timed out waiting for {what}; core log tail:\n{}", tail(log));
        }
        std::thread::sleep(POLL);
    }
}

/// The last lines of the core's log.
fn tail(log: &Path) -> String {
    let log = std::fs::read_to_string(log).unwrap_or_default();
    let lines: Vec<&str> = log.lines().collect();
    lines[lines.len().saturating_sub(20)..].join("\n")
}

/// Once this process is gone (however it ends), stops the core `launch` started, its terminals and PTY holders
/// included, and removes `home`: a shell blocked reading a pipe whose only writer this process holds. A core that
/// does not stop is killed by its id `pid`.
pub(super) fn reap_at_exit(launch: &Launch, pid: u32, home: &Path) {
    let mut reaper = Command::new(if cfg!(windows) { "cmd" } else { "/bin/sh" });
    #[cfg(unix)]
    reaper
        .args(["-c", r#"read _; "$1" core stop || kill -9 "$2"; rm -rf "$3""#, "sh"])
        .arg(zookeepr_bin())
        .arg(pid.to_string())
        .arg(home);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // `cmd /c "…"` strips the outer quotes; `set /p` returns at EOF. No `/T`: it goes by parent ids, which Windows
        // gives to other processes again.
        reaper.raw_arg(format!(
            r#"/d /c "set /p _= & ("{}" core stop || taskkill /F /PID {pid}) >nul 2>&1 & rmdir /s /q "{}" >nul 2>&1""#,
            zookeepr_bin().display(),
            home.display()
        ));
    }
    let reaper = reaper
        .env_clear()
        .envs(launch.env.iter().cloned())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("FakeCore reaper: {e}"));
    lock(&REAPERS).push(reaper);
}
