//! `Clock` (testing/E2E.md §2.8): the virtual time of an instance's daemons. The bootstrap sets
//! `ZOOKEEPR_TEST_CLOCK=virtual`; a daemon starts at `<h>/test/clock.json` and moves only through the wire method
//! `test.clock {advance_ms}`, which returns after every timer due by the new time has fired. `advance` moves every
//! running participant and persists the new time, so a restarted daemon continues from it.

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_proto::msg::Reply;

use crate::instance::{Instance, InstanceBuilder, TestHome};
use crate::wire::RawConn;
use crate::{Must, journey};

/// Where every virtual clock starts: 2025-12-13T07:51:40Z.
pub const VIRTUAL_EPOCH_MS: u64 = 1_765_612_300_000;

/// `{"now_ms":…}` of `clock.json`.
pub fn parse_clock(text: &str) -> Option<u64> {
    serde_json::from_str::<Value>(text).ok()?.get("now_ms")?.as_u64()
}

/// The virtual clock of one instance. Participants are its daemons' sockets, in a fixed order (by env id; one
/// native daemon until the pseudo-WSL instances of E2E-15).
///
/// Each participant is driven over one `reporter` connection kept open across advances: a connection counts as a
/// client until its handshake, so reconnecting on every advance would restart the idle clock each time.
pub struct Clock {
    file: PathBuf,
    sockets: Vec<PathBuf>,
    conns: RefCell<Vec<Option<RawConn>>>,
}

impl Clock {
    pub fn new(home: &TestHome) -> Clock {
        Clock::over(home.path("test/clock.json"), vec![home.socket().to_path_buf()])
    }

    /// A clock persisted in `file` whose participants are `sockets`, in order.
    pub fn over(file: PathBuf, sockets: Vec<PathBuf>) -> Clock {
        let conns = RefCell::new(sockets.iter().map(|_| None).collect());
        Clock { file, sockets, conns }
    }

    /// `test.clock` on participant `i`, reconnecting once when its daemon was replaced; `None` when none runs.
    fn advance_one(&self, i: usize, ms: u64) -> Option<Reply> {
        let mut conns = self.conns.borrow_mut();
        for _ in 0..2 {
            if conns[i].is_none() {
                conns[i] = Some(RawConn::connect(&self.sockets[i]).ok()?);
            }
            match conns[i].as_mut()?.call("test.clock", json!({"advance_ms": ms})) {
                Ok(reply) => return Some(reply),
                Err(_) => conns[i] = None,
            }
        }
        None
    }

    /// The persisted virtual time.
    pub fn now_ms(&self) -> u64 {
        let text = std::fs::read_to_string(&self.file).must("read clock.json");
        parse_clock(&text).must(format!("clock.json holds {text:?}"))
    }

    /// Advances every running daemon by `by` (in order) and persists the new time; returns it. A participant that
    /// is not running is skipped: it starts from the persisted time.
    #[track_caller]
    pub fn advance(&self, by: Duration) -> u64 {
        let ms = u64::try_from(by.as_millis()).must("advance fits in u64 ms");
        let mut now = self.now_ms() + ms;
        for i in 0..self.sockets.len() {
            match self.advance_one(i, ms) {
                Some(Reply::Ok(v)) => now = v["now_ms"].as_u64().must(format!("test.clock reply {v}")),
                Some(other) => panic!("test.clock: {other:?} (is the daemon a test-hooks build on the virtual clock?)"),
                // Not running, or it exited while the clock moved (an idle exit on this very advance).
                None => {}
            }
        }
        std::fs::write(&self.file, format!("{{\"now_ms\":{now}}}\n")).must("write clock.json");
        journey::record("clock", json!({"advance_ms": ms, "now_ms": now}));
        now
    }
}

impl Instance {
    /// The clients that connected since `core.log` was `from` bytes long and that the daemon has not noticed leave. It counts
    /// its idle time from when it notices: before the clock moves to an idle exit, the CLI calls before must be gone here.
    /// Needs [`InstanceBuilder::log_clients`].
    pub fn clients_since(&self, from: usize) -> usize {
        let log = self.core_log();
        let ids = |what: &str| -> std::collections::BTreeSet<String> {
            let id = |line: &str| Some(line.split_once(what)?.1.split_whitespace().next()?.to_owned());
            log[from..].lines().filter_map(id).collect()
        };
        ids("client connected client=")
            .difference(&ids("client disconnected client="))
            .count()
    }
}

impl InstanceBuilder {
    /// `core.log` says when a client connects and leaves ([`Instance::clients_since`]).
    pub fn log_clients(self) -> Self {
        self.bootstrap_env("ZOOKEEPR_LOG", "info,zookeepr::ipc::conn=debug")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advance_without_a_running_daemon_persists_the_time() {
        let dir = std::env::temp_dir().join(format!("zk-clock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("clock.json");
        std::fs::write(&file, format!("{{\"now_ms\":{VIRTUAL_EPOCH_MS}}}")).unwrap();
        let clock = Clock::over(file.clone(), vec![dir.join("no.sock")]);
        assert_eq!(clock.now_ms(), VIRTUAL_EPOCH_MS);
        assert_eq!(clock.advance(Duration::from_millis(1500)), VIRTUAL_EPOCH_MS + 1500);
        assert_eq!(clock.advance(Duration::from_secs(2)), VIRTUAL_EPOCH_MS + 3500);
        assert_eq!(
            parse_clock(&std::fs::read_to_string(&file).unwrap()),
            Some(VIRTUAL_EPOCH_MS + 3500)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn clock_file_shape() {
        assert_eq!(parse_clock(r#"{"now_ms":1765612300000}"#), Some(VIRTUAL_EPOCH_MS));
        assert_eq!(parse_clock(r#"{"now_ms":"1"}"#), None);
        assert_eq!(parse_clock("{}"), None);
        assert_eq!(parse_clock("nope"), None);
    }
}
