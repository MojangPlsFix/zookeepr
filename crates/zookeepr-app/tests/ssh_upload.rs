//! AC-SSH-64: what is typed while files go to a server over a slow connection: the test bed's `sshd` behind a narrow relay,
//! a real core, and the parts the app makes.
#![cfg(target_os = "linux")]

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr_app::conn::{Before, Inbox, Item, Launch, Link, StreamFrame};
use zookeepr_app::vm::paste::send::{Outgoing, Pace, Part};
use zookeepr_app::vm::server::{Destination, Server};
use zookeepr_proto::model::ServerKey;
use zookeepr_proto::msg::{DaemonMsg, Reply};
use zookeepr_testkit::sshd::HOST;
use zookeepr_testkit::{Must as _, Relay, Sshd, bin_dir, skip_without};

const PATIENCE: Duration = Duration::from_secs(60);
/// The connection's way there and back.
const WAY: Duration = Duration::from_millis(50);
/// A key is typed this often.
const TYPED: Duration = Duration::from_millis(130);
const KEYS: usize = 25;
/// The number of an upload's parts; each upload has its own, as the last part of the one before may still be answered.
const PART: u64 = 1000;

fn launch(sshd: &Sshd) -> Launch {
    let server = Server {
        key: ServerKey::new("box").must("a key"),
        destination: Destination::new(HOST).must("a destination"),
        name: None,
    };
    let mut launch = Launch::server(&server, false);
    launch.program = sshd.client_dir().join("ssh");
    let Some(Before::Server(ssh)) = launch.deploy.as_mut() else {
        panic!("a server's launch: {launch:?}")
    };
    ssh.bundle = bin_dir().join("zookeepr");
    ssh.root = ".local/share/zookeepr".to_owned();
    ssh.isolated = false;
    // The user said yes to setting it up there (AC-SSH-104).
    ssh.agreed = true;
    launch
}

struct App {
    link: Link,
    inbox: Inbox,
    stream: u32,
    next: u64,
    part: u64,
}

impl App {
    fn next_item(&self) -> Option<Vec<Item>> {
        let items: Vec<Item> = self.inbox.drain().into_iter().map(|incoming| incoming.item).collect();
        if items.is_empty() {
            // sleep: the poll interval of the inbox.
            std::thread::sleep(Duration::from_micros(500));
            return None;
        }
        Some(items)
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.link.wire.request(id, method, params);
        let start = Instant::now();
        loop {
            for item in self.next_item().into_iter().flatten() {
                match item {
                    Item::Msg(DaemonMsg::Response(answer)) if answer.id == id => match answer.reply {
                        Reply::Ok(result) => return result,
                        other => panic!("{method}: {other:?}"),
                    },
                    Item::Ended(why) => panic!("the link ended: {why}"),
                    _ => {}
                }
            }
            assert!(start.elapsed() < PATIENCE, "no answer to {method}");
        }
    }

    /// How long each of [`KEYS`] keys takes until its echo is here, while `files` go to `terminal`.
    fn echoes(&mut self, terminal: &str, mut files: Option<Outgoing>) -> (Vec<Duration>, u64) {
        self.part += 1;
        let (mut pace, mut asked) = (Pace::default(), None);
        let mut took = Vec::new();
        let (mut typed, mut wait) = (Instant::now(), false);
        let start = Instant::now();
        while took.len() < KEYS {
            assert!(start.elapsed() < PATIENCE, "{} echoes", took.len());
            if let Some(out) = files.as_mut().filter(|_| asked.is_none()) {
                let part = out.next(pace.size()).must("a part");
                self.put(terminal, &part);
                asked = Some(Instant::now());
            }
            if !wait && typed.elapsed() >= TYPED {
                self.link.wire.data(self.stream, b"k");
                (typed, wait) = (Instant::now(), true);
            }
            for item in self.next_item().into_iter().flatten() {
                match item {
                    Item::Msg(DaemonMsg::Response(answer)) if answer.id == self.part => {
                        assert!(matches!(answer.reply, Reply::Ok(_)), "{answer:?}");
                        pace.answered(asked.take().map_or(Duration::ZERO, |asked: Instant| asked.elapsed()));
                    }
                    Item::Stream {
                        frame: StreamFrame::Data(bytes),
                        ..
                    } => {
                        self.link
                            .wire
                            .credit(self.stream, u32::try_from(bytes.len()).must("short"));
                        if wait && bytes.contains(&b'k') {
                            took.push(typed.elapsed());
                            wait = false;
                        }
                    }
                    Item::Ended(why) => panic!("the link ended: {why}"),
                    _ => {}
                }
            }
        }
        (took, files.map_or(0, |files| files.percent()))
    }

