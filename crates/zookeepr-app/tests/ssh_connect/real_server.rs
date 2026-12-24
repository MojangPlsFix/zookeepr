//! Against a real server, from Linux and from Windows' `ssh.exe`: `ZOOKEEPR_TEST_SSH` is its `<user>@<host>`,
//! `ZOOKEEPR_SSH_CONFIG` the `ssh_config` with its key and known hosts, `ZOOKEEPR_TEST_SSH_CORE` a musl `zookeepr`.
//! Everything goes into one folder there, which is removed at the end; the core in it is stopped.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use zookeepr_app::conn::{Before, Launch};
use zookeepr_app::ssh_deploy::ssh_program;
use zookeepr_proto::handshake::Role;
use zookeepr_proto::msg::DaemonMsg;
use zookeepr_testkit::skip_without;

use super::{Attempt, Inbox, Item, Link, PATIENCE, Scratch, attempt, attempt_until, launch, program, ssh_of};

fn set(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

struct Real {
    destination: String,
    root: String,
}

impl Real {
    fn new(case: &str) -> Option<Real> {
        Some(Real {
            destination: set("ZOOKEEPR_TEST_SSH")?,
            root: format!(".zookeepr-home/zt{}{case}", std::process::id()),
        })
    }

    fn launch(&self, bundle: PathBuf) -> Launch {
        let mut launch = launch(&self.destination, bundle);
        let ssh = ssh_of(&mut launch);
        ssh.root = self.root.clone();
        ssh.isolated = true;
        launch
    }

    /// Runs `script` in the folder.
    fn sh(&self, script: &str) -> String {
        let Some(Before::Server(ssh)) = self.launch(PathBuf::new()).deploy else {
            unreachable!("a server")
        };
        let out = Command::new(ssh_program())
            .args(ssh.options)
            .args(["-T", "-o", "BatchMode=yes", "--", &self.destination])
            .arg(format!("mkdir -p {0} && cd {0} && {{ {script}; }}", self.root))
            .stdin(Stdio::null())
            .output()
            .expect("run ssh");
        assert!(out.status.success(), "{script}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim_end().to_owned()
    }
}

impl Drop for Real {
    fn drop(&mut self) {
        self.sh(&format!("cd && rm -rf {}", self.root));
    }
}

macro_rules! real {
    ($case:expr) => {
        match Real::new($case) {
            Some(real) => real,
            None => return skip_without("ssh-server", "ZOOKEEPR_TEST_SSH names no server"),
        }
    };
}

/// AC-SSH-12, AC-SSH-13 on a real server: installed once, a cut upload leaves nothing, two at once both connect.
#[test]
fn installs_and_survives_a_cut_and_a_race() {
    let real = real!("a");
    let scratch = Scratch::new();
    let bundle = program(&scratch.0, "echo zookeepr test", 64 << 20);
    let halfway = |a: &Attempt| a.installing.last().is_some_and(|&percent| percent >= 20);
    let mut cut = attempt_until(&real.launch(bundle.clone()), halfway);
    assert!(cut.first.is_none() && cut.ended.is_none(), "too fast to cut: {cut:?}");
    drop(cut.link.take());
    let start = std::time::Instant::now();
    while !real.sh("ls -A core").is_empty() {
        assert!(start.elapsed() < PATIENCE, "the cut upload stays");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }

    let launches = [real.launch(bundle.clone()), real.launch(bundle.clone())];
    std::thread::scope(|s| {
        for launch in &launches {
            s.spawn(|| attempt(launch).connected());
        }
    });
    assert_eq!(real.sh("ls -A core | wc -l"), "2", "one version and `newest`");
    let ours = zookeepr_app::wsl_deploy::bundle(&bundle).expect("hash the program");
    let theirs = real.sh("sha256sum <bin/zookeepr");
    assert!(theirs.starts_with(&ours.sha256), "{theirs}");
    let again = attempt(&real.launch(bundle)).connected();
    assert_eq!(again.installing, [0; 0]);
}

/// The real program: installed, its core welcomes, a second link finds the same core, and it stops when told to.
#[test]
fn a_real_core_welcomes() {
    let Some(core) = set("ZOOKEEPR_TEST_SSH_CORE") else {
        return skip_without("ssh-server", "ZOOKEEPR_TEST_SSH_CORE names no program");
    };
    let real = real!("b");
    let launch = real.launch(core.into());
    let mut pids = Vec::new();
    for _ in 0..2 {
        let start = std::time::Instant::now();
        let inbox = Inbox::default();
        let link = Link::spawn(&launch, &inbox, 0, 1).expect("start the link");
        link.wire.hello(Role::App);
        let mut stop_sent = false;
        'link: loop {
            assert!(start.elapsed() < PATIENCE, "no welcome");
            for incoming in inbox.drain() {
                match incoming.item {
                    Item::Msg(DaemonMsg::Welcome(welcome)) => {
                        eprintln!("welcome after {:?}, {:?}", start.elapsed(), welcome.persistence);
                        pids.push(welcome.pid);
                        if pids.len() == 1 {
                            break 'link;
                        }
                        link.wire.request(1, "core.stop", serde_json::json!({}));
                        stop_sent = true;
                    }
                    Item::Ended(why) => {
                        assert!(stop_sent, "{why}");
                        break 'link;
                    }
                    Item::Msg(_) | Item::Installing(_) | Item::Build(_) | Item::Why(_) => {}
                    other => panic!("{other:?}"),
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    assert!(pids.len() == 2 && pids[0] == pids[1], "{pids:?}");
}