    fn put(&self, terminal: &str, part: &Part) {
        let mut params = json!({"id": terminal, "data": part.data, "last": part.last});
        if let Some(total) = part.total {
            params["total"] = total.into();
            params["name"] = json!(part.name);
        }
        self.link.wire.request(self.part, "terminal.put_part", params);
    }
}

/// The 90th of a hundred.
fn most(mut took: Vec<Duration>) -> Duration {
    took.sort();
    took[took.len() * 9 / 10]
}

#[test]
fn a_key_waits_less_than_100_ms_behind_an_upload() {
    let mut sshd = match Sshd::start() {
        Ok(sshd) => sshd,
        Err(why) => return skip_without("sshd", &why),
    };
    let relay = Relay::to(sshd.addr());
    let inbox = Inbox::default();
    // Installed over the fast connection.
    let first = Link::spawn(&launch(&sshd), &inbox, 0, 1).must("start the link");
    let mut app = App {
        link: first,
        inbox,
        stream: 0,
        next: 1,
        part: PART,
    };
    app.link.wire.hello_app("ssh:box");
    let project = sshd.home().join("project");
    std::fs::create_dir(&project).must("a folder");
    app.ask("project.add", json!({"path": project, "folder": true}));
    let created = app.ask(
        "terminal.new",
        json!({"cwd": project, "argv": ["sh", "-c", "stty raw -echo; echo ready; exec cat"]}),
    );
    let terminal = created["id"].as_str().must("an id").to_owned();
    sshd.via(relay.addr());
    app.inbox = Inbox::default();
    app.link = Link::spawn(&launch(&sshd), &app.inbox, 0, 2).must("start the link");
    app.link.wire.hello_app("ssh:box");
    let attached = app.ask(
        "terminal.attach",
        json!({"id": terminal, "cols": 80, "rows": 24, "owner": true}),
    );
    app.stream = u32::try_from(attached["stream"].as_u64().must("a stream")).must("a stream");

    relay.delay(WAY / 2);
    // 1 and 10 Mbit/s.
    for rate in [125_000, 1_250_000] {
        relay.rate(Some(rate));
        let (alone, _) = app.echoes(&terminal, None);
        let files = Outgoing::new(vec![(
            "long.bin".to_owned(),
            1 << 30,
            Box::new(std::io::repeat(7)) as Box<dyn std::io::Read + Send>,
        )]);
        let start = Instant::now();
        let (behind, _) = app.echoes(&terminal, Some(files));
        let there: u64 = std::fs::read_dir(sshd.home().join(".local/state/zookeepr/files/.staging"))
            .must("the staged file")
            .flatten()
            .filter_map(|file| Some(file.metadata().ok()?.len()))
            .sum();
        let used = there as f64 * 4.0 / 3.0 / start.elapsed().as_secs_f64() / rate as f64;
        let (alone, behind) = (most(alone), most(behind));
        println!(
            "{rate} B/s: a key takes {alone:?}, during an upload {behind:?}; {:.0} % of the line used",
            used * 100.0
        );
        assert!(
            behind < alone + Duration::from_millis(100),
            "{rate} B/s: {alone:?}, then {behind:?}"
        );
        assert!(used > 0.2, "{rate} B/s: only {used} of the connection");
        // The next one takes its place, as a paste after a cancelled one does.
        app.next += 1;
        app.link
            .wire
            .request(app.next, "terminal.put_part", json!({"id": terminal, "data": "-"}));
        app.ask("core.status", json!({}));
    }
    app.ask("terminal.close", json!({"id": terminal, "force": true}));
}
